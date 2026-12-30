//! O que a aplicação guarda de uma execução do CLT para a outra: as abas de
//! agentes (como **abas guardadas**), o que cada execução informou, o
//! histórico de prompts e o rascunho de cada chat.
//!
//! Um processo não sobrevive ao fechamento do CLT, e reabrir o CLT não
//! inicia agente nenhum: cada aba de agente volta parada, com o que ficou
//! registrado dela, e só o usuário a retoma (`Enter` ou `/resume-agent`).
//! Retomar é pedir ao CLI a conversa que **ele** guardou — pelo
//! identificador dela, quando o CLT o conhece e o CLI aceita um; senão, a
//! mais recente da pasta, dito com essas palavras antes e depois.
//!
//! As gravações respondem a acontecimentos (uma aba aberta ou fechada, um
//! prompt enviado, um processo que terminou, a saída do CLT), nunca a um
//! quadro ou a um relógio. Uma falha do banco não impede o uso: a aba abre
//! e o prompt é enviado do mesmo jeito; fica um aviso e o motivo no log.

use std::path::Path;
use std::time::{Duration, Instant};

use super::prompt::HISTORY_CAPACITY;
use super::usage::Meter;
use super::{App, Chat, Mode, NoticeLevel, Overlay, Tab, TabKind};
use crate::agents::profile::secret_shape;
use crate::agents::{
    self, AgentInstance, AgentState, Ending, InstanceId, InstanceRecord, LaunchMode, NewInstance,
    Owner, Profile, ProfileId, Provider,
};
use crate::chats::ChatId;
use crate::local_use;
use crate::sessions::Timestamp;
use crate::storage::ExitState;
use crate::terminal::{ExitInfo, Terminal, TerminalId};

/// Intervalo mínimo entre duas gravações do que uma aba informa (modelo,
/// tokens). O identificador da conversa é gravado assim que aparece; o
/// resto, no máximo uma vez neste intervalo — e sempre quando o processo
/// termina, a aba fecha ou o CLT sai.
pub const SEEN_SAVE_GAP: Duration = Duration::from_secs(30);

/// Execuções anteriores de um chat mostradas na janela de uso.
pub const HISTORY_SHOWN: usize = 20;

/// O que `Enter` faz em uma aba guardada, pelo que se sabe sem ler os
/// arquivos do CLI. É o que a aba diz antes de o usuário decidir.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SavedHint {
    /// Retoma a conversa desta aba, pelo identificador dela.
    ById(String),
    /// O CLT só viu o começo do identificador: o resto é procurado nos
    /// arquivos do CLI na hora de retomar.
    Partial(String),
    /// O CLI não informou qual era a conversa desta aba: retoma a mais
    /// recente que ele guardou. O texto diz de onde (da pasta, do projeto).
    Latest(&'static str),
    /// Os argumentos escritos no perfil escolhem a conversa (`--continue`,
    /// `--resume`, um identificador): o CLT não acrescenta a dele, e a
    /// conversa aberta pode não ser a desta aba.
    ProfileChoice,
    /// O perfil passou a usar outro CLI (o de agora): a conversa desta aba
    /// é de outro programa e não pode ser retomada por ele.
    OtherCli(Provider),
    /// O perfil foi removido: não há como reabrir.
    NoProfile,
}

/// O que foi decidido na hora de retomar, depois de ler os arquivos do CLI.
enum Resume {
    ById(String),
    Latest,
    /// O CLI não guardou a conversa (sem nenhuma mensagem, o Claude Code
    /// não grava o transcrito; o Codex, encerrado por quem o abriu, também
    /// não): abre uma nova.
    Fresh,
    /// Os argumentos do perfil escolhem a conversa: abre como o perfil
    /// abre, sem pedir nada além.
    Profile,
}

/// O que voltou do banco ao abrir o CLT.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Restored {
    /// Abas de agentes que voltaram, guardadas.
    pub tabs: usize,
    /// Abas de agentes que outro CLT aberto tem na tela: ficam com ele.
    pub elsewhere: usize,
    /// Linhas que esta versão não entende: não são usadas nem apagadas.
    pub unreadable: usize,
    /// O que não pôde ser lido do banco. O CLT abre sem isso.
    pub problem: Option<String>,
}

impl Restored {
    /// O que dizer ao usuário do que voltou — e do que não voltou por estar
    /// em uso em outro CLT. `None`: nada a dizer.
    pub fn describe(&self) -> Option<String> {
        let saved = match self.tabs {
            0 => None,
            1 => Some(
                crate::tr!(
                    "1 agent conversation saved from last time: Enter on the tab resumes it",
                    "1 conversa de agente guardada da última vez: Enter na aba retoma"
                )
                .into(),
            ),
            count => Some(crate::trf!(
                "{count} agent conversations saved from last time: Enter on the tab resumes it",
                "{count} conversas de agentes guardadas da última vez: Enter na aba retoma"
            )),
        };
        let elsewhere = match self.elsewhere {
            0 => None,
            1 => Some(
                crate::tr!(
                    "1 agent tab is in another open CLT and stays with it",
                    "1 aba de agente está em outro CLT aberto e continua com ele"
                )
                .to_string(),
            ),
            count => Some(crate::trf!(
                "{count} agent tabs are in another open CLT and stay with it",
                "{count} abas de agentes estão em outro CLT aberto e continuam com ele"
            )),
        };
        match (saved, elsewhere) {
            (Some(saved), Some(elsewhere)) => Some(format!("{saved} · {elsewhere}")),
            (saved, elsewhere) => saved.or(elsewhere),
        }
    }
}

