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

use serde_json::{Value, json};
use unicode_width::UnicodeWidthChar;

use super::attach;
use super::persist::Past;
use super::{App, Meter, Mode, NoticeLevel, Overlay, Tab, TabKind};
use crate::acp::chat::Prompt;
use crate::acp::chat::{
    Choice, Command, Conversation, Detail, Event, Open, Setting, SettingKind, Sign, Stop,
    ToolStatus,
};
use crate::acp::launch;
use crate::agents::usage::Tracking;
use crate::agents::{AgentInstance, AgentState, LaunchMode, Profile};
use crate::sessions::Timestamp;
use crate::team::flow::{self, Piece, TurnEnd};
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
        /// A saída do comando e os diffs das alterações.
        detail: Vec<Detail>,
    },
    Approval {
        id: u64,
        title: String,
        choices: Vec<Choice>,
        outcome: Option<Outcome>,
    },
    /// O que o CLT trouxe de outro membro da equipe. `task`: é um prompt
    /// para este agente; senão, um recado para o usuário.
    Team {
        from: String,
        text: String,
        task: bool,
    },
    /// Um aviso do CLT sobre a conversa.
    Note {
        text: String,
        error: bool,
    },
}

/// Partes guardadas de uma conversa: as últimas.
pub const SAVED_ENTRIES: usize = 400;

/// Linhas de um prompt da equipe à vista enquanto ele está recolhido.
const TASK_ROWS: usize = 8;

const CHOICES: [(Choice, &str); 4] = [
    (Choice::AllowOnce, "allow_once"),
    (Choice::AllowAlways, "allow_always"),
    (Choice::Deny, "deny"),
    (Choice::DenyAlways, "deny_always"),
];

fn choice_key(choice: Choice) -> &'static str {
    CHOICES
        .iter()
        .find(|(known, _)| *known == choice)
        .map_or("deny", |(_, key)| key)
}

fn choice_from(key: &Value) -> Option<Choice> {
    let key = key.as_str()?;
    CHOICES
        .iter()
        .find(|(_, known)| *known == key)
        .map(|(choice, _)| *choice)
}

/// A conversa em texto (JSON), para ser guardada: as últimas
/// [`SAVED_ENTRIES`] partes, como estão na tela.
pub fn encode(entries: &[Entry]) -> String {
    let from = entries.len().saturating_sub(SAVED_ENTRIES);
    let items: Vec<Value> = entries[from..]
        .iter()
        .map(|entry| match entry {
            Entry::User(text) => json!({"t": "user", "x": text}),
            Entry::Agent(text) => json!({"t": "agent", "x": text}),
            Entry::Thought(text) => json!({"t": "thought", "x": text}),
            Entry::Tool {
                id,
                title,
                status,
                detail,
            } => {
                let detail: Vec<Value> = detail
                    .iter()
                    .map(|detail| match detail {
                        Detail::Output(text) => json!({"out": text}),
                        Detail::Diff { path, lines } => {
                            let lines: Vec<Value> = lines
                                .iter()
                                .map(|(sign, text)| {
                                    let sign = match sign {
                                        Sign::Same => " ",
                                        Sign::Added => "+",
                                        Sign::Removed => "-",
                                    };
                                    json!([sign, text])
                                })
                                .collect();
                            json!({"diff": path, "lines": lines})
                        }
                    })
                    .collect();
                let status = match status {
                    ToolStatus::Pending => "pending",
                    ToolStatus::Running => "running",
                    ToolStatus::Done => "done",
                    ToolStatus::Failed => "failed",
                };
                json!({"t": "tool", "id": id, "title": title, "status": status, "detail": detail})
            }
            Entry::Approval {
                id,
                title,
                choices,
                outcome,
            } => {
                let choices: Vec<&str> = choices.iter().copied().map(choice_key).collect();
                let outcome = match outcome {
                    Some(Outcome::Chose(choice)) => json!(choice_key(*choice)),
                    Some(Outcome::Withdrawn) => json!("withdrawn"),
                    None => Value::Null,
                };
                json!({"t": "ask", "id": id, "title": title, "choices": choices, "outcome": outcome})
            }
            Entry::Team { from, text, task } => {
                json!({"t": "team", "from": from, "x": text, "task": task})
            }
            Entry::Note { text, error } => json!({"t": "note", "x": text, "error": error}),
        })
        .collect();
    Value::Array(items).to_string()
}

/// O contrário de [`encode`]. O que ficou pela metade quando a conversa
/// foi guardada volta fechado: uma ferramenta em andamento volta como
/// falha, e um pedido sem resposta, como retirado. Uma parte que esta
/// versão não entende fica de fora; `None`: o texto não é uma conversa.
pub fn decode(text: &str) -> Option<Vec<Entry>> {
    let value: Value = serde_json::from_str(text).ok()?;
    let text_of = |value: &Value| value.as_str().unwrap_or("").to_string();
    let entries = value
        .as_array()?
        .iter()
        .filter_map(|item| {
            Some(match item["t"].as_str()? {
                "user" => Entry::User(text_of(&item["x"])),
                "agent" => Entry::Agent(text_of(&item["x"])),
                "thought" => Entry::Thought(text_of(&item["x"])),
                "tool" => {
                    let detail = item["detail"]
                        .as_array()
                        .map_or(&[][..], Vec::as_slice)
                        .iter()
                        .filter_map(|detail| {
                            if let Some(out) = detail["out"].as_str() {
                                return Some(Detail::Output(out.to_string()));
                            }
                            let path = detail["diff"].as_str()?.to_string();
                            let lines = detail["lines"]
                                .as_array()?
                                .iter()
                                .filter_map(|line| {
                                    let sign = match line[0].as_str()? {
                                        "+" => Sign::Added,
                                        "-" => Sign::Removed,
                                        _ => Sign::Same,
                                    };
                                    Some((sign, line[1].as_str()?.to_string()))
                                })
                                .collect();
                            Some(Detail::Diff { path, lines })
                        })
                        .collect();
                    Entry::Tool {
                        id: text_of(&item["id"]),
                        title: text_of(&item["title"]),
                        status: match item["status"].as_str() {
                            Some("done") => ToolStatus::Done,
                            _ => ToolStatus::Failed,
                        },
                        detail,
                    }
                }
                "ask" => Entry::Approval {
                    id: item["id"].as_u64()?,
                    title: text_of(&item["title"]),
                    choices: item["choices"]
                        .as_array()
                        .map_or(&[][..], Vec::as_slice)
                        .iter()
                        .filter_map(choice_from)
                        .collect(),
                    outcome: Some(
                        choice_from(&item["outcome"]).map_or(Outcome::Withdrawn, Outcome::Chose),
                    ),
                },
                "team" => Entry::Team {
                    from: text_of(&item["from"]),
                    text: text_of(&item["x"]),
                    task: item["task"] == true,
                },
                "note" => Entry::Note {
                    text: text_of(&item["x"]),
                    error: item["error"] == true,
                },
                _ => return None,
            })
        })
        .collect();
    Some(entries)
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

/// O que o agente faz agora, para a linha de atividade da conversa.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Activity {
    pub what: &'static str,
    /// Quando o turno começou.
    pub since: Option<Instant>,
    /// Tokens no contexto, quando o agente informa.
    pub tokens: Option<u64>,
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
    /// Uma linha do que o usuário escreveu: tem o fundo mais claro.
    Mine,
    Thought,
    Tool(ToolStatus),
    /// A moldura e o título de um pedido de aprovação à espera.
    Asking,
    /// As teclas que respondem ao pedido.
    Keys,
    /// De quem é o que a equipe trouxe.
    Team,
    /// Um pedido já respondido, ou um aviso.
    Note,
    Error,
    Blank,
    /// Um título do markdown.
    Heading,
    /// Uma linha de um bloco de código.
    Code,
    /// A saída de um comando.
    Output,
    /// O arquivo de um diff.
    Path,
    /// Linhas de um diff.
    Added,
    Removed,
    Same,
}

/// Um trecho de uma linha com destaque próprio.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Plain,
    Bold,
    Code,
}

/// Uma linha da conversa, pronta para a tela.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub tone: Tone,
    pub text: String,
    /// Texto alinhado à direita (o estado de uma ferramenta).
    pub right: Option<String>,
    /// Trechos destacados: o caractere em que começam, quantos são e como.
    pub marks: Vec<(usize, usize, Mark)>,
}

impl Row {
    /// A linha com `space` antes dela.
    fn indented(mut self, space: &str) -> Self {
        for (start, ..) in &mut self.marks {
            *start += space.chars().count();
        }
        self.text.insert_str(0, space);
        self
    }

