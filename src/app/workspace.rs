//! Sessões e chats na aplicação: seleção, criação, renomeação e remoção.
//!
//! Tudo o que muda um registro passa primeiro pelo banco; a lista em memória
//! só é alterada depois que a gravação deu certo. As operações do Git que
//! podem demorar (trocar de branch, criar um worktree) rodam em uma thread
//! própria e voltam ao laço de eventos como um [`JobDone`].

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use unicode_segmentation::UnicodeSegmentation;

use super::form::{self, Form, GitContext, RenameTarget, Request};
use super::{App, BranchView, Chat, Confirm, Mode, NoticeLevel, Overlay, Row};
use crate::chats::{self, ChatId, DEFAULT_CHAT_NAME, Workplace};
use crate::config::display_path;
use crate::git::{self, GitError};
use crate::sessions::{MAX_NAME_CHARS, Session, SessionId, Timestamp};
use crate::storage::{NewChat, StoreError};
use crate::terminal::{Terminal, TerminalId};

/// Intervalo mínimo entre duas leituras da branch em exibição.
const BRANCH_TTL: Duration = Duration::from_secs(1);

/// Intervalo mínimo entre duas gravações do nome automático de um chat: um
/// programa pode trocar o título do terminal muitas vezes por segundo.
const AUTO_NAME_GAP: Duration = Duration::from_secs(1);

/// Onde um chat novo vai trabalhar, depois de o Git ter feito a sua parte.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Placed {
    work_dir: PathBuf,
    branch: Option<String>,
    worktree: bool,
}

/// Resultado de uma operação do Git executada fora do laço de eventos.
#[derive(Debug)]
/// Operação do Git em andamento, vista do laço de eventos.
pub(super) struct Job {
    interrupt: git::Interrupt,
    /// Quantas vezes o usuário pediu para parar.
    stops: u8,
}

pub struct JobDone {
    session: SessionId,
    name: String,
    auto_name: bool,
    result: Result<Placed, String>,
}

impl App {
    // -- consultas ------------------------------------------------------------

    pub fn sessions(&self) -> &[Session] {
        &self.sessions
    }

    /// Os chats de todas as sessões, em ordem de número.
    pub fn chats(&self) -> &[Chat] {
        &self.chats
    }

    pub fn session(&self, id: SessionId) -> Option<&Session> {
        self.sessions.iter().find(|session| session.id == id)
    }

    pub fn chat(&self, id: ChatId) -> Option<&Chat> {
        self.chats.iter().find(|chat| chat.id() == id)
    }

    pub fn chats_of(&self, session: SessionId) -> impl Iterator<Item = &Chat> {
        self.chats
            .iter()
            .filter(move |chat| chat.session() == session)
    }

    /// A sessão que guarda as conversas soltas. Para quem usa não é uma
    /// sessão: não tem projeto, não se renomeia nem se remove.
    pub fn is_talks(&self, session: SessionId) -> bool {
        self.session(session)
            .is_some_and(|session| session.project_dir == self.talks_dir)
    }