impl Tab {
    /// A aba de uma execução anterior: sem processo e sem terminal.
    fn saved(terminal: TerminalId, record: InstanceRecord) -> Self {
        Self {
            terminal,
            kind: TabKind::Agent(record.provider),
            label: record.label.clone(),
            unseen: false,
            bell: false,
            agent: Some(AgentInstance::saved(&record)),
            stopped: false,
            meter: Meter::saved(&record),
            state: AgentState::Stopped,
            saved: Some(Box::new(record)),
        }
    }

    /// O registro desta aba no banco, se ela é de um agente e pôde ser
    /// gravada.
    pub fn record(&self) -> Option<InstanceId> {
        self.agent.as_ref().and_then(|agent| agent.record)
    }
}

/// Quanto tempo uma aba guardada fica à vista antes de ser retomada sozinha.
const RESUME_DWELL: Duration = Duration::from_millis(400);

impl App {
    /// Este processo do CLT: o número e quando começou.
    pub(super) fn this_process() -> Option<Owner> {
        let pid = std::process::id();
        local_use::process_start(pid).map(|started| Owner { pid, started })
    }

    // -- ao abrir o CLT -----------------------------------------------------------

    /// Traz do banco as abas de agentes que estavam abertas, como abas
    /// guardadas, e os rascunhos. Nenhum processo é iniciado. O que não
    /// puder ser lido fica de fora e é dito: uma falha do banco aqui não
    /// impede o CLT de abrir.
    pub(super) fn restore(&mut self) -> Restored {
        let mut restored = Restored::default();
        // Uma aba é do CLT que a tem na tela: as de outro CLT aberto ficam
        // com ele, e as que voltam aqui passam a ser deste.
        let alive = |owner: Owner| local_use::process_start(owner.pid) == Some(owner.started);
        match self
            .store
            .claim_instances(self.owner, Timestamp::now(), &alive)
        {
            Ok(claimed) => {
                restored.elsewhere = claimed.elsewhere;
                restored.unreadable = claimed.skipped.len();
                for record in claimed.records {
                    let Some(chat) = self.chats.iter_mut().find(|chat| chat.id() == record.chat)
                    else {
                        continue;
                    };
                    let terminal = self.manager.reserve();
                    // Uma aba de chat volta com a conversa na tela.
                    match self.store.talk(record.id) {
                        Ok(Some((text, mode))) => {
                            let entries = super::talk::decode(&text).unwrap_or_default();
                            self.talks
                                .insert(terminal, super::talk::Talk::saved(entries, mode));
                        }
                        Ok(None) => {}
                        Err(error) => tracing::warn!(%error, "conversa guardada não lida"),
                    }
                    chat.tabs.push(Tab::saved(terminal, record));
                    restored.tabs += 1;
                }
            }
            Err(error) => {
                tracing::warn!(%error, "abas guardadas não lidas");
                restored.problem = Some(crate::trf!(
                    "the saved tabs could not be read: {error}",
                    "as abas guardadas não puderam ser lidas: {error}"
                ));
            }
        }
        match self.store.active_instances() {
            Ok(active) => {
                for (chat, instance) in active {
                    let Some(chat) = self.chats.iter_mut().find(|known| known.id() == chat) else {
                        continue;
                    };
                    if let Some(index) = chat
                        .tabs
                        .iter()
                        .position(|tab| tab.record() == Some(instance))
                    {
                        chat.active = index;
                    }
                }
            }
            // Sem isso, cada chat abre na primeira aba.
            Err(error) => tracing::warn!(%error, "aba ativa de cada chat não lida"),
        }
        if self.settings.prompt_history() {
            match self.store.drafts() {
                Ok(drafts) => {
                    // O que o banco tem de cada chat passa a ser sabido.
                    for chat in &mut self.chats {
                        chat.stored_draft = Some(String::new());
                    }
                    for (chat, draft) in drafts {
                        if let Some(chat) = self.chats.iter_mut().find(|known| known.id() == chat) {
                            chat.draft.set_text(&draft);
                            chat.stored_draft = Some(draft);
                        }
                    }
                }
                Err(error) => {
                    tracing::warn!(%error, "rascunhos não lidos");
                    restored.problem.get_or_insert_with(|| {
                        crate::trf!(
                            "the saved drafts could not be read: {error}",
                            "os rascunhos guardados não puderam ser lidos: {error}"
                        )
                    });
                }
            }
        }
        restored
    }

    // -- execuções ----------------------------------------------------------------

