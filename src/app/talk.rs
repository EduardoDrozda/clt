//! A aba de chat: a conversa com um agente desenhada pelo CLT, no lugar do
//! terminal do CLI ([ADR-115](../../docs/DECISIONS.md)).
//!
//! [`Talk`] é o que a aba guarda: o que foi dito, as ferramentas que o
//! agente usou, os pedidos de aprovação e em que pé a conversa está. Ele é
//! alimentado pelos acontecimentos de [`crate::acp::chat`] e não sabe de
//! cores nem de tela: [`Talk::rows`] entrega linhas já quebradas na largura
//! pedida, cada uma com o seu [`Tone`], e a interface só as pinta.
//!
//! Aprovar é sempre um gesto do usuário: o CLT mostra o pedido com as
//! respostas que o agente ofereceu e envia a que foi escolhida. Uma tecla
//! digitada logo que o pedido aparece não vale como resposta
//! ([`APPROVAL_GRACE`]).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use unicode_width::UnicodeWidthChar;

use super::{App, Meter, Mode, NoticeLevel, Overlay, Tab, TabKind};
use crate::acp::chat::{Choice, Command, Conversation, Event, Open, Stop, ToolStatus};
use crate::acp::launch;
use crate::agents::usage::Tracking;
use crate::agents::{AgentInstance, AgentState, LaunchMode, Profile};
use crate::sessions::Timestamp;
use crate::terminal::{ScrollTarget, TerminalId};

/// Quanto tempo um pedido de aprovação fica na tela antes de aceitar uma
/// tecla como resposta: o que se estava digitando quando ele apareceu não
/// aprova nada.
pub const APPROVAL_GRACE: Duration = Duration::from_millis(700);

/// Um acontecimento de uma conversa, com a aba a que pertence.
#[derive(Debug)]
pub struct TalkEvent {
    pub tab: TerminalId,
    pub event: Event,
}

/// O que foi feito de um pedido de aprovação.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Chose(Choice),
    /// O turno acabou ou foi interrompido antes da resposta.
    Withdrawn,
}

/// Uma parte da conversa, na ordem em que aconteceu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    User(String),
    Agent(String),
    Thought(String),
    Tool {
        id: String,
        title: String,
        status: ToolStatus,
    },
    Approval {
        id: u64,
        title: String,
        choices: Vec<Choice>,
        outcome: Option<Outcome>,
    },
    /// Um aviso do CLT sobre a conversa.
    Note {
        text: String,
        error: bool,
    },
}

/// Em que pé a conversa está.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Phase {
    Opening,
    Idle,
    Working,
    /// A conversa acabou. `failed`: não foi a pedido do usuário.
    Closed {
        why: String,
        failed: bool,
    },
}

/// Um resultado que o usuário ainda não viu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unseen {
    Done,
    Failed,
}

/// Como pintar uma linha da conversa.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// Quem fala: o usuário.
    You,
    /// Quem fala: o agente.
    Agent,
    Text,
    Thought,
    Tool(ToolStatus),
    /// A moldura e o título de um pedido de aprovação à espera.
    Asking,
    /// As teclas que respondem ao pedido.
    Keys,
    /// Um pedido já respondido, ou um aviso.
    Note,
    Error,
    Blank,
}

/// Uma linha da conversa, pronta para a tela.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub tone: Tone,
    pub text: String,
    /// Texto alinhado à direita (o estado de uma ferramenta).
    pub right: Option<String>,
}

impl Row {
    fn new(tone: Tone, text: impl Into<String>) -> Self {
        Self {
            tone,
            text: text.into(),
            right: None,
        }
    }
}

/// A conversa de uma aba de chat.
pub struct Talk {
    /// `None`: sem processo (a conversa acabou, ou é de um teste).
    conversation: Option<Conversation>,
    pub entries: Vec<Entry>,
    pub phase: Phase,
    /// O identificador que o agente deu à conversa.
    pub session: Option<String>,
    /// Tokens no contexto e o tamanho da janela, quando o agente informa.
    pub context: (Option<u64>, Option<u64>),
    /// Os comandos internos que o agente anunciou.
    pub commands: Vec<String>,
    /// Linhas roladas para cima, a partir do fim.
    pub scroll: usize,
    unseen: Option<Unseen>,
    /// O papel e as instruções do perfil: vão junto com o primeiro prompt.
    preface: Option<String>,
    /// Um prompt escrito antes de a conversa abrir.
    queued: Option<String>,
    /// Desde quando o pedido de aprovação à espera está na tela.
    asked_at: Option<Instant>,
    /// O usuário pediu o encerramento.
    stopping: bool,
}

impl Talk {
    /// Uma conversa sem processo, para alimentar à mão.
    pub fn detached() -> Self {
        Self {
            conversation: None,
            entries: Vec::new(),
            phase: Phase::Opening,
            session: None,
            context: (None, None),
            commands: Vec::new(),
            scroll: 0,
            unseen: None,
            preface: None,
            queued: None,
            asked_at: None,
            stopping: false,
        }
    }

