//! Formulários das janelas de criação e de renomeação.
//!
//! Só estado e regras: nada aqui desenha nem lê o teclado. A interface recebe
//! uma descrição pronta ([`FormView`]) e a pinta linha a linha; a aplicação
//! recebe um pedido ([`Request`]) quando o formulário é confirmado. A única
//! consulta ao disco é a de [`worktree_path`], que confere se a pasta de
//! destino de um worktree já existe.

use std::path::{Path, PathBuf};

use super::profile_form::ProfileForm;
use super::prompt::{EditOp, PromptEditor};
use super::role_form::RoleForm;
use super::team_form::{TeamDraft, TeamForm};
use crate::agents::{Profile, ProfileId, ProfileSettings, Provider};
use crate::chats::{self, ChatId, DEFAULT_CHAT_NAME, Workplace};
use crate::config::display_path;
use crate::roles::{Role, RoleId, RoleSettings};
use crate::sessions::{Session, SessionId, validate_name};

/// Largura passada ao editor nos campos de uma linha só (ela só importa para
/// os movimentos verticais, que esses campos não têm).
const FIELD_WIDTH: usize = 4096;
/// Quantas branches a lista de escolha mostra de cada vez.
pub const BRANCH_ROWS: usize = 4;

/// O que o campo do nome de um chat mostra quando está vazio e nada mais
/// serve de nome.
const AUTO_NAME_HINT: crate::i18n::Text = crate::tx!(
    "blank: the name the first tab gives",
    "em branco: o nome que a primeira aba der"
);

/// O que se sabe do Git no diretório da sessão ao abrir o formulário.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GitContext {
    Repository {
        /// Branch em uso no diretório da sessão.
        current: Option<String>,
        /// Branches locais.
        branches: Vec<String>,
    },
    NotARepository,
    /// O `git` não pôde ser executado; o texto diz por quê.
    Unavailable(String),
}

/// As opções de lugar de trabalho de um chat novo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    CurrentDir,
    ExistingBranch,
    NewBranch,
    Worktree,
}

impl Place {
    pub const ALL: [Place; 4] = [
        Place::CurrentDir,
        Place::ExistingBranch,
        Place::NewBranch,
        Place::Worktree,
    ];

    fn needs_branch(self) -> bool {
        self != Place::CurrentDir
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ChatField {
    Name,
    Place,
    Branch,
}

/// Formulário de um chat novo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatForm {
    session: SessionId,
    name: PromptEditor,
    place: Place,
    branch: PromptEditor,
    /// Posição escolhida entre as branches que passam pelo filtro.
    pick: usize,
    focus: ChatField,
    git: GitContext,
    /// Pasta em que os worktrees desta sessão são criados.
    worktrees_dir: PathBuf,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SessionField {
    Name,
    Dir,
}

/// Formulário de uma sessão nova.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionForm {
    dir: PromptEditor,
    name: PromptEditor,
    focus: SessionField,
    /// O diretório em que o CLT foi aberto: é o que vale quando o campo do
    /// diretório fica em branco.
    start_dir: PathBuf,
}

/// O que um formulário de renomeação renomeia.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenameTarget {
    Chat(ChatId),
    Session(SessionId),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenameForm {
    target: RenameTarget,
    name: PromptEditor,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FormKind {
    NewChat(ChatForm),
    NewSession(SessionForm),
    Rename(RenameForm),
    Profile(Box<ProfileForm>),
    Role(Box<RoleForm>),
    Team(Box<TeamForm>),
}

/// Uma janela de formulário aberta.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Form {
    title: String,
    kind: FormKind,
    /// Por que a última confirmação foi recusada.
    error: Option<String>,
    /// Operação em andamento; enquanto houver uma, o formulário não aceita
    /// edição, confirmação nem cancelamento.
    busy: Option<&'static str>,
    /// O usuário já foi avisado de que fechar descarta o que alterou.
    discard_armed: bool,
}

/// O que o usuário pediu ao confirmar um formulário.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    CreateChat {
        session: SessionId,
        name: String,
        /// O campo do nome ficou vazio: o chat acompanha o título da
        /// primeira aba.
        auto_name: bool,
        place: Workplace,
    },
    CreateSession {
        /// Caminho como foi digitado (pode ter `~` ou ser relativo). `None`:
        /// o campo ficou em branco, e vale o diretório em que o CLT foi
        /// aberto.
        dir: Option<String>,
        /// `None`: usar o nome da pasta.
        name: Option<String>,
    },
    RenameChat {
        id: ChatId,
        /// `None`: o nome volta a acompanhar o título da primeira aba.
        name: Option<String>,
    },
    RenameSession {
        id: SessionId,
        name: String,
    },
    SaveProfile {
        /// `None`: um perfil novo.
        id: Option<ProfileId>,
        settings: ProfileSettings,
    },
    SaveRole {
        /// `None`: uma role nova.
        id: Option<RoleId>,
        settings: RoleSettings,
    },
    /// O prompt de uma role da equipe, na janela dela.
    SetBehavior {
        seat: usize,
        text: String,
    },
    SaveTeam {
        session: SessionId,
        draft: TeamDraft,
    },
}