    /// Registra no banco a execução da aba `id`, recém-aberta. Sem
    /// conseguir, a aba segue aberta: só não volta na próxima vez. Com
    /// `replaces`, a execução anterior da mesma aba (a conversa foi
    /// retomada no lugar) sai das abas guardadas na mesma gravação — se a
    /// gravação falhar, é a anterior que volta na próxima vez.
    pub(super) fn record_opened(&mut self, id: TerminalId, replaces: Option<InstanceId>) {
        let owner = self.owner;
        let Some((chat, tab)) = self.find_tab(id) else {
            return;
        };
        let Some(agent) = tab.agent.as_ref() else {
            return;
        };
        let new = NewInstance {
            chat: chat.id(),
            profile: agent.profile,
            profile_name: agent.profile_name.clone(),
            provider: agent.provider,
            icon: agent.icon.clone(),
            label: tab.label.clone(),
            mode: agent.mode,
            model: agent.model.clone(),
            effort: agent.effort.clone(),
            started_at: agent.started_at,
            seen: agent.seen(),
        };
        let created = match replaces {
            Some(old) => self
                .store
                .reopen_instance(old, &new, owner, Timestamp::now()),
            None => self.store.create_instance(&new, owner),
        };
        match created {
            Ok(record) => {
                let seen = new.seen;
                self.mark_tab(id, |tab| {
                    if let Some(agent) = tab.agent.as_mut() {
                        agent.record = Some(record);
                    }
                    tab.meter.saved = seen;
                    tab.meter.saved_at = Some(Instant::now());
                    false
                });
            }
            Err(error) => {
                tracing::warn!(%error, "execução não registrada");
                self.notify(
                    crate::trf!(
                        "could not save this tab for next time: {error}",
                        "não foi possível guardar esta aba para a próxima vez: {error}"
                    ),
                    NoticeLevel::Error,
                );
            }
        }
    }

    /// Grava o que a aba `id` informou, se mudou desde a última gravação.
    /// Sem `force`, só o identificador da conversa é gravado na hora; o
    /// resto espera [`SEEN_SAVE_GAP`] — e, depois de uma gravação que
    /// falhou, tudo espera esse intervalo.
    pub(super) fn save_seen(&mut self, id: TerminalId, force: bool) {
        let Some((_, tab)) = self.find_tab(id) else {
            return;
        };
        let (Some(agent), None) = (tab.agent.as_ref(), tab.saved.as_ref()) else {
            return;
        };
        let Some(record) = agent.record else {
            return;
        };
        let seen = seen_to_save(agent, &tab.meter.saved);
        if seen == tab.meter.saved {
            return;
        }
        let same_conversation = seen.session == tab.meter.saved.session
            && seen.session_whole == tab.meter.saved.session_whole;
        let since = |at: Option<Instant>| at.map(|at| at.elapsed());
        if !save_due(
            force,
            same_conversation,
            since(tab.meter.saved_at),
            since(tab.meter.save_failed_at),
        ) {
            return;
        }
        match self.store.update_instance(record, &seen) {
            Ok(()) => {
                self.mark_tab(id, |tab| {
                    tab.meter.saved = seen;
                    tab.meter.saved_at = Some(Instant::now());
                    tab.meter.save_failed_at = None;
                    false
                });
            }
            Err(error) => {
                tracing::warn!(%error, "o que o agente informou não foi gravado");
                // Com o banco ocupado ou o disco cheio, insistir a cada
                // mudança só pararia a interface outra vez.
                self.mark_tab(id, |tab| {
                    tab.meter.save_failed_at = Some(Instant::now());
                    false
                });
            }
        }
    }

    /// O processo da aba `id` terminou: grava o total e como terminou.
    pub(super) fn record_exit(&mut self, id: TerminalId, info: &ExitInfo) {
        self.save_seen(id, true);
        let Some(record) = self.find_tab(id).and_then(|(_, tab)| tab.record()) else {
            return;
        };
        let ending = match &info.signal {
            Some(signal) => Ending::Signaled(signal.to_string()),
            None => Ending::Exited(info.code),
        };
        if let Err(error) = self.store.end_instance(record, Timestamp::now(), &ending) {
            tracing::warn!(%error, "fim de execução não gravado");
        }
    }

    /// A aba `id` vai ser fechada: a execução dela sai das abas guardadas e
    /// fica só na história do chat.
    pub(super) fn record_closed(&mut self, id: TerminalId) {
        // O que o CLI gravou até aqui é o que fica.
        self.read_session(id, true);
        self.save_seen(id, true);
        let Some(record) = self.find_tab(id).and_then(|(_, tab)| tab.record()) else {
            return;
        };
        if let Err(error) = self.store.close_instance(record, Timestamp::now()) {
            tracing::warn!(%error, "fechamento de aba não gravado");
        }
        // Uma conversa de chat que o usuário fechou não fica guardada.
        if let Err(error) = self.store.drop_talk(record) {
            tracing::warn!(%error, "conversa da aba fechada não apagada");
        }
    }

    /// Grava a ordem das abas guardáveis do chat na posição `at`.
    pub(super) fn save_arrangement(&mut self, at: usize) {
        let Some(chat) = self.chats.get(at) else {
            return;
        };
        let (order, active) = arrangement(chat);
        if let Err(error) = self.store.arrange_instances(chat.id(), &order, active) {
            tracing::warn!(%error, "ordem das abas não gravada");
        }
    }

    // -- abas guardadas -----------------------------------------------------------