    /// O nome de uma sessão como é mostrado: o do grupo das conversas soltas
    /// é guardado em português e traduzido só na exibição.
    pub fn session_title<'a>(&self, session: &'a Session) -> &'a str {
        if session.name == TALKS_NAME && session.project_dir == self.talks_dir {
            crate::tr!("Conversations", TALKS_NAME)
        } else {
            &session.name
        }
    }

    /// As sessões de projeto, sem a das conversas soltas.
    pub(super) fn projects(&self) -> impl Iterator<Item = &Session> {
        self.sessions
            .iter()
            .filter(|session| session.project_dir != self.talks_dir)
    }

    /// As linhas da barra lateral: cada sessão seguida dos seus chats e, no
    /// fim, as conversas soltas, quando há alguma.
    pub fn rows(&self) -> Vec<Row<'_>> {
        let mut rows = Vec::with_capacity(self.sessions.len() + self.chats.len());
        let talks = self.sessions.iter().find(|session| {
            session.project_dir == self.talks_dir && self.chats_of(session.id).next().is_some()
        });
        for session in self.projects().chain(talks) {
            rows.push(Row::Session(session));
            rows.extend(self.chats_of(session.id).map(Row::Chat));
        }
        rows
    }

    /// O chat selecionado na barra lateral. As sessões são só títulos: `None`
    /// quer dizer que não há chat nenhum.
    pub fn selection(&self) -> Option<ChatId> {
        self.selection
    }

    /// Posição da seleção entre as linhas da barra lateral.
    pub fn selected_row(&self) -> Option<usize> {
        let selection = self.selection?;
        self.rows()
            .iter()
            .position(|row| matches!(row, Row::Chat(chat) if chat.id() == selection))
    }

    /// O chat selecionado.
    pub fn selected_chat(&self) -> Option<&Chat> {
        self.chat(self.selection?)
    }

    /// A sessão do chat selecionado.
    pub fn selected_session(&self) -> Option<&Session> {
        self.session(self.selected_chat()?.session())
    }

    /// Diretório de trabalho do chat selecionado.
    pub fn work_dir(&self) -> Option<&Path> {
        self.selected_chat().map(Chat::work_dir)
    }

    /// Branch em uso no diretório da seleção, lida do próprio diretório.
    pub fn branch(&self) -> Option<&str> {
        self.branch.name.as_deref()
    }

    /// Processos em execução nas abas de um chat.
    pub fn running_in_chat(&self, chat: &Chat) -> usize {
        chat.tabs
            .iter()
            .filter(|tab| {
                self.manager
                    .get(tab.terminal)
                    .is_some_and(Terminal::is_running)
            })
            .count()
    }

    /// Processos em execução em todos os chats de uma sessão.
    pub fn running_in_session(&self, session: SessionId) -> usize {
        self.chats_of(session)
            .map(|chat| self.running_in_chat(chat))
            .sum()
    }

    /// Mantém a branch exibida em dia. Chamado antes de cada quadro: relê o
    /// diretório se a última leitura já tem [`BRANCH_TTL`]; caso contrário
    /// devolve o instante em que vale a pena conferi-la de novo, com
    /// [`App::recheck_branch`].
    pub fn refresh_branch(&mut self) -> Option<Instant> {
        self.branch.dir.as_ref()?;
        let due = self.branch.checked + BRANCH_TTL;
        if Instant::now() >= due {
            self.reload_branch();
            None
        } else {
            Some(due)
        }
    }

    /// Relê a branch do diretório da seleção, fora de um quadro. Devolve
    /// `true` se ela mudou — só então há o que redesenhar.
    pub fn recheck_branch(&mut self) -> bool {
        let before = self.branch.name.take();
        self.reload_branch();
        self.branch.name != before
    }

    pub(super) fn reload_branch(&mut self) {
        let dir = self.work_dir().map(Path::to_path_buf);
        self.branch = BranchView {
            name: dir.as_deref().and_then(git::current_branch),
            dir,
            checked: Instant::now(),
        };
    }

    // -- partida --------------------------------------------------------------

    /// Seleciona a sessão do diretório de partida: a que tem exatamente esse
    /// diretório (se forem várias, a usada por último); a do chat que
    /// trabalha nele (um worktree criado pelo CLT);
    /// ou, dentro do mesmo repositório Git, a que o contém. Se não há
    /// nenhuma, cria a sessão e um primeiro chat.
    pub(super) fn select_start(&mut self) -> Result<(), StoreError> {
        let dir = self.start_dir.clone();
        // Um diretório pode ter várias sessões: vale a usada por último.
        let exact = self
            .sessions
            .iter()
            .filter(|session| session.project_dir == dir)
            .max_by_key(|session| (session.last_activity_at, session.id))
            .map(|session| session.id);
        if exact.is_none()
            && let Some(chat) = self.recent_chat_in(&dir)
        {
            self.selection = Some(chat);
            self.fill_sessions();
            self.reload_branch();
            return Ok(());
        }
        let repository = git::enclosing_root(&dir);
        let found = exact.or_else(|| {
            self.sessions
                .iter()
                .filter(|session| {
                    let project = &session.project_dir;
                    dir.starts_with(project)
                        && repository
                            .as_deref()
                            .is_some_and(|root| project.starts_with(root))
                })
                .max_by_key(|session| session.project_dir.components().count())
                .map(|session| session.id)
        });

        let session = match found {
            Some(id) => id,
            None => {
                let now = Timestamp::now();
                let session = self
                    .store
                    .create_session(&default_session_name(&dir), &dir, now)?;
                let id = session.id;
                self.sessions.push(session);
                self.new_project = Some(id);
                id
            }
        };
        // Volta ao chat em que se trabalhou por último.
        self.selection = Some(match self.recent_chat_of(session) {
            Some(chat) => chat,
            None => self.first_chat(session, dir)?,
        });
        self.fill_sessions();
        self.reload_branch();
        Ok(())
    }

    /// Cria o chat vazio de uma sessão que não tem nenhum: como só os chats
    /// se selecionam, sem um a sessão ficaria fora do alcance.
    fn first_chat(&mut self, session: SessionId, work_dir: PathBuf) -> Result<ChatId, StoreError> {
        let new = NewChat {
            session,
            name: DEFAULT_CHAT_NAME.to_string(),
            auto_name: true,
            work_dir,
            branch: None,
            worktree: false,
        };
        let record = self.store.create_chat(&new, Timestamp::now())?;
        let id = record.id;
        self.chats.push(Chat::new(record));
        Ok(id)
    }

    /// Dá um chat às sessões que uma versão anterior deixou sem nenhum. Uma
    /// falha não impede o CLT de abrir: a sessão fica só com o título.
    fn fill_sessions(&mut self) {
        let empty: Vec<(SessionId, PathBuf)> = self
            .projects()
            .filter(|session| self.chats_of(session.id).next().is_none())
            .map(|session| (session.id, session.project_dir.clone()))
            .collect();
        for (session, dir) in empty {
            if let Err(error) = self.first_chat(session, dir) {
                tracing::warn!(%error, session = session.0, "sessão sem chat");
            }
        }
    }

    /// O chat usado por último em uma sessão.
    fn recent_chat_of(&self, session: SessionId) -> Option<ChatId> {
        self.chats_of(session)
            .max_by_key(|chat| (chat.record.last_activity_at, chat.id()))
            .map(Chat::id)
    }

    /// O chat usado por último entre os que trabalham exatamente em `dir`.
    fn recent_chat_in(&self, dir: &Path) -> Option<ChatId> {
        self.chats
            .iter()
            .filter(|chat| chat.work_dir() == dir)
            .max_by_key(|chat| (chat.record.last_activity_at, chat.id()))
            .map(Chat::id)
    }

    /// Seleciona um chat que trabalhe no diretório de partida, criando um na
    /// sessão selecionada se preciso. Usado quando a linha de comando pede
    /// para abrir terminais: eles nascem no diretório em que o CLT foi
    /// aberto, e não no do chat que por acaso foi usado por último (que pode
    /// ser um worktree).
    pub fn ensure_chat(&mut self) -> Result<(), String> {
        let dir = self.start_dir.clone();
        if self
            .selected_chat()
            .is_some_and(|chat| chat.work_dir() == dir)
        {
            return Ok(());
        }
        if let Some(chat) = self.recent_chat_in(&dir) {
            self.select(chat);
            return Ok(());
        }
        let session = self.selected_session().ok_or_else(|| {
            crate::tr!("no session selected", "nenhuma sessão selecionada").to_string()
        })?;
        let new = NewChat {
            session: session.id,
            name: DEFAULT_CHAT_NAME.to_string(),
            auto_name: true,
            work_dir: dir,
            branch: None,
            worktree: false,
        };
        self.add_chat(&new).map(drop)
    }

    // -- seleção --------------------------------------------------------------

    pub(super) fn step_row(&mut self, delta: isize) -> bool {
        // Só os chats: os títulos das sessões ficam pelo caminho.
        let chats: Vec<ChatId> = self
            .rows()
            .iter()
            .filter_map(|row| match row {
                Row::Chat(chat) => Some(chat.id()),
                Row::Session(_) => None,
            })
            .collect();
        if chats.is_empty() {
            return false;
        }
        let count = chats.len() as isize;
        let next = match chats.iter().position(|chat| Some(*chat) == self.selection) {
            Some(at) => (at as isize + delta).rem_euclid(count) as usize,
            None => 0,
        };
        self.select(chats[next])
    }

    /// Um clique em uma linha. No título de uma sessão, vai ao primeiro chat
    /// dela — ou fica onde está, se já é um deles.
    pub(super) fn select_row(&mut self, index: usize) -> bool {
        let chat = match self.rows().get(index) {
            Some(Row::Chat(chat)) => Some(chat.id()),
            Some(Row::Session(session)) => {
                let here = self
                    .selected_chat()
                    .is_some_and(|chat| chat.session() == session.id);
                self.chats_of(session.id)
                    .next()
                    .map(Chat::id)
                    .filter(|_| !here)
            }
            None => None,
        };
        chat.is_some_and(|chat| self.select(chat))
    }

    fn select(&mut self, selection: ChatId) -> bool {
        if self.selection == Some(selection) {
            return false;
        }
        // A aba que sai da tela foi vista.
        self.clear_attention();
        self.selection = Some(selection);
        self.after_selection_change();
        true
    }

    /// Ajusta o que depende da seleção: o modo, o foco, os indicadores de
    /// atenção e a branch exibida.
    pub(super) fn after_selection_change(&mut self) {
        let lost_input = self.mode == Mode::Input && self.selected_chat().is_none();
        let lost_terminal = self.mode == Mode::Terminal && !self.can_focus_terminal();
        if lost_input || lost_terminal {
            self.mode = Mode::Navigation;
        }
        self.clear_attention();
        self.sync_focus();
        self.reload_branch();
    }

    // -- formulários ----------------------------------------------------------

    pub(super) fn open_chat_form(&mut self) -> bool {
        let Some(session) = self.selected_session().cloned() else {
            self.notify(
                crate::tr!(
                    "create a session (S) or a standalone conversation (C)",
                    "crie uma sessão (S) ou uma conversa solta (C)"
                ),
                NoticeLevel::Info,
            );
            return true;
        };
        // Numa conversa solta não há projeto nem branch a escolher.
        if self.is_talks(session.id) {
            if let Err(message) = self.new_talk(None) {
                self.notify(message, NoticeLevel::Error);
            }
            return true;
        }
        let git = git_context(&session.project_dir);
        let worktrees = self.session_worktrees_dir(&session);
        let form = Form::new_chat(&session, git, worktrees);
        self.set_overlay(Overlay::Form(Box::new(form)))
    }

    /// Abre o formulário de sessão nova, com o nome já preenchido se ele
    /// veio de um comando.
    pub(super) fn open_session_form(&mut self, name: Option<&str>) -> bool {
        let form = match name {
            Some(name) => Form::new_session_named(name, &self.start_dir),
            None => Form::new_session(&self.start_dir),
        };
        self.set_overlay(Overlay::Form(Box::new(form)))
    }

    pub(super) fn open_rename_form(&mut self) -> bool {
        let form = self
            .selected_chat()
            .map(|chat| Form::rename(RenameTarget::Chat(chat.id()), chat.name()));
        match form {
            Some(form) => self.set_overlay(Overlay::Form(Box::new(form))),
            None => false,
        }
    }

    /// Confirma o formulário aberto. Uma recusa fica escrita nele; um pedido
    /// que depende do Git deixa o formulário à espera do resultado.
    pub(super) fn submit_form(&mut self) -> bool {
        let request = match &mut self.overlay {
            Overlay::Form(form) if form.is_busy() => return false,
            Overlay::Form(form) => {
                // Enter no nome de uma sessão nova, sem diretório: falta ele.
                if form.advance() {
                    return true;
                }
                match form.submit() {
                    Ok(request) => request,
                    Err(message) => {
                        form.set_error(message);
                        return true;
                    }
                }
            }
            _ => return false,
        };
        let outcome = match request {
            // O perfil tem um caminho próprio: pode pedir uma confirmação e,
            // ao terminar, volta ao seletor.
            Request::SaveProfile { id, settings } => return self.submit_profile(id, settings),
            Request::SaveRole { .. } | Request::SetBehavior { .. } => {
                return self.submit_role(request);
            }
            Request::SaveTeam { session, draft } => return self.submit_team(session, draft),
            Request::RenameChat { id, name } => {
                self.rename_chat(id, name.as_deref()).map(|()| None)
            }
            Request::RenameSession { id, name } => self.rename_session(id, &name).map(|()| None),
            Request::CreateSession { dir, name } => {
                self.create_session(dir.as_deref(), name).map(|()| None)
            }
            Request::CreateChat {
                session,
                name,
                auto_name,
                place,
            } => self.create_chat(session, name, auto_name, place),
        };
        match (outcome, &mut self.overlay) {
            (Ok(None), _) => {
                self.overlay = Overlay::None;
                self.sync_focus();
                self.offer_team();
            }
            (Ok(Some(waiting)), Overlay::Form(form)) => form.set_busy(Some(waiting)),
            (Err(message), Overlay::Form(form)) => form.set_error(message),
            (Ok(Some(_)), _) => {}
            (Err(message), _) => self.notify(message, NoticeLevel::Error),
        }
        true
    }

    // -- sessões --------------------------------------------------------------

    /// Cria uma sessão no diretório digitado ou, sem ele, no diretório em
    /// que o CLT foi aberto.
    fn create_session(
        &mut self,
        typed_dir: Option<&str>,
        name: Option<String>,
    ) -> Result<(), String> {
        let dir = match typed_dir {
            Some(typed) => resolve_dir(typed, &self.start_dir)?,
            None => existing_dir(&self.start_dir)?,
        };
        let name = name.unwrap_or_else(|| default_session_name(&dir));
        let session = self
            .store
            .create_session(&name, &dir, Timestamp::now())
            .map_err(|error| error.to_string())?;
        let id = session.id;
        self.sessions.push(session);
        self.new_project = Some(id);
        // Um chat já pronto: é nele que se começa.
        let chat = self
            .first_chat(id, dir)
            .map_err(|error| error.to_string())?;
        self.select(chat);
        Ok(())
    }

    pub(super) fn rename_session(&mut self, id: SessionId, name: &str) -> Result<(), String> {
        self.store
            .rename_session(id, name)
            .map_err(|error| error.to_string())?;
        if let Some(session) = self.sessions.iter_mut().find(|s| s.id == id) {
            session.name = name.to_string();
        }
        Ok(())
    }

    /// Remove uma sessão e os chats dela: encerra os processos e apaga os
    /// registros. Nenhum arquivo, branch ou worktree é tocado.
    pub(super) fn remove_session(&mut self, id: SessionId) {
        let Some(index) = self.sessions.iter().position(|s| s.id == id) else {
            return;
        };
        if let Err(error) = self.store.delete_session(id) {
            self.notify(
                crate::trf!(
                    "the session was not removed: {error}",
                    "a sessão não foi removida: {error}"
                ),
                NoticeLevel::Error,
            );
            return;
        }
        let (gone, kept): (Vec<Chat>, Vec<Chat>) = std::mem::take(&mut self.chats)
            .into_iter()
            .partition(|chat| chat.session() == id);
        self.chats = kept;
        for chat in &gone {
            // O plano em execução no chat termina aqui, com o relatório.
            self.team_drop(chat.id());
            self.drop_flow(chat.id());
            self.close_terminals(chat);
        }
        let session = self.sessions.remove(index);
        self.project_teams.remove(&id);
        if self
            .selection
            .is_some_and(|chat| gone.iter().any(|gone| gone.id() == chat))
        {
            // A seleção passa à sessão que ocupou o lugar, ou à anterior; sem
            // projetos, a uma conversa solta.
            let next = self
                .sessions
                .get(index)
                .filter(|next| next.project_dir != self.talks_dir)
                .or_else(|| self.projects().last())
                .map(|next| next.id);
            self.selection = next
                .and_then(|next| self.recent_chat_of(next))
                .or_else(|| self.chats.last().map(Chat::id));
        }
        self.after_selection_change();
        self.notify(
            crate::trf!(
                "session \"{}\" removed",
                "sessão \"{}\" removida",
                session.name
            ),
            NoticeLevel::Info,
        );
    }

    // -- conversas soltas -------------------------------------------------------

    /// Cria uma conversa que não é de nenhum projeto. Os agentes precisam
    /// rodar em alguma pasta: usam a das conversas, dentro da do CLT.
    pub(super) fn new_talk(&mut self, name: Option<String>) -> Result<(), String> {
        let dir = self.talks_dir.clone();
        std::fs::create_dir_all(&dir).map_err(|error| {
            crate::trf!(
                "could not create {}: {error}",
                "não foi possível criar {}: {error}",
                display_path(&dir)
            )
        })?;
        let found = self
            .sessions
            .iter()
            .find(|session| session.project_dir == dir)
            .map(|session| session.id);
        let session = match found {
            Some(id) => id,
            None => {
                let session = self
                    .store
                    .create_session(TALKS_NAME, &dir, Timestamp::now())
                    .map_err(|error| error.to_string())?;
                let id = session.id;
                self.sessions.push(session);
                id
            }
        };
        let auto_name = name.is_none();
        let name = name.unwrap_or_else(|| DEFAULT_CHAT_NAME.to_string());
        self.create_chat(session, name, auto_name, Workplace::CurrentDir)?;
        Ok(())
    }

    // -- chats ----------------------------------------------------------------

    /// Cria um chat. No diretório da sessão a criação é imediata; as demais
    /// opções passam antes pelo Git, em segundo plano, e devolvem o texto a
    /// exibir enquanto isso. Com `auto_name`, o nome é provisório: o chat
    /// passa a se chamar como a primeira aba dele se intitular.
    pub(super) fn create_chat(
        &mut self,
        session: SessionId,
        name: String,
        auto_name: bool,
        place: Workplace,
    ) -> Result<Option<&'static str>, String> {
        let Some(found) = self.session(session) else {
            return Err(
                crate::tr!("the session no longer exists", "a sessão não existe mais").to_string(),
            );
        };
        let project_dir = found.project_dir.clone();
        if !project_dir.is_dir() {
            return Err(crate::trf!(
                "the session directory no longer exists: {}",
                "o diretório da sessão não existe mais: {}",
                display_path(&project_dir)
            ));
        }
        let waiting = match &place {
            Workplace::CurrentDir => {
                let new = NewChat {
                    session,
                    name,
                    auto_name,
                    work_dir: project_dir,
                    branch: None,
                    worktree: false,
                };
                return self.add_chat(&new).map(|_| None);
            }
            Workplace::ExistingBranch(_) => crate::tr!("switching branch…", "trocando de branch…"),
            Workplace::NewBranch(_) => crate::tr!("creating the branch…", "criando a branch…"),
            Workplace::Worktree { .. } => {
                crate::tr!("creating the worktree…", "criando o worktree…")
            }
        };
        let worktrees = self.session_worktrees_dir(found);
        let jobs = self.jobs.clone();
        let interrupt = git::Interrupt::default();
        let handle = interrupt.clone();
        std::thread::Builder::new()
            .name("clt-git".to_string())
            .spawn(move || {
                // Aconteça o que acontecer, um resultado é enviado: sem ele
                // o formulário ficaria esperando para sempre.
                let attempt = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    prepare_place(&project_dir, &place, &worktrees, &handle)
                }));
                let result = match attempt {
                    Ok(result) => result.map_err(|error| error.to_string()),
                    Err(_) => Err(crate::tr!(
                        "internal failure during the Git operation",
                        "falha interna durante a operação do Git"
                    )
                    .to_string()),
                };
                // Se a aplicação já saiu, não há a quem avisar.
                let _ = jobs.send(JobDone {
                    session,
                    name,
                    auto_name,
                    result,
                });
            })
            .map_err(|error| {
                crate::trf!(
                    "could not start the operation: {error}",
                    "não foi possível iniciar a operação: {error}"
                )
            })?;
        self.job = Some(Job {
            interrupt,
            stops: 0,
        });
        Ok(Some(waiting))
    }

    /// Há uma operação do Git em andamento, com o formulário à espera dela.
    pub fn job_running(&self) -> bool {
        self.job.is_some()
    }

    /// O usuário pediu para sair do formulário com o Git ainda trabalhando.
    /// O primeiro pedido só avisa: interromper uma troca de branch pode
    /// deixá-la pela metade. O segundo pede ao Git que pare; do terceiro em
    /// diante ele é encerrado à força.
    pub(super) fn stop_job(&mut self) -> bool {
        let Some(job) = &mut self.job else {
            return false;
        };
        job.stops = job.stops.saturating_add(1);
        let status = match job.stops {
            1 => {
                crate::tr!(
                    "Git is still working · Esc again interrupts (the operation may be left half done)",
                    "o Git ainda está trabalhando · Esc de novo interrompe (a operação pode ficar pela metade)"
                )
            }
            2 => {
                job.interrupt.signal(false);
                crate::tr!(
                    "interrupting Git… · Esc again force-kills it",
                    "interrompendo o Git… · Esc de novo encerra à força"
                )
            }
            _ => {
                job.interrupt.signal(true);
                crate::tr!("force-killing Git…", "encerrando o Git à força…")
            }
        };
        if let Overlay::Form(form) = &mut self.overlay {
            form.set_busy(Some(status));
        }
        true
    }

    /// Recebe o resultado de uma operação do Git e conclui a criação do chat.
    pub fn on_job(&mut self, done: JobDone) -> bool {
        let JobDone {
            session,
            name,
            auto_name,
            result,
        } = done;
        let interrupted = self.job.take().is_some_and(|job| job.stops >= 2);
        let result = result.map_err(|error| {
            if interrupted {
                // O Git foi interrompido a pedido: o que ele já tinha feito
                // fica como está, e o usuário precisa saber onde olhar.
                crate::tr!("operation interrupted · check the repository with `git status` and `git worktree list`", "operação interrompida · confira o repositório com `git status` e `git worktree list`")
                    .to_string()
            } else {
                error
            }
        });
        let outcome = result.and_then(|placed| {
            let new = NewChat {
                session,
                name,
                auto_name,
                work_dir: placed.work_dir,
                branch: placed.branch,
                worktree: placed.worktree,
            };
            // O Git já fez a parte dele: se a gravação falhar, o usuário
            // precisa saber o que ficou para trás.
            match self.add_chat(&new) {
                Ok(id) => Ok((id, new)),
                Err(error) if new.worktree => Err(crate::trf!(
                    "the worktree was created at {}, but the chat could not be saved: {error}",
                    "o worktree foi criado em {}, mas o chat não pôde ser gravado: {error}",
                    display_path(&new.work_dir)
                )),
                Err(error) => Err(crate::trf!(
                    "the branch was switched, but the chat could not be saved: {error}",
                    "a branch foi trocada, mas o chat não pôde ser gravado: {error}"
                )),
            }
        });
        match outcome {
            Ok((id, new)) => {
                if matches!(&self.overlay, Overlay::Form(form) if form.is_busy()) {
                    self.overlay = Overlay::None;
                }
                let branch = new.branch.as_deref().unwrap_or_default();
                let text = if new.worktree {
                    crate::trf!(
                        "chat {id:02} created · worktree at {}",
                        "chat {id:02} criado · worktree em {}",
                        display_path(&new.work_dir)
                    )
                } else {
                    crate::trf!(
                        "chat {id:02} created · session directory on branch {branch}",
                        "chat {id:02} criado · diretório da sessão na branch {branch}"
                    )
                };
                self.notify(text, NoticeLevel::Info);
            }
            Err(message) => {
                // Fica também no registro: a mensagem pode trazer o caminho
                // de algo que o Git criou e a janela nem sempre a mostra toda.
                tracing::warn!(%message, "criação de chat não concluída");
                match &mut self.overlay {
                    Overlay::Form(form) if form.is_busy() => form.set_error(message),
                    _ => self.notify(message, NoticeLevel::Error),
                }
                // Mesmo sem chat novo, o Git pode ter trocado a branch do
                // diretório (uma operação interrompida, um hook que falhou).
                self.reload_branch();
            }
        }
        self.sync_focus();
        true
    }

    /// Grava um chat novo, coloca-o na lista e o seleciona.
    fn add_chat(&mut self, new: &NewChat) -> Result<ChatId, String> {
        let now = Timestamp::now();
        let record = self
            .store
            .create_chat(new, now)
            .map_err(|error| error.to_string())?;
        let id = record.id;
        self.chats.push(Chat::new(record));
        if let Some(session) = self.sessions.iter_mut().find(|s| s.id == new.session) {
            session.last_activity_at = now;
        }
        self.select(id);
        Ok(id)
    }

    /// Dá ao chat o nome que o usuário escolheu, que fica fixo. Sem nome, o
    /// chat volta a acompanhar o título da primeira aba.
    pub(super) fn rename_chat(&mut self, id: ChatId, name: Option<&str>) -> Result<(), String> {
        let (name, auto_name) = match name {
            Some(name) => (name, false),
            None => (DEFAULT_CHAT_NAME, true),
        };
        self.store
            .rename_chat(id, name, auto_name)
            .map_err(|error| error.to_string())?;
        if let Some(index) = self.chats.iter().position(|chat| chat.id() == id) {
            let chat = &mut self.chats[index];
            chat.record.name = name.to_string();
            chat.record.auto_name = auto_name;
            chat.name_unsaved = false;
            chat.name_saved_at = None;
            // De volta ao automático: a primeira aba já pode ter um título.
            self.name_after_first_tab(index);
        }
        Ok(())
    }

    // -- nome automático --------------------------------------------------------

    /// O programa de uma aba trocou o título do terminal. Se ela é a primeira
    /// do chat e o nome do chat é automático, o chat passa a se chamar como o
    /// programa se intitula. Devolve `true` se o nome mudou.
    pub(super) fn follow_title(&mut self, id: TerminalId) -> bool {
        let first_of = |chat: &Chat| chat.tabs.first().is_some_and(|tab| tab.terminal == id);
        match self.chats.iter().position(first_of) {
            Some(index) => self.name_after_first_tab(index),
            None => false,
        }
    }

    /// Dá ao chat em `index` o nome que a primeira aba dele se deu, se o nome
    /// do chat for automático e o título servir de nome.
    pub(super) fn name_after_first_tab(&mut self, index: usize) -> bool {
        let Some(chat) = self.chats.get(index).filter(|chat| chat.record.auto_name) else {
            return false;
        };
        // No chat não há título de janela: vale o primeiro prompt.
        let title = chat.tabs.first().and_then(|tab| match self.talk_of(tab) {
            Some(talk) => talk.first_prompt(),
            None => self.tab_title(tab),
        });
        let Some(title) = title else {
            return false;
        };
        // A pasta do projeto já aparece na sessão: no título, ela é ruído.
        let folder = |dir: &Path| {
            dir.file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        let work = folder(chat.work_dir());
        let project = self
            .session(chat.session())
            .map(|session| folder(&session.project_dir))
            .unwrap_or_default();
        let Some(name) = chats::name_from_title(&title, &[&work, &project]) else {
            return false;
        };
        if name == chat.record.name {
            return false;
        }
        let chat = &mut self.chats[index];
        chat.record.name = name;
        chat.name_unsaved = true;
        self.save_auto_names(false);
        true
    }

    /// Grava os nomes automáticos que mudaram. A lista em memória já está
    /// atualizada; sem `force`, cada chat é gravado no máximo uma vez por
    /// [`AUTO_NAME_GAP`], e o que ficou para depois é gravado no próximo
    /// evento de um terminal ou ao sair.
    ///
    /// Devolve `true` se algum nome mostrado mudou: o banco pode dizer que o
    /// nome de um chat deixou de ser automático (outra instância do CLT
    /// gravou um nome escolhido pelo usuário), e esse nome prevalece.
    pub(super) fn save_auto_names(&mut self, force: bool) -> bool {
        let mut changed = false;
        for chat in &mut self.chats {
            if !chat.name_unsaved {
                continue;
            }
            let due = chat
                .name_saved_at
                .is_none_or(|at| at.elapsed() >= AUTO_NAME_GAP);
            if !(force || due) {
                continue;
            }
            chat.name_unsaved = false;
            chat.name_saved_at = Some(Instant::now());
            let id = chat.record.id;
            match self.store.save_auto_name(id, &chat.record.name) {
                Ok(None) => {}
                Ok(Some(chosen)) => {
                    chat.record.name = chosen;
                    chat.record.auto_name = false;
                    changed = true;
                }
                // O nome é automático: se não puder ser gravado, o chat volta
                // ao anterior no próximo início, e nada do usuário se perde.
                Err(error) => {
                    tracing::warn!(%error, chat = id.0, "nome automático do chat não gravado");
                }
            }
        }
        changed
    }

    /// Remove um chat: encerra os processos dele e apaga o registro, o
    /// rascunho e o histórico de prompts. O diretório de trabalho, a branch
    /// e o worktree ficam como estão.
    pub(super) fn remove_chat(&mut self, id: ChatId) {
        let Some(index) = self.chats.iter().position(|chat| chat.id() == id) else {
            return;
        };
        if let Err(error) = self.store.delete_chat(id) {
            self.notify(
                crate::trf!(
                    "the chat was not removed: {error}",
                    "o chat não foi removido: {error}"
                ),
                NoticeLevel::Error,
            );
            return;
        }
        // Quem herda a seleção: o chat seguinte da sessão ou o anterior.
        let session = self.chats[index].session();
        let siblings: Vec<ChatId> = self.chats_of(session).map(Chat::id).collect();
        let at = siblings.iter().position(|c| *c == id).unwrap_or(0);
        let heir = siblings
            .get(at + 1)
            .or_else(|| at.checked_sub(1).and_then(|before| siblings.get(before)))
            .copied();

        let chat = self.chats.remove(index);
        // O plano em execução no chat termina aqui, com o relatório.
        self.team_drop(id);
        self.drop_flow(id);
        self.close_terminals(&chat);
        // O último chat de um projeto dá lugar a um vazio: sem nenhum, a
        // sessão não seria alcançada. As conversas soltas não: o grupo some.
        let mut heir = heir;
        if heir.is_none() && !self.is_talks(session) {
            let dir = self.session(session).map(|s| s.project_dir.clone());
            match dir.map(|dir| self.first_chat(session, dir)) {
                Some(Ok(fresh)) => heir = Some(fresh),
                Some(Err(error)) => tracing::warn!(%error, "sessão sem chat"),
                None => {}
            }
        }
        if self.selection == Some(id) {
            self.selection = heir
                .or_else(|| {
                    let project = self.projects().last()?.id;
                    self.recent_chat_of(project)
                })
                .or_else(|| self.chats.last().map(Chat::id));
        }
        self.after_selection_change();
        self.notify(
            crate::trf!(
                "chat {id:02} · {} removed",
                "chat {id:02} · {} removido",
                chat.name()
            ),
            NoticeLevel::Info,
        );
    }

    fn close_terminals(&mut self, chat: &Chat) {
        for tab in &chat.tabs {
            if self.focused == Some(tab.terminal) {
                self.focused = None;
            }
            self.manager.close(tab.terminal);
        }
    }

    /// Pede a confirmação para remover o chat selecionado.
    pub(super) fn request_remove(&mut self) -> bool {
        match self.selection {
            Some(id) => self.set_overlay(Overlay::Confirm(Confirm::RemoveChat(id))),
            None => false,
        }
    }

    /// Registra atividade no chat selecionado e na sessão dele.
    pub(super) fn touch_selected_chat(&mut self) {
        let Some(index) = self.chat_index() else {
            return;
        };
        let now = Timestamp::now();
        let (id, session) = (self.chats[index].id(), self.chats[index].session());
        match self.store.touch_chat(id, now) {
            Ok(()) => {
                self.chats[index].record.last_activity_at = now;
                if let Some(session) = self.sessions.iter_mut().find(|s| s.id == session) {
                    session.last_activity_at = now;
                }
            }
            // Perder um carimbo de atividade não justifica interromper o uso.
            Err(error) => tracing::warn!(%error, chat = id.0, "registrar atividade do chat"),
        }
    }

    /// Pasta dos worktrees de uma sessão: `<worktrees>/<projeto>-<id>`.
    fn session_worktrees_dir(&self, session: &Session) -> PathBuf {
        let project = session
            .project_dir
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.worktrees_dir.join(format!(
            "{}-{}",
            chats::worktree_dir_name(&project),
            session.id
        ))
    }
}