    fn new(tone: Tone, text: impl Into<String>) -> Self {
        Self {
            tone,
            text: text.into(),
            right: None,
            marks: Vec::new(),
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
    /// O que se pode escolher na conversa: modelo, esforço, modo.
    pub settings: Vec<Setting>,
    /// O modelo e o esforço do perfil, e o modo em que a conversa estava, a
    /// pedir quando ela disser o que oferece.
    wanted: Vec<(SettingKind, String)>,
    /// O modo em que a conversa está desde que o usuário escolheu um: ela
    /// volta nele. `None`: ele não escolheu, vale o do agente.
    pub(super) mode: Option<String>,
    /// O modo pedido ao agente, que ainda não respondeu.
    mode_asked: Option<String>,
    /// Linhas roladas para cima, a partir do fim.
    pub scroll: usize,
    /// As saídas e os diffs das ferramentas estão abertos.
    pub expanded: bool,
    unseen: Option<Unseen>,
    /// Quando o turno em andamento começou.
    turn_since: Option<Instant>,
    /// As instruções do perfil e o aviso da memória: vão junto com o
    /// primeiro prompt.
    preface: Option<String>,
    /// A role, com as instruções dela: vai antes, no próximo prompt.
    role_text: Option<String>,
    /// A role dada por `/role`, que vale no lugar da do perfil (vazio:
    /// nenhuma).
    picked_role: Option<String>,
    /// O agente já recebeu um prompt: uma role dada agora é uma mudança.
    told: bool,
    /// Um prompt escrito antes de a conversa abrir: o do usuário, ou o que
    /// a equipe mandou.
    queued: Option<Entry>,
    /// O que o usuário enviou com o agente ocupado: segue ao fim do turno.
    waiting: Vec<Waiting>,
    /// Onde começou, em `entries`, o turno em andamento (ou o último).
    turn_from: usize,
    /// Desde quando o pedido de aprovação à espera está na tela.
    asked_at: Option<Instant>,
    /// O usuário pediu o encerramento.
    stopping: bool,
    /// A conversa foi retomada com o que o CLT guardou dela na tela: o
    /// histórico que o agente repete ao abrir não é mostrado outra vez.
    skip_replay: bool,
    /// As partes da conversa como foram guardadas por último, para não
    /// gravar de novo o que não mudou.
    pub(super) stored: Option<usize>,
    /// A conversa foi pedida ao agente pelo identificador: se ele não a
    /// tiver mais, abre-se uma nova no lugar.
    resumed: bool,
}

/// Uma mensagem na fila: o que vai para o agente e o que foi digitado.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Waiting {
    text: String,
    typed: String,
}

/// Quantas linhas de cada mensagem na fila aparecem.
const WAITING_ROWS: usize = 3;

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
            settings: Vec::new(),
            wanted: Vec::new(),
            mode: None,
            mode_asked: None,
            scroll: 0,
            expanded: false,
            unseen: None,
            turn_since: None,
            preface: None,
            role_text: None,
            picked_role: None,
            told: false,
            queued: None,
            waiting: Vec::new(),
            turn_from: 0,
            asked_at: None,
            stopping: false,
            skip_replay: false,
            stored: None,
            resumed: false,
        }
    }

    /// A conversa de uma aba guardada, como o CLT a mostrou da última vez:
    /// sem processo, até ser retomada.
    pub fn saved(entries: Vec<Entry>, mode: Option<String>) -> Self {
        let mut talk = Self::detached();
        talk.mode = mode;
        talk.stored = Some(entries.len());
        talk.entries = entries;
        talk.phase = Phase::Closed {
            why: crate::tr!("saved conversation", "conversa guardada").to_string(),
            failed: false,
        };
        talk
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

    /// A role dada por `/role` nesta conversa, se alguma.
    pub(super) fn picked_role(&self) -> Option<&str> {
        self.picked_role.as_deref()
    }

    /// O agente passa a ter a role `name` (vazio: nenhuma), de texto `text`,
    /// a partir do próximo prompt. Se ele já trabalha com outra, o texto diz
    /// que ela mudou.
    pub(super) fn take_role(&mut self, name: &str, text: Option<String>) {
        self.role_text = match (self.told, text) {
            (false, text) => text,
            (true, Some(text)) => Some(crate::trf!(
                "From now on your role in this conversation is another one; it replaces any \
                 earlier role.\n\n{text}",
                "A partir de agora o seu papel nesta conversa é outro; ele substitui qualquer \
                 papel anterior.\n\n{text}"
            )),
            (true, None) => Some(
                crate::tr!(
                    "From now on you no longer have a specific role in this conversation: \
                     disregard the earlier one.",
                    "A partir de agora você não tem mais um papel específico nesta conversa: \
                     desconsidere o anterior."
                )
                .to_string(),
            ),
        };
        self.picked_role = Some(name.to_string());
        self.note(
            if name.is_empty() {
                crate::tr!("no role", "sem role").to_string()
            } else {
                format!("role: {name}")
            },
            false,
        );
    }

    /// O ajuste de `kind` que a conversa oferece.
    pub fn setting(&self, kind: SettingKind) -> Option<&Setting> {
        self.settings.iter().find(|setting| setting.kind == kind)
    }

    /// O ajuste, a escolha e o valor atual de `kind`, se `wanted` (o valor
    /// ou o nome, sem contar maiúsculas) está entre as escolhas.
    fn offered(&self, kind: SettingKind, wanted: &str) -> Option<(String, String, String)> {
        let setting = self.setting(kind)?;
        let wanted = wanted.trim().to_lowercase();
        let exact = setting
            .choices
            .iter()
            .find(|(value, _)| value.to_lowercase() == wanted);
        let named = || {
            setting
                .choices
                .iter()
                .find(|(_, name)| name.to_lowercase() == wanted)
        };
        let (value, _) = exact.or_else(named)?;
        Some((setting.id.clone(), value.clone(), setting.current.clone()))
    }

    /// Troca o ajuste de `kind` para `wanted`. Devolve o valor escolhido,
    /// como o agente o chama.
    pub fn choose(&mut self, kind: SettingKind, wanted: &str) -> Result<String, String> {
        match self.phase {
            Phase::Idle => {}
            Phase::Opening => {
                return Err(crate::tr!(
                    "the conversation is still opening",
                    "a conversa ainda está abrindo"
                )
                .to_string());
            }
            Phase::Working => {
                return Err(crate::tr!(
                    "wait for the agent to finish answering",
                    "espere o agente terminar de responder"
                )
                .to_string());
            }
            Phase::Closed { .. } => {
                return Err(
                    crate::tr!("the conversation has ended", "a conversa acabou").to_string(),
                );
            }
        }
        let Some(setting) = self.setting(kind) else {
            return Err(crate::tr!(
                "this agent does not offer that choice in the chat",
                "este agente não oferece essa escolha no chat"
            )
            .to_string());
        };
        let Some((id, value, _)) = self.offered(kind, wanted) else {
            let values: Vec<&str> = setting
                .choices
                .iter()
                .map(|(value, _)| value.as_str())
                .collect();
            return Err(crate::trf!(
                "{} is not among the choices ({})",
                "{} não está entre as escolhas ({})",
                wanted.trim(),
                values.join(", ")
            ));
        };
        if kind == SettingKind::Mode {
            self.mode_asked = Some(value.clone());
        }
        self.send(Command::Set {
            id,
            value: value.clone(),
        });
        Ok(value)
    }

    /// O nome que o agente dá ao que vale em `kind`.
    pub fn current(&self, kind: SettingKind) -> Option<&str> {
        let setting = self.setting(kind)?;
        let named = setting
            .choices
            .iter()
            .find(|(value, _)| *value == setting.current);
        match named {
            Some((_, name)) => Some(name.as_str()),
            None if setting.current.is_empty() => None,
            None => Some(setting.current.as_str()),
        }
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
        // Numa conversa retomada, o que o agente manda antes de abrir é o
        // histórico dela — que já está na tela, como o CLT o guardou.
        if self.skip_replay
            && !matches!(
                event,
                Event::Ready { .. }
                    | Event::Closed(_)
                    | Event::Settings(_)
                    | Event::Commands(_)
                    | Event::Usage { .. }
            )
        {
            return;
        }
        match event {
            Event::Ready { session, .. } => {
                self.skip_replay = false;
                self.session = Some(session);
                self.phase = Phase::Idle;
                if let Some(entry) = self.queued.take() {
                    // Em repouso, o envio não tem por que ser recusado.
                    if let Err(why) = self.send_entry(entry) {
                        self.note(
                            crate::trf!(
                                "{why} — the prompt was not sent",
                                "{why} — o prompt não foi enviado"
                            ),
                            true,
                        );
                    }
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
                id,
                title,
                status,
                detail,
                ..
            } => self.entries.push(Entry::Tool {
                id,
                title,
                status,
                detail,
            }),
            Event::ToolUpdate {
                id,
                status,
                title,
                detail,
            } => {
                let found =
                    self.entries.iter_mut().rev().find(
                        |entry| matches!(entry, Entry::Tool { id: known, .. } if *known == id),
                    );
                if let Some(Entry::Tool {
                    status: known_status,
                    title: known_title,
                    detail: known_detail,
                    ..
                }) = found
                {
                    *known_status = status.unwrap_or(*known_status);
                    if let Some(title) = title {
                        *known_title = title;
                    }
                    // O conteúdo novo substitui o anterior.
                    if let Some(detail) = detail {
                        *known_detail = detail;
                    }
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
            Event::Settings(settings) => {
                self.settings = settings;
                // Na abertura, o que o perfil pede e o modo em que o usuário
                // deixou a conversa. Fora isso o CLT não muda o modo: quanto
                // o agente pergunta antes de agir só muda a pedido.
                for (kind, value) in std::mem::take(&mut self.wanted) {
                    let what = match kind {
                        SettingKind::Model => crate::tr!("model", "modelo"),
                        SettingKind::Mode => crate::tr!("mode", "modo"),
                        _ => crate::tr!("effort", "esforço"),
                    };
                    let left_in = kind == SettingKind::Mode && self.mode.is_some();
                    match self.offered(kind, &value) {
                        Some((id, choice, current)) if choice != current => {
                            if left_in {
                                self.mode_asked = Some(choice.clone());
                            }
                            self.send(Command::Set { id, value: choice });
                        }
                        Some(_) => {}
                        None if left_in => {
                            self.mode = None;
                            self.note(
                                crate::trf!(
                                    "this conversation was in mode {value}, which this agent does not offer here",
                                    "esta conversa estava no modo {value}, que este agente não oferece aqui"
                                ),
                                false,
                            );
                        }
                        None => self.note(
                            crate::trf!("the profile asks for {what} {value}, which this agent does not offer here", "o perfil pede o {what} {value}, que este agente não oferece aqui"
                            ),
                            false,
                        ),
                    }
                }
                self.follow_mode();
            }
            Event::TurnEnded(stop) => {
                self.phase = Phase::Idle;
                let failed = match stop {
                    Stop::Completed => false,
                    Stop::Cancelled => {
                        self.note(crate::tr!("interrupted", "interrompido"), false);
                        false
                    }
                    Stop::Refused => {
                        self.note(
                            crate::tr!(
                                "the agent refused to continue",
                                "o agente se recusou a continuar"
                            ),
                            true,
                        );
                        true
                    }
                    Stop::Limit => {
                        self.note(
                            crate::tr!(
                                "the turn limit was reached",
                                "o limite do turno foi atingido"
                            ),
                            true,
                        );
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
            Event::Rejected(why) => {
                self.mode_asked = None;
                self.note(why, false);
            }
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

    /// Anota o modo em que a conversa ficou. Só depois de o usuário escolher
    /// um: a partir daí vale o que o agente disser, inclusive se ele mesmo o
    /// trocar (ao sair do plano, por exemplo). O que ele diz antes de atender
    /// ao pedido ainda é o modo antigo.
    fn follow_mode(&mut self) {
        let Some(current) = self
            .setting(SettingKind::Mode)
            .map(|setting| setting.current.clone())
            .filter(|current| !current.is_empty())
        else {
            return;
        };
        match &self.mode_asked {
            Some(asked) if *asked != current => {}
            None if self.mode.is_none() => {}
            _ => {
                self.mode_asked = None;
                self.mode = Some(current);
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
    pub fn prompt(&mut self, text: &str) -> Result<(), String> {
        self.send_entry(Entry::User(text.to_string()))
    }

    /// Entrega ao agente o que outro membro da equipe mandou.
    pub(super) fn deliver(&mut self, from: &str, text: &str) -> Result<(), String> {
        self.send_entry(Entry::Team {
            from: from.to_string(),
            text: text.to_string(),
            task: true,
        })
    }

    /// Mostra um recado da equipe ao usuário. O agente não o recebe agora.
    pub(super) fn hear(&mut self, from: String, text: String) {
        self.entries.push(Entry::Team {
            from,
            text,
            task: false,
        });
        self.scroll = 0;
    }

    /// Um aviso do CLT na conversa.
    pub(super) fn tell(&mut self, text: &str) {
        self.note(text, false);
    }

    /// A conversa aceita um prompt agora?
    pub(super) fn takes_prompt(&self) -> bool {
        match self.phase {
            Phase::Idle => true,
            Phase::Opening => self.queued.is_none(),
            Phase::Working | Phase::Closed { .. } => false,
        }
    }

    /// O agente está ocupado, mas vai poder receber um prompt depois?
    fn will_take_prompt(&self) -> bool {
        !self.takes_prompt() && self.is_live()
    }

    /// Há mensagens do usuário na fila?
    pub(super) fn has_waiting(&self) -> bool {
        !self.waiting.is_empty()
    }

    /// Tira da fila o que segue agora: as mensagens vão juntas, como uma só.
    /// Um comando do próprio agente (`/compact`) só vale sozinho.
    fn next_waiting(&mut self) -> Option<Waiting> {
        if self.phase != Phase::Idle || self.waiting.is_empty() {
            return None;
        }
        let command = |waiting: &Waiting| waiting.text.starts_with('/');
        let count = if command(&self.waiting[0]) {
            1
        } else {
            self.waiting.iter().take_while(|w| !command(w)).count()
        };
        let (texts, typed): (Vec<String>, Vec<String>) = self
            .waiting
            .drain(..count)
            .map(|waiting| (waiting.text, waiting.typed))
            .unzip();
        Some(Waiting {
            text: texts.join("\n\n"),
            typed: typed.join("\n\n"),
        })
    }

    /// As linhas da fila, no pé da conversa.
    fn waiting_rows(&self, width: usize) -> Vec<Row> {
        if self.waiting.is_empty() {
            return Vec::new();
        }
        let mut rows = vec![
            Row::new(Tone::Blank, ""),
            Row::new(
                Tone::Note,
                clip(
                    crate::tr!(
                        "queued · follows when the agent finishes · ↑ edits",
                        "na fila · segue quando o agente terminar · ↑ edita"
                    ),
                    width,
                ),
            ),
        ];
        for waiting in &self.waiting {
            let mut lines = wrap(&attach::shortened(&waiting.text), width.saturating_sub(3));
            if lines.len() > WAITING_ROWS {
                lines.truncate(WAITING_ROWS);
                if let Some(last) = lines.last_mut() {
                    last.push('…');
                }
            }
            rows.extend(
                lines
                    .into_iter()
                    .map(|line| Row::new(Tone::Mine, format!(" {line}"))),
            );
        }
        rows
    }

    /// Textos que vão junto com o próximo prompt, antes dele.
    pub(super) fn add_preface(&mut self, parts: Vec<String>) {
        let all: Vec<String> = self.preface.take().into_iter().chain(parts).collect();
        self.preface = (!all.is_empty()).then(|| all.join("\n\n"));
    }

    /// O que o agente disse no último turno: tudo, e a última fala.
    pub(super) fn turn_text(&self) -> (String, String) {
        let said: Vec<&str> = self
            .entries
            .get(self.turn_from..)
            .unwrap_or_default()
            .iter()
            .filter_map(|entry| match entry {
                Entry::Agent(text) => Some(text.as_str()),
                _ => None,
            })
            .collect();
        (
            said.join("\n\n"),
            said.last().map_or(String::new(), |text| text.to_string()),
        )
    }

    fn send_entry(&mut self, entry: Entry) -> Result<(), String> {
        match self.phase {
            Phase::Idle => {}
            Phase::Opening if self.queued.is_none() => {
                // Segue assim que a conversa abrir.
                self.queued = Some(entry);
                return Ok(());
            }
            Phase::Opening => {
                return Err(crate::tr!(
                    "the conversation is still opening",
                    "a conversa ainda está abrindo"
                )
                .to_string());
            }
            Phase::Working => {
                return Err(crate::tr!(
                    "the agent is still answering (Esc interrupts)",
                    "o agente ainda está respondendo (Esc interrompe)"
                )
                .to_string());
            }
            Phase::Closed { .. } => {
                return Err(
                    crate::tr!("the conversation has ended", "a conversa acabou").to_string(),
                );
            }
        }
        let (text, images) = match &entry {
            // As imagens são lidas agora: se uma falta, nada é enviado.
            Entry::User(text) => (text, attach::load(text)?),
            // Um caminho no texto de um agente não anexa nada.
            Entry::Team { text, .. } => (text, Vec::new()),
            _ => return Ok(()),
        };
        let parts = [
            self.role_text.take(),
            self.preface.take(),
            Some(text.to_string()),
        ];
        let sent = parts.into_iter().flatten().collect::<Vec<_>>().join("\n\n");
        self.told = true;
        self.turn_from = self.entries.len();
        self.entries.push(entry);
        self.phase = Phase::Working;
        self.turn_since = Some(Instant::now());
        self.unseen = None;
        self.scroll = 0;
        self.send(Command::Prompt(Prompt { text: sent, images }));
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
                Event::Closed(crate::tr!("closed on request", "encerrada a pedido").to_string()),
                true,
                Instant::now(),
            );
        }
    }

    /// O que o agente faz agora, enquanto trabalha, em uma ou duas palavras:
    /// o comando e o raciocínio já estão na conversa. `None` com ela
    /// parada ou à espera de uma aprovação (aí quem age é o usuário).
    pub fn activity(&self) -> Option<Activity> {
        if self.phase != Phase::Working || self.pending_approval().is_some() {
            return None;
        }
        let what = match self.entries.last() {
            Some(Entry::Tool {
                status: ToolStatus::Pending | ToolStatus::Running,
                ..
            }) => crate::tr!("Working", "Trabalhando"),
            Some(Entry::Agent(_)) => crate::tr!("Responding", "Respondendo"),
            _ => crate::tr!("Thinking", "Pensando"),
        };
        Some(Activity {
            what,
            since: self.turn_since,
            tokens: self.context.0,
        })
    }

    /// A primeira linha do primeiro prompt da conversa.
    pub(super) fn first_prompt(&self) -> Option<String> {
        self.entries.iter().find_map(|entry| match entry {
            Entry::User(text) => text.trim().lines().next().map(str::to_string),
            _ => None,
        })
    }

    /// A conversa em linhas de até `width` colunas. `label` é o nome do
    /// agente; `typing`, se há um rascunho na área de entrada (as teclas de
    /// aprovação só valem com ela vazia).
    pub fn rows(&self, width: usize, label: &str, typing: bool) -> Vec<Row> {
        let width = width.max(8);
        let mut rows = Vec::new();
        let mut speaker = None;
        // A parte anterior do mesmo falante era trabalho (ferramenta,
        // aprovação) ou fala: entre uma coisa e outra vai um respiro.
        let mut working: Option<bool> = None;
        for (index, entry) in self.entries.iter().enumerate() {
            // Quem fala é anunciado quando muda.
            let who = match entry {
                Entry::User(_) => Some(Tone::You),
                Entry::Agent(_)
                | Entry::Thought(_)
                | Entry::Tool { .. }
                | Entry::Approval { .. } => Some(Tone::Agent),
                Entry::Team { .. } | Entry::Note { .. } => None,
            };
            if let Some(who) = who
                && speaker != Some(who)
            {
                if !rows.is_empty() {
                    rows.push(Row::new(Tone::Blank, ""));
                }
                rows.push(Row::new(
                    who,
                    if who == Tone::You {
                        crate::tr!("you", "você")
                    } else {
                        label
                    },
                ));
                speaker = Some(who);
                working = None;
            }
            let work = match entry {
                Entry::Tool { .. } | Entry::Approval { .. } => Some(true),
                Entry::Agent(_) | Entry::Thought(_) => Some(false),
                Entry::User(_) | Entry::Team { .. } | Entry::Note { .. } => None,
            };
            if let (Some(now), Some(before)) = (work, working)
                && now != before
            {
                rows.push(Row::new(Tone::Blank, ""));
            }
            // Um pedido de aprovação tem uma linha livre em volta dele.
            if matches!(entry, Entry::Approval { .. })
                && rows.last().is_some_and(|row: &Row| row.tone != Tone::Blank)
            {
                rows.push(Row::new(Tone::Blank, ""));
            }
            working = work.or(working);
            match entry {
                Entry::User(text) => {
                    // Uma coluna de folga de cada lado, dentro do fundo.
                    rows.extend(
                        wrap(&attach::shortened(text), width.saturating_sub(2))
                            .into_iter()
                            .map(|line| Row::new(Tone::Mine, format!(" {line}"))),
                    );
                }
                Entry::Agent(text) => rows.extend(said_rows(text, width)),
                Entry::Team { from, text, task } => {
                    if !rows.is_empty() {
                        rows.push(Row::new(Tone::Blank, ""));
                    }
                    rows.push(Row::new(Tone::Team, format!("◆ {from}")));
                    let mut said = markdown(text, width.saturating_sub(2));
                    // Um prompt da equipe é longo: aparece o começo.
                    if *task && !self.expanded && said.len() > TASK_ROWS + 1 {
                        let more = said.len() - TASK_ROWS;
                        said.truncate(TASK_ROWS);
                        said.push(Row::new(
                            Tone::Note,
                            crate::trf!("▸ {more} more lines", "▸ mais {more} linhas"),
                        ));
                    }
                    rows.extend(said.into_iter().map(|row| row.indented("  ")));
                    rows.push(Row::new(Tone::Blank, ""));
                    // Quem falar em seguida é anunciado de novo.
                    speaker = None;
                }
                Entry::Thought(text) => {
                    let lines = wrap(text.trim(), width.saturating_sub(2));
                    let long = lines.len() > 1;
                    if long && !self.expanded {
                        // Recolhido: a primeira linha, e que há mais.
                        let first = lines.first().map_or("", String::as_str);
                        let text = format!("▸ {}…", clip(first, width.saturating_sub(3)));
                        rows.push(Row::new(Tone::Thought, text));
                    } else {
                        let mark = if long { "▾ " } else { "" };
                        rows.extend(lines.into_iter().enumerate().map(|(at, line)| {
                            let indent = match at {
                                0 => mark,
                                _ => "  ",
                            };
                            Row::new(Tone::Thought, format!("{indent}{line}"))
                        }));
                    }
                }
                Entry::Tool {
                    title,
                    status,
                    detail,
                    ..
                } => {
                    // O que se vai aprovar fica à vista: a ferramenta logo
                    // antes de um pedido à espera mostra o que fará.
                    let asked = matches!(
                        self.entries.get(index + 1),
                        Some(Entry::Approval { outcome: None, .. })
                    );
                    let open = !detail.is_empty() && (self.expanded || asked);
                    let state = match status {
                        ToolStatus::Pending => crate::tr!("pending", "pendente"),
                        ToolStatus::Running => crate::tr!("running", "em execução"),
                        ToolStatus::Done => crate::tr!("done", "concluído"),
                        ToolStatus::Failed => crate::tr!("failed", "falhou"),
                    };
                    // Fechada, é uma linha só: de um diff fica o que mudou.
                    let changed: Vec<String> = detail
                        .iter()
                        .filter(|detail| matches!(detail, Detail::Diff { .. }))
                        .map(changes)
                        .collect();
                    let state = match changed.as_slice() {
                        [] => state.to_string(),
                        changed => format!("{} · {state}", changed.join(" ")),
                    };
                    let room = width.saturating_sub(state.chars().count() + 4);
                    rows.push(Row {
                        tone: Tone::Tool(*status),
                        text: format!("{} {}", if open { "▾" } else { "▸" }, clip(title, room)),
                        right: Some(state),
                        marks: Vec::new(),
                    });
                    if open {
                        rows.extend(detail.iter().flat_map(|detail| detail_rows(detail, width)));
                    }
                }
                Entry::Approval {
                    title,
                    choices,
                    outcome,
                    ..
                } => match outcome {
                    None => {
                        rows.push(Row::new(
                            Tone::Asking,
                            crate::tr!("▌ Approval", "▌ Aprovação"),
                        ));
                        for line in wrap(title, width.saturating_sub(2)) {
                            rows.push(Row::new(Tone::Asking, format!("▌ {line}")));
                        }
                        let keys = if typing {
                            crate::tr!(
                                "clear the draft to answer (Ctrl+C)",
                                "apague o rascunho para responder (Ctrl+C)"
                            )
                            .to_string()
                        } else {
                            choices
                                .iter()
                                .map(|choice| format!("[{}] {}", key_of(*choice), name_of(*choice)))
                                .collect::<Vec<_>>()
                                .join("  ")
                        };
                        // Uma folga entre o que se pede e as teclas, e outra
                        // depois do bloco.
                        rows.push(Row::new(Tone::Asking, "▌"));
                        rows.push(Row::new(
                            Tone::Keys,
                            format!("▌ {}", clip(&keys, width.saturating_sub(2))),
                        ));
                        rows.push(Row::new(Tone::Blank, ""));
                    }
                    Some(outcome) => {
                        let what = match outcome {
                            Outcome::Chose(Choice::AllowOnce) => crate::tr!("allowed", "permitido"),
                            Outcome::Chose(Choice::AllowAlways) => {
                                crate::tr!(
                                    "allowed until the conversation ends",
                                    "permitido até o fim da conversa"
                                )
                            }
                            Outcome::Chose(Choice::Deny) => crate::tr!("denied", "recusado"),
                            Outcome::Chose(Choice::DenyAlways) => crate::tr!(
                                "denied until the conversation ends",
                                "recusado até o fim da conversa"
                            ),
                            Outcome::Withdrawn => crate::tr!("no answer", "sem resposta"),
                        };
                        let room = width.saturating_sub(what.chars().count() + 16);
                        rows.push(Row::new(
                            Tone::Note,
                            crate::trf!(
                                "▌ Approval · {} · {what}",
                                "▌ Aprovação · {} · {what}",
                                clip(title, room)
                            ),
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
            Phase::Opening => rows.push(Row::new(
                Tone::Note,
                crate::tr!("· opening the conversation…", "· abrindo a conversa…"),
            )),
            Phase::Closed { why, failed } => {
                let tone = if *failed { Tone::Error } else { Tone::Note };
                rows.push(Row::new(
                    tone,
                    clip(
                        &crate::trf!(
                            "· conversation closed: {why}",
                            "· conversa encerrada: {why}"
                        ),
                        width,
                    ),
                ));
            }
            Phase::Idle | Phase::Working => {}
        }
        rows.extend(self.waiting_rows(width));
        rows
    }

    /// Abre ou recolhe as saídas e os diffs das ferramentas. Devolve se há
    /// algum para mostrar.
    pub fn toggle_details(&mut self) -> bool {
        let any = self.entries.iter().any(|entry| match entry {
            Entry::Tool { detail, .. } => !detail.is_empty(),
            Entry::Thought(_) => true,
            Entry::Team { task, .. } => *task,
            _ => false,
        });
        if any {
            self.expanded = !self.expanded;
        }
        any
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
            ScrollTarget::Lines(lines) if lines >= 0 => {
                (self.scroll.min(most) + lines.unsigned_abs() as usize).min(most)
            }
            ScrollTarget::Lines(lines) => self
                .scroll
                .min(most)
                .saturating_sub(lines.unsigned_abs() as usize),
        };
    }
}

/// Linhas de uma saída ou de um diff mostradas quando abertos.
const DETAIL_ROWS: usize = 1000;

/// Quantas linhas um diff acrescentou e tirou.
fn changes(detail: &Detail) -> String {
    let Detail::Diff { lines, .. } = detail else {
        return String::new();
    };
    let count = |sign| lines.iter().filter(|(known, _)| *known == sign).count();
    format!("+{} −{}", count(Sign::Added), count(Sign::Removed))
}

/// Um detalhe aberto: a saída, ou o diff com o arquivo em cima.
fn detail_rows(detail: &Detail, width: usize) -> Vec<Row> {
    let room = width.saturating_sub(4);
    let mut rows = Vec::new();
    let total = match detail {
        Detail::Output(text) => {
            let lines: Vec<&str> = text.lines().collect();
            // Da saída interessa o fim.
            let from = lines.len().saturating_sub(DETAIL_ROWS);
            rows.extend(
                lines[from..]
                    .iter()
                    .map(|line| Row::new(Tone::Output, format!("  │ {}", clip(line, room)))),
            );
            lines.len()
        }
        Detail::Diff { path, lines } => {
            rows.push(Row::new(
                Tone::Path,
                format!("  {}", clip(path, width.saturating_sub(2))),
            ));
            rows.extend(lines.iter().take(DETAIL_ROWS).map(|(sign, line)| {
                let (tone, mark) = match sign {
                    Sign::Added => (Tone::Added, '+'),
                    Sign::Removed => (Tone::Removed, '-'),
                    Sign::Same => (Tone::Same, ' '),
                };
                Row::new(tone, format!("  {mark} {}", clip(line, room)))
            }));
            lines.len()
        }
    };
    if total > DETAIL_ROWS {
        let hidden = total - DETAIL_ROWS;
        rows.push(Row::new(
            Tone::Note,
            crate::trf!("  … {hidden} more lines", "  … mais {hidden} linhas"),
        ));
    }
    rows
}

/// Os destaques de uma linha de markdown: `**negrito**` e `` `código` ``.
/// Um marcador sem par fica como texto.
fn inline(text: &str) -> Vec<(char, Mark)> {
    let chars: Vec<char> = text.chars().filter(|ch| !ch.is_control()).collect();
    let find = |from: usize, pattern: &[char]| {
        (from..chars.len().saturating_sub(pattern.len() - 1))
            .find(|&at| chars[at..at + pattern.len()] == *pattern)
    };
    let mut out = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        if chars[at] == '`'
            && let Some(end) = find(at + 1, &['`'])
            && end > at + 1
        {
            out.extend(chars[at + 1..end].iter().map(|ch| (*ch, Mark::Code)));
            at = end + 1;
        } else if chars[at..].starts_with(&['*', '*'])
            && let Some(end) = find(at + 2, &['*', '*'])
            && end > at + 2
        {
            out.extend(chars[at + 2..end].iter().map(|ch| (*ch, Mark::Bold)));
            at = end + 2;
        } else {
            out.push((chars[at], Mark::Plain));
            at += 1;
        }
    }
    out
}

/// Quebra um texto com destaques em linhas de até `width` colunas, a
/// primeira depois de `first` e as demais depois de `rest`.
fn wrap_marked(
    chars: &[(char, Mark)],
    width: usize,
    first: &str,
    rest: &str,
    tone: Tone,
) -> Vec<Row> {
    let mut lines: Vec<Vec<(char, Mark)>> = vec![Vec::new()];
    let room = |lines: &Vec<Vec<(char, Mark)>>| {
        let prefix = if lines.len() == 1 { first } else { rest };
        width.saturating_sub(prefix.chars().count()).max(4)
    };
    let size = |line: &[(char, Mark)]| line.iter().map(|(ch, _)| cols(*ch)).sum::<usize>();
    for word in chars.split(|(ch, _)| *ch == ' ') {
        let line = lines.last().map_or(0, |line| size(line));
        if line > 0 && line + 1 + size(word) > room(&lines) {
            lines.push(Vec::new());
        } else if line > 0 {
            // O espaço entre duas palavras do mesmo destaque continua nele.
            let mark = match (lines.last().and_then(|line| line.last()), word.first()) {
                (Some((_, before)), Some((_, after))) if before == after => *before,
                _ => Mark::Plain,
            };
            if let Some(line) = lines.last_mut() {
                line.push((' ', mark));
            }
        }
        for (ch, mark) in word {
            if lines.last().map_or(0, |line| size(line)) + cols(*ch) > room(&lines) {
                lines.push(Vec::new());
            }
            if let Some(line) = lines.last_mut() {
                line.push((*ch, *mark));
            }
        }
    }
    lines
        .into_iter()
        .enumerate()
        .map(|(index, line)| {
            let prefix = if index == 0 { first } else { rest };
            let mut row = Row::new(tone, prefix);
            let mut at = prefix.chars().count();
            for run in line.chunk_by(|(_, a), (_, b)| a == b) {
                if run[0].1 != Mark::Plain {
                    row.marks.push((at, run.len(), run[0].1));
                }
                row.text.extend(run.iter().map(|(ch, _)| *ch));
                at += run.len();
            }
            row
        })
        .collect()
}

/// A resposta de um agente, com o markdown mais comum interpretado:
/// títulos, listas, blocos de código, negrito e código na linha. O resto
/// aparece como veio.
fn markdown(text: &str, width: usize) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    let mut in_code = false;
    for line in text.trim_end().split('\n') {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            in_code = !in_code;
            continue;
        }
        if in_code {
            // O código não é reescrito: só cortado em linhas que caibam.
            let plain: Vec<(char, Mark)> = line
                .chars()
                .map(|ch| if ch == '\t' { ' ' } else { ch })
                .filter(|ch| !ch.is_control())
                .map(|ch| (ch, Mark::Plain))
                .collect();
            let mut at = 0;
            loop {
                let mut used = 0;
                let mut end = at;
                while end < plain.len() && used + cols(plain[end].0) <= width.saturating_sub(2) {
                    used += cols(plain[end].0);
                    end += 1;
                }
                let piece: String = plain[at..end].iter().map(|(ch, _)| *ch).collect();
                rows.push(Row::new(Tone::Code, format!("  {piece}")));
                at = end;
                if at >= plain.len() {
                    break;
                }
            }
            continue;
        }
        if trimmed.is_empty() {
            // Uma linha em branco só, por mais que venham.
            if rows.last().is_some_and(|row| row.tone != Tone::Blank) {
                rows.push(Row::new(Tone::Blank, ""));
            }
            continue;
        }
        let indent = &line[..line.len() - trimmed.len()];
        let indent: String = indent.chars().map(|_| ' ').take(8).collect();
        let level = trimmed.chars().take_while(|ch| *ch == '#').count();
        let numbered = trimmed
            .find(['.', ')'])
            .filter(|&at| at > 0 && at <= 3 && trimmed[..at].chars().all(|ch| ch.is_ascii_digit()))
            .filter(|&at| trimmed[at + 1..].starts_with(' '));
        if (1..=6).contains(&level) && trimmed[level..].starts_with(' ') {
            rows.extend(wrap_marked(
                &inline(trimmed[level..].trim()),
                width,
                "",
                "",
                Tone::Heading,
            ));
        } else if let Some(item) = ["- ", "* ", "+ "]
            .iter()
            .find_map(|mark| trimmed.strip_prefix(mark))
        {
            let first = format!("{indent}• ");
            let rest = format!("{indent}  ");
            rows.extend(wrap_marked(
                &inline(item.trim()),
                width,
                &first,
                &rest,
                Tone::Text,
            ));
        } else if let Some(at) = numbered {
            let first = format!("{indent}{} ", &trimmed[..=at]);
            let rest: String = first.chars().map(|_| ' ').collect();
            rows.extend(wrap_marked(
                &inline(trimmed[at + 1..].trim()),
                width,
                &first,
                &rest,
                Tone::Text,
            ));
        } else {
            rows.extend(wrap_marked(
                &inline(trimmed),
                width,
                &indent,
                &indent,
                Tone::Text,
            ));
        }
    }
    while rows.last().is_some_and(|row| row.tone == Tone::Blank) {
        rows.pop();
    }
    rows
}

/// A fala de um agente. O que ele manda a alguém da equipe aparece com o nome
/// de quem recebe, não como o bloco em que veio.
fn said_rows(text: &str, width: usize) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    for piece in flow::pieces(text) {
        if !rows.is_empty() {
            rows.push(Row::new(Tone::Blank, ""));
        }
        match piece {
            Piece::Text(text) => rows.extend(markdown(&text, width)),
            Piece::Block { what, text } => {
                let to = clip(&flow::addressee(&what), width.saturating_sub(2));
                rows.push(Row::new(Tone::Team, format!("→ {to}")));
                let said = markdown(&text, width.saturating_sub(2));
                rows.extend(said.into_iter().map(|row| row.indented("  ")));
            }
        }
    }
    rows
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
        Choice::AllowOnce => crate::tr!("allow", "permitir"),
        Choice::AllowAlways => crate::tr!("always", "sempre"),
        Choice::Deny => crate::tr!("deny", "recusar"),
        Choice::DenyAlways => crate::tr!("never", "nunca"),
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

    /// A aba `id` é uma conversa de chat em andamento?
    pub fn talk_is_live(&self, id: TerminalId) -> bool {
        self.talks.get(&id).is_some_and(Talk::is_live)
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
    /// Abre o processo do agente do perfil `profile` para a aba de chat
    /// `id`, no diretório do chat `index`. Com `resume`, pede a conversa
    /// que o agente guardou com esse identificador. Devolve a conversa,
    /// ainda fora de qualquer aba, e o que foi dito da memória do projeto.
    fn connect_talk(
        &mut self,
        index: usize,
        profile: &Profile,
        resume: Option<String>,
        id: TerminalId,
    ) -> Result<(Talk, crate::agents::profile::MemoryNotice), String> {
        let settings = &profile.settings;
        let mode = if resume.is_some() {
            LaunchMode::Resume
        } else {
            LaunchMode::New
        };
        let cwd = self.chats[index].work_dir().to_path_buf();
        if !cwd.is_dir() {
            return Err(crate::trf!(
                "the chat's working directory no longer exists: {}",
                "o diretório de trabalho do chat não existe mais: {}",
                crate::config::display_path(&cwd)
            ));
        }
        // O aviso da memória do projeto, como no terminal: aqui ele vai
        // junto com o primeiro prompt, com o papel e as instruções.
        let project = self
            .session(self.chats[index].session())
            .map(|session| session.project_dir.clone());
        let (notice, memory) = self.memory_notice(project.as_deref(), &cwd, settings, mode);
        let path = self.agent_search_path();
        // O executável escolhido no perfil é o que roda; sem escolha, o
        // CLI do `PATH`. Nos três agentes o servidor é o próprio CLI.
        let mut found = if settings.executable.trim().is_empty() {
            launch::chat(settings.provider, path.as_deref()).ok_or_else(|| {
                crate::trf!(
                    "{}: unavailable: {} not found — {}",
                    "{}: indisponível: {} não encontrado — {}",
                    settings.name,
                    launch::chat_name(settings.provider),
                    launch::chat_hint(settings.provider)
                )
            })?
        } else {
            let home = std::env::var_os("HOME");
            let chosen = settings
                .resolve_executable(path.as_deref(), home.as_deref())
                .map_err(|reason| {
                    crate::trf!(
                        "{}: unavailable: {reason}",
                        "{}: indisponível: {reason}",
                        settings.name
                    )
                })?;
            launch::chat_at(settings.provider, chosen)
        };
        // As variáveis do perfil vão junto; as de cobrança são recusadas
        // por quem abre o processo.
        found.env.extend(settings.env_vars().unwrap_or_default());
        let options = crate::acp::options::chat_options(
            settings.provider,
            &settings.permissions,
            &settings.extra_args().unwrap_or_default(),
        )
        .map_err(|reason| format!("{}: {reason}", settings.name))?;
        found.args.extend(options.args);
        let events = self.talk_events.clone();
        let resumed = resume.is_some();
        let conversation = Conversation::open(
            settings.provider,
            &found,
            Open { cwd, resume },
            move |event| {
                let _ = events.send(TalkEvent { tab: id, event });
            },
        )
        .map_err(|error| format!("{}: {error}", settings.name))?;
        tracing::info!(
            profile = %settings.name,
            provider = settings.provider.key(),
            resumed,
            "abrindo agente no chat"
        );
        let mut talk = Talk::detached();
        talk.conversation = Some(conversation);
        // Numa conversa retomada, o papel e as instruções já foram ditos.
        talk.told = resumed;
        if !resumed {
            // A role fica à parte: `/role` a troca antes do primeiro prompt.
            let name = settings.role.trim();
            let project = self.chats[index].session();
            talk.role_text = (!name.is_empty()).then(|| self.role_message(project, name));
            let own = Some(settings.instructions.trim().to_string());
            let parts: Vec<String> = [own, notice]
                .into_iter()
                .flatten()
                .filter(|part| !part.is_empty())
                .collect();
            talk.preface = (!parts.is_empty()).then(|| parts.join("\n\n"));
        }
        talk.wanted = [
            (SettingKind::Model, settings.model.trim()),
            (SettingKind::Effort, settings.effort.trim()),
        ]
        .into_iter()
        .filter(|(_, value)| !value.is_empty() && !resumed)
        .map(|(kind, value)| (kind, value.to_string()))
        .collect();
        if let Some(mode) = options.mode.filter(|_| !resumed) {
            talk.wanted.push((SettingKind::Mode, mode));
        }
        Ok((talk, memory))
    }

    pub(super) fn open_talk(
        &mut self,
        index: usize,
        profile: &Profile,
        mode: LaunchMode,
        focus: bool,
        label: &str,
    ) -> Result<TerminalId, String> {
        let project = self.chats[index].session();
        let settings = &profile.settings;
        if mode != LaunchMode::New {
            return Err(crate::trf!(
                "{}: in the chat, a conversation is resumed in its tab (Enter on the saved tab)",
                "{}: no chat, uma conversa é retomada na aba dela (Enter na aba guardada)",
                settings.name
            ));
        }
        let id = self.manager.reserve();
        let (talk, memory) = self.connect_talk(index, profile, None, id)?;
        self.talks.insert(id, talk);

        let tracking = Tracking::none(crate::tr!(
            "conversation through CLT's chat",
            "conversa pelo chat do CLT"
        ));
        let mut instance = AgentInstance::new(
            &self.staffed(project, profile),
            mode,
            Timestamp::now(),
            tracking,
        );
        instance.memory = memory;
        let label = self.unique_label(index, label);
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
        // A aba fica guardada para a próxima vez, com a conversa dela.
        self.record_opened(id, None);
        self.save_talk(id, None);
        self.save_arrangement(index);
        Ok(id)
    }

    /// Retoma, na aba `position` do chat `index`, a conversa de chat que
    /// ela teve: abre o agente de novo e pede a ele a conversa pelo
    /// identificador. O que o CLT guardou da conversa continua na tela.
    /// Sem o identificador (o agente não chegou a informá-lo), abre uma
    /// conversa nova, e diz isso. Com `focus`, é a aba em que o usuário passa
    /// a escrever.
    pub(super) fn resume_talk(
        &mut self,
        index: usize,
        position: usize,
        profile: &Profile,
        past: &Past,
        focus: bool,
    ) -> Result<(), String> {
        let Some(id) = self.chats[index].tabs.get(position).map(|tab| tab.terminal) else {
            return Ok(());
        };
        let project = self.chats[index].session();
        let profile = &self.seated(id, profile);
        let session = past.session.clone().filter(|_| past.session_whole);
        let (mut talk, memory) = self.connect_talk(index, profile, session.clone(), id)?;
        // O que estava na tela continua nela.
        if let Some(old) = self.talks.remove(&id) {
            talk.entries = old.entries;
            talk.expanded = old.expanded;
            // O que o usuário escreveu e ainda não seguiu vai para a nova.
            talk.queued = old.queued.filter(|entry| matches!(entry, Entry::User(_)));
            talk.waiting = old.waiting;
            // E ela segue no modo em que o usuário a deixou, não no do perfil.
            if let Some(mode) = old.mode {
                talk.wanted.retain(|(kind, _)| *kind != SettingKind::Mode);
                talk.wanted.push((SettingKind::Mode, mode.clone()));
                talk.mode = Some(mode);
            }
        }
        let known = !talk.entries.is_empty();
        match &session {
            Some(_) => {
                talk.skip_replay = known;
                talk.resumed = true;
            }
            None if known => talk.note(
                crate::tr!("the agent does not have this conversation saved: a new one was opened (what is above is not in its context)", "o agente não tem esta conversa guardada: aberta uma nova (o que está acima \
                 não está no contexto dele)"),
                false,
            ),
            None => {}
        }
        self.talks.insert(id, talk);
        if session.is_none() {
            self.flow_forgot(id);
        }

        let mut tracking = Tracking::none(crate::tr!(
            "conversation through CLT's chat",
            "conversa pelo chat do CLT"
        ));
        tracking.session = session.clone();
        tracking.session_whole = session.is_some();
        let mode = if session.is_some() {
            LaunchMode::Resume
        } else {
            LaunchMode::New
        };
        let mut instance = AgentInstance::new(
            &self.staffed(project, profile),
            mode,
            Timestamp::now(),
            tracking,
        );
        instance.memory = memory;
        let settings = &profile.settings;
        if let Some(tab) = self.chats[index].tabs.get_mut(position) {
            tab.kind = TabKind::Agent(settings.provider);
            tab.agent = Some(instance);
            tab.saved = None;
            tab.stopped = false;
            tab.unseen = false;
            tab.meter = Meter::default();
            tab.state = AgentState::Starting;
        }
        if focus {
            self.mode = Mode::Input;
            self.overlay = Overlay::None;
            self.touch_selected_chat();
        }
        self.sync_focus();
        // A execução anterior fica na história e a nova toma o lugar dela;
        // a conversa guardada passa para a nova.
        self.record_opened(id, past.record);
        self.save_talk(id, past.record);
        self.save_arrangement(index);
        self.save_flow(self.chats[index].id());
        Ok(())
    }

    /// Abre uma conversa nova na aba `id`, cuja conversa o agente não
    /// conseguiu retomar. Devolve se abriu.
    fn reopen_fresh(&mut self, id: TerminalId) -> bool {
        let Some((index, position)) = self.chats.iter().enumerate().find_map(|(at, chat)| {
            let position = chat.tabs.iter().position(|tab| tab.terminal == id)?;
            Some((at, position))
        }) else {
            return false;
        };
        let Some(mut past) = Past::of(&self.chats[index].tabs[position]) else {
            return false;
        };
        let Some(profile) = self.profile(past.profile).cloned() else {
            return false;
        };
        // Sem identificador: a próxima abertura é de uma conversa nova.
        past.session = None;
        // O que o usuário faz continua como está.
        match self.resume_talk(index, position, &profile, &past, false) {
            Ok(()) => true,
            Err(error) => {
                tracing::warn!(%error, "conversa nova não aberta no lugar da que se perdeu");
                false
            }
        }
    }

    fn run_after_ready(&mut self, line: &str) {
        if let Err(message) = self.run_command_line(line) {
            self.notify(message, NoticeLevel::Error);
            return;
        }
        // O comando pediu para o argumento ser escolhido na lista.
        if let Some(next) = self.palette_reopen.take() {
            let origin = self.selected_chat().map(super::Chat::id);
            self.open_palette_with(origin, &next);
        }
    }

    /// Anota o modelo e o esforço que o agente diz usar, para a tela inicial.
    fn note_seen_settings(&mut self, id: TerminalId) {
        let Some(profile) = self
            .chats
            .iter()
            .flat_map(|chat| chat.tabs.iter())
            .find(|tab| tab.terminal == id)
            .and_then(|tab| tab.agent.as_ref())
            .map(|agent| agent.profile)
        else {
            return;
        };
        let Some(talk) = self.talks.get(&id) else {
            return;
        };
        let told: Vec<(String, String)> = [
            (SettingKind::Model, "model"),
            (SettingKind::Effort, "effort"),
        ]
        .into_iter()
        .filter_map(|(kind, what)| {
            let value = talk.current(kind)?;
            Some((super::home::seen_key(profile, what), value.to_string()))
        })
        .collect();
        for (key, value) in told {
            if self.seen_settings.get(&key) != Some(&value) {
                if let Err(error) = self.store.set_setting(&key, &value, Timestamp::now()) {
                    tracing::warn!(%error, "o modelo do agente não foi anotado");
                }
                self.seen_settings.insert(key, value);
            }
        }
    }

    /// Guarda a conversa da aba de chat `id`, como está na tela. `from`: a
    /// execução de que ela veio, quando acaba de ser retomada. Uma falha
    /// do banco não atrapalha a conversa: fica no log.
    pub(super) fn save_talk(&mut self, id: TerminalId, from: Option<crate::agents::InstanceId>) {
        let Some(record) = self.find_tab(id).and_then(|(_, tab)| tab.record()) else {
            return;
        };
        let Some(talk) = self.talks.get(&id) else {
            return;
        };
        let text = encode(&talk.entries);
        match self
            .store
            .save_talk(record, &text, talk.mode.as_deref(), from, Timestamp::now())
        {
            Ok(()) => {
                if let Some(talk) = self.talks.get_mut(&id) {
                    talk.stored = Some(talk.entries.len());
                }
            }
            Err(error) => tracing::warn!(%error, "conversa não guardada"),
        }
    }

    /// Guarda as conversas de chat abertas (na saída do CLT).
    pub(super) fn save_talks(&mut self) {
        let live: Vec<TerminalId> = self.talks.keys().copied().collect();
        for id in live {
            // Uma aba guardada que não foi retomada já está no banco.
            if self
                .find_tab(id)
                .is_some_and(|(_, tab)| tab.saved.is_none())
            {
                self.save_talk(id, None);
            }
        }
    }

    /// Um acontecimento de uma conversa chegou. Devolve se a tela mudou.
    pub fn on_talk_event(&mut self, incoming: TalkEvent) -> bool {
        let id = incoming.tab;
        let shown = self.active_tab().is_some_and(|tab| tab.terminal == id)
            && self.overlay == Overlay::None;
        let Some(talk) = self.talks.get_mut(&id) else {
            return false;
        };
        let was_working = talk.phase == Phase::Working;
        let was_opening = talk.phase == Phase::Opening;
        let was_live = talk.is_live();
        let end = turn_end(&incoming.event);
        let mode = talk.mode.clone();
        talk.apply(incoming.event, shown, Instant::now());
        let new_mode = talk.mode != mode;
        let rested = was_working && talk.phase != Phase::Working;
        let opened = was_opening && talk.phase == Phase::Idle;
        let over = rested || (was_live && !talk.is_live());
        // O agente não tem mais a conversa pedida (sem nenhuma mensagem, o
        // Codex e o Claude Code não a gravam): abre-se uma nova no lugar,
        // uma vez só.
        let lost =
            was_opening && talk.resumed && matches!(talk.phase, Phase::Closed { failed: true, .. });
        let session = talk.session.clone();
        if lost && self.reopen_fresh(id) {
            return true;
        }
        // O identificador que o agente deu à conversa é o que permite
        // retomá-la: fica na aba e vai para o banco assim que aparece.
        let new_session = self.mark_tab(id, |tab| {
            let Some(agent) = tab.agent.as_mut() else {
                return false;
            };
            if session.is_none() || agent.tracking.session == session {
                return false;
            }
            agent.tracking.session = session.clone();
            agent.tracking.session_whole = true;
            true
        });
        if new_session {
            self.save_seen(id, true);
        }
        // A conversa é guardada quando um turno termina, não a cada pedaço; o
        // modo, assim que muda.
        if rested || new_mode {
            self.save_talk(id, None);
        }
        // Os limites da assinatura, para a barra de contexto: lidos quando
        // a conversa abre e ao fim de um turno, se a leitura já é velha.
        if opened || rested {
            self.want_plan_limits();
        }
        self.note_seen_settings(id);
        // O chat ainda sem nome passa a se chamar como a conversa dele.
        self.follow_title(id);
        if opened
            && let Some((_, line)) = self.after_ready.take_if(|(waiting, _)| *waiting == id)
            && self.active_tab().is_some_and(|tab| tab.terminal == id)
        {
            self.run_after_ready(&line);
        }
        let end = end.filter(|_| over);
        // Depois de uma falha, a fila não insiste: volta para o usuário.
        if matches!(end, Some(TurnEnd::Failed(_))) {
            self.take_back_waiting(id);
        }
        let quiet = end.is_some_and(|end| self.flow_ended(id, &end, shown));
        if quiet && let Some(talk) = self.talks.get_mut(&id) {
            talk.seen();
        }
        if opened {
            self.flow_moved(id);
        }
        if opened || rested {
            self.send_waiting(id);
        }
        self.talk_changed(id, quiet);
        true
    }

    /// Confere o estado da aba de chat `id` e avisa o que mudou —
    /// a menos que `quiet`: o fim de uma tarefa da equipe interessa a quem
    /// lidera, não ao usuário.
    pub(super) fn talk_changed(&mut self, id: TerminalId, quiet: bool) {
        // Numa conversa que acabou, nada mais segue.
        if self.talks.get(&id).is_some_and(|talk| !talk.is_live()) {
            self.take_back_waiting(id);
        }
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
        if quiet {
            return;
        }
        let shown = self.active_tab().is_some_and(|tab| tab.terminal == id);
        if state.needs_user() || before == AgentState::Working {
            self.call_user(shown);
        }
        let Some(label) = self.qualified_label(id) else {
            return;
        };
        match state {
            AgentState::AwaitingApproval if !shown => {
                self.notify_state(
                    id,
                    crate::trf!(
                        "{label}: asks for approval · a takes you there",
                        "{label}: pede aprovação · a leva até lá"
                    ),
                    NoticeLevel::Attention,
                );
            }
            AgentState::Completed => {
                self.notify_state(
                    id,
                    crate::trf!("{label}: finished", "{label}: concluiu"),
                    NoticeLevel::Info,
                );
            }
            AgentState::Error if !shown || closed.is_some() => {
                let why = closed
                    .unwrap_or_else(|| crate::tr!("the turn failed", "o turno falhou").to_string());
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
        if let Some(id) = self.active_tab().map(|tab| tab.terminal) {
            self.flow_brief_front(id);
        }
        let Some((id, talk)) = self.active_talk_mut() else {
            return false;
        };
        if talk.pending_approval().is_some() {
            self.notify(
                crate::tr!(
                    "the agent is waiting for your approval — answer before writing",
                    "o agente espera a sua aprovação — responda antes de escrever"
                ),
                NoticeLevel::Attention,
            );
            return true;
        }
        // Com o agente ocupado, a mensagem espera na fila. As imagens são
        // conferidas já: o erro interessa a quem acabou de escrever.
        let queued = talk.will_take_prompt();
        let sent = if queued {
            attach::load(text).map(|_| {
                talk.waiting.push(Waiting {
                    text: text.to_string(),
                    typed: typed.to_string(),
                });
                talk.scroll = 0;
            })
        } else {
            talk.prompt(text)
        };
        match sent {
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
                if queued {
                    return true;
                }
                self.flow_user_said(id, text);
                self.talk_changed(id, false);
            }
            Err(why) => {
                let label = self
                    .tab_label(id)
                    .unwrap_or(crate::tr!("agent", "agente"))
                    .to_string();
                self.notify(
                    crate::trf!(
                        "{label}: {why} — the prompt was not sent",
                        "{label}: {why} — o prompt não foi enviado"
                    ),
                    NoticeLevel::Error,
                );
            }
        }
        true
    }

    /// Envia o que está na fila da aba `id`, se o agente já pode receber.
    fn send_waiting(&mut self, id: TerminalId) {
        let Some(next) = self.talks.get_mut(&id).and_then(Talk::next_waiting) else {
            return;
        };
        self.flow_brief_front(id);
        let Some(talk) = self.talks.get_mut(&id) else {
            return;
        };
        // Quem rolou a conversa para ler continua onde estava.
        let scroll = talk.scroll;
        match talk.prompt(&next.text) {
            Ok(()) => {
                talk.scroll = scroll;
                self.flow_user_said(id, &next.text);
            }
            Err(why) => {
                talk.note(
                    crate::trf!(
                        "{why} — the prompt was not sent",
                        "{why} — o prompt não foi enviado"
                    ),
                    true,
                );
                talk.waiting.insert(0, next);
                self.take_back_waiting(id);
            }
        }
    }

    /// Devolve à área de entrada do chat o que está na fila da aba `id`,
    /// antes do que já estiver escrito nela. Devolve se havia algo.
    pub(super) fn take_back_waiting(&mut self, id: TerminalId) -> bool {
        let Some(talk) = self.talks.get_mut(&id) else {
            return false;
        };
        let mut parts: Vec<String> = std::mem::take(&mut talk.waiting)
            .into_iter()
            .map(|waiting| waiting.typed)
            .collect();
        if parts.is_empty() {
            return false;
        }
        let Some(chat) = self
            .chats
            .iter_mut()
            .find(|chat| chat.tabs.iter().any(|tab| tab.terminal == id))
        else {
            return false;
        };
        if !chat.draft.is_blank() {
            parts.push(chat.draft.text().to_string());
        }
        chat.draft.set_text(&parts.join("\n\n"));
        chat.history.reset();
        true
    }

    /// `/image`: confere o arquivo e põe a marca dele na área de entrada.
    pub(super) fn attach_image(&mut self, written: &str) -> Result<(), String> {
        let dir = match self.work_dir() {
            Some(dir) => dir.to_path_buf(),
            None => std::env::current_dir().map_err(|error| {
                crate::trf!(
                    "no current directory: {error}",
                    "sem diretório atual: {error}"
                )
            })?,
        };
        let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
        let path = attach::resolve(written, &dir, home.as_deref())?;
        self.offer_in_prompt(&format!("{} ", attach::marker(&path)))
    }

    /// Guarda `text` para seguir quando a conversa da aba `id` abrir.
    pub(super) fn queue_talk(&mut self, id: TerminalId, text: &str) -> bool {
        self.flow_brief_front(id);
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
        self.talk_changed(id, false);
        true
    }

    /// Interrompe o turno da aba ativa. O que estava na fila volta para a
    /// área de entrada; sem fila e com ela vazia, volta o último prompt, para
    /// ser corrigido e reenviado.
    pub(super) fn cancel_turn(&mut self) -> bool {
        let Some((id, talk)) = self.active_talk_mut() else {
            return false;
        };
        if !talk.cancel() {
            return false;
        }
        if talk.has_waiting() {
            return self.take_back_waiting(id);
        }
        // Um turno que a equipe pediu não tem um prompt do usuário a devolver.
        let last = match talk.entries.get(talk.turn_from) {
            Some(Entry::User(text)) => Some(text.clone()),
            _ => None,
        };
        if let Some(text) = last
            && self.draft().is_some_and(|draft| draft.is_blank())
            && let Err(message) = self.offer_in_prompt(&text)
        {
            self.notify(message, NoticeLevel::Info);
        }
        true
    }

    /// Troca um ajuste da conversa da aba ativa. Devolve o valor escolhido.
    pub(super) fn choose_setting(
        &mut self,
        kind: SettingKind,
        wanted: &str,
    ) -> Result<String, String> {
        match self.active_talk_mut() {
            Some((_, talk)) => talk.choose(kind, wanted),
            None => Err(crate::tr!(
                "this tab is not a CLT chat",
                "esta aba não é um chat do CLT"
            )
            .to_string()),
        }
    }

    /// Abre ou recolhe as saídas e os diffs da aba de chat ativa.
    pub(super) fn toggle_details(&mut self) -> bool {
        let Some((_, talk)) = self.active_talk_mut() else {
            return false;
        };
        if !talk.toggle_details() {
            self.notify(
                crate::tr!(
                    "no tool with output or diff in this conversation",
                    "nenhuma ferramenta com saída ou diff nesta conversa"
                ),
                NoticeLevel::Info,
            );
        }
        true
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
        self.take_back_waiting(id);
        let Some(talk) = self.talks.get_mut(&id) else {
            return false;
        };
        talk.stop();
        self.mark_tab(id, |tab| {
            tab.stopped = true;
            tab.state = AgentState::Stopped;
            true
        });
        self.flow_ended(id, &TurnEnd::Stopped, false);
        true
    }
}

/// Como um acontecimento encerra um turno, se encerra.
fn turn_end(event: &Event) -> Option<TurnEnd> {
    Some(match event {
        Event::TurnEnded(Stop::Completed) => TurnEnd::Completed,
        Event::TurnEnded(Stop::Cancelled) => TurnEnd::Stopped,
        Event::TurnEnded(Stop::Refused) => TurnEnd::Failed(
            crate::tr!(
                "the agent refused to continue",
                "o agente se recusou a continuar"
            )
            .to_string(),
        ),
        Event::TurnEnded(Stop::Limit) => TurnEnd::Failed(
            crate::tr!(
                "the turn limit was reached",
                "o limite do turno foi atingido"
            )
            .to_string(),
        ),
        Event::TurnEnded(Stop::Failed(why)) | Event::Closed(why) => TurnEnd::Failed(why.clone()),
        _ => return None,
    })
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
                " Crie o endpoint",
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
                detail: Vec::new(),
            },
            true,
            now(),
        );
        assert_eq!(texts(&talk, 40)[4], "▸ cargo test | em execução");
        assert!(!talk.toggle_details(), "nada a abrir ainda");
        // Uma atualização traz só o que mudou: aqui, o título.
        let update = |status, title: Option<&str>, detail| Event::ToolUpdate {
            id: "t1".into(),
            status,
            title: title.map(str::to_string),
            detail,
        };
        talk.apply(update(None, Some("cargo test --lib"), None), true, now());
        assert_eq!(texts(&talk, 40)[4], "▸ cargo test --lib | em execução");
        let output = Detail::Output("running 2 tests\ntest result: ok".into());
        talk.apply(
            update(Some(ToolStatus::Done), None, Some(vec![output])),
            true,
            now(),
        );
        // Recolhida, é uma linha; aberta, mostra o que tem.
        assert_eq!(texts(&talk, 60)[4..], ["▸ cargo test --lib | concluído"]);
        assert!(talk.toggle_details());
        assert_eq!(
            texts(&talk, 60)[4..],
            [
                "▾ cargo test --lib | concluído",
                "  │ running 2 tests",
                "  │ test result: ok"
            ]
        );
        assert!(talk.toggle_details());
        assert!(!talk.expanded);
    }

    fn offering() -> Talk {
        let mut talk = talking();
        let choices = |all: &[(&str, &str)]| -> Vec<(String, String)> {
            all.iter()
                .map(|(value, name)| ((*value).to_string(), (*name).to_string()))
                .collect()
        };
        talk.apply(
            Event::Settings(vec![
                Setting {
                    id: "model".into(),
                    name: "Model".into(),
                    kind: SettingKind::Model,
                    current: "a".into(),
                    choices: choices(&[("a", "Modelo A"), ("b", "Modelo B")]),
                },
                Setting {
                    id: "mode".into(),
                    name: "Mode".into(),
                    kind: SettingKind::Mode,
                    current: "outro".into(),
                    choices: choices(&[("default", "Manual")]),
                },
            ]),
            true,
            now(),
        );
        talk
    }

    #[test]
    fn a_setting_is_chosen_by_value_or_name_only_between_turns() {
        let mut talk = offering();
        // Vale o nome que o agente mostra; fora das escolhas, o valor cru.
        assert_eq!(talk.current(SettingKind::Model), Some("Modelo A"));
        assert_eq!(talk.current(SettingKind::Mode), Some("outro"));
        assert_eq!(talk.current(SettingKind::Effort), None);

        assert_eq!(talk.choose(SettingKind::Model, " B "), Ok("b".into()));
        assert_eq!(talk.choose(SettingKind::Model, "modelo b"), Ok("b".into()));
        assert_eq!(
            talk.choose(SettingKind::Model, "c"),
            Err("c não está entre as escolhas (a, b)".into())
        );
        assert_eq!(
            talk.choose(SettingKind::Effort, "high"),
            Err("este agente não oferece essa escolha no chat".into())
        );
        talk.prompt("oi").expect("enviar");
        assert_eq!(
            talk.choose(SettingKind::Model, "b"),
            Err("espere o agente terminar de responder".into())
        );
    }

    #[test]
    fn what_the_profile_asks_and_the_agent_lacks_is_said_once() {
        let mut talk = Talk::detached();
        talk.wanted = vec![
            (SettingKind::Model, "Modelo B".into()),
            (SettingKind::Effort, "high".into()),
        ];
        let settings = offering().settings;
        talk.apply(Event::Settings(settings.clone()), true, now());
        let note = Entry::Note {
            text: "o perfil pede o esforço high, que este agente não oferece aqui".into(),
            error: false,
        };
        assert_eq!(talk.entries, std::slice::from_ref(&note));
        // Os ajustes voltam a cada troca: o aviso não se repete.
        talk.apply(Event::Settings(settings), true, now());
        assert_eq!(talk.entries, [note]);
    }

    fn edit(lines: usize) -> Event {
        let mut changed = vec![
            (Sign::Same, "um".to_string()),
            (Sign::Removed, "dois".to_string()),
        ];
        changed.extend((0..lines).map(|n| (Sign::Added, format!("linha {n}"))));
        Event::Tool {
            id: "e1".into(),
            title: "alterar nota.txt".into(),
            kind: "edit".into(),
            status: ToolStatus::Running,
            detail: vec![Detail::Diff {
                path: "nota.txt".into(),
                lines: changed,
            }],
        }
    }

    #[test]
    fn a_diff_is_summed_up_when_closed_and_shown_line_by_line_when_open() {
        let mut talk = talking();
        talk.prompt("edite").expect("enviar");
        talk.apply(edit(1), true, now());
        assert_eq!(
            texts(&talk, 60)[4..],
            ["▸ alterar nota.txt | +1 −1 · em execução"]
        );
        talk.toggle_details();
        let rows = talk.rows(60, "Tech Lead", false);
        let shown: Vec<(Tone, &str)> = rows[5..]
            .iter()
            .map(|row| (row.tone, row.text.as_str()))
            .collect();
        assert_eq!(
            shown,
            [
                (Tone::Path, "  nota.txt"),
                (Tone::Same, "    um"),
                (Tone::Removed, "  - dois"),
                (Tone::Added, "  + linha 0"),
            ]
        );

        // Um diff longo mostra o começo e diz quanto ficou de fora.
        let mut long = talking();
        long.prompt("edite").expect("enviar");
        long.apply(edit(DETAIL_ROWS + 10), true, now());
        long.toggle_details();
        let shown = texts(&long, 60);
        assert_eq!(shown.len(), 5 + 1 + DETAIL_ROWS + 1);
        assert_eq!(shown.last().map(String::as_str), Some("  … mais 12 linhas"));
    }

    #[test]
    fn the_users_lines_stand_apart_and_work_is_spaced_from_speech() {
        let mut talk = talking();
        talk.prompt("edite").expect("enviar");
        talk.apply(Event::Message("vou editar".into()), true, now());
        talk.apply(edit(1), true, now());
        talk.apply(Event::Message("pronto".into()), true, now());
        let rows = talk.rows(60, "Dev", false);
        let tones: Vec<Tone> = rows.iter().map(|row| row.tone).collect();
        // O que o usuário escreveu tem o seu tom (o fundo mais claro).
        assert_eq!(tones[1], Tone::Mine);
        assert_eq!(rows[1].text, " edite");
        // Entre a fala e a ferramenta, e entre a ferramenta e a fala, um
        // respiro.
        let texts: Vec<&str> = rows.iter().map(|row| row.text.as_str()).collect();
        let said = texts.iter().position(|text| *text == "vou editar").unwrap();
        let done = texts.iter().position(|text| *text == "pronto").unwrap();
        assert_eq!(tones[said + 1], Tone::Blank);
        assert!(matches!(tones[said + 2], Tone::Tool(_)), "{texts:?}");
        assert_eq!(tones[done - 1], Tone::Blank);
    }

    #[test]
    fn a_conversation_is_saved_as_text_and_comes_back_closed() {
        let entries = vec![
            Entry::User("edite".into()),
            Entry::Thought("pensando".into()),
            Entry::Tool {
                id: "t1".into(),
                title: "Editar a.rs".into(),
                status: ToolStatus::Done,
                detail: vec![
                    Detail::Output("ok\nfeito".into()),
                    Detail::Diff {
                        path: "a.rs".into(),
                        lines: vec![
                            (Sign::Same, "fn a() {".into()),
                            (Sign::Removed, "    1".into()),
                            (Sign::Added, "    2".into()),
                        ],
                    },
                ],
            },
            Entry::Approval {
                id: 7,
                title: "rm x".into(),
                choices: vec![Choice::AllowOnce, Choice::Deny],
                outcome: Some(Outcome::Chose(Choice::Deny)),
            },
            Entry::Agent("pronto — \"aspas\" e ✓".into()),
            Entry::Note {
                text: "interrompido".into(),
                error: true,
            },
        ];
        assert_eq!(decode(&encode(&entries)), Some(entries.clone()));

        // O que ficou pela metade volta fechado.
        let open = vec![
            Entry::Tool {
                id: "t2".into(),
                title: "cargo test".into(),
                status: ToolStatus::Running,
                detail: Vec::new(),
            },
            Entry::Approval {
                id: 8,
                title: "rm y".into(),
                choices: vec![Choice::AllowOnce],
                outcome: None,
            },
        ];
        let back = decode(&encode(&open)).expect("conversa");
        assert!(matches!(
            back[0],
            Entry::Tool {
                status: ToolStatus::Failed,
                ..
            }
        ));
        assert!(matches!(
            back[1],
            Entry::Approval {
                outcome: Some(Outcome::Withdrawn),
                ..
            }
        ));

        // Só as últimas partes são guardadas; o que não é uma conversa não
        // vira uma, e uma parte desconhecida fica de fora.
        let long: Vec<Entry> = (0..SAVED_ENTRIES + 5)
            .map(|n| Entry::User(n.to_string()))
            .collect();
        let kept = decode(&encode(&long)).expect("conversa");
        assert_eq!(kept.len(), SAVED_ENTRIES);
        assert_eq!(kept[0], Entry::User("5".into()));
        assert_eq!(decode("não é json"), None);
        assert_eq!(decode("{}"), None);
        assert_eq!(
            decode(r#"[{"t":"novidade"},{"t":"user","x":"oi"}]"#),
            Some(vec![Entry::User("oi".into())])
        );
    }

    #[test]
    fn a_resumed_conversation_does_not_show_its_history_twice() {
        let mut talk = Talk::saved(
            vec![Entry::User("oi".into()), Entry::Agent("olá".into())],
            None,
        );
        assert!(!talk.is_live());
        assert_eq!(talk.state(), AgentState::Stopped);
        // Retomada: o agente repete o histórico antes de abrir.
        talk.phase = Phase::Opening;
        talk.skip_replay = true;
        talk.apply(Event::User("oi".into()), true, now());
        talk.apply(Event::Message("olá".into()), true, now());
        assert_eq!(talk.entries.len(), 2);
        talk.apply(
            Event::Ready {
                session: "s1".into(),
                restored: true,
            },
            true,
            now(),
        );
        // Aberta: o que vem agora é conversa nova.
        talk.apply(Event::User("e agora?".into()), true, now());
        talk.apply(Event::Message("continuando".into()), true, now());
        assert_eq!(talk.entries.len(), 4);
        assert_eq!(talk.session.as_deref(), Some("s1"));
    }

    #[test]
    fn a_long_thought_is_one_line_until_it_is_opened_and_the_wheel_scrolls() {
        let mut talk = talking();
        talk.prompt("oi").expect("enviar");
        let thought = "uma frase comprida do raciocínio ".repeat(8);
        talk.apply(Event::Thought(thought), true, now());
        let thoughts = |talk: &Talk| {
            talk.rows(40, "Dev", false)
                .into_iter()
                .filter(|row| row.tone == Tone::Thought)
                .map(|row| row.text)
                .collect::<Vec<_>>()
        };
        let closed = thoughts(&talk);
        assert_eq!(closed.len(), 1);
        assert!(closed[0].starts_with("▸ uma frase"), "{closed:?}");
        assert!(talk.toggle_details());
        let open = thoughts(&talk);
        assert!(open.len() > 3 && open[0].starts_with("▾ "), "{open:?}");

        let total = talk.rows(40, "Dev", false).len();
        talk.scroll_to(ScrollTarget::Lines(3), total, 4);
        assert_eq!(talk.scroll, 3);
        talk.scroll_to(ScrollTarget::Lines(-2), total, 4);
        assert_eq!(talk.scroll, 1);
        talk.scroll_to(ScrollTarget::Lines(1000), total, 4);
        assert_eq!(talk.scroll, total - 4);
    }

    #[test]
    fn the_mode_is_kept_only_after_the_user_picks_one_and_then_follows_the_agent() {
        let modes = |current: &str| {
            let named = |value: &str| (value.to_string(), value.to_string());
            Event::Settings(vec![Setting {
                id: "mode".into(),
                name: "Modo".into(),
                kind: SettingKind::Mode,
                current: current.into(),
                choices: vec![named("default"), named("plan"), named("auto")],
            }])
        };
        let mut talk = talking();
        talk.apply(modes("plan"), true, now());
        assert_eq!(talk.mode, None, "o usuário não escolheu");
        assert_eq!(talk.choose(SettingKind::Mode, "auto"), Ok("auto".into()));
        assert_eq!(talk.mode, None, "o agente ainda não respondeu");
        talk.apply(modes("plan"), true, now());
        assert_eq!(talk.mode, None, "ainda é o modo antigo");
        talk.apply(modes("auto"), true, now());
        assert_eq!(talk.mode.as_deref(), Some("auto"));
        // Uma recusa não muda o que vale.
        assert!(talk.choose(SettingKind::Mode, "plan").is_ok());
        talk.apply(Event::Rejected("não".into()), true, now());
        assert_eq!(talk.mode.as_deref(), Some("auto"));
        // O agente trocou sozinho.
        talk.apply(modes("default"), true, now());
        assert_eq!(talk.mode.as_deref(), Some("default"));

        // Ao voltar, um modo que o agente não oferece mais é dito.
        talk.mode = Some("antigo".into());
        talk.wanted = vec![(SettingKind::Mode, "antigo".into())];
        talk.apply(modes("default"), true, now());
        assert_eq!(talk.mode, None);
        assert!(matches!(
            talk.entries.last(),
            Some(Entry::Note { text, .. }) if text.contains("modo antigo")
        ));
    }

    #[test]
    fn while_the_agent_works_the_conversation_says_what_it_is_doing() {
        let mut talk = talking();
        assert_eq!(talk.activity(), None, "parada, nada a dizer");
        talk.prompt("edite").expect("enviar");
        let what = |talk: &Talk| talk.activity().map(|activity| activity.what);
        assert_eq!(what(&talk), Some("Pensando"));
        assert!(
            talk.activity()
                .is_some_and(|activity| activity.since.is_some())
        );
        talk.apply(
            Event::Thought("primeiro\nvou ler o arquivo\n".into()),
            true,
            now(),
        );
        assert_eq!(what(&talk), Some("Pensando"));
        talk.apply(Event::Message("vou editar".into()), true, now());
        assert_eq!(what(&talk), Some("Respondendo"));
        talk.apply(
            Event::Usage {
                used: Some(1200),
                window: None,
            },
            true,
            now(),
        );
        assert_eq!(
            talk.activity().and_then(|activity| activity.tokens),
            Some(1200)
        );
        talk.apply(edit(1), true, now());
        // O comando ou o arquivo está na conversa, não aqui.
        assert_eq!(what(&talk), Some("Trabalhando"));
        // À espera de uma aprovação, quem age é o usuário.
        talk.apply(
            Event::Approval {
                id: 1,
                title: "alterar nota.txt".into(),
                choices: vec![Choice::AllowOnce, Choice::Deny],
            },
            true,
            now(),
        );
        assert_eq!(talk.activity(), None);
        talk.apply(Event::TurnEnded(Stop::Completed), true, now());
        assert_eq!(talk.activity(), None);
    }

    #[test]
    fn what_is_about_to_be_approved_is_shown_without_asking() {
        let mut talk = talking();
        talk.prompt("edite").expect("enviar");
        talk.apply(edit(1), true, now());
        talk.apply(
            Event::Approval {
                id: 1,
                title: "alterar nota.txt".into(),
                choices: vec![Choice::AllowOnce, Choice::Deny],
            },
            true,
            now(),
        );
        // Recolhido como está, o diff do que se vai aprovar aparece.
        assert!(!talk.expanded);
        let shown = texts(&talk, 60);
        assert!(shown.contains(&"  - dois".to_string()), "{shown:#?}");
        assert!(shown.contains(&"  + linha 0".to_string()), "{shown:#?}");
        // Respondido, volta a ficar recolhido.
        assert!(talk.answer(Choice::Deny));
        let shown = texts(&talk, 60);
        assert!(!shown.contains(&"  - dois".to_string()), "{shown:#?}");
        assert!(shown.iter().any(|row| row.contains("+1 −1")), "{shown:#?}");
    }

    fn said(text: &str, width: usize) -> Vec<Row> {
        let mut talk = talking();
        talk.apply(Event::Message(text.into()), true, now());
        // Sem a linha de quem fala.
        talk.rows(width, "Tech Lead", false).split_off(1)
    }

    #[test]
    fn the_common_markdown_of_an_answer_is_drawn_and_the_rest_stays_as_it_came() {
        let rows = said(
            "## Plano\n\nUse **dois passos** e rode `cargo test`.\n\n\n- primeiro item\n- segundo\n1. um\n\n```rust\nfn main() {}\n```\nfim * solto ` e **",
            40,
        );
        let shown: Vec<(Tone, &str)> = rows
            .iter()
            .map(|row| (row.tone, row.text.as_str()))
            .collect();
        assert_eq!(
            shown,
            [
                (Tone::Heading, "Plano"),
                (Tone::Blank, ""),
                (Tone::Text, "Use dois passos e rode cargo test."),
                (Tone::Blank, ""),
                (Tone::Text, "• primeiro item"),
                (Tone::Text, "• segundo"),
                (Tone::Text, "1. um"),
                (Tone::Blank, ""),
                (Tone::Code, "  fn main() {}"),
                // Marcadores sem par ficam como texto.
                (Tone::Text, "fim * solto ` e **"),
            ]
        );
        // Os destaques dizem onde começam e quantos caracteres têm.
        assert_eq!(rows[2].marks, [(4, 11, Mark::Bold), (23, 10, Mark::Code)]);
    }

    #[test]
    fn what_goes_to_the_team_is_shown_by_who_gets_it() {
        let rows = said(
            "Vou dividir.\n````clt task Backend\nCrie a **API**\n````\n```clt user\noi\n```",
            40,
        );
        let shown: Vec<(Tone, &str)> = rows.iter().map(|r| (r.tone, r.text.as_str())).collect();
        assert_eq!(
            shown,
            [
                (Tone::Text, "Vou dividir."),
                (Tone::Blank, ""),
                (Tone::Team, "→ Backend"),
                (Tone::Text, "  Crie a API"),
                (Tone::Blank, ""),
                (Tone::Team, "→ você"),
                (Tone::Text, "  oi"),
            ]
        );
        // O destaque anda junto com o recuo.
        assert_eq!(rows[3].marks, [(9, 3, Mark::Bold)]);
    }

    #[test]
    fn marked_text_wraps_with_its_marks_and_lists_keep_their_indent() {
        let rows = said("- um item **bem comprido** que não cabe", 16);
        let shown: Vec<&str> = rows.iter().map(|row| row.text.as_str()).collect();
        assert_eq!(shown, ["• um item bem", "  comprido que", "  não cabe"]);
        assert_eq!(rows[0].marks, [(10, 3, Mark::Bold)]);
        assert_eq!(rows[1].marks, [(2, 8, Mark::Bold)]);
        assert!(rows[2].marks.is_empty());

        // Código não é reescrito: só cortado na largura.
        let code = said("```\nabcdefghijkl\n\n  x\n```", 8);
        let shown: Vec<&str> = code.iter().map(|row| row.text.as_str()).collect();
        assert_eq!(shown, ["  abcdef", "  ghijkl", "  ", "    x"]);
        // Um bloco ainda aberto (a resposta está chegando) já é código.
        let open = said("veja:\n```sh\nls", 20);
        assert_eq!(
            open.last().map(|row| (row.tone, row.text.as_str())),
            Some((Tone::Code, "  ls"))
        );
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
            shown[shown.len() - 5..],
            [
                "▌ Aprovação",
                "▌ git push origin main",
                "▌",
                "▌ [p] permitir  [r] recusar",
                ""
            ]
        );
        // Com um rascunho na área de entrada, as teclas são dele.
        let typing = talk.rows(60, "Tech Lead", true);
        assert!(
            typing[typing.len() - 2].text.contains("apague o rascunho"),
            "{typing:?}"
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
        assert_eq!(
            talk.prompt("outro"),
            Err("a conversa ainda está abrindo".to_string())
        );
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
            Err("o agente ainda está respondendo (Esc interrompe)".to_string())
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
        assert_eq!(talk.prompt("oi"), Err("a conversa acabou".to_string()));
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