/// Uma linha de um formulário, pronta para ser desenhada.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FormLine<'a> {
    Blank,
    Label(&'static str),
    /// Campo de texto de uma linha.
    Field {
        editor: &'a PromptEditor,
        placeholder: String,
        focused: bool,
    },
    /// Opção de escolha única.
    Option {
        label: String,
        chosen: bool,
        focused: bool,
        enabled: bool,
    },
    /// Item de uma lista filtrada (as branches existentes).
    Item {
        label: &'a str,
        picked: bool,
    },
    Hint(String),
    /// Um caminho: se não couber, é o fim dele que precisa ficar à vista.
    Path {
        label: &'static str,
        path: String,
    },
    /// Campo de texto de uma linha, com o nome à esquerda.
    Row {
        label: &'static str,
        editor: &'a PromptEditor,
        placeholder: String,
        focused: bool,
    },
    /// Escolha entre valores fixos, trocada com ←/→.
    Choice {
        label: &'static str,
        value: String,
        focused: bool,
        /// O valor escolhido pede atenção (reduz confirmações).
        alert: bool,
        /// Nada foi escolhido: vale o padrão.
        unset: bool,
    },
    /// Uma role da equipe e o agente que a faz.
    Seat {
        role: &'a str,
        agent: &'a str,
        chosen: bool,
        note: &'static str,
        focused: bool,
        /// O agente não existe ou o CLI dele não está instalado.
        missing: bool,
    },
    /// Campo de texto de várias linhas; ocupa `rows` linhas do formulário e
    /// quebra o texto em `width` colunas.
    Area {
        label: &'static str,
        editor: &'a PromptEditor,
        placeholder: String,
        focused: bool,
        rows: usize,
        width: usize,
    },
}

impl FormLine<'_> {
    /// Quantas linhas da janela esta linha do formulário ocupa.
    pub fn height(&self) -> usize {
        match self {
            FormLine::Area { rows, .. } => *rows,
            _ => 1,
        }
    }
}

/// Uma linha fixa abaixo dos campos de um formulário.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FooterLine {
    pub text: String,
    /// Um alerta (em vermelho); senão, uma dica.
    pub alert: bool,
}

/// Descrição de um formulário para a interface.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormView<'a> {
    pub title: &'a str,
    pub lines: Vec<FormLine<'a>>,
    /// Nome da ação que o Enter dispara.
    pub accept: &'static str,
    pub error: Option<&'a str>,
    pub busy: Option<&'static str>,
    /// Aviso que não impede nada (fechar descarta as alterações).
    pub notice: Option<&'static str>,
    /// Linhas fixas abaixo dos campos, sempre visíveis.
    pub footer: Vec<FooterLine>,
    /// Linha de `lines` com o campo em foco, para a rolagem em janelas
    /// baixas.
    pub focus_line: Option<usize>,
    /// O formulário pede uma janela mais larga.
    pub wide: bool,
}

impl Form {
    pub fn new_chat(session: &Session, git: GitContext, worktrees_dir: PathBuf) -> Self {
        Self::new(
            crate::trf!("New chat in {}", "Novo chat em {}", session.name),
            FormKind::NewChat(ChatForm {
                session: session.id,
                name: PromptEditor::default(),
                place: Place::CurrentDir,
                branch: PromptEditor::default(),
                pick: 0,
                focus: ChatField::Name,
                git,
                worktrees_dir,
            }),
        )
    }

    /// Sessão nova: primeiro o nome, depois o diretório do projeto.
    ///
    /// `start_dir` é o diretório em que o CLT foi aberto: é o que vale quando
    /// o campo do diretório fica em branco.
    pub fn new_session(start_dir: &Path) -> Self {
        Self::new(
            crate::tr!("New session", "Nova sessão").to_string(),
            FormKind::NewSession(SessionForm {
                dir: PromptEditor::default(),
                name: PromptEditor::default(),
                focus: SessionField::Name,
                start_dir: start_dir.to_path_buf(),
            }),
        )
    }

    /// Sessão nova com o nome já preenchido; falta confirmar o diretório.
    pub fn new_session_named(name: &str, start_dir: &Path) -> Self {
        let mut form = Self::new_session(start_dir);
        if let FormKind::NewSession(session) = &mut form.kind {
            session.name.set_text(name);
            session.focus = SessionField::Dir;
        }
        form
    }

    /// Enter em um campo que ainda não é o último a preencher: passa ao
    /// seguinte em vez de confirmar. Devolve `false` quando o Enter deve
    /// confirmar o formulário.
    pub fn advance(&mut self) -> bool {
        if self.is_busy() {
            return false;
        }
        match &mut self.kind {
            FormKind::NewSession(form)
                if form.focus == SessionField::Name && form.dir.text().trim().is_empty() =>
            {
                form.focus = SessionField::Dir;
                self.error = None;
                true
            }
            _ => false,
        }
    }

    pub fn rename(target: RenameTarget, current: &str) -> Self {
        let title = match target {
            RenameTarget::Chat(id) => crate::trf!("Rename chat {id:02}", "Renomear o chat {id:02}"),
            RenameTarget::Session(_) => {
                crate::tr!("Rename session", "Renomear a sessão").to_string()
            }
        };
        let mut name = PromptEditor::default();
        name.set_text(current);
        Self::new(title, FormKind::Rename(RenameForm { target, name }))
    }

    /// Perfil novo para `provider`.
    pub fn new_profile(provider: Provider) -> Self {
        Self::new(
            crate::tr!("New agent profile", "Novo perfil de agente").to_string(),
            FormKind::Profile(Box::new(ProfileForm::new(provider))),
        )
    }

    /// Perfil novo para `provider`, com o nome já preenchido.
    pub fn new_profile_named(provider: Provider, name: &str) -> Self {
        Self::new(
            crate::tr!("New agent profile", "Novo perfil de agente").to_string(),
            FormKind::Profile(Box::new(ProfileForm::new(provider).named(name))),
        )
    }

    /// Edição de um perfil guardado.
    pub fn edit_profile(profile: &Profile) -> Self {
        Self::new(
            crate::trf!(
                "Edit profile {}",
                "Editar o perfil {}",
                profile.settings.name
            ),
            FormKind::Profile(Box::new(ProfileForm::edit(profile))),
        )
    }

    /// Role nova, com o nome já preenchido (ou vazio).
    pub fn new_role(name: &str) -> Self {
        Self::new(
            crate::tr!("New role", "Nova role").to_string(),
            FormKind::Role(Box::new(RoleForm::new(name))),
        )
    }