/// O que o Git sabe do diretório de uma sessão.
fn git_context(dir: &Path) -> GitContext {
    let unavailable = |error: GitError| GitContext::Unavailable(error.to_string());
    match git::repository_root(dir) {
        Ok(Some(_)) => match git::branches(dir) {
            Ok(branches) => GitContext::Repository {
                current: git::current_branch(dir),
                branches,
            },
            Err(error) => unavailable(error),
        },
        Ok(None) => GitContext::NotARepository,
        Err(error) => unavailable(error),
    }
}

/// Prepara o lugar de trabalho de um chat. Executa o Git e pode demorar; por
/// isso roda fora do laço de eventos.
fn prepare_place(
    project_dir: &Path,
    place: &Workplace,
    worktrees_dir: &Path,
    interrupt: &git::Interrupt,
) -> Result<Placed, GitError> {
    let in_project = |branch: &str| Placed {
        work_dir: project_dir.to_path_buf(),
        branch: Some(branch.to_string()),
        worktree: false,
    };
    match place {
        // O formulário resolve este caso sem thread (ele não usa o Git); a
        // função continua correta para ele.
        Workplace::CurrentDir => Ok(Placed {
            work_dir: project_dir.to_path_buf(),
            branch: None,
            worktree: false,
        }),
        Workplace::ExistingBranch(branch) => {
            git::switch_branch(project_dir, branch, interrupt)?;
            Ok(in_project(branch))
        }
        Workplace::NewBranch(branch) => {
            git::create_branch(project_dir, branch, interrupt)?;
            Ok(in_project(branch))
        }
        Workplace::Worktree { branch } => {
            let root = git::repository_root(project_dir)?.ok_or_else(|| {
                GitError::Failed(
                    crate::tr!(
                        "the session directory is not a Git repository",
                        "o diretório da sessão não é um repositório Git"
                    )
                    .to_string(),
                )
            })?;
            std::fs::create_dir_all(worktrees_dir).map_err(|error| {
                GitError::Failed(crate::trf!(
                    "could not create the worktrees folder ({}): {error}",
                    "não foi possível criar a pasta dos worktrees ({}): {error}",
                    display_path(worktrees_dir)
                ))
            })?;
            let path = form::worktree_path(worktrees_dir, branch);
            git::add_worktree(project_dir, &path, branch, interrupt)?;
            // A sessão pode ser uma subpasta do repositório: o chat trabalha
            // na mesma subpasta dentro do worktree.
            let inside = project_dir
                .strip_prefix(&root)
                .ok()
                .filter(|relative| !relative.as_os_str().is_empty())
                .map(|relative| path.join(relative))
                .filter(|dir| dir.is_dir());
            Ok(Placed {
                work_dir: inside.unwrap_or(path),
                branch: Some(branch.clone()),
                worktree: true,
            })
        }
    }
}