    /// O que `Enter` faz na aba guardada `tab`, pelo que se sabe sem ler os
    /// arquivos do CLI. `None`: a aba não é guardada.
    pub fn saved_hint(&self, tab: &Tab) -> Option<SavedHint> {
        let record = tab.saved.as_deref()?;
        let Some(profile) = self.profile(record.profile) else {
            return Some(SavedHint::NoProfile);
        };
        let settings = &profile.settings;
        if settings.provider != record.provider {
            return Some(SavedHint::OtherCli(settings.provider));
        }
        let adapter = record.provider.adapter();
        if adapter.picks_conversation(&settings.extra_args().unwrap_or_default()) {
            return Some(SavedHint::ProfileChoice);
        }
        Some(match (&record.seen.session, adapter.resumes_by_id()) {
            (Some(session), true) if record.seen.session_whole => SavedHint::ById(session.clone()),
            (Some(session), true) => SavedHint::Partial(session.clone()),
            _ => SavedHint::Latest(adapter.continue_scope()),
        })
    }

    /// A aba ativa é uma aba guardada.
    pub fn active_is_saved(&self) -> bool {
        self.active_tab().is_some_and(|tab| tab.saved.is_some())
    }

    /// A aba ativa pode ser retomada no lugar: é uma aba guardada, ou a de
    /// um agente cujo processo já terminou.
    pub fn active_is_resumable(&self) -> bool {
        self.active_tab().is_some_and(|tab| {
            tab.saved.is_some()
                || self
                    .talks
                    .get(&tab.terminal)
                    .is_some_and(|talk| !talk.is_live())
                || (tab.agent.is_some()
                    && self
                        .manager
                        .get(tab.terminal)
                        .is_some_and(|terminal| !terminal.is_running()))
        })
    }

    /// Quando retomar sozinha a aba guardada que está à vista. `None`: não
    /// há nenhuma à espera. A espera é curta e recomeça a cada troca de
    /// aba: passar pelos chats na barra lateral não inicia um CLI em cada
    /// um, só naquele em que o usuário parou ([ADR-118]).
    ///
    /// [ADR-118]: ../../docs/DECISIONS.md#adr-118
    pub fn resume_due(&mut self) -> Option<Instant> {
        let shown = self
            .active_tab()
            .filter(|tab| tab.saved.is_some())
            .map(|tab| tab.terminal)
            .filter(|id| !self.resume_failed.contains(id));
        self.resume_watch = match (shown, self.resume_watch) {
            (None, _) => None,
            (Some(id), Some((watched, at))) if watched == id => Some((id, at)),
            (Some(id), _) => Some((id, Instant::now() + RESUME_DWELL)),
        };
        // Com uma janela aberta por cima, a retomada espera ela fechar.
        let free = matches!(self.overlay, Overlay::None);
        self.resume_watch.filter(|_| free).map(|(_, at)| at)
    }

    /// A hora marcada chegou: retoma a aba guardada à vista, sem tirar o
    /// usuário de onde ele está. Devolve se a tela mudou.
    pub fn resume_tick(&mut self) -> bool {
        self.resume_step(Instant::now())
    }

    pub(super) fn resume_step(&mut self, now: Instant) -> bool {
        let Some((id, at)) = self.resume_watch else {
            return false;
        };
        let shown = self
            .active_tab()
            .is_some_and(|tab| tab.saved.is_some() && tab.terminal == id);
        if !shown {
            self.resume_watch = None;
            return false;
        }
        // Com uma janela aberta por cima, a retomada a fecharia: espera.
        if now < at || !matches!(self.overlay, Overlay::None) {
            return false;
        }
        self.resume_watch = None;
        let mode = self.mode;
        match self.resume_in_place() {
            // Quem navegava continua navegando: as teclas não passam a ir
            // para o CLI sem o usuário pedir.
            Ok(()) if mode != Mode::Terminal => {
                self.set_mode(mode);
            }
            Ok(()) => {}
            Err(message) => {
                self.resume_failed.push(id);
                self.notify(message, NoticeLevel::Error);
            }
        }
        true
    }