    /// Edição de uma role guardada.
    pub fn edit_role(role: &Role) -> Self {
        Self::new(
            crate::trf!("Edit role {}", "Editar a role {}", role.name),
            FormKind::Role(Box::new(RoleForm::edit(role))),
        )
    }

    /// O prompt de uma role da equipe, só no projeto.
    pub fn role_in_project(role: &str, text: &str, seat: usize) -> Self {
        Self::new(
            crate::trf!("{role} in this project", "{role} neste projeto"),
            FormKind::Role(Box::new(RoleForm::in_project(role, text, seat))),
        )
    }

    /// A equipe do projeto `project`.
    pub fn team(project: &str, form: TeamForm) -> Self {
        Self::new(
            crate::trf!("Team of {project}", "Equipe de {project}"),
            FormKind::Team(Box::new(form)),
        )
    }

    /// É o formulário da equipe?
    pub(super) fn team_mut(&mut self) -> Option<&mut TeamForm> {
        match &mut self.kind {
            FormKind::Team(form) => Some(form),
            _ => None,
        }
    }

    pub fn is_team(&self) -> bool {
        matches!(self.kind, FormKind::Team(_))
    }

    fn new(title: String, kind: FormKind) -> Self {
        Self {
            title,
            kind,
            error: None,
            busy: None,
            discard_armed: false,
        }
    }

    /// É o formulário de um perfil de agente?
    pub(super) fn profile_mut(&mut self) -> Option<&mut ProfileForm> {
        match &mut self.kind {
            FormKind::Profile(form) => Some(form),
            _ => None,
        }
    }

    pub fn is_profile(&self) -> bool {
        matches!(self.kind, FormKind::Profile(_))
    }

    pub fn is_role(&self) -> bool {
        matches!(self.kind, FormKind::Role(_))
    }

    /// Pedido de fechar sem confirmar. Devolve `false` quando há alterações
    /// que seriam perdidas e o usuário ainda não foi avisado: o formulário
    /// fica aberto e mostra o aviso; um segundo pedido fecha.
    pub fn try_cancel(&mut self) -> bool {
        let unsaved = match &self.kind {
            FormKind::Profile(form) => form.is_dirty(),
            FormKind::Role(form) => form.is_dirty(),
            FormKind::Team(form) => form.is_dirty(),
            _ => false,
        };
        if unsaved && !self.discard_armed {
            self.discard_armed = true;
            self.error = None;
            return false;
        }
        true
    }

    pub fn is_busy(&self) -> bool {
        self.busy.is_some()
    }

    /// Marca (ou desmarca) uma operação em andamento.
    pub fn set_busy(&mut self, what: Option<&'static str>) {
        self.busy = what;
        if what.is_some() {
            self.error = None;
        }
    }

    pub fn set_error(&mut self, message: impl Into<String>) {
        self.error = Some(message.into());
        self.busy = None;
        self.discard_armed = false;
    }

    /// Aplica uma edição ao campo de texto em foco.
    pub fn edit(&mut self, op: &EditOp) -> bool {
        if self.is_busy() {
            return false;
        }
        let applied = match &mut self.kind {
            FormKind::Profile(form) => Some(form.apply(op)),
            FormKind::Role(form) => Some(form.apply(op)),
            FormKind::Team(form) => match form.apply(op) {
                Ok(changed) => Some(changed),
                Err(why) => {
                    self.set_error(why);
                    return true;
                }
            },
            _ => None,
        };
        if let Some(changed) = applied {
            if changed {
                self.error = None;
                self.discard_armed = false;
            }
            return changed;
        }
        // Campos de uma linha: quebras coladas viram espaços.
        let flattened;
        let op = match op {
            EditOp::Newline | EditOp::Up | EditOp::Down => return false,
            EditOp::Insert(text) if text.contains(['\n', '\r', '\t']) => {
                flattened = EditOp::Insert(text.replace(['\n', '\r', '\t'], " "));
                &flattened
            }
            other => other,
        };
        let editor = match &mut self.kind {
            FormKind::NewChat(form) => {
                // Digitar com o foco nas opções leva o texto ao campo que a
                // opção escolhida pede.
                if form.focus == ChatField::Place
                    && form.place.needs_branch()
                    && matches!(op, EditOp::Insert(_))
                {
                    form.focus = ChatField::Branch;
                }
                match form.focus {
                    ChatField::Name => &mut form.name,
                    ChatField::Branch => {
                        form.pick = 0;
                        &mut form.branch
                    }
                    ChatField::Place => return false,
                }
            }
            FormKind::NewSession(form) => match form.focus {
                SessionField::Dir => &mut form.dir,
                SessionField::Name => &mut form.name,
            },
            FormKind::Rename(form) => &mut form.name,
            FormKind::Profile(_) | FormKind::Role(_) | FormKind::Team(_) => return false,
        };
        editor.apply(op, FIELD_WIDTH);
        self.error = None;
        true
    }

    /// Tab: próximo campo.
    pub fn focus_next(&mut self) {
        self.cycle(true);
    }

    /// Shift+Tab: campo anterior.
    pub fn focus_prev(&mut self) {
        self.cycle(false);
    }

    fn cycle(&mut self, forward: bool) {
        if self.is_busy() {
            return;
        }
        match &mut self.kind {
            FormKind::NewChat(form) => {
                let mut order = vec![ChatField::Name, ChatField::Place];
                if form.place.needs_branch() {
                    order.push(ChatField::Branch);
                }
                let at = order.iter().position(|f| *f == form.focus).unwrap_or(0);
                let step = if forward { 1 } else { order.len() - 1 };
                form.focus = order[(at + step) % order.len()];
            }
            FormKind::NewSession(form) => {
                form.focus = match form.focus {
                    SessionField::Name => SessionField::Dir,
                    SessionField::Dir => SessionField::Name,
                };
            }
            FormKind::Rename(_) => {}
            FormKind::Profile(form) => form.cycle(forward),
            FormKind::Role(form) => form.cycle(),
            FormKind::Team(form) => form.step(forward),
        }
        self.discard_armed = false;
    }