    fn send(&self, command: Command) {
        if let Some(conversation) = &self.conversation {
            conversation.send(command);
        }
    }

    fn note(&mut self, text: impl Into<String>, error: bool) {
        self.entries.push(Entry::Note {
            text: text.into(),
            error,
        });
    }

    /// O pedido de aprovação à espera de resposta, se há um: o número dele
    /// e as respostas oferecidas.
    pub fn pending_approval(&self) -> Option<(u64, &[Choice])> {
        self.entries.iter().rev().find_map(|entry| match entry {
            Entry::Approval {
                id,
                choices,
                outcome: None,
                ..
            } => Some((*id, choices.as_slice())),
            _ => None,
        })
    }

    /// O pedido à espera já aceita uma tecla como resposta?
    pub fn approval_ready(&self, now: Instant) -> bool {
        self.pending_approval().is_some()
            && self
                .asked_at
                .is_some_and(|at| now.duration_since(at) >= APPROVAL_GRACE)
    }

    pub fn is_live(&self) -> bool {
        !matches!(self.phase, Phase::Closed { .. })
    }

    /// O estado da aba, nos termos comuns a todos os agentes.
    pub fn state(&self) -> AgentState {
        match &self.phase {
            Phase::Opening => AgentState::Starting,
            Phase::Working if self.pending_approval().is_some() => AgentState::AwaitingApproval,
            Phase::Working => AgentState::Working,
            Phase::Idle => match self.unseen {
                Some(Unseen::Done) => AgentState::Completed,
                Some(Unseen::Failed) => AgentState::Error,
                None => AgentState::Idle,
            },
            Phase::Closed { failed: true, .. } => AgentState::Error,
            Phase::Closed { .. } => AgentState::Stopped,
        }
    }

    /// O usuário viu a conversa.
    pub fn seen(&mut self) -> bool {
        self.unseen.take().is_some()
    }

    /// Acrescenta um pedaço de texto: ao que o mesmo falante vinha dizendo,
    /// ou como uma fala nova.
    fn say(
        &mut self,
        text: String,
        same: fn(&mut Entry) -> Option<&mut String>,
        new: fn(String) -> Entry,
    ) {
        match self.entries.last_mut().and_then(same) {
            Some(said) => said.push_str(&text),
            None => self.entries.push(new(text)),
        }
    }

    /// Aplica um acontecimento da conversa. `shown`: o usuário está vendo
    /// esta aba.
    pub fn apply(&mut self, event: Event, shown: bool, now: Instant) {
        match event {
            Event::Ready { session, .. } => {
                self.session = Some(session);
                self.phase = Phase::Idle;
                if let Some(text) = self.queued.take() {
                    // Em repouso, o envio não tem por que ser recusado.
                    let _ = self.prompt(&text);
                }
            }
            Event::User(text) => self.say(
                text,
                |entry| match entry {
                    Entry::User(said) => Some(said),
                    _ => None,
                },
                Entry::User,
            ),
            Event::Message(text) => self.say(
                text,
                |entry| match entry {
                    Entry::Agent(said) => Some(said),
                    _ => None,
                },
                Entry::Agent,
            ),
            Event::Thought(text) => self.say(
                text,
                |entry| match entry {
                    Entry::Thought(said) => Some(said),
                    _ => None,
                },
                Entry::Thought,
            ),
            Event::Tool {
                id, title, status, ..
            } => self.entries.push(Entry::Tool { id, title, status }),
            Event::ToolUpdate { id, status } => {
                let found = self.entries.iter_mut().rev().find_map(|entry| match entry {
                    Entry::Tool {
                        id: known, status, ..
                    } if *known == id => Some(status),
                    _ => None,
                });
                if let Some(known) = found {
                    *known = status;
                }
            }
            Event::Approval { id, title, choices } => {
                // O primeiro pedido à espera é o que as teclas respondem; a
                // contagem do prazo é a do que acabou de aparecer.
                self.asked_at = Some(now);
                self.entries.push(Entry::Approval {
                    id,
                    title,
                    choices,
                    outcome: None,
                });
            }
            Event::ApprovalWithdrawn { id } => self.settle(id, Outcome::Withdrawn),
            Event::Usage { used, window } => {
                self.context = (used.or(self.context.0), window.or(self.context.1));
            }
            Event::Commands(names) => self.commands = names,
            Event::TurnEnded(stop) => {
                self.phase = Phase::Idle;
                let failed = match stop {
                    Stop::Completed => false,
                    Stop::Cancelled => {
                        self.note("interrompido", false);
                        false
                    }
                    Stop::Refused => {
                        self.note("o agente se recusou a continuar", true);
                        true
                    }
                    Stop::Limit => {
                        self.note("o limite do turno foi atingido", true);
                        true
                    }
                    Stop::Failed(why) => {
                        self.note(why, true);
                        true
                    }
                };
                if failed {
                    self.unseen = Some(Unseen::Failed);
                } else if !shown {
                    self.unseen = Some(Unseen::Done);
                }
            }
            Event::Rejected(why) => self.note(why, false),
            Event::Closed(why) => {
                // Um pedido que ficou sem resposta não vale mais.
                while let Some((id, _)) = self.pending_approval() {
                    self.settle(id, Outcome::Withdrawn);
                }
                self.phase = Phase::Closed {
                    why,
                    failed: !self.stopping,
                };
                self.conversation = None;
            }
        }
    }