    /// Retoma a conversa da aba ativa — uma aba guardada, ou a de um agente
    /// cujo processo terminou: inicia o CLI de novo, no lugar dela.
    pub(super) fn resume_in_place(&mut self) -> Result<(), String> {
        let Some(index) = self.chat_index() else {
            return Ok(());
        };
        let chat = &self.chats[index];
        let position = chat.active;
        let past = chat
            .tabs
            .get(position)
            .filter(|_| self.active_is_resumable())
            .and_then(Past::of)
            .ok_or_else(|| {
                crate::tr!(
                    "this tab has no ended conversation to resume",
                    "esta aba não tem uma conversa encerrada para retomar"
                )
                .to_string()
            })?;
        let name = &past.profile_name;
        let profile = self.profile(past.profile).cloned().ok_or_else(|| {
            crate::trf!(
                "profile {name} was removed: this tab cannot be reopened (x closes the tab)",
                "o perfil {name} foi removido: não há como reabrir esta aba (x fecha a aba)"
            )
        })?;
        // Outro CLT aberto pode ter retomado esta mesma conversa: duas
        // retomadas ao mesmo tempo escreveriam na mesma conversa do CLI.
        if let Some(record) = past.record {
            match self.store.instance_open(record) {
                Ok(true) => {}
                Ok(false) => {
                    if past.saved {
                        self.drop_saved(index, position);
                    }
                    return Err(crate::trf!(
                        "{}: this conversation was already resumed or closed in another open CLT",
                        "{}: esta conversa já foi retomada ou fechada em outro CLT aberto",
                        past.label
                    ));
                }
                Err(error) => tracing::warn!(%error, "estado da aba guardada não conferido"),
            }
        }
        let settings = &profile.settings;
        // A conversa é do CLI em que ela aconteceu: um perfil que passou a
        // usar outro não tem como retomá-la.
        if settings.provider != past.provider {
            return Err(crate::trf!(
                "{}: the profile now uses {}, and this conversation belongs to {} — it cannot be resumed (x closes the tab)",
                "{}: o perfil agora usa o {}, e esta conversa é do {} — não há como retomá-la \
                 (x fecha a aba)",
                past.label,
                settings.provider.adapter().short_name(),
                past.provider.adapter().short_name(),
            ));
        }
        // Uma aba de chat é retomada pelo protocolo, não pelo terminal.
        if self
            .chats
            .get(index)
            .and_then(|chat| chat.tabs.get(position))
            .is_some_and(|tab| self.talks.contains_key(&tab.terminal))
        {
            return self.resume_talk(index, position, &profile, &past, true);
        }
        let env = settings.env_vars().unwrap_or_default();
        let data_dir = self.agent_data_dir(settings.provider, &env);
        let picks = settings
            .provider
            .adapter()
            .picks_conversation(&settings.extra_args().unwrap_or_default());
        let resume = if picks {
            Resume::Profile
        } else {
            past.decide(data_dir.as_deref())?
        };
        let label = past.label.clone();
        let scope = settings.provider.adapter().continue_scope();
        self.relaunch(index, position, &profile, &past, &resume)?;
        let said = match resume {
            Resume::ById(_) => crate::trf!(
                "{label}: asked the CLI to resume this tab's conversation",
                "{label}: pedido ao CLI — retomar a conversa desta aba"
            ),
            Resume::Latest => {
                crate::trf!(
                    "{label}: the CLI did not report this tab's conversation — asked for {scope}",
                    "{label}: o CLI não informou a conversa desta aba — pedida {scope}"
                )
            }
            Resume::Fresh => {
                crate::trf!(
                    "{label}: the CLI did not keep this tab's conversation — opened a new one",
                    "{label}: o CLI não guardou a conversa desta aba — aberta uma conversa nova"
                )
            }
            Resume::Profile => crate::trf!(
                "{label}: the profile arguments choose the conversation — the CLI was opened with them",
                "{label}: os argumentos do perfil escolhem a conversa — o CLI foi aberto com eles"
            ),
        };
        self.notify(said, NoticeLevel::Info);
        Ok(())
    }

    /// O perfil com que `/clear` abriria outro agente na aba `id`, e a
    /// execução que ela tem; ou por que não há como.
    fn clear_plan(&self, id: TerminalId) -> Result<Option<(usize, usize, Profile, Past)>, String> {
        let found = self.chats.iter().enumerate().find_map(|(at, chat)| {
            let position = chat.tabs.iter().position(|tab| tab.terminal == id)?;
            Some((at, position))
        });
        let Some((index, position)) = found else {
            return Ok(None);
        };
        let past = Past::of(&self.chats[index].tabs[position]).ok_or_else(|| {
            crate::tr!("this tab is not an agent's", "esta aba não é de um agente").to_string()
        })?;
        let name = &past.profile_name;
        let profile = self.profile(past.profile).cloned().ok_or_else(|| {
            crate::trf!(
                "profile {name} was removed: another agent cannot be opened in this tab",
                "o perfil {name} foi removido: não há como abrir outro agente nesta aba"
            )
        })?;
        let settings = &profile.settings;
        // A aba é de um CLI: se o perfil passou a usar outro, o agente novo
        // seria de outro CLI, com o nome e o ícone do antigo.
        if settings.provider != past.provider {
            return Err(crate::trf!(
                "{}: the profile now uses {}, and this tab belongs to {} — close the tab (x) and open another with the profile",
                "{}: o perfil agora usa o {}, e esta aba é do {} — feche a aba (x) e abra outra \
                 com o perfil",
                past.label,
                settings.provider.adapter().short_name(),
                past.provider.adapter().short_name(),
            ));
        }
        if settings
            .provider
            .adapter()
            .picks_conversation(&settings.extra_args().unwrap_or_default())
        {
            return Err(crate::trf!(
                "{}: the profile arguments choose the conversation — CLT has no way to ask for a new one",
                "{}: os argumentos do perfil escolhem a conversa — o CLT não tem como pedir uma \
                 nova",
                past.label
            ));
        }
        Ok(Some((index, position, profile, past)))
    }

    /// Por que `/clear` não pode ser feito na aba `id`, se não pode.
    pub(super) fn clear_obstacle(&self, id: TerminalId) -> Result<(), String> {
        self.clear_plan(id).map(|_| ())
    }