    /// Seta para cima: opção ou item anterior; nas bordas, o campo de cima.
    pub fn up(&mut self) {
        if self.is_busy() {
            return;
        }
        match &mut self.kind {
            FormKind::NewChat(form) => match form.focus {
                ChatField::Name => {}
                ChatField::Place => {
                    if !form.step_place(false) {
                        form.focus = ChatField::Name;
                    }
                }
                ChatField::Branch => {
                    if form.place == Place::ExistingBranch && form.pick > 0 {
                        form.pick -= 1;
                    } else {
                        form.focus = ChatField::Place;
                    }
                }
            },
            FormKind::NewSession(form) => form.focus = SessionField::Name,
            FormKind::Rename(_) => {}
            FormKind::Profile(form) => form.up(),
            FormKind::Role(form) => form.up(),
            FormKind::Team(form) => form.step(false),
        }
        self.error = None;
        self.discard_armed = false;
    }

    /// Seta para baixo: próxima opção ou item; nas bordas, o campo de baixo.
    pub fn down(&mut self) {
        if self.is_busy() {
            return;
        }
        match &mut self.kind {
            FormKind::NewChat(form) => match form.focus {
                ChatField::Name => form.focus = ChatField::Place,
                ChatField::Place => {
                    if !form.step_place(true) && form.place.needs_branch() {
                        form.focus = ChatField::Branch;
                    }
                }
                ChatField::Branch => {
                    if form.place == Place::ExistingBranch {
                        let last = form.matches().len().saturating_sub(1);
                        form.pick = (form.pick + 1).min(last);
                    }
                }
            },
            FormKind::NewSession(form) => form.focus = SessionField::Dir,
            FormKind::Rename(_) => {}
            FormKind::Profile(form) => form.down(),
            FormKind::Role(form) => form.down(),
            FormKind::Team(form) => form.step(true),
        }
        self.error = None;
        self.discard_armed = false;
    }

    /// Confere o formulário e devolve o pedido, ou o motivo da recusa.
    pub fn submit(&self) -> Result<Request, String> {
        match &self.kind {
            FormKind::NewChat(form) => form.submit(),
            FormKind::NewSession(form) => {
                // Em branco: o diretório em que o CLT foi aberto.
                let dir = match form.dir.text().trim() {
                    "" => None,
                    dir => Some(dir.to_string()),
                };
                let name = match form.name.text().trim() {
                    "" => None,
                    name => Some(validate_name(name).map_err(|e| e.to_string())?),
                };
                Ok(Request::CreateSession { dir, name })
            }
            FormKind::Rename(form) => {
                let typed = form.name.text().trim();
                Ok(match form.target {
                    // Sem nome, o chat volta a acompanhar a primeira aba.
                    RenameTarget::Chat(id) if typed.is_empty() => {
                        Request::RenameChat { id, name: None }
                    }
                    RenameTarget::Chat(id) => Request::RenameChat {
                        id,
                        name: Some(validate_name(typed).map_err(|e| e.to_string())?),
                    },
                    RenameTarget::Session(id) => Request::RenameSession {
                        id,
                        name: validate_name(typed).map_err(|e| e.to_string())?,
                    },
                })
            }
            FormKind::Profile(form) => {
                let (id, settings) = form.submit()?;
                Ok(Request::SaveProfile { id, settings })
            }
            FormKind::Team(form) => Ok(Request::SaveTeam {
                session: form.session,
                draft: form.submit()?,
            }),
            FormKind::Role(form) => {
                if let Some(seat) = form.seat() {
                    let text = form.project_text()?;
                    return Ok(Request::SetBehavior { seat, text });
                }
                let (id, settings) = form.submit()?;
                Ok(Request::SaveRole { id, settings })
            }
        }
    }

    pub fn view(&self) -> FormView<'_> {
        let (lines, accept) = match &self.kind {
            FormKind::NewChat(form) => (form.lines(), crate::tr!("Create", "Criar")),
            FormKind::NewSession(form) => (form.lines(), crate::tr!("Create", "Criar")),
            FormKind::Rename(form) => {
                let mut lines = vec![
                    FormLine::Label(crate::tr!("Name", "Nome")),
                    FormLine::Field {
                        editor: &form.name,
                        placeholder: String::new(),
                        focused: true,
                    },
                ];
                if matches!(form.target, RenameTarget::Chat(_)) {
                    lines.push(FormLine::Hint(
                        crate::tr!(
                            "left blank, the chat goes back to the first tab's name",
                            "em branco, o chat volta a usar o nome da primeira aba"
                        )
                        .to_string(),
                    ));
                }
                (lines, crate::tr!("Rename", "Renomear"))
            }
            FormKind::Profile(form) => (form.lines(), crate::tr!("Save", "Salvar")),
            FormKind::Role(form) => (form.lines(), crate::tr!("Save", "Salvar")),
            FormKind::Team(form) => (form.lines(), crate::tr!("Save", "Salvar")),
        };
        let (footer, focus_line) = match &self.kind {
            FormKind::Profile(form) => (form.footer(), Some(form.focus_line())),
            FormKind::Role(form) => (form.footer(), Some(form.focus_line())),
            FormKind::Team(form) => (form.footer(), Some(form.focus_line())),
            _ => (Vec::new(), None),
        };
        FormView {
            title: &self.title,
            lines,
            accept,
            error: self.error.as_deref(),
            busy: self.busy,
            notice: self.discard_armed.then_some(crate::tr!(
                "unsaved changes · Esc again discards",
                "alterações não salvas · Esc de novo descarta"
            )),
            footer,
            focus_line,
            wide: self.is_profile() || self.is_role() || self.is_team(),
        }
    }
}