    fn settle(&mut self, id: u64, outcome: Outcome) {
        for entry in &mut self.entries {
            if let Entry::Approval {
                id: known,
                outcome: slot @ None,
                ..
            } = entry
                && *known == id
            {
                *slot = Some(outcome);
            }
        }
    }

    /// Envia um prompt. Devolve o motivo, se ele não pôde ser enviado.
    pub fn prompt(&mut self, text: &str) -> Result<(), &'static str> {
        match self.phase {
            Phase::Idle => {}
            Phase::Opening if self.queued.is_none() => {
                // Segue assim que a conversa abrir.
                self.queued = Some(text.to_string());
                return Ok(());
            }
            Phase::Opening => return Err("a conversa ainda está abrindo"),
            Phase::Working => return Err("o agente ainda está respondendo (Esc interrompe)"),
            Phase::Closed { .. } => return Err("a conversa acabou"),
        }
        let sent = match self.preface.take() {
            Some(preface) => format!("{preface}\n\n{text}"),
            None => text.to_string(),
        };
        self.entries.push(Entry::User(text.to_string()));
        self.phase = Phase::Working;
        self.unseen = None;
        self.scroll = 0;
        self.send(Command::Prompt(sent));
        Ok(())
    }

    /// Interrompe o turno em andamento. Devolve se havia um.
    pub fn cancel(&mut self) -> bool {
        if self.phase != Phase::Working {
            return false;
        }
        self.send(Command::Cancel);
        true
    }

    /// Responde ao pedido de aprovação à espera. Devolve se respondeu.
    pub fn answer(&mut self, choice: Choice) -> bool {
        let Some((id, choices)) = self.pending_approval() else {
            return false;
        };
        if !choices.contains(&choice) {
            return false;
        }
        self.settle(id, Outcome::Chose(choice));
        self.send(Command::Answer { id, choice });
        true
    }

    /// Encerra a conversa a pedido do usuário.
    pub fn stop(&mut self) {
        self.stopping = true;
        // Soltar a conversa encerra o processo do agente.
        self.conversation = None;
        if self.is_live() {
            self.apply(
                Event::Closed("encerrada a pedido".to_string()),
                true,
                Instant::now(),
            );
        }
    }

    /// A conversa em linhas de até `width` colunas. `label` é o nome do
    /// agente; `typing`, se há um rascunho na área de entrada (as teclas de
    /// aprovação só valem com ela vazia).
    pub fn rows(&self, width: usize, label: &str, typing: bool) -> Vec<Row> {
        let width = width.max(8);
        let mut rows = Vec::new();
        let mut speaker = None;
        for entry in &self.entries {
            // Quem fala é anunciado quando muda.
            let who = match entry {
                Entry::User(_) => Some(Tone::You),
                Entry::Agent(_)
                | Entry::Thought(_)
                | Entry::Tool { .. }
                | Entry::Approval { .. } => Some(Tone::Agent),
                Entry::Note { .. } => None,
            };
            if let Some(who) = who
                && speaker != Some(who)
            {
                if !rows.is_empty() {
                    rows.push(Row::new(Tone::Blank, ""));
                }
                rows.push(Row::new(who, if who == Tone::You { "você" } else { label }));
                speaker = Some(who);
            }
            match entry {
                Entry::User(text) | Entry::Agent(text) => {
                    rows.extend(
                        wrap(text, width)
                            .into_iter()
                            .map(|line| Row::new(Tone::Text, line)),
                    );
                }
                Entry::Thought(text) => {
                    rows.extend(
                        wrap(text, width)
                            .into_iter()
                            .map(|line| Row::new(Tone::Thought, line)),
                    );
                }
                Entry::Tool { title, status, .. } => {
                    let state = match status {
                        ToolStatus::Pending => "pendente",
                        ToolStatus::Running => "em execução",
                        ToolStatus::Done => "concluído",
                        ToolStatus::Failed => "falhou",
                    };
                    let room = width.saturating_sub(state.chars().count() + 4);
                    rows.push(Row {
                        tone: Tone::Tool(*status),
                        text: format!("▸ {}", clip(title, room)),
                        right: Some(state.to_string()),
                    });
                }
                Entry::Approval {
                    title,
                    choices,
                    outcome,
                    ..
                } => match outcome {
                    None => {
                        rows.push(Row::new(Tone::Asking, "▌ Aprovação"));
                        for line in wrap(title, width.saturating_sub(2)) {
                            rows.push(Row::new(Tone::Asking, format!("▌ {line}")));
                        }
                        let keys = if typing {
                            "apague o rascunho para responder (Ctrl+C)".to_string()
                        } else {
                            choices
                                .iter()
                                .map(|choice| format!("[{}] {}", key_of(*choice), name_of(*choice)))
                                .collect::<Vec<_>>()
                                .join("  ")
                        };
                        rows.push(Row::new(
                            Tone::Keys,
                            format!("▌ {}", clip(&keys, width.saturating_sub(2))),
                        ));
                    }
                    Some(outcome) => {
                        let what = match outcome {
                            Outcome::Chose(Choice::AllowOnce) => "permitido",
                            Outcome::Chose(Choice::AllowAlways) => {
                                "permitido até o fim da conversa"
                            }
                            Outcome::Chose(Choice::Deny) => "recusado",
                            Outcome::Chose(Choice::DenyAlways) => "recusado até o fim da conversa",
                            Outcome::Withdrawn => "sem resposta",
                        };
                        let room = width.saturating_sub(what.chars().count() + 16);
                        rows.push(Row::new(
                            Tone::Note,
                            format!("▌ Aprovação · {} · {what}", clip(title, room)),
                        ));
                    }
                },
                Entry::Note { text, error } => {
                    let tone = if *error { Tone::Error } else { Tone::Note };
                    rows.extend(
                        wrap(text, width.saturating_sub(2))
                            .into_iter()
                            .map(|line| Row::new(tone, format!("· {line}"))),
                    );
                }
            }
        }
        match &self.phase {
            Phase::Opening => rows.push(Row::new(Tone::Note, "· abrindo a conversa…")),
            Phase::Closed { why, failed } => {
                let tone = if *failed { Tone::Error } else { Tone::Note };
                rows.push(Row::new(
                    tone,
                    clip(&format!("· conversa encerrada: {why}"), width),
                ));
            }
            Phase::Idle | Phase::Working => {}
        }
        rows
    }

    /// Rola a conversa. `total` é o número de linhas dela e `page`, o de
    /// linhas visíveis.
    pub fn scroll_to(&mut self, target: ScrollTarget, total: usize, page: usize) {
        let most = total.saturating_sub(page);
        let step = page.saturating_sub(1).max(1);
        self.scroll = match target {
            ScrollTarget::PageUp => (self.scroll + step).min(most),
            ScrollTarget::PageDown => self.scroll.saturating_sub(step),
            ScrollTarget::Top => most,
            ScrollTarget::Bottom => 0,
            _ => self.scroll.min(most),
        };
    }
}