/// Transforma o caminho digitado em um diretório existente, em forma
/// canônica. `~` vale como o diretório pessoal; caminhos relativos partem de
/// `base`.
fn resolve_dir(typed: &str, base: &Path) -> Result<PathBuf, String> {
    let home = || {
        std::env::var_os("HOME")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .ok_or_else(|| {
                crate::tr!(
                    "HOME is not set; use a full path",
                    "HOME não está definido; use um caminho completo"
                )
                .to_string()
            })
    };
    let expanded = match typed.strip_prefix('~') {
        Some("") => home()?,
        Some(rest) if rest.starts_with('/') => home()?.join(rest.trim_start_matches('/')),
        _ => PathBuf::from(typed),
    };
    let absolute = if expanded.is_absolute() {
        expanded
    } else {
        base.join(expanded)
    };
    existing_dir(&absolute)
}

/// `path` em forma canônica, se for um diretório que existe.
fn existing_dir(path: &Path) -> Result<PathBuf, String> {
    let canonical = std::fs::canonicalize(path).map_err(|_| {
        crate::trf!(
            "directory not found: {}",
            "diretório não encontrado: {}",
            path.display()
        )
    })?;
    if !canonical.is_dir() {
        return Err(crate::trf!(
            "not a directory: {}",
            "não é um diretório: {}",
            canonical.display()
        ));
    }
    Ok(canonical)
}