impl ChatForm {
    fn is_repository(&self) -> bool {
        matches!(self.git, GitContext::Repository { .. })
    }

    fn enabled(&self, place: Place) -> bool {
        place == Place::CurrentDir || self.is_repository()
    }

    /// Passa à opção habilitada seguinte (ou anterior). Devolve `false` se
    /// não há mais opções nessa direção.
    fn step_place(&mut self, forward: bool) -> bool {
        let at = Place::ALL
            .iter()
            .position(|p| *p == self.place)
            .unwrap_or(0);
        let next = if forward {
            Place::ALL[at + 1..].iter().find(|p| self.enabled(**p))
        } else {
            Place::ALL[..at].iter().rev().find(|p| self.enabled(**p))
        };
        match next {
            Some(place) => {
                self.place = *place;
                self.pick = 0;
                true
            }
            None => false,
        }
    }

    fn branches(&self) -> &[String] {
        match &self.git {
            GitContext::Repository { branches, .. } => branches,
            _ => &[],
        }
    }

    fn current_branch(&self) -> Option<&str> {
        match &self.git {
            GitContext::Repository { current, .. } => current.as_deref(),
            _ => None,
        }
    }

    /// Branches existentes que contêm o texto digitado.
    fn matches(&self) -> Vec<&str> {
        let filter = self.branch.text().trim().to_lowercase();
        self.branches()
            .iter()
            .map(String::as_str)
            .filter(|branch| branch.to_lowercase().contains(&filter))
            .collect()
    }

    /// Branch que o formulário indica neste momento, se alguma.
    fn chosen_branch(&self) -> Option<String> {
        match self.place {
            Place::CurrentDir => None,
            Place::ExistingBranch => self.matches().get(self.pick).map(|b| (*b).to_string()),
            Place::NewBranch | Place::Worktree => {
                let typed = self.branch.text().trim();
                (!typed.is_empty()).then(|| typed.to_string())
            }
        }
    }

    /// Nome usado quando o campo fica vazio: a branch escolhida, se servir
    /// de nome, ou o nome padrão.
    fn default_name(&self) -> String {
        self.chosen_branch()
            .and_then(|branch| validate_name(&branch).ok())
            .unwrap_or_else(|| DEFAULT_CHAT_NAME.to_string())
    }

    fn submit(&self) -> Result<Request, String> {
        let (name, auto_name) = match self.name.text().trim() {
            "" => (self.default_name(), true),
            name => (validate_name(name).map_err(|e| e.to_string())?, false),
        };
        let branch = self.chosen_branch();
        let place = match (self.place, branch) {
            (Place::CurrentDir, _) => Workplace::CurrentDir,
            (Place::ExistingBranch, Some(branch)) => Workplace::ExistingBranch(branch),
            (Place::ExistingBranch, None) => {
                return Err(crate::tr!(
                    "no branch matches the filter",
                    "nenhuma branch corresponde ao filtro"
                )
                .to_string());
            }
            (Place::NewBranch, Some(branch)) => Workplace::NewBranch(branch),
            (Place::NewBranch, None) => {
                return Err(crate::tr!(
                    "enter the new branch name",
                    "informe o nome da nova branch"
                )
                .to_string());
            }
            (Place::Worktree, Some(branch)) => Workplace::Worktree { branch },
            (Place::Worktree, None) => {
                return Err(crate::tr!(
                    "enter the worktree branch",
                    "informe a branch do worktree"
                )
                .to_string());
            }
        };
        Ok(Request::CreateChat {
            session: self.session,
            name,
            auto_name,
            place,
        })
    }

    fn lines(&self) -> Vec<FormLine<'_>> {
        let mut lines = vec![
            FormLine::Label(crate::tr!("Name", "Nome")),
            FormLine::Field {
                editor: &self.name,
                // Sem nome, o chat usa a branch escolhida e, depois, o
                // título que a primeira aba der a si mesma.
                placeholder: match self.default_name() {
                    name if name == DEFAULT_CHAT_NAME => AUTO_NAME_HINT.get().to_string(),
                    name => name,
                },
                focused: self.focus == ChatField::Name,
            },
            FormLine::Blank,
            FormLine::Label(crate::tr!("Where to work", "Onde trabalhar")),
        ];
        for place in Place::ALL {
            let label = match place {
                Place::CurrentDir => match self.current_branch() {
                    Some(branch) => crate::trf!(
                        "Session directory · branch {branch}",
                        "Diretório da sessão · branch {branch}"
                    ),
                    None => crate::tr!("Session directory", "Diretório da sessão").to_string(),
                },
                Place::ExistingBranch => {
                    crate::tr!("Use an existing branch", "Usar uma branch existente").to_string()
                }
                Place::NewBranch => {
                    crate::tr!("Create a new branch", "Criar uma nova branch").to_string()
                }
                Place::Worktree => {
                    crate::tr!("Create an isolated worktree", "Criar um worktree isolado")
                        .to_string()
                }
            };
            lines.push(FormLine::Option {
                label,
                chosen: place == self.place,
                focused: place == self.place && self.focus == ChatField::Place,
                enabled: self.enabled(place),
            });
        }
        match &self.git {
            GitContext::Repository { .. } => {}
            GitContext::NotARepository => lines.push(FormLine::Hint(
                crate::tr!(
                    "the directory is not a Git repository",
                    "o diretório não é um repositório Git"
                )
                .to_string(),
            )),
            GitContext::Unavailable(reason) => lines.push(FormLine::Hint(reason.clone())),
        }
        if !self.place.needs_branch() {
            return lines;
        }