/// A tecla que escolhe cada resposta.
pub fn key_of(choice: Choice) -> char {
    match choice {
        Choice::AllowOnce => 'p',
        Choice::AllowAlways => 's',
        Choice::Deny => 'r',
        Choice::DenyAlways => 'n',
    }
}

/// A resposta que a tecla `key` escolhe.
pub fn choice_of(key: char) -> Option<Choice> {
    [
        Choice::AllowOnce,
        Choice::AllowAlways,
        Choice::Deny,
        Choice::DenyAlways,
    ]
    .into_iter()
    .find(|choice| key_of(*choice) == key)
}

fn name_of(choice: Choice) -> &'static str {
    match choice {
        Choice::AllowOnce => "permitir",
        Choice::AllowAlways => "sempre",
        Choice::Deny => "recusar",
        Choice::DenyAlways => "nunca",
    }
}

fn cols(ch: char) -> usize {
    ch.width().unwrap_or(0)
}

/// `text` em uma linha de até `width` colunas, com reticências se cortado.
fn clip(text: &str, width: usize) -> String {
    let mut out = String::new();
    let mut used = 0;
    for ch in text
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
    {
        if used + cols(ch) > width.saturating_sub(1)
            && text.chars().map(cols).sum::<usize>() > width
        {
            out.push('…');
            return out;
        }
        used += cols(ch);
        out.push(ch);
    }
    out
}

/// Quebra `text` em linhas de até `width` colunas, nas palavras quando dá.
/// As quebras do próprio texto ficam; os caracteres de controle saem.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.trim_end().split('\n') {
        let mut line = String::new();
        let mut used = 0;
        for word in paragraph.split(' ') {
            let word: String = word.chars().filter(|ch| !ch.is_control()).collect();
            let size: usize = word.chars().map(cols).sum();
            if used > 0 && used + 1 + size > width {
                lines.push(std::mem::take(&mut line));
                used = 0;
            }
            if used > 0 {
                line.push(' ');
                used += 1;
            }
            // Uma palavra mais larga que a linha é partida.
            for ch in word.chars() {
                if used + cols(ch) > width {
                    lines.push(std::mem::take(&mut line));
                    used = 0;
                }
                line.push(ch);
                used += cols(ch);
            }
        }
        lines.push(line);
    }
    lines
}