    /// `/clear`, confirmado: encerra o agente da aba `id` e abre outro no
    /// lugar, pelo mesmo perfil, com uma conversa nova. A conversa anterior
    /// não é apagada — ela é do CLI —, só deixa de ser a desta aba.
    pub(super) fn clear_agent(&mut self, id: TerminalId) -> Result<(), String> {
        // Conferido de novo: entre o pedido e a confirmação o perfil pode
        // ter mudado.
        let Some((index, position, profile, past)) = self.clear_plan(id)? else {
            return Ok(());
        };
        // O que o CLI informou até aqui fica na história da execução que
        // termina.
        if !past.saved {
            self.read_session(id, true);
            self.save_seen(id, true);
        }
        self.take_back_waiting(id);
        if let Some(old) = self.talks.remove(&id) {
            // Uma aba de chat recomeça como chat, com a tela limpa e a role
            // que o usuário tinha dado a ela.
            let role = old.picked_role().map(str::to_string);
            let past = Past {
                session: None,
                ..past
            };
            if let Err(error) = self.resume_talk(index, position, &profile, &past, true) {
                // Nada foi aberto: a conversa que havia continua.
                self.talks.insert(id, old);
                return Err(error);
            }
            drop(old);
            if let Some(role) = role {
                self.give_role(id, &role)?;
            }
            self.notify(
                crate::trf!(
                    "{}: agent restarted, with a new conversation",
                    "{}: agente reiniciado, com uma conversa nova",
                    past.label
                ),
                NoticeLevel::Info,
            );
            return Ok(());
        }
        self.relaunch(index, position, &profile, &past, &Resume::Fresh)?;
        self.notify(
            crate::trf!(
                "{}: agent restarted, with a new conversation",
                "{}: agente reiniciado, com uma conversa nova",
                past.label
            ),
            NoticeLevel::Info,
        );
        Ok(())
    }

    /// Inicia o CLI do perfil `profile` na aba `position` do chat `index`,
    /// no lugar do que havia nela: uma aba guardada, um processo que já
    /// terminou ou — em `/clear` — um que ainda está em execução, e que é
    /// encerrado. `past` é a execução que a aba tinha.
    fn relaunch(
        &mut self,
        index: usize,
        position: usize,
        profile: &Profile,
        past: &Past,
        resume: &Resume,
    ) -> Result<(), String> {
        let chat = &self.chats[index];
        let session = chat.session();
        let profile = &self.staffed(session, profile);
        let cwd = chat.work_dir().to_path_buf();
        if !cwd.is_dir() {
            return Err(crate::trf!(
                "the chat's working directory no longer exists: {}",
                "o diretório de trabalho do chat não existe mais: {}",
                crate::config::display_path(&cwd)
            ));
        }
        let project = self
            .session(chat.session())
            .map(|session| session.project_dir.clone());
        let settings = &profile.settings;
        let (path, home) = (self.agent_search_path(), std::env::var_os("HOME"));
        let executable = settings
            .resolve_executable(path.as_deref(), home.as_deref())
            .map_err(|reason| {
                crate::trf!(
                    "{}: unavailable: {reason}",
                    "{}: indisponível: {reason}",
                    settings.name
                )
            })?;
        let env = settings.env_vars().unwrap_or_default();
        let data_dir = self.agent_data_dir(settings.provider, &env);
        let (mode, session) = match resume {
            Resume::ById(id) => (LaunchMode::Resume, Some(id.clone())),
            Resume::Latest => (LaunchMode::ContinueLast, None),
            // Como qualquer abertura por este perfil.
            Resume::Fresh | Resume::Profile => (LaunchMode::New, agents::fresh_session_id()),
        };
        let by_id = match resume {
            Resume::ById(id) => Some(id.as_str()),
            Resume::Latest | Resume::Fresh | Resume::Profile => None,
        };
        let plan = settings.track(mode, session);
        let (notice, memory) = self.memory_notice(project.as_deref(), &cwd, settings, mode);
        let spec = settings
            .spawn_spec(
                &executable,
                &cwd,
                mode,
                by_id,
                &plan.args,
                notice.as_deref(),
            )
            .map_err(|error| format!("{}: {error}", settings.name))?;
        let mut instance = AgentInstance::new(profile, mode, Timestamp::now(), plan.tracking);
        instance.memory = memory;
        tracing::info!(
            profile = %settings.name,
            provider = settings.provider.key(),
            mode = mode.key(),
            unattended = ?instance.unattended,
            "retomando agente"
        );
        let terminal = self
            .manager
            .spawn(spec, self.panel)
            .map_err(|error| format!("{}: {error}", settings.name))?;
        let label = past.label.clone();
        let Some(tab) = self.chats[index].tabs.get_mut(position) else {
            return Ok(());
        };
        let old = std::mem::replace(
            tab,
            Tab {
                terminal,
                kind: TabKind::Agent(settings.provider),
                label,
                unseen: false,
                bell: false,
                agent: Some(instance),
                stopped: false,
                meter: Meter::opened(data_dir, executable, env),
                state: AgentState::Starting,
                saved: None,
            },
        );
        if old.saved.is_none() {
            // A aba tinha um terminal: a tela de um processo que terminou,
            // ou um processo que termina agora.
            if self.focused == Some(old.terminal) {
                self.focused = None;
            }
            self.manager.close(old.terminal);
        }
        self.mode = Mode::Terminal;
        self.overlay = Overlay::None;
        self.sync_focus();
        self.touch_selected_chat();
        // A execução anterior fica na história e a nova toma o lugar dela,
        // em uma gravação só.
        self.record_opened(terminal, past.record);
        self.save_arrangement(index);
        Ok(())
    }