        let from = self
            .current_branch()
            .unwrap_or(crate::tr!("the current commit", "o commit atual"));
        let (label, placeholder) = match self.place {
            Place::ExistingBranch => (
                "Branch",
                crate::tr!("type to filter", "digite para filtrar"),
            ),
            Place::NewBranch => (
                crate::tr!("New branch", "Nova branch"),
                crate::tr!("branch name", "nome da branch"),
            ),
            _ => (
                crate::tr!("Worktree branch", "Branch do worktree"),
                crate::tr!("branch name", "nome da branch"),
            ),
        };
        lines.push(FormLine::Blank);
        lines.push(FormLine::Label(label));
        lines.push(FormLine::Field {
            editor: &self.branch,
            placeholder: placeholder.to_string(),
            focused: self.focus == ChatField::Branch,
        });
        match self.place {
            Place::ExistingBranch => {
                let matches = self.matches();
                // A janela da lista acompanha o item escolhido.
                let first = self.pick.saturating_sub(BRANCH_ROWS - 1);
                for (index, branch) in matches.iter().enumerate().skip(first).take(BRANCH_ROWS) {
                    lines.push(FormLine::Item {
                        label: branch,
                        picked: index == self.pick,
                    });
                }
                let hidden = matches.len().saturating_sub(first + BRANCH_ROWS);
                lines.push(FormLine::Hint(match (matches.len(), hidden) {
                    (0, _) => crate::tr!(
                        "no branch matches the filter",
                        "nenhuma branch corresponde ao filtro"
                    )
                    .to_string(),
                    (_, 0) => crate::tr!(
                        "switches the session directory's branch",
                        "troca a branch do diretório da sessão"
                    )
                    .to_string(),
                    (_, more) => crate::trf!(
                        "+{more} · switches the session directory's branch",
                        "+{more} · troca a branch do diretório da sessão"
                    ),
                }));
            }
            Place::NewBranch => {
                // Duas linhas: em uma só, um nome de branch comum já não cabe.
                lines.push(FormLine::Hint(crate::trf!(
                    "created from {from}",
                    "criada a partir de {from}"
                )));
                lines.push(FormLine::Hint(
                    crate::tr!(
                        "switches the session directory's branch",
                        "troca a branch do diretório da sessão"
                    )
                    .to_string(),
                ));
            }
            _ => {
                if let Some(branch) = self.chosen_branch() {
                    let exists = self.branches().contains(&branch);
                    let path = worktree_path(&self.worktrees_dir, &branch);
                    lines.push(FormLine::Hint(if exists {
                        crate::tr!("existing branch", "branch existente").to_string()
                    } else {
                        crate::trf!(
                            "new branch, created from {from}",
                            "branch nova, criada a partir de {from}"
                        )
                    }));
                    lines.push(FormLine::Path {
                        label: crate::tr!("folder: ", "pasta: "),
                        path: display_path(&path),
                    });
                } else {
                    lines.push(FormLine::Hint(
                        crate::tr!(
                            "a separate folder, with a branch just for this chat",
                            "uma pasta separada, com a branch só deste chat"
                        )
                        .to_string(),
                    ));
                }
            }
        }
        lines
    }
}

impl SessionForm {
    fn lines(&self) -> Vec<FormLine<'_>> {
        // O nome sugerido acompanha o diretório: o digitado ou, em branco, o
        // diretório em que o CLT foi aberto.
        let typed = self.dir.text().trim();
        let dir = if typed.is_empty() {
            self.start_dir.as_path()
        } else {
            Path::new(typed)
        };
        let suggestion = dir
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| {
                crate::tr!("blank: the folder name", "em branco: o nome da pasta").to_string()
            });
        vec![
            FormLine::Label(crate::tr!("Name", "Nome")),
            FormLine::Field {
                editor: &self.name,
                placeholder: suggestion,
                focused: self.focus == SessionField::Name,
            },
            FormLine::Blank,
            FormLine::Label(crate::tr!("Project directory", "Diretório do projeto")),
            FormLine::Field {
                editor: &self.dir,
                placeholder: crate::tr!(
                    "path of an existing directory",
                    "caminho de um diretório existente"
                )
                .to_string(),
                focused: self.focus == SessionField::Dir,
            },
            // Em branco, vale o diretório em que o CLT foi aberto: ele fica
            // à vista, para que o Enter não seja uma aposta.
            FormLine::Path {
                label: crate::tr!("blank: ", "em branco: "),
                path: display_path(&self.start_dir),
            },
            FormLine::Hint(
                crate::tr!(
                    "~ means your home directory",
                    "~ vale como o seu diretório pessoal"
                )
                .to_string(),
            ),
        ]
    }
}