/// As conversas das abas de chat, pela aba.
pub(super) type Talks = HashMap<TerminalId, Talk>;

impl App {
    /// A conversa da aba, se ela é uma aba de chat.
    pub fn talk_of(&self, tab: &Tab) -> Option<&Talk> {
        self.talks.get(&tab.terminal)
    }

    /// A conversa da aba ativa.
    pub fn active_talk(&self) -> Option<&Talk> {
        self.active_tab().and_then(|tab| self.talk_of(tab))
    }

    fn active_talk_mut(&mut self) -> Option<(TerminalId, &mut Talk)> {
        let id = self.active_tab()?.terminal;
        self.talks.get_mut(&id).map(|talk| (id, talk))
    }

    /// Conversas em andamento, em todas as abas.
    pub(super) fn live_talks(&self) -> usize {
        self.talks.values().filter(|talk| talk.is_live()).count()
    }

    /// Largura e altura, em células, da conversa na tela.
    fn talk_page(&self) -> (usize, usize) {
        (
            usize::from(self.panel.cols).saturating_sub(2),
            usize::from(self.panel.rows),
        )
    }

    /// Abre um agente do perfil `profile` como aba de chat.
    pub(super) fn open_talk(
        &mut self,
        index: usize,
        profile: &Profile,
        mode: LaunchMode,
        focus: bool,
    ) -> Result<TerminalId, String> {
        let settings = &profile.settings;
        if mode != LaunchMode::New {
            return Err(format!(
                "{}: retomar uma conversa ainda só vale para perfis do terminal",
                settings.name
            ));
        }
        let cwd = self.chats[index].work_dir().to_path_buf();
        let path = self.agent_search_path();
        let mut found = launch::detect(settings.provider, path.as_deref()).ok_or_else(|| {
            format!(
                "{}: {} não encontrado — {}",
                settings.name,
                launch::adapter_name(settings.provider),
                launch::install_hint(settings.provider)
            )
        })?;
        // O executável escolhido no perfil é o que roda: no Codex e no
        // Antigravity, o próprio CLI é o servidor; no Claude Code, o
        // adaptador é apontado para ele.
        if !settings.executable.trim().is_empty() {
            let home = std::env::var_os("HOME");
            let chosen = settings
                .resolve_executable(path.as_deref(), home.as_deref())
                .map_err(|reason| format!("{}: indisponível: {reason}", settings.name))?;
            match settings.provider {
                crate::agents::Provider::Claude => {
                    found
                        .env
                        .retain(|(name, _)| name != "CLAUDE_CODE_EXECUTABLE");
                    let chosen = chosen.display().to_string();
                    found.env.push(("CLAUDE_CODE_EXECUTABLE".into(), chosen));
                }
                _ => found.program = chosen,
            }
        }
        // As variáveis do perfil vão junto; as de cobrança são recusadas
        // por quem abre o processo.
        found.env.extend(settings.env_vars().unwrap_or_default());
        let id = self.manager.reserve();
        let events = self.talk_events.clone();
        let conversation = Conversation::open(
            settings.provider,
            &found,
            Open { cwd, resume: None },
            move |event| {
                let _ = events.send(TalkEvent { tab: id, event });
            },
        )
        .map_err(|error| format!("{}: {error}", settings.name))?;
        tracing::info!(
            profile = %settings.name,
            provider = settings.provider.key(),
            "abrindo agente no chat"
        );
        let mut talk = Talk::detached();
        talk.conversation = Some(conversation);
        talk.preface = settings.instructions_text();
        self.talks.insert(id, talk);

        let tracking = Tracking::none("conversa pelo chat do CLT");
        let instance = AgentInstance::new(profile, mode, Timestamp::now(), tracking);
        let label = self.unique_label(index, &settings.name);
        if focus {
            self.clear_attention();
        }
        let chat = &mut self.chats[index];
        chat.tabs.push(Tab {
            terminal: id,
            kind: TabKind::Agent(settings.provider),
            label,
            unseen: false,
            bell: false,
            agent: Some(instance),
            stopped: false,
            meter: Meter::default(),
            state: AgentState::Starting,
            saved: None,
        });
        if focus {
            chat.active = chat.tabs.len() - 1;
            // Numa aba de chat escreve-se na área de entrada do CLT.
            self.mode = Mode::Input;
            self.overlay = Overlay::None;
            self.touch_selected_chat();
        }
        self.sync_focus();
        Ok(id)
    }

    /// Um acontecimento de uma conversa chegou. Devolve se a tela mudou.
    pub fn on_talk_event(&mut self, incoming: TalkEvent) -> bool {
        let id = incoming.tab;
        let shown = self.active_tab().is_some_and(|tab| tab.terminal == id)
            && self.overlay == Overlay::None;
        let Some(talk) = self.talks.get_mut(&id) else {
            return false;
        };
        talk.apply(incoming.event, shown, Instant::now());
        self.talk_changed(id);
        true
    }