/// Nome do grupo das conversas soltas.
const TALKS_NAME: &str = "Conversas";

/// Pasta das conversas soltas: `<pasta do CLT>/conversas`.
pub(super) fn talks_dir(worktrees_dir: &Path) -> PathBuf {
    let home = worktrees_dir.parent().unwrap_or(worktrees_dir);
    std::fs::canonicalize(home)
        .unwrap_or_else(|_| home.to_path_buf())
        .join("conversas")
}

/// Nome de uma sessão criada sem nome: o da pasta do projeto.
fn default_session_name(dir: &Path) -> String {
    let raw = dir
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| dir.display().to_string());
    let clean: String = raw.chars().filter(|ch| !ch.is_control()).collect();
    let name: String = clean.trim().graphemes(true).take(MAX_NAME_CHARS).collect();
    if name.trim().is_empty() {
        "Sessão".to_string()
    } else {
        name.trim().to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("clt-ws-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::canonicalize(dir).unwrap()
    }

    #[test]
    fn typed_directories_are_resolved_and_checked() {
        let base = temp_dir("resolve");
        std::fs::create_dir_all(base.join("projeto/sub")).unwrap();
        std::fs::write(base.join("arquivo.txt"), "x").unwrap();

        assert_eq!(resolve_dir("projeto", &base), Ok(base.join("projeto")));
        assert_eq!(
            resolve_dir("projeto/sub/..", &base),
            Ok(base.join("projeto"))
        );
        let absolute = base.join("projeto/sub");
        assert_eq!(
            resolve_dir(&absolute.display().to_string(), Path::new("/")),
            Ok(absolute)
        );
        assert!(
            resolve_dir("não-existe", &base)
                .unwrap_err()
                .starts_with("diretório não encontrado")
        );
        assert!(
            resolve_dir("arquivo.txt", &base)
                .unwrap_err()
                .starts_with("não é um diretório")
        );
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn tilde_means_the_home_directory() {
        // Lê `HOME` sem alterá-lo: outros testes rodam em paralelo.
        let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
            return;
        };
        let Ok(home) = std::fs::canonicalize(home) else {
            return;
        };
        assert_eq!(resolve_dir("~", Path::new("/")), Ok(home.clone()));
        assert_eq!(resolve_dir("~/", Path::new("/")), Ok(home));
        // `~usuario` não é expandido: vira um nome de pasta comum.
        assert!(resolve_dir("~ninguem-clt", Path::new("/")).is_err());
    }

    #[test]
    fn session_name_comes_from_the_folder() {
        assert_eq!(default_session_name(Path::new("/projetos/loja")), "loja");
        assert_eq!(default_session_name(Path::new("/")), "/");
        let long = format!("/tmp/{}", "ã".repeat(MAX_NAME_CHARS + 20));
        assert_eq!(
            default_session_name(Path::new(&long)),
            "ã".repeat(MAX_NAME_CHARS)
        );
    }
}