/// Pasta em que o worktree de `branch` será criado dentro de `root`: o nome
/// da branch achatado e, se já houver uma pasta com esse nome, um sufixo
/// numérico.
pub fn worktree_path(root: &Path, branch: &str) -> PathBuf {
    let base = chats::worktree_dir_name(branch);
    let first = root.join(&base);
    if !first.exists() {
        return first;
    }
    (2..)
        .map(|n| root.join(format!("{base}-{n}")))
        .find(|path| !path.exists())
        .unwrap_or(first)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sessions::Timestamp;

    fn session() -> Session {
        Session {
            id: SessionId(7),
            name: "App".to_string(),
            project_dir: PathBuf::from("/projetos/app"),
            created_at: Timestamp(0),
            last_activity_at: Timestamp(0),
        }
    }

    fn repository() -> GitContext {
        GitContext::Repository {
            current: Some("main".to_string()),
            branches: ["dev", "feature/login", "feature/pagamento", "main"]
                .map(String::from)
                .to_vec(),
        }
    }

    fn chat_form(git: GitContext) -> Form {
        Form::new_chat(&session(), git, PathBuf::from("/clt/worktrees/app-7"))
    }

    fn type_text(form: &mut Form, text: &str) {
        for ch in text.chars() {
            form.edit(&EditOp::Insert(ch.to_string()));
        }
    }

    fn hints<'a>(view: &'a FormView<'a>) -> Vec<&'a str> {
        view.lines
            .iter()
            .filter_map(|line| match line {
                FormLine::Hint(text) => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn empty_chat_form_creates_a_default_chat_in_the_session_directory() {
        let form = chat_form(repository());
        assert_eq!(
            form.submit(),
            Ok(Request::CreateChat {
                session: SessionId(7),
                name: DEFAULT_CHAT_NAME.to_string(),
                // Ninguém escolheu o nome: ele acompanha a primeira aba.
                auto_name: true,
                place: Workplace::CurrentDir,
            })
        );
        let view = form.view();
        assert!(matches!(
            &view.lines[1],
            FormLine::Field { placeholder, .. } if placeholder == AUTO_NAME_HINT.get()
        ));
    }

    #[test]
    fn typed_name_is_validated() {
        let mut form = chat_form(repository());
        type_text(&mut form, "  Tela de login ");
        let Ok(Request::CreateChat {
            name, auto_name, ..
        }) = form.submit()
        else {
            panic!("deveria aceitar");
        };
        assert!(!auto_name, "um nome digitado fica fixo");
        assert_eq!(name, "Tela de login");

        let mut form = chat_form(repository());
        type_text(&mut form, &"x".repeat(61));
        assert!(form.submit().is_err());
    }

    #[test]
    fn git_options_are_unavailable_outside_a_repository() {
        let mut form = chat_form(GitContext::NotARepository);
        form.down(); // Nome → opções
        form.down(); // não há outra opção habilitada
        form.down();
        let view = form.view();
        let enabled: Vec<bool> = view
            .lines
            .iter()
            .filter_map(|line| match line {
                FormLine::Option { enabled, .. } => Some(*enabled),
                _ => None,
            })
            .collect();
        assert_eq!(enabled, [true, false, false, false]);
        assert_eq!(hints(&view), ["o diretório não é um repositório Git"]);
        assert!(matches!(
            form.submit(),
            Ok(Request::CreateChat {
                place: Workplace::CurrentDir,
                ..
            })
        ));
    }

    #[test]
    fn existing_branch_is_picked_from_the_filtered_list() {
        let mut form = chat_form(repository());
        form.down(); // opções
        form.down(); // branch existente
        // Digitar com o foco nas opções leva o texto ao filtro.
        type_text(&mut form, "FEAT");
        let view = form.view();
        let items: Vec<(&str, bool)> = view
            .lines
            .iter()
            .filter_map(|line| match line {
                FormLine::Item { label, picked } => Some((*label, *picked)),
                _ => None,
            })
            .collect();
        assert_eq!(
            items,
            [("feature/login", true), ("feature/pagamento", false)]
        );

        form.down();
        form.down(); // não passa do último
        assert_eq!(
            form.submit(),
            Ok(Request::CreateChat {
                session: SessionId(7),
                // Sem nome digitado, o chat leva o nome da branch, até a
                // primeira aba dar um.
                name: "feature/pagamento".to_string(),
                auto_name: true,
                place: Workplace::ExistingBranch("feature/pagamento".to_string()),
            })
        );

        type_text(&mut form, "zzz");
        assert_eq!(
            form.submit(),
            Err("nenhuma branch corresponde ao filtro".to_string())
        );
    }

    #[test]
    fn new_branch_and_worktree_need_a_branch_name() {
        let mut form = chat_form(repository());
        form.down();
        form.down();
        form.down(); // nova branch
        assert_eq!(
            form.submit(),
            Err("informe o nome da nova branch".to_string())
        );
        type_text(&mut form, "feature/nova");
        assert!(matches!(
            form.submit(),
            Ok(Request::CreateChat { place: Workplace::NewBranch(branch), .. })
                if branch == "feature/nova"
        ));

        let mut form = chat_form(repository());
        for _ in 0..4 {
            form.down(); // worktree
        }
        assert_eq!(
            form.submit(),
            Err("informe a branch do worktree".to_string())
        );
        type_text(&mut form, "feature/login");
        let view = form.view();
        assert_eq!(hints(&view), ["branch existente"]);
        assert!(view.lines.contains(&FormLine::Path {
            label: "pasta: ",
            path: "/clt/worktrees/app-7/feature-login".to_string()
        }));
        assert!(matches!(
            form.submit(),
            Ok(Request::CreateChat { place: Workplace::Worktree { branch }, .. })
                if branch == "feature/login"
        ));
    }

    #[test]
    fn tab_walks_only_through_the_fields_in_use() {
        let mut form = chat_form(repository());
        let focused = |form: &Form| -> Vec<bool> {
            form.view()
                .lines
                .iter()
                .filter_map(|line| match line {
                    FormLine::Field { focused, .. } => Some(*focused),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(focused(&form), [true]);
        form.focus_next(); // opções
        assert_eq!(focused(&form), [false]);
        form.focus_next(); // sem campo de branch: volta ao nome
        assert_eq!(focused(&form), [true]);

        form.focus_next();
        form.down(); // branch existente: aparece o campo de branch
        form.focus_next();
        assert_eq!(focused(&form), [false, true]);
        form.focus_prev();
        form.focus_prev();
        assert_eq!(focused(&form), [true, false]);
    }

    #[test]
    fn pasted_line_breaks_do_not_enter_a_field() {
        let mut form = Form::rename(RenameTarget::Chat(ChatId(3)), "antigo");
        form.edit(&EditOp::DeleteToLineStart);
        form.edit(&EditOp::Insert("duas\nlinhas\te tab".to_string()));
        assert!(!form.edit(&EditOp::Newline));
        assert_eq!(
            form.submit(),
            Ok(Request::RenameChat {
                id: ChatId(3),
                name: Some("duas linhas e tab".to_string())
            })
        );
        assert_eq!(form.view().title, "Renomear o chat 03");
    }

    #[test]
    fn a_session_cannot_be_renamed_to_nothing() {
        let mut form = Form::rename(RenameTarget::Session(SessionId(1)), "x");
        form.edit(&EditOp::Backspace);
        assert_eq!(
            form.submit(),
            Err("o nome não pode ficar vazio".to_string())
        );
        assert_eq!(hints(&form.view()), [""; 0]);
    }

    #[test]
    fn a_chat_renamed_to_nothing_goes_back_to_the_automatic_name() {
        let mut form = Form::rename(RenameTarget::Chat(ChatId(3)), "Login");
        form.edit(&EditOp::DeleteToLineStart);
        type_text(&mut form, "   ");
        assert_eq!(
            form.submit(),
            Ok(Request::RenameChat {
                id: ChatId(3),
                name: None
            })
        );
        // O formulário diz o que um nome em branco significa.
        let view = form.view();
        assert_eq!(
            hints(&view),
            ["em branco, o chat volta a usar o nome da primeira aba"]
        );
        // Um nome inválido continua recusado.
        type_text(&mut form, &"x".repeat(80));
        assert!(form.submit().is_err());
    }

    #[test]
    fn session_form_asks_the_name_first_and_defaults_to_where_clt_was_opened() {
        fn fields(form: &Form) -> Vec<(String, String, bool)> {
            form.view()
                .lines
                .iter()
                .filter_map(|line| match line {
                    FormLine::Field {
                        editor,
                        placeholder,
                        focused,
                    } => Some((editor.text().to_string(), placeholder.clone(), *focused)),
                    _ => None,
                })
                .collect()
        }
        fn hints(form: &Form) -> Vec<String> {
            form.view()
                .lines
                .iter()
                .filter_map(|line| match line {
                    FormLine::Hint(text) => Some(text.clone()),
                    FormLine::Path { label, path } => Some(format!("{label}{path}")),
                    _ => None,
                })
                .collect()
        }
        let start = Path::new("/trabalho/projetos/loja");
        let mut form = Form::new_session(start);
        // O nome vem primeiro, e é nele que o cursor começa. Em branco, o
        // nome é o da pasta em que o CLT foi aberto, e o diretório é ela.
        let shown = fields(&form);
        assert_eq!(shown[0], (String::new(), "loja".to_string(), true));
        assert_eq!(
            shown[1],
            (
                String::new(),
                "caminho de um diretório existente".to_string(),
                false
            )
        );
        assert_eq!(
            hints(&form),
            [
                "em branco: /trabalho/projetos/loja",
                "~ vale como o seu diretório pessoal"
            ]
        );
        // Tudo em branco: a sessão do diretório em que o CLT foi aberto.
        assert_eq!(
            form.submit(),
            Ok(Request::CreateSession {
                dir: None,
                name: None
            })
        );
        // Enter no nome leva ao diretório, que mostra o que vale em branco…
        type_text(&mut form, "Loja");
        assert!(form.advance());
        let shown = fields(&form);
        assert_eq!((shown[0].0.as_str(), shown[0].2), ("Loja", false));
        assert!(shown[1].2);
        // …e ali o Enter confirma, com ou sem um caminho.
        assert!(!form.advance());
        assert_eq!(
            form.submit(),
            Ok(Request::CreateSession {
                dir: None,
                name: Some("Loja".to_string())
            })
        );
        type_text(&mut form, "~/projetos/outra");
        assert!(!form.advance());
        assert_eq!(
            form.submit(),
            Ok(Request::CreateSession {
                dir: Some("~/projetos/outra".to_string()),
                name: Some("Loja".to_string())
            })
        );
        // De volta ao nome, com o diretório preenchido, o Enter confirma.
        form.focus_prev();
        assert!(!form.advance());

        // Sem nome, a sugestão acompanha o diretório digitado.
        let mut form = Form::new_session(start);
        assert!(form.advance());
        type_text(&mut form, "~/projetos/site");
        assert_eq!(fields(&form)[0].1, "site");
        assert_eq!(
            form.submit(),
            Ok(Request::CreateSession {
                dir: Some("~/projetos/site".to_string()),
                name: None
            })
        );

        // Com o nome já dado pelo comando, falta só confirmar o diretório.
        let form = Form::new_session_named("Scalare", start);
        let shown = fields(&form);
        assert_eq!((shown[0].0.as_str(), shown[0].2), ("Scalare", false));
        assert!(shown[1].2);
        assert_eq!(
            form.submit(),
            Ok(Request::CreateSession {
                dir: None,
                name: Some("Scalare".to_string())
            })
        );
    }

    #[test]
    fn a_busy_form_ignores_edits_and_reports_the_operation() {
        let mut form = chat_form(repository());
        form.set_error("falhou");
        form.set_busy(Some("criando o worktree…"));
        assert!(!form.edit(&EditOp::Insert("x".to_string())));
        form.down();
        let view = form.view();
        assert_eq!(view.busy, Some("criando o worktree…"));
        assert_eq!(view.error, None);
        form.set_error("o git recusou");
        assert!(!form.is_busy());
        assert_eq!(form.view().error, Some("o git recusou"));
    }

    #[test]
    fn worktree_folder_gets_a_suffix_when_taken() {
        let root = std::env::temp_dir().join(format!("clt-form-wt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(worktree_path(&root, "feature/x"), root.join("feature-x"));
        std::fs::create_dir_all(root.join("feature-x")).unwrap();
        assert_eq!(worktree_path(&root, "feature/x"), root.join("feature-x-2"));
        std::fs::create_dir_all(root.join("feature-x-2")).unwrap();
        assert_eq!(worktree_path(&root, "feature/x"), root.join("feature-x-3"));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