    /// Confere o estado da aba de chat `id` e avisa o que mudou.
    fn talk_changed(&mut self, id: TerminalId) {
        let Some(talk) = self.talks.get(&id) else {
            return;
        };
        let state = talk.state();
        let closed = match &talk.phase {
            Phase::Closed { why, failed: true } => Some(why.clone()),
            _ => None,
        };
        let Some(before) = self.find_tab(id).map(|(_, tab)| tab.state) else {
            return;
        };
        if before == state {
            return;
        }
        self.mark_tab(id, |tab| {
            tab.state = state;
            true
        });
        let shown = self.active_tab().is_some_and(|tab| tab.terminal == id);
        let Some(label) = self.qualified_label(id) else {
            return;
        };
        match state {
            AgentState::AwaitingApproval if !shown => {
                self.notify_state(
                    id,
                    format!("{label}: pede aprovação · a leva até lá"),
                    NoticeLevel::Attention,
                );
            }
            AgentState::Completed => {
                self.notify_state(id, format!("{label}: concluiu"), NoticeLevel::Info);
            }
            AgentState::Error if !shown || closed.is_some() => {
                let why = closed.unwrap_or_else(|| "o turno falhou".to_string());
                self.notify_state(id, format!("{label}: {why}"), NoticeLevel::Error);
            }
            _ => {}
        }
    }

    /// O usuário viu a aba de chat `id`.
    pub(super) fn talk_seen(&mut self, id: TerminalId) {
        if self.talks.get_mut(&id).is_some_and(Talk::seen) {
            let state = self.talks.get(&id).map(Talk::state);
            self.mark_tab(id, |tab| {
                tab.state = state.unwrap_or(tab.state);
                true
            });
        }
    }

    /// Envia `text` à conversa da aba ativa. `typed` é o que foi digitado,
    /// para o histórico de prompts.
    pub(super) fn submit_talk(&mut self, text: &str, typed: &str) -> bool {
        let Some((id, talk)) = self.active_talk_mut() else {
            return false;
        };
        if talk.pending_approval().is_some() {
            self.notify(
                "o agente espera a sua aprovação — responda antes de escrever",
                NoticeLevel::Attention,
            );
            return true;
        }
        match talk.prompt(text) {
            Ok(()) => {
                if let Some(index) = self.chat_index() {
                    self.load_history(index);
                    let chat = &mut self.chats[index];
                    let (origin, kept) = (chat.id(), chat.history.push(typed));
                    chat.draft.take();
                    self.draft_sent(index);
                    if kept {
                        self.store_prompt(origin, typed);
                    }
                }
                self.touch_selected_chat();
                self.talk_changed(id);
            }
            Err(why) => {
                let label = self.tab_label(id).unwrap_or("agente").to_string();
                self.notify(
                    format!("{label}: {why} — o prompt não foi enviado"),
                    NoticeLevel::Error,
                );
            }
        }
        true
    }

    /// Guarda `text` para seguir quando a conversa da aba `id` abrir.
    pub(super) fn queue_talk(&mut self, id: TerminalId, text: &str) -> bool {
        self.talks
            .get_mut(&id)
            .is_some_and(|talk| talk.prompt(text).is_ok())
    }

    /// As respostas que as teclas aceitam agora na aba ativa: há um pedido
    /// à espera, ele já está na tela há tempo bastante e a área de entrada
    /// está vazia.
    pub fn approval_keys(&self, now: Instant) -> Option<&[Choice]> {
        let talk = self.active_talk()?;
        let (_, choices) = talk.pending_approval()?;
        let blank = self.draft().is_none_or(|draft| draft.is_blank());
        (blank && talk.approval_ready(now)).then_some(choices)
    }

    /// Há um pedido de aprovação à espera na aba ativa (aceite ou não
    /// teclas ainda).
    pub fn approval_pending(&self) -> bool {
        self.active_talk()
            .is_some_and(|talk| talk.pending_approval().is_some())
    }

    /// O agente da aba ativa está respondendo.
    pub fn turn_running(&self) -> bool {
        self.active_talk()
            .is_some_and(|talk| talk.phase == Phase::Working)
    }

    /// Responde ao pedido de aprovação da aba ativa.
    pub(super) fn approve(&mut self, choice: Choice) -> bool {
        let Some((id, talk)) = self.active_talk_mut() else {
            return false;
        };
        if !talk.answer(choice) {
            return false;
        }
        self.talk_changed(id);
        true
    }

    /// Interrompe o turno da aba ativa.
    pub(super) fn cancel_turn(&mut self) -> bool {
        self.active_talk_mut()
            .is_some_and(|(_, talk)| talk.cancel())
    }