    /// Tira da tela uma aba guardada que não é mais desta instância.
    fn drop_saved(&mut self, at: usize, position: usize) {
        let chat = &mut self.chats[at];
        if position < chat.tabs.len() {
            chat.tabs.remove(position);
            if chat.active > position || chat.active >= chat.tabs.len() {
                chat.active = chat.active.saturating_sub(1);
            }
        }
    }

    // -- histórico de prompts e rascunhos -----------------------------------------

    /// Traz do banco os prompts enviados no chat em execuções anteriores,
    /// na primeira vez em que o histórico dele é usado.
    pub(super) fn load_history(&mut self, at: usize) {
        let keep = self.settings.prompt_history();
        let Some(chat) = self.chats.get_mut(at) else {
            return;
        };
        // Com o histórico desligado nada é lido — nem marcado como lido: se
        // ele for religado nesta execução, o próximo uso traz o que há.
        if !keep || std::mem::replace(&mut chat.history_loaded, true) {
            return;
        }
        match self.store.prompts(chat.id(), HISTORY_CAPACITY) {
            Ok(older) => chat.history.preload(older),
            Err(error) => tracing::warn!(%error, "histórico de prompts não lido"),
        }
    }

    /// Guarda um prompt enviado no chat `chat`. Um prompt com formato de
    /// credencial não vai para o disco: fica só na memória desta execução.
    pub(super) fn store_prompt(&mut self, chat: ChatId, text: &str) {
        if !self.settings.prompt_history() {
            return;
        }
        if let Some(what) = secret_shape(text) {
            self.notify(
                crate::trf!(
                    "the prompt seems to contain {what}: it was not saved to the history on disk",
                    "o prompt parece conter {what}: não foi guardado no histórico em disco"
                ),
                NoticeLevel::Info,
            );
            return;
        }
        if let Err(error) = self
            .store
            .add_prompt(chat, text, Timestamp::now(), HISTORY_CAPACITY)
        {
            tracing::warn!(%error, "prompt não guardado no histórico");
        }
    }

    /// O rascunho do chat na posição `at` acaba de ser enviado. Se ele
    /// estava guardado no banco, deixa de estar: senão, um CLT interrompido
    /// depois disso o traria de volta como se não tivesse sido enviado.
    pub(super) fn draft_sent(&mut self, at: usize) {
        let Some(chat) = self.chats.get_mut(at) else {
            return;
        };
        if chat.stored_draft.as_deref().is_none_or(str::is_empty) {
            return;
        }
        match self.store.save_draft(chat.id(), "") {
            Ok(()) => chat.stored_draft = Some(String::new()),
            Err(error) => tracing::warn!(%error, "rascunho enviado não apagado do banco"),
        }
    }

    // -- ao sair ------------------------------------------------------------------

    /// Grava o que fica para a próxima abertura: o último estado de cada
    /// execução, a ordem das abas e os rascunhos. Vem antes de os processos
    /// serem encerrados, para o que cada CLI informou por último ser lido.
    pub(super) fn save_exit(&mut self) {
        // O que estava na fila não seguiu: fica no rascunho.
        let talks: Vec<TerminalId> = self.talks.keys().copied().collect();
        for id in talks {
            self.take_back_waiting(id);
        }
        self.save_talks();
        self.save_flows();
        let live: Vec<TerminalId> = self
            .chats
            .iter()
            .flat_map(|chat| chat.tabs.iter())
            .filter(|tab| tab.saved.is_none() && tab.record().is_some())
            .map(|tab| tab.terminal)
            .collect();
        for id in &live {
            self.read_session(*id, true);
        }
        let keep_drafts = self.settings.prompt_history();
        let mut state = ExitState {
            owner: self.owner,
            ..ExitState::default()
        };
        for chat in &self.chats {
            for tab in chat.tabs.iter().filter(|tab| tab.saved.is_none()) {
                let (Some(agent), Some(record)) = (tab.agent.as_ref(), tab.record()) else {
                    continue;
                };
                let running = self
                    .manager
                    .get(tab.terminal)
                    .is_some_and(Terminal::is_running);
                let seen = seen_to_save(agent, &tab.meter.saved);
                state.instances.push((record, seen, running));
            }
            // Só os chats que têm abas aqui: os outros podem estar em uso
            // em outro CLT aberto, e a ordem e a aba ativa deles são dele.
            let (order, active) = arrangement(chat);
            if !order.is_empty() {
                state.tabs.push((chat.id(), order, active));
            }
            if keep_drafts {
                // Um rascunho com formato de credencial não vai para o disco.
                let draft = chat.draft.text();
                let draft = if secret_shape(draft).is_some() {
                    ""
                } else {
                    draft
                };
                // Só o que mudou: o rascunho de um chat em que este CLT não
                // tocou pode ter sido escrito em outro. Sem saber o que o
                // banco tem (os rascunhos não foram lidos ao abrir), um
                // rascunho vazio não apaga o que estiver lá.
                let changed = match chat.stored_draft.as_deref() {
                    Some(stored) => stored != draft,
                    None => !draft.is_empty(),
                };
                if changed {
                    state.drafts.push((chat.id(), draft.to_string()));
                }
            }
        }
        if let Err(error) = self.store.save_exit(&state, Timestamp::now()) {
            tracing::error!(%error, "estado de saída não gravado");
        }
    }
}