    /// Rola a conversa da aba ativa. `None`: a aba não é de chat.
    pub(super) fn scroll_talk(&mut self, target: ScrollTarget) -> Option<bool> {
        let (width, page) = self.talk_page();
        let label = self.active_tab()?.label.clone();
        let (_, talk) = self.active_talk_mut()?;
        let total = talk.rows(width, &label, false).len();
        let before = talk.scroll;
        talk.scroll_to(target, total, page);
        Some(talk.scroll != before)
    }

    /// Encerra a conversa da aba `id` a pedido do usuário. Devolve se ela
    /// é uma aba de chat.
    pub(super) fn stop_talk(&mut self, id: TerminalId) -> bool {
        let Some(talk) = self.talks.get_mut(&id) else {
            return false;
        };
        talk.stop();
        self.mark_tab(id, |tab| {
            tab.stopped = true;
            tab.state = AgentState::Stopped;
            true
        });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> Instant {
        Instant::now()
    }

    fn talking() -> Talk {
        let mut talk = Talk::detached();
        talk.apply(
            Event::Ready {
                session: "s1".into(),
                restored: false,
            },
            true,
            now(),
        );
        talk
    }

    fn texts(talk: &Talk, width: usize) -> Vec<String> {
        talk.rows(width, "Tech Lead", false)
            .into_iter()
            .map(|row| match row.right {
                Some(right) => format!("{} | {right}", row.text),
                None => row.text,
            })
            .collect()
    }

    #[test]
    fn pieces_of_an_answer_become_one_speech() {
        let mut talk = talking();
        assert_eq!(talk.state(), AgentState::Idle);
        talk.prompt("Crie o endpoint").expect("enviar");
        assert_eq!(talk.state(), AgentState::Working);
        for piece in ["Vou ", "começar ", "pelo modelo."] {
            talk.apply(Event::Message(piece.into()), true, now());
        }
        talk.apply(Event::TurnEnded(Stop::Completed), true, now());
        assert_eq!(
            talk.entries,
            [
                Entry::User("Crie o endpoint".into()),
                Entry::Agent("Vou começar pelo modelo.".into()),
            ]
        );
        // Visto na hora: nada fica à espera de ser visto.
        assert_eq!(talk.state(), AgentState::Idle);
        assert_eq!(
            texts(&talk, 40),
            [
                "você",
                "Crie o endpoint",
                "",
                "Tech Lead",
                "Vou começar pelo modelo."
            ]
        );
    }

    #[test]
    fn a_result_nobody_saw_waits_to_be_seen() {
        let mut talk = talking();
        talk.prompt("oi").expect("enviar");
        talk.apply(Event::TurnEnded(Stop::Completed), false, now());
        assert_eq!(talk.state(), AgentState::Completed);
        assert!(talk.seen());
        assert_eq!(talk.state(), AgentState::Idle);

        // Uma falha fica marcada mesmo com a aba na tela.
        talk.prompt("de novo").expect("enviar");
        talk.apply(
            Event::TurnEnded(Stop::Failed("limite esgotado".into())),
            true,
            now(),
        );
        assert_eq!(talk.state(), AgentState::Error);
        assert_eq!(
            texts(&talk, 40).last().map(String::as_str),
            Some("· limite esgotado")
        );
    }

    #[test]
    fn tools_show_their_state_and_change_in_place() {
        let mut talk = talking();
        talk.prompt("rode os testes").expect("enviar");
        talk.apply(
            Event::Tool {
                id: "t1".into(),
                title: "cargo test".into(),
                kind: "execute".into(),
                status: ToolStatus::Running,
            },
            true,
            now(),
        );
        assert_eq!(texts(&talk, 40)[4], "▸ cargo test | em execução");
        talk.apply(
            Event::ToolUpdate {
                id: "t1".into(),
                status: ToolStatus::Done,
            },
            true,
            now(),
        );
        assert_eq!(texts(&talk, 40)[4], "▸ cargo test | concluído");
    }

    #[test]
    fn an_approval_waits_for_the_user_and_takes_only_what_was_offered() {
        let mut talk = talking();
        talk.prompt("publique").expect("enviar");
        let asked = now();
        talk.apply(
            Event::Approval {
                id: 7,
                title: "git push origin main".into(),
                choices: vec![Choice::AllowOnce, Choice::Deny],
            },
            true,
            asked,
        );
        assert_eq!(talk.state(), AgentState::AwaitingApproval);
        // O que se digitava quando o pedido apareceu não o responde.
        assert!(!talk.approval_ready(asked + Duration::from_millis(100)));
        assert!(talk.approval_ready(asked + APPROVAL_GRACE));
        let shown = texts(&talk, 60);
        assert_eq!(
            shown[shown.len() - 3..],
            [
                "▌ Aprovação",
                "▌ git push origin main",
                "▌ [p] permitir  [r] recusar"
            ]
        );
        // Com um rascunho na área de entrada, as teclas são dele.
        let typing = talk.rows(60, "Tech Lead", true);
        assert!(
            typing
                .last()
                .is_some_and(|row| row.text.contains("apague o rascunho"))
        );

        assert!(!talk.answer(Choice::AllowAlways), "não foi oferecida");
        assert!(talk.answer(Choice::Deny));
        assert_eq!(talk.pending_approval(), None);
        assert_eq!(talk.state(), AgentState::Working);
        assert_eq!(
            texts(&talk, 60).last().map(String::as_str),
            Some("▌ Aprovação · git push origin main · recusado")
        );
        assert!(!talk.answer(Choice::Deny), "já respondido");
    }

    #[test]
    fn an_approval_left_behind_is_withdrawn() {
        let mut talk = talking();
        talk.prompt("publique").expect("enviar");
        talk.apply(
            Event::Approval {
                id: 1,
                title: "rm -rf alvo".into(),
                choices: vec![Choice::AllowOnce],
            },
            true,
            now(),
        );
        talk.apply(Event::ApprovalWithdrawn { id: 1 }, true, now());
        talk.apply(Event::TurnEnded(Stop::Cancelled), true, now());
        assert_eq!(talk.pending_approval(), None);
        let shown = texts(&talk, 60);
        assert_eq!(
            shown[shown.len() - 2..],
            ["▌ Aprovação · rm -rf alvo · sem resposta", "· interrompido"]
        );
    }

    #[test]
    fn a_prompt_written_while_opening_follows_when_ready() {
        let mut talk = Talk::detached();
        talk.preface = Some("Papel: Tech Lead".into());
        assert_eq!(talk.state(), AgentState::Starting);
        talk.prompt("oi").expect("fica à espera");
        assert_eq!(talk.prompt("outro"), Err("a conversa ainda está abrindo"));
        assert!(talk.entries.is_empty());
        talk.apply(
            Event::Ready {
                session: "s".into(),
                restored: false,
            },
            true,
            now(),
        );
        // A conversa mostra o que o usuário escreveu, sem as instruções.
        assert_eq!(talk.entries, [Entry::User("oi".into())]);
        assert_eq!(talk.state(), AgentState::Working);
        assert_eq!(
            talk.preface, None,
            "as instruções seguiram com o primeiro prompt"
        );
        assert_eq!(
            talk.prompt("mais"),
            Err("o agente ainda está respondendo (Esc interrompe)")
        );
    }

    #[test]
    fn a_conversation_that_ends_says_why() {
        let mut talk = talking();
        talk.prompt("oi").expect("enviar");
        talk.apply(
            Event::Approval {
                id: 1,
                title: "x".into(),
                choices: vec![Choice::AllowOnce],
            },
            true,
            now(),
        );
        talk.apply(Event::Closed("o agente encerrou".into()), true, now());
        assert_eq!(talk.state(), AgentState::Error);
        assert_eq!(talk.pending_approval(), None);
        assert_eq!(talk.prompt("oi"), Err("a conversa acabou"));
        assert_eq!(
            texts(&talk, 60).last().map(String::as_str),
            Some("· conversa encerrada: o agente encerrou")
        );

        // A pedido do usuário, o fim não é uma falha.
        let mut stopped = talking();
        stopped.stop();
        assert_eq!(stopped.state(), AgentState::Stopped);
    }

    #[test]
    fn long_text_wraps_at_words_and_keeps_its_own_breaks() {
        assert_eq!(
            wrap("um dois três quatro", 9),
            ["um dois", "três", "quatro"]
        );
        assert_eq!(wrap("a\n\nb", 9), ["a", "", "b"]);
        assert_eq!(wrap("abcdefghijkl", 5), ["abcde", "fghij", "kl"]);
        // Caracteres de controle do agente não chegam à tela.
        assert_eq!(wrap("a\u{1b}[31mb", 20), ["a[31mb"]);
        assert_eq!(clip("um título comprido", 10), "um título…");
        assert_eq!(clip("curto", 10), "curto");
    }

    #[test]
    fn scrolling_stays_inside_the_conversation() {
        let mut talk = talking();
        talk.scroll_to(ScrollTarget::PageUp, 50, 10);
        assert_eq!(talk.scroll, 9);
        talk.scroll_to(ScrollTarget::Top, 50, 10);
        assert_eq!(talk.scroll, 40);
        talk.scroll_to(ScrollTarget::PageUp, 50, 10);
        assert_eq!(talk.scroll, 40);
        talk.scroll_to(ScrollTarget::Bottom, 50, 10);
        assert_eq!(talk.scroll, 0);
        // Uma conversa que cabe na tela não rola.
        talk.scroll_to(ScrollTarget::PageUp, 5, 10);
        assert_eq!(talk.scroll, 0);
    }

    #[test]
    fn every_choice_has_its_own_key() {
        for choice in [
            Choice::AllowOnce,
            Choice::AllowAlways,
            Choice::Deny,
            Choice::DenyAlways,
        ] {
            assert_eq!(choice_of(key_of(choice)), Some(choice));
        }
        assert_eq!(choice_of('x'), None);
    }
}