/// É hora de gravar o que uma aba informou? `since_saved` e `since_failed`
/// são o tempo desde a última gravação e desde a última que falhou.
fn save_due(
    force: bool,
    same_conversation: bool,
    since_saved: Option<Duration>,
    since_failed: Option<Duration>,
) -> bool {
    if force {
        return true;
    }
    if since_failed.is_some_and(|gap| gap < SEEN_SAVE_GAP) {
        return false;
    }
    !same_conversation || since_saved.is_none_or(|gap| gap >= SEEN_SAVE_GAP)
}

/// O que gravar de uma aba: o que o CLI informa agora e, da mesma conversa,
/// o que ele informou antes e deixou de informar — o título some quando o
/// CLI termina, e o modelo que ele mostrou continua sendo o da conversa.
fn seen_to_save(agent: &AgentInstance, saved: &agents::Seen) -> agents::Seen {
    let mut seen = agent.seen();
    if seen.session == saved.session {
        seen.model = seen.model.or_else(|| saved.model.clone());
        seen.effort = seen.effort.or_else(|| saved.effort.clone());
        seen.tokens = seen.tokens.or_else(|| saved.tokens.clone());
    }
    seen
}

/// As abas guardáveis de um chat, na ordem em que estão, e a ativa (se ela
/// é uma delas).
fn arrangement(chat: &Chat) -> (Vec<InstanceId>, Option<InstanceId>) {
    let order = chat.tabs.iter().filter_map(Tab::record).collect();
    let active = chat.tabs.get(chat.active).and_then(Tab::record);
    (order, active)
}

/// O que se sabe da execução que uma aba teve, para retomar a conversa.
pub(super) struct Past {
    pub(super) record: Option<InstanceId>,
    /// A aba é guardada (não tem terminal).
    saved: bool,
    pub(super) profile: ProfileId,
    profile_name: String,
    provider: Provider,
    label: String,
    pub(super) session: Option<String>,
    pub(super) session_whole: bool,
}

impl Past {
    pub(super) fn of(tab: &Tab) -> Option<Self> {
        let agent = tab.agent.as_ref()?;
        Some(Self {
            record: agent.record,
            saved: tab.saved.is_some(),
            profile: agent.profile,
            profile_name: agent.profile_name.clone(),
            provider: agent.provider,
            label: tab.label.clone(),
            session: agent.tracking.session.clone(),
            session_whole: agent.tracking.session_whole,
        })
    }

    /// Decide como retomar, lendo os arquivos do CLI em `data_dir` quando é
    /// preciso.
    fn decide(&self, data_dir: Option<&Path>) -> Result<Resume, String> {
        let adapter = self.provider.adapter();
        let Some(session) = self.session.as_deref().filter(|_| adapter.resumes_by_id()) else {
            return Ok(Resume::Latest);
        };
        let whole = if self.session_whole {
            Some(session.to_string())
        } else {
            // Só o começo do identificador foi visto: o resto está no nome
            // do arquivo que o CLI gravou.
            data_dir.and_then(|dir| adapter.whole_session(dir, session))
        };
        let Some(id) = whole else {
            return Err(crate::trf!(
                "{}: the conversation's full identifier was not found in the CLI files — /resume-agent {} opens the most recent one",
                "{}: o identificador completo da conversa não foi encontrado nos arquivos do \
                 CLI — /resume-agent {} abre a mais recente",
                self.label,
                self.profile_name
            ));
        };
        match data_dir.and_then(|dir| adapter.session_exists(dir, &id)) {
            Some(false) => Ok(Resume::Fresh),
            Some(true) | None => Ok(Resume::ById(id)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_tab_informs_is_saved_at_once_only_when_it_matters() {
        let secs = |n| Some(Duration::from_secs(n));
        // Fechar a aba, o fim do processo e a saída do CLT gravam sempre.
        assert!(save_due(true, true, secs(0), secs(0)));
        // Nunca gravado, ou outra conversa: na hora.
        assert!(save_due(false, true, None, None));
        assert!(save_due(false, false, secs(1), None));
        // A mesma conversa espera o intervalo desde a última gravação.
        assert!(!save_due(false, true, secs(29), None));
        assert!(save_due(false, true, secs(30), None));
        // Depois de uma gravação que falhou, nem a troca de conversa
        // insiste antes do intervalo: com o banco ocupado, cada tentativa
        // pararia a interface de novo.
        assert!(!save_due(false, false, secs(120), secs(3)));
        assert!(!save_due(false, true, None, secs(29)));
        assert!(save_due(false, false, secs(120), secs(30)));
    }

    #[test]
    fn the_startup_notice_says_what_came_back_and_what_stayed_elsewhere() {
        let said = |tabs, elsewhere| {
            Restored {
                tabs,
                elsewhere,
                ..Restored::default()
            }
            .describe()
        };
        assert_eq!(said(0, 0), None);
        assert_eq!(
            said(1, 0).as_deref(),
            Some("1 conversa de agente guardada da última vez: Enter na aba retoma")
        );
        assert_eq!(
            said(0, 1).as_deref(),
            Some("1 aba de agente está em outro CLT aberto e continua com ele")
        );
        assert_eq!(
            said(3, 2).as_deref(),
            Some(
                "3 conversas de agentes guardadas da última vez: Enter na aba retoma · 2 abas \
                 de agentes estão em outro CLT aberto e continuam com ele"
            )
        );
    }
}
