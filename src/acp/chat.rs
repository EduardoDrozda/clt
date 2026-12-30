//! Uma conversa com um agente, igual para quem a usa seja qual for o
//! protocolo por baixo: ACP (Antigravity), o servidor do próprio Codex ou o
//! modo de conversa do próprio `claude` ([`super::claude`]).
//!
//! Cada protocolo é um [`Dialect`]: uma máquina de estados que recebe as
//! mensagens do agente e os pedidos de quem conversa, e devolve o que
//! escrever para o agente e os [`Event`]s a mostrar. Ela não abre processo
//! nem espera nada, e por isso é conferida mensagem a mensagem nos testes.
//! [`Conversation`] é quem a liga a um processo de verdade.
//!
//! O CLT não muda a política de aprovações do agente: a conversa é aberta
//! com a configuração que o usuário tem no CLI, e cada pedido de aprovação
//! é entregue a quem conversa, que decide.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, Sender};
use std::thread::{self, JoinHandle};

use serde_json::{Value, json};

use super::{AcpError, Launch, PROTOCOL_VERSION, Wire};
use crate::agents::Provider;
use crate::agents::usage::clean;

/// Como abrir a conversa.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Open {
    /// Diretório de trabalho do agente.
    pub cwd: PathBuf,
    /// Conversa a retomar, pelo identificador que o agente deu a ela.
    pub resume: Option<String>,
}

/// Em que pé está uma ferramenta que o agente usa.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolStatus {
    Pending,
    Running,
    Done,
    Failed,
}

/// Uma linha de um diff: igual dos dois lados, acrescentada ou retirada.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sign {
    Same,
    Added,
    Removed,
}

/// O que uma ferramenta produziu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Detail {
    /// A saída de um comando (o fim dela, se for longa).
    Output(String),
    /// A alteração de um arquivo, linha a linha.
    Diff {
        path: String,
        lines: Vec<(Sign, String)>,
    },
}

/// Linhas guardadas da saída de um comando: as últimas.
const MAX_OUTPUT_LINES: usize = 200;
/// Linhas guardadas de um diff: as primeiras.
const MAX_DIFF_LINES: usize = 400;
/// Colunas guardadas de cada linha.
const MAX_LINE_CHARS: usize = 400;

fn line_of(text: &str) -> String {
    text.chars()
        .take(MAX_LINE_CHARS)
        .map(|ch| match ch {
            '\t' => ' ',
            ch if ch.is_control() => ' ',
            ch => ch,
        })
        .collect::<String>()
        .trim_end()
        .to_string()
}

/// A saída de um comando, sem a cerca de código em que alguns agentes a
/// embrulham. `None`: vazia.
pub(super) fn output(text: &str) -> Option<Detail> {
    let mut lines: Vec<&str> = text.trim_end().lines().collect();
    if lines.first().is_some_and(|line| line.starts_with("```"))
        && lines.len() >= 2
        && lines.last().is_some_and(|line| line.trim() == "```")
    {
        lines = lines[1..lines.len() - 1].to_vec();
    }
    let from = lines.len().saturating_sub(MAX_OUTPUT_LINES);
    let kept: Vec<String> = lines[from..].iter().map(|line| line_of(line)).collect();
    let text = kept.join("\n");
    (!text.trim().is_empty()).then_some(Detail::Output(text))
}

/// `path` como se mostra: relativo ao diretório de trabalho, quando está
/// dentro dele.
pub(super) fn shown_path(path: &str, cwd: &std::path::Path) -> String {
    let relative = std::path::Path::new(path)
        .strip_prefix(cwd)
        .ok()
        .and_then(|rest| rest.to_str())
        .filter(|rest| !rest.is_empty());
    clean(relative.unwrap_or(path), 200)
}

/// O diff entre dois textos, linha a linha.
pub(super) fn diff_texts(path: String, old: &str, new: &str) -> Detail {
    let old: Vec<&str> = old.lines().take(MAX_DIFF_LINES).collect();
    let new: Vec<&str> = new.lines().take(MAX_DIFF_LINES).collect();
    // A maior subsequência comum, pela tabela clássica: os dois lados já
    // estão limitados, e a tabela cabe com folga.
    let mut table = vec![vec![0u16; new.len() + 1]; old.len() + 1];
    for i in (0..old.len()).rev() {
        for j in (0..new.len()).rev() {
            table[i][j] = if old[i] == new[j] {
                table[i + 1][j + 1] + 1
            } else {
                table[i + 1][j].max(table[i][j + 1])
            };
        }
    }
    let mut lines = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < old.len() || j < new.len() {
        if i < old.len() && j < new.len() && old[i] == new[j] {
            lines.push((Sign::Same, line_of(old[i])));
            i += 1;
            j += 1;
        } else if i < old.len() && (j == new.len() || table[i + 1][j] >= table[i][j + 1]) {
            lines.push((Sign::Removed, line_of(old[i])));
            i += 1;
        } else {
            lines.push((Sign::Added, line_of(new[j])));
            j += 1;
        }
    }
    lines.truncate(MAX_DIFF_LINES);
    Detail::Diff { path, lines }
}

/// Um diff no formato unificado (`@@`, ` `, `-`, `+`), linha a linha.
fn diff_unified(path: String, text: &str) -> Detail {
    let lines = text
        .lines()
        .filter(|line| !line.starts_with("@@") && !line.starts_with("\\"))
        .take(MAX_DIFF_LINES)
        .map(|line| match line.split_at_checked(1) {
            Some(("+", rest)) => (Sign::Added, line_of(rest)),
            Some(("-", rest)) => (Sign::Removed, line_of(rest)),
            Some((" ", rest)) => (Sign::Same, line_of(rest)),
            _ => (Sign::Same, line_of(line)),
        })
        .collect();
    Detail::Diff { path, lines }
}

/// O que se pode responder a um pedido de aprovação.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    AllowOnce,
    /// Permitir este e os próximos iguais, até a conversa acabar.
    AllowAlways,
    Deny,
    DenyAlways,
}

/// Como um turno terminou.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stop {
    Completed,
    Cancelled,
    /// O agente se recusou a continuar.
    Refused,
    /// O limite de tokens ou de passos do turno foi atingido.
    Limit,
    Failed(String),
}

/// O que acontece numa conversa.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// A conversa está aberta e aceita prompts. O que chegou antes disto,
    /// numa conversa retomada, é o histórico dela.
    Ready {
        session: String,
        restored: bool,
    },
    /// Um pedaço do que o usuário escreveu (só no histórico).
    User(String),
    /// Um pedaço da resposta do agente.
    Message(String),
    /// Um pedaço do raciocínio do agente.
    Thought(String),
    /// O agente começou a usar uma ferramenta.
    Tool {
        id: String,
        title: String,
        kind: String,
        status: ToolStatus,
        detail: Vec<Detail>,
    },
    /// Uma ferramenta mudou: `None` é "como estava".
    ToolUpdate {
        id: String,
        status: Option<ToolStatus>,
        title: Option<String>,
        detail: Option<Vec<Detail>>,
    },
    /// O agente pede aprovação. Responde-se com [`Command::Answer`].
    Approval {
        id: u64,
        title: String,
        choices: Vec<Choice>,
    },
    /// Um pedido de aprovação deixou de valer sem resposta.
    ApprovalWithdrawn {
        id: u64,
    },
    /// Tokens no contexto e o tamanho da janela do modelo.
    Usage {
        used: Option<u64>,
        window: Option<u64>,
    },
    /// Os comandos internos que o agente aceita.
    Commands(Vec<String>),
    /// O que se pode escolher na conversa, com o que vale agora. Cada vez
    /// que chega, substitui o anterior.
    Settings(Vec<Setting>),
    TurnEnded(Stop),
    /// Um pedido que não pôde ser atendido agora; a conversa continua.
    Rejected(String),
    /// A conversa acabou: o agente saiu ou não pôde ser aberto.
    Closed(String),
}

/// O que um ajuste da conversa escolhe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingKind {
    Model,
    Effort,
    /// O modo de trabalho: quanto o agente pergunta antes de agir.
    Mode,
    Other,
}

/// Um ajuste que a conversa oferece: o que vale e o que se pode escolher.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Setting {
    pub id: String,
    pub name: String,
    pub kind: SettingKind,
    pub current: String,
    /// Cada escolha: o valor que o agente entende e o nome que ele mostra.
    pub choices: Vec<(String, String)>,
}

/// Uma imagem que vai com um prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    /// O arquivo, para quem o lê direto (o Codex).
    pub path: String,
    pub mime: &'static str,
    /// O conteúdo em base64, para quem o recebe na mensagem.
    pub data: String,
}

/// O que se envia ao agente.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Prompt {
    pub text: String,
    pub images: Vec<Image>,
}

impl From<&str> for Prompt {
    fn from(text: &str) -> Self {
        Self {
            text: text.to_string(),
            images: Vec::new(),
        }
    }
}

/// O que quem conversa pede.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Prompt(Prompt),
    /// Interrompe o turno em andamento.
    Cancel,
    Answer {
        id: u64,
        choice: Choice,
    },
    /// Escolhe `value` no ajuste `id` (de um [`Event::Settings`]).
    Set {
        id: String,
        value: String,
    },
}

/// O que um dialeto devolve a cada passo.
#[derive(Debug, Default, PartialEq)]
pub struct Out {
    /// Mensagens a escrever para o agente, na ordem.
    pub send: Vec<Value>,
    pub events: Vec<Event>,
}

impl Out {
    fn request(&mut self, id: u64, method: &str, params: Value) {
        self.send
            .push(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.send
            .push(json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    fn reply(&mut self, id: &Value, result: Value) {
        self.send
            .push(json!({"jsonrpc": "2.0", "id": id, "result": result}));
    }

    fn refuse(&mut self, id: &Value) {
        self.send.push(json!({"jsonrpc": "2.0", "id": id,
            "error": {"code": -32601, "message": "método não atendido pelo CLT"}}));
    }

    pub(super) fn event(&mut self, event: Event) {
        self.events.push(event);
    }
}

/// Um protocolo de conversa.
pub trait Dialect: Send {
    /// As primeiras mensagens, logo que o processo abre.
    fn start(&mut self, out: &mut Out);
    /// Chegou uma mensagem do agente.
    fn on_agent(&mut self, message: &Value, out: &mut Out);
    /// Quem conversa pediu alguma coisa.
    fn on_command(&mut self, command: Command, out: &mut Out);
}

/// O dialeto de `provider`.
pub fn dialect(provider: Provider, open: Open) -> Box<dyn Dialect> {
    match provider {
        Provider::Codex => Box::new(CodexDialect::new(open)),
        Provider::Claude => Box::new(super::claude::ClaudeDialect::new(open)),
        Provider::Antigravity => Box::new(AcpDialect::new(open)),
    }
}

/// O que se espera de cada pedido feito ao agente.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Asked {
    Initialize,
    Session,
    Prompt,
    /// A troca de um ajuste da conversa.
    Set,
    /// A lista de modelos do Codex.
    Models,
    Other,
}

/// Em que fase a conversa está.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Phase {
    Opening,
    Idle,
    /// Um turno em andamento; no Codex, com o identificador dele quando já
    /// se sabe.
    Turn(Option<String>),
    Closed,
}

/// O que é comum aos dois dialetos: os pedidos em aberto e as aprovações.
pub(super) struct Core {
    pub(super) open: Open,
    pub(super) phase: Phase,
    pub(super) session: String,
    next_id: u64,
    asked: HashMap<u64, Asked>,
    next_approval: u64,
    /// Aprovações à espera: o identificador do pedido do agente e, para
    /// cada escolha oferecida, o que responder.
    pub(super) approvals: HashMap<u64, (Value, Vec<(Choice, Value)>)>,
}

impl Core {
    pub(super) fn new(open: Open) -> Self {
        Self {
            open,
            phase: Phase::Opening,
            session: String::new(),
            next_id: 0,
            asked: HashMap::new(),
            next_approval: 0,
            approvals: HashMap::new(),
        }
    }

    fn ask(&mut self, what: Asked, method: &str, params: Value, out: &mut Out) {
        self.next_id += 1;
        self.asked.insert(self.next_id, what);
        out.request(self.next_id, method, params);
    }

    /// A que pedido `message` responde, se responde a algum.
    fn answered(&mut self, message: &Value) -> Option<Asked> {
        if message.get("method").is_some() {
            return None;
        }
        self.asked.remove(&message.get("id")?.as_u64()?)
    }

    pub(super) fn fail(&mut self, why: String, out: &mut Out) {
        self.phase = Phase::Closed;
        out.event(Event::Closed(why));
    }

    pub(super) fn approval(
        &mut self,
        request: &Value,
        title: &str,
        answers: Vec<(Choice, Value)>,
        out: &mut Out,
    ) {
        self.next_approval += 1;
        let choices = answers.iter().map(|(choice, _)| *choice).collect();
        self.approvals
            .insert(self.next_approval, (request.clone(), answers));
        out.event(Event::Approval {
            id: self.next_approval,
            title: clean(title, 200),
            choices,
        });
    }

    /// A resposta guardada para a escolha `choice` do pedido `id`.
    pub(super) fn answer(
        &mut self,
        id: u64,
        choice: Choice,
        out: &mut Out,
    ) -> Option<(Value, Value)> {
        let Some((request, answers)) = self.approvals.remove(&id) else {
            out.event(Event::Rejected(
                crate::tr!(
                    "that approval request is no longer valid",
                    "esse pedido de aprovação já não vale"
                )
                .to_string(),
            ));
            return None;
        };
        match answers.iter().find(|(offered, _)| *offered == choice) {
            Some((_, answer)) => Some((request, answer.clone())),
            None => {
                self.approvals.insert(id, (request, answers));
                out.event(Event::Rejected(
                    crate::tr!(
                        "the agent did not offer that answer",
                        "o agente não ofereceu essa resposta"
                    )
                    .to_string(),
                ));
                None
            }
        }
    }

    /// Retira as aprovações à espera, em ordem, avisando quem conversa.
    fn withdraw(&mut self, out: &mut Out) -> Vec<Value> {
        let mut ids: Vec<u64> = self.approvals.keys().copied().collect();
        ids.sort_unstable();
        ids.into_iter()
            .filter_map(|id| {
                out.event(Event::ApprovalWithdrawn { id });
                self.approvals.remove(&id).map(|(request, _)| request)
            })
            .collect()
    }

    /// Um ajuste pode ser trocado agora? Entre um turno e outro.
    pub(super) fn may_set(&self, out: &mut Out) -> bool {
        let why = match self.phase {
            Phase::Idle => return true,
            Phase::Opening => crate::tr!(
                "the conversation is still opening",
                "a conversa ainda está abrindo"
            ),
            Phase::Turn(_) => crate::tr!(
                "wait for the agent to finish replying",
                "espere o agente terminar de responder"
            ),
            Phase::Closed => crate::tr!("the conversation is over", "a conversa acabou"),
        };
        out.event(Event::Rejected(why.to_string()));
        false
    }

    /// O prompt pode ser enviado agora?
    pub(super) fn may_prompt(&self, out: &mut Out) -> bool {
        let why = match self.phase {
            Phase::Idle => return true,
            Phase::Opening => crate::tr!(
                "the conversation is still opening",
                "a conversa ainda está abrindo"
            ),
            Phase::Turn(_) => crate::tr!(
                "the agent is still replying",
                "o agente ainda está respondendo"
            ),
            Phase::Closed => crate::tr!("the conversation is over", "a conversa acabou"),
        };
        out.event(Event::Rejected(why.to_string()));
        false
    }

    pub(super) fn end_turn(&mut self, stop: Stop, out: &mut Out) {
        if matches!(self.phase, Phase::Turn(_)) {
            self.phase = Phase::Idle;
            // Uma aprovação que ficou sem resposta não vale mais.
            self.withdraw(out);
            out.event(Event::TurnEnded(stop));
        }
    }
}

fn error_text(message: &Value) -> Option<String> {
    let error = message.get("error")?;
    Some(clean(
        error["message"]
            .as_str()
            .unwrap_or(crate::tr!("error", "erro")),
        200,
    ))
}

fn text_of(value: &Value) -> Option<String> {
    value
        .as_str()
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

// -- ACP ------------------------------------------------------------------------

/// Agent Client Protocol, versão 1.
pub struct AcpDialect {
    core: Core,
    /// Os ajustes como o agente os anunciou por último.
    settings: Vec<Setting>,
    /// O agente disse que aceita imagens no prompt.
    images: bool,
}

/// Os ajustes de escolha que um agente ACP anuncia em `configOptions`.
/// `None`: a mensagem não os trouxe.
fn acp_settings(options: &Value) -> Option<Vec<Setting>> {
    let choice = |option: &Value| {
        let value = clean(option["value"].as_str()?, 120);
        let name = clean(option["name"].as_str().unwrap_or(&value), 80);
        Some((value, name))
    };
    Some(
        options
            .as_array()?
            .iter()
            .filter(|option| option["type"] == "select")
            .filter_map(|option| {
                let id = clean(option["id"].as_str()?, 80);
                let kind = match option["category"].as_str() {
                    Some("model") => SettingKind::Model,
                    Some("thought_level") => SettingKind::Effort,
                    Some("mode") => SettingKind::Mode,
                    _ => SettingKind::Other,
                };
                // As escolhas podem vir em grupos: valem todas, em ordem.
                let listed = option["options"].as_array().into_iter().flatten();
                let choices = listed
                    .flat_map(|entry| match entry["options"].as_array() {
                        Some(group) => group.iter().filter_map(choice).collect::<Vec<_>>(),
                        None => choice(entry).into_iter().collect(),
                    })
                    .take(100)
                    .collect();
                Some(Setting {
                    name: clean(option["name"].as_str().unwrap_or(&id), 80),
                    id,
                    kind,
                    current: clean(option["currentValue"].as_str().unwrap_or(""), 120),
                    choices,
                })
            })
            .collect(),
    )
}

impl AcpDialect {
    pub fn new(open: Open) -> Self {
        Self {
            core: Core::new(open),
            settings: Vec::new(),
            images: false,
        }
    }

    /// Guarda e anuncia os ajustes que `options` traz, se traz.
    fn announce(&mut self, options: &Value, out: &mut Out) {
        if let Some(settings) = acp_settings(options) {
            self.settings = settings.clone();
            out.event(Event::Settings(settings));
        }
    }

    /// O conteúdo de uma ferramenta: texto (a saída) e diffs. `None`: a
    /// mensagem não trouxe conteúdo.
    fn details(&self, content: &Value) -> Option<Vec<Detail>> {
        let parts = content.as_array()?;
        let cwd = &self.core.open.cwd;
        Some(
            parts
                .iter()
                .filter_map(|part| match part["type"].as_str() {
                    Some("content") => output(part["content"]["text"].as_str()?),
                    Some("diff") => Some(diff_texts(
                        shown_path(part["path"].as_str().unwrap_or(""), cwd),
                        part["oldText"].as_str().unwrap_or(""),
                        part["newText"].as_str().unwrap_or(""),
                    )),
                    _ => None,
                })
                .collect(),
        )
    }

    fn update(&mut self, update: &Value, out: &mut Out) {
        let status = |value: &Value| match value.as_str() {
            Some("in_progress") => ToolStatus::Running,
            Some("completed") => ToolStatus::Done,
            Some("failed") => ToolStatus::Failed,
            _ => ToolStatus::Pending,
        };
        let id = || clean(update["toolCallId"].as_str().unwrap_or(""), 80);
        match update["sessionUpdate"].as_str() {
            Some("agent_message_chunk") => out
                .events
                .extend(text_of(&update["content"]["text"]).map(Event::Message)),
            Some("agent_thought_chunk") => out
                .events
                .extend(text_of(&update["content"]["text"]).map(Event::Thought)),
            Some("user_message_chunk") => out
                .events
                .extend(text_of(&update["content"]["text"]).map(Event::User)),
            Some("tool_call") => out.event(Event::Tool {
                id: id(),
                title: clean(update["title"].as_str().unwrap_or(""), 200),
                kind: clean(update["kind"].as_str().unwrap_or("other"), 30),
                status: status(&update["status"]),
                detail: self.details(&update["content"]).unwrap_or_default(),
            }),
            // Uma atualização traz só o que mudou: o estado, o título (o
            // Claude Code só diz o comando aqui) ou o conteúdo.
            Some("tool_call_update") => {
                let new_status = update["status"]
                    .is_string()
                    .then(|| status(&update["status"]));
                let title = update["title"].as_str().map(|title| clean(title, 200));
                let detail = self
                    .details(&update["content"])
                    .filter(|detail| !detail.is_empty());
                if new_status.is_some() || title.is_some() || detail.is_some() {
                    out.event(Event::ToolUpdate {
                        id: id(),
                        status: new_status,
                        title,
                        detail,
                    });
                }
            }
            Some("usage_update") => out.event(Event::Usage {
                used: update["used"].as_u64(),
                window: update["size"].as_u64(),
            }),
            Some("config_option_update") => self.announce(&update["configOptions"], out),
            // O agente mudou de modo por conta própria (ao sair do plano,
            // por exemplo).
            Some("current_mode_update") => {
                let mode = update["currentModeId"]
                    .as_str()
                    .map(|mode| clean(mode, 120));
                let known = self
                    .settings
                    .iter_mut()
                    .find(|setting| setting.kind == SettingKind::Mode);
                if let (Some(mode), Some(known)) = (mode, known)
                    && known.current != mode
                {
                    known.current = mode;
                    out.event(Event::Settings(self.settings.clone()));
                }
            }
            Some("available_commands_update") => {
                let names = update["availableCommands"].as_array().into_iter().flatten();
                out.event(Event::Commands(
                    names
                        .filter_map(|command| command["name"].as_str())
                        .map(|name| clean(name, 80))
                        .collect(),
                ));
            }
            _ => {}
        }
    }

    fn permission(&mut self, request: &Value, params: &Value, out: &mut Out) {
        let mut answers = Vec::new();
        for option in params["options"].as_array().into_iter().flatten() {
            let choice = match option["kind"].as_str() {
                Some("allow_once") => Choice::AllowOnce,
                Some("allow_always") => Choice::AllowAlways,
                Some("reject_once") => Choice::Deny,
                Some("reject_always") => Choice::DenyAlways,
                _ => continue,
            };
            // A primeira opção de cada tipo é a que vale.
            if !answers.iter().any(|(offered, _)| *offered == choice) {
                let outcome = json!({"outcome": "selected", "optionId": option["optionId"]});
                answers.push((choice, json!({"outcome": outcome})));
            }
        }
        let title = params["toolCall"]["title"].as_str().unwrap_or("");
        self.core.approval(request, title, answers, out);
    }
}

impl Dialect for AcpDialect {
    fn start(&mut self, out: &mut Out) {
        let params = json!({
            "protocolVersion": PROTOCOL_VERSION,
            "clientCapabilities": {"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false},
            "clientInfo": {"name": "clt", "title": "CLT", "version": env!("CARGO_PKG_VERSION")},
        });
        self.core.ask(Asked::Initialize, "initialize", params, out);
    }

    fn on_agent(&mut self, message: &Value, out: &mut Out) {
        if self.core.phase == Phase::Closed {
            return;
        }
        if let Some(asked) = self.core.answered(message) {
            let failed = error_text(message);
            let result = &message["result"];
            match (asked, failed) {
                (Asked::Initialize, Some(why)) => self.core.fail(format!("initialize: {why}"), out),
                (Asked::Initialize, None)
                    if result["protocolVersion"] != json!(PROTOCOL_VERSION) =>
                {
                    let version = result["protocolVersion"].to_string();
                    self.core.fail(AcpError::Version(version).to_string(), out);
                }
                (Asked::Initialize, None) => {
                    self.images =
                        result["agentCapabilities"]["promptCapabilities"]["image"] == true;
                    let cwd = self.core.open.cwd.clone();
                    match self.core.open.resume.clone() {
                        Some(session) if result["agentCapabilities"]["loadSession"] == true => {
                            self.core.session = session.clone();
                            let params =
                                json!({"sessionId": session, "cwd": cwd, "mcpServers": []});
                            self.core.ask(Asked::Session, "session/load", params, out);
                        }
                        Some(_) => self.core.fail(
                            crate::tr!(
                                "the agent cannot resume conversations",
                                "o agente não retoma conversas"
                            )
                            .to_string(),
                            out,
                        ),
                        None => {
                            let params = json!({"cwd": cwd, "mcpServers": []});
                            self.core.ask(Asked::Session, "session/new", params, out);
                        }
                    }
                }
                (Asked::Session, Some(why)) => self.core.fail(
                    crate::trf!("opening the conversation: {why}", "abrir a conversa: {why}"),
                    out,
                ),
                (Asked::Session, None) => {
                    if let Some(session) = result["sessionId"].as_str() {
                        self.core.session = session.to_string();
                    }
                    self.core.phase = Phase::Idle;
                    // Antes de `Ready`: quem conversa já sabe o que pode
                    // escolher quando a conversa abre.
                    self.announce(&result["configOptions"], out);
                    out.event(Event::Ready {
                        session: self.core.session.clone(),
                        restored: self.core.open.resume.is_some(),
                    });
                }
                (Asked::Prompt, Some(why)) => self.core.end_turn(Stop::Failed(why), out),
                (Asked::Prompt, None) => {
                    let stop = match result["stopReason"].as_str() {
                        Some("end_turn") => Stop::Completed,
                        Some("cancelled") => Stop::Cancelled,
                        Some("refusal") => Stop::Refused,
                        Some("max_tokens" | "max_turn_requests") => Stop::Limit,
                        other => Stop::Failed(crate::trf!(
                            "unknown turn end: {}",
                            "fim de turno desconhecido: {}",
                            other.unwrap_or("?")
                        )),
                    };
                    self.core.end_turn(stop, out);
                }
                (Asked::Set, Some(why)) => out.event(Event::Rejected(why)),
                (Asked::Set, None) => self.announce(&result["configOptions"], out),
                (Asked::Other | Asked::Models, _) => {}
            }
            return;
        }
        let Some(method) = message["method"].as_str() else {
            return;
        };
        let params = &message["params"];
        match (method, message.get("id")) {
            ("session/update", None) => self.update(&params["update"], out),
            ("session/request_permission", Some(id)) => self.permission(id, params, out),
            (_, Some(id)) => out.refuse(id),
            _ => {}
        }
    }

    fn on_command(&mut self, command: Command, out: &mut Out) {
        match command {
            Command::Prompt(prompt) => {
                if !prompt.images.is_empty() && !self.images {
                    out.event(Event::Rejected(
                        crate::tr!(
                            "this agent does not accept images: nothing was sent",
                            "este agente não aceita imagens: nada foi enviado"
                        )
                        .to_string(),
                    ));
                    out.event(Event::TurnEnded(Stop::Cancelled));
                } else if self.core.may_prompt(out) {
                    self.core.phase = Phase::Turn(None);
                    let mut content = vec![json!({"type": "text", "text": prompt.text})];
                    content.extend(prompt.images.iter().map(|image| {
                        json!({"type": "image", "mimeType": image.mime, "data": image.data})
                    }));
                    let params = json!({"sessionId": self.core.session, "prompt": content});
                    self.core.ask(Asked::Prompt, "session/prompt", params, out);
                }
            }
            Command::Cancel => {
                if matches!(self.core.phase, Phase::Turn(_)) {
                    out.notify("session/cancel", json!({"sessionId": self.core.session}));
                    // O protocolo pede: as aprovações à espera são
                    // respondidas como canceladas.
                    for request in self.core.withdraw(out) {
                        out.reply(&request, json!({"outcome": {"outcome": "cancelled"}}));
                    }
                }
            }
            Command::Answer { id, choice } => {
                if let Some((request, answer)) = self.core.answer(id, choice, out) {
                    out.reply(&request, answer);
                }
            }
            Command::Set { id, value } => {
                if self.core.may_set(out) {
                    let params = json!({"sessionId": self.core.session,
                        "configId": id, "value": value});
                    self.core
                        .ask(Asked::Set, "session/set_config_option", params, out);
                }
            }
        }
    }
}

// -- servidor do Codex ----------------------------------------------------------

/// O protocolo de `codex app-server`.
pub struct CodexDialect {
    core: Core,
    /// O título das ferramentas em andamento, pelo identificador do item.
    titles: HashMap<String, String>,
    /// Os modelos que o Codex lista.
    models: Vec<CodexModel>,
    /// O que vale na conversa: o modelo, o esforço e o sandbox.
    model: String,
    effort: String,
    sandbox: String,
    /// O que foi escolhido e ainda não foi dito ao Codex: vai com o
    /// próximo turno, e vale dali em diante.
    changed: Vec<SettingKind>,
    /// Pediu-se para interromper um turno que o Codex ainda não identificou.
    interrupt: bool,
}

/// Um modelo da lista do Codex.
struct CodexModel {
    id: String,
    name: String,
    default_effort: String,
    efforts: Vec<String>,
}

/// Os sandboxes que o CLT oferece no Codex: o valor, o nome e o que vai
/// no turno. O acesso total fica de fora: o CLT não o propõe.
const CODEX_MODES: [(&str, crate::i18n::Text, &str); 2] = [
    (
        "read-only",
        crate::tx!("Read only", "Somente leitura"),
        "readOnly",
    ),
    (
        "workspace-write",
        crate::tx!("Write to project", "Escrever no projeto"),
        "workspaceWrite",
    ),
];

/// Uma ferramenta como o Codex a descreve num item.
struct Tool {
    id: String,
    title: String,
    kind: String,
    status: ToolStatus,
    detail: Vec<Detail>,
}

impl Tool {
    fn started(self) -> Event {
        Event::Tool {
            id: self.id,
            title: self.title,
            kind: self.kind,
            status: self.status,
            detail: self.detail,
        }
    }
}

impl CodexDialect {
    pub fn new(open: Open) -> Self {
        Self {
            core: Core::new(open),
            titles: HashMap::new(),
            models: Vec::new(),
            model: String::new(),
            effort: String::new(),
            sandbox: String::new(),
            interrupt: false,
            changed: Vec::new(),
        }
    }

    /// Os ajustes da conversa: o Codex não os anuncia prontos, eles saem
    /// da lista de modelos e do que a conversa disse ao abrir.
    fn settings(&self) -> Vec<Setting> {
        let named = |value: &str| (value.to_string(), value.to_string());
        let mut settings = Vec::new();
        let mut models: Vec<(String, String)> = self
            .models
            .iter()
            .map(|model| (model.id.clone(), model.name.clone()))
            .collect();
        if !self.model.is_empty() && !models.iter().any(|(id, _)| *id == self.model) {
            models.insert(0, named(&self.model));
        }
        if !models.is_empty() {
            settings.push(Setting {
                id: "model".into(),
                name: crate::tr!("Model", "Modelo").into(),
                kind: SettingKind::Model,
                current: self.model.clone(),
                choices: models,
            });
        }
        if let Some(model) = self.models.iter().find(|model| model.id == self.model)
            && !model.efforts.is_empty()
        {
            settings.push(Setting {
                id: "effort".into(),
                name: crate::tr!("Effort", "Esforço").into(),
                kind: SettingKind::Effort,
                current: self.effort.clone(),
                choices: model.efforts.iter().map(|effort| named(effort)).collect(),
            });
        }
        let mut modes: Vec<(String, String)> = CODEX_MODES
            .iter()
            .map(|(value, name, _)| ((*value).to_string(), (*name).to_string()))
            .collect();
        // Outro sandbox, vindo da configuração do usuário, aparece como o
        // que vale, sem virar escolha do CLT.
        if !self.sandbox.is_empty() && !modes.iter().any(|(value, _)| *value == self.sandbox) {
            modes.push(named(&self.sandbox));
        }
        settings.push(Setting {
            id: "mode".into(),
            name: crate::tr!("Mode", "Modo").into(),
            kind: SettingKind::Mode,
            current: self.sandbox.clone(),
            choices: modes,
        });
        settings
    }

    /// Troca um ajuste. Nada vai ao Codex agora: a escolha acompanha o
    /// próximo turno.
    fn set(&mut self, id: &str, value: &str, out: &mut Out) {
        let settings = self.settings();
        let Some(setting) = settings.iter().find(|setting| setting.id == id) else {
            out.event(Event::Rejected(crate::trf!(
                "Codex does not offer the setting {id}",
                "o Codex não oferece o ajuste {id}"
            )));
            return;
        };
        let offered = match setting.kind {
            // Um sandbox fora dos que o CLT oferece não é escolhido aqui.
            SettingKind::Mode => CODEX_MODES.iter().any(|(mode, _, _)| *mode == value),
            _ => setting.choices.iter().any(|(choice, _)| choice == value),
        };
        if !offered {
            out.event(Event::Rejected(crate::trf!(
                "{value} is not among the choices for {}",
                "{value} não está entre as escolhas de {}",
                setting.name
            )));
            return;
        }
        let kind = setting.kind;
        match kind {
            SettingKind::Model => {
                self.model = value.to_string();
                // O esforço que o modelo novo não aceita volta ao padrão dele.
                if let Some(model) = self.models.iter().find(|model| model.id == value)
                    && !model.efforts.contains(&self.effort)
                {
                    self.effort = model.default_effort.clone();
                    self.changed.push(SettingKind::Effort);
                }
            }
            SettingKind::Effort => self.effort = value.to_string(),
            SettingKind::Mode => self.sandbox = value.to_string(),
            SettingKind::Other => {}
        }
        self.changed.push(kind);
        out.event(Event::Settings(self.settings()));
    }

    /// Interrompe o turno que acaba de ganhar identificador, se foi pedido.
    fn interrupt_if_asked(&mut self, out: &mut Out) {
        if let Phase::Turn(Some(turn)) = &self.core.phase
            && std::mem::take(&mut self.interrupt)
        {
            let params = json!({"threadId": self.core.session, "turnId": turn});
            self.core.ask(Asked::Other, "turn/interrupt", params, out);
        }
    }

    /// A conversa está aberta: os ajustes e, depois, o aviso.
    fn ready(&mut self, out: &mut Out) {
        self.core.phase = Phase::Idle;
        out.event(Event::Settings(self.settings()));
        out.event(Event::Ready {
            session: self.core.session.clone(),
            restored: self.core.open.resume.is_some(),
        });
    }

    /// Um item da conversa que não é texto: comando, alteração de arquivo,
    /// chamada de ferramenta.
    fn tool(&self, item: &Value) -> Option<Tool> {
        let kind = item["type"].as_str()?;
        if matches!(kind, "agentMessage" | "userMessage" | "reasoning") {
            return None;
        }
        let status = match item["status"].as_str() {
            Some("completed") => ToolStatus::Done,
            Some("failed" | "declined") => ToolStatus::Failed,
            _ => ToolStatus::Running,
        };
        let cwd = &self.core.open.cwd;
        let changes = item["changes"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let paths: Vec<String> = changes
            .iter()
            .map(|change| shown_path(change["path"].as_str().unwrap_or(""), cwd))
            .collect();
        // O comando como o agente o pensou, sem o shell em volta.
        let actions = item["commandActions"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let plain = match actions {
            [only] => only["command"].as_str(),
            _ => None,
        };
        let title = match kind {
            "fileChange" if !paths.is_empty() => {
                crate::trf!("edit {}", "alterar {}", paths.join(", "))
            }
            _ => [
                plain,
                item["command"].as_str(),
                item["tool"].as_str(),
                item["query"].as_str(),
            ]
            .into_iter()
            .flatten()
            .next()
            .unwrap_or(kind)
            .to_string(),
        };
        let mut detail = Vec::new();
        for (change, path) in changes.iter().zip(paths) {
            let text = change["diff"].as_str().unwrap_or("");
            detail.push(match change["kind"]["type"].as_str() {
                // De um arquivo novo vem o conteúdo; de um apagado, o que
                // havia.
                Some("add") => diff_texts(path, "", text),
                Some("delete") => diff_texts(path, text, ""),
                _ => diff_unified(path, text),
            });
        }
        detail.extend(item["aggregatedOutput"].as_str().and_then(output));
        Some(Tool {
            id: clean(item["id"].as_str().unwrap_or(""), 80),
            title: clean(&title, 200),
            kind: clean(kind, 30),
            status,
            detail,
        })
    }

    /// O histórico de uma conversa retomada, como eventos.
    fn history(&self, thread: &Value, out: &mut Out) {
        let turns = thread["turns"].as_array().into_iter().flatten();
        for item in turns.flat_map(|turn| turn["items"].as_array().into_iter().flatten()) {
            match item["type"].as_str() {
                Some("userMessage") => {
                    let parts = item["content"].as_array().into_iter().flatten();
                    let text: Vec<&str> = parts.filter_map(|part| part["text"].as_str()).collect();
                    out.events
                        .extend(text_of(&json!(text.join("\n"))).map(Event::User));
                }
                Some("agentMessage") => out
                    .events
                    .extend(text_of(&item["text"]).map(Event::Message)),
                _ => out.events.extend(self.tool(item).map(Tool::started)),
            }
        }
    }
}

impl Dialect for CodexDialect {
    fn start(&mut self, out: &mut Out) {
        let params = json!({"clientInfo": {"name": "clt", "title": "CLT", "version": env!("CARGO_PKG_VERSION")}});
        self.core.ask(Asked::Initialize, "initialize", params, out);
    }

    fn on_agent(&mut self, message: &Value, out: &mut Out) {
        if self.core.phase == Phase::Closed {
            return;
        }
        if let Some(asked) = self.core.answered(message) {
            let failed = error_text(message);
            let result = &message["result"];
            match (asked, failed) {
                (Asked::Initialize, Some(why)) => self.core.fail(format!("initialize: {why}"), out),
                (Asked::Initialize, None) => {
                    out.notify("initialized", json!({}));
                    let cwd = self.core.open.cwd.clone();
                    // Só o diretório: a política de aprovações e o sandbox
                    // ficam como o usuário os tem no Codex.
                    match self.core.open.resume.clone() {
                        Some(thread) => {
                            let params = json!({"threadId": thread, "cwd": cwd});
                            self.core.ask(Asked::Session, "thread/resume", params, out);
                        }
                        None => {
                            self.core
                                .ask(Asked::Session, "thread/start", json!({"cwd": cwd}), out)
                        }
                    }
                }
                (Asked::Session, Some(why)) => self.core.fail(
                    crate::trf!("opening the conversation: {why}", "abrir a conversa: {why}"),
                    out,
                ),
                (Asked::Session, None) => {
                    let Some(thread) = result["thread"]["id"].as_str() else {
                        self.core.fail(
                            crate::tr!(
                                "codex did not report the conversation",
                                "o codex não informou a conversa"
                            )
                            .to_string(),
                            out,
                        );
                        return;
                    };
                    self.core.session = thread.to_string();
                    if self.core.open.resume.is_some() {
                        self.history(&result["thread"], out);
                    }
                    let text = |value: &Value| clean(value.as_str().unwrap_or(""), 120);
                    self.model = text(&result["model"]);
                    self.effort = text(&result["reasoningEffort"]);
                    self.sandbox = match result["sandbox"]["type"].as_str() {
                        Some(kind) => CODEX_MODES
                            .iter()
                            .find(|(_, _, sent)| *sent == kind)
                            .map_or_else(|| clean(kind, 40), |(value, _, _)| (*value).to_string()),
                        None => String::new(),
                    };
                    // A conversa só se diz aberta com os modelos em mãos:
                    // quem conversa escolhe antes do primeiro prompt.
                    self.core.ask(Asked::Models, "model/list", json!({}), out);
                }
                (Asked::Models, failed) => {
                    if failed.is_none() {
                        let text = |value: &Value| clean(value.as_str().unwrap_or(""), 120);
                        let listed = result["data"].as_array().into_iter().flatten();
                        self.models = listed
                            .filter(|model| model["hidden"] != true)
                            .filter_map(|model| {
                                let id = text(&model["model"]);
                                let efforts = model["supportedReasoningEfforts"].as_array();
                                (!id.is_empty()).then(|| CodexModel {
                                    name: match text(&model["displayName"]) {
                                        name if name.is_empty() => id.clone(),
                                        name => name,
                                    },
                                    id,
                                    default_effort: text(&model["defaultReasoningEffort"]),
                                    efforts: efforts
                                        .into_iter()
                                        .flatten()
                                        .map(|effort| text(&effort["reasoningEffort"]))
                                        .filter(|effort| !effort.is_empty())
                                        .collect(),
                                })
                            })
                            .take(100)
                            .collect();
                    }
                    // Sem esforço dito, vale o padrão do modelo.
                    if self.effort.is_empty()
                        && let Some(model) = self.models.iter().find(|model| model.id == self.model)
                    {
                        self.effort = model.default_effort.clone();
                    }
                    // Sem a lista, a conversa abre do mesmo jeito.
                    self.ready(out);
                }
                // O turno termina por `turn/completed`; a resposta só diz
                // se ele começou.
                (Asked::Prompt, Some(why)) => self.core.end_turn(Stop::Failed(why), out),
                (Asked::Prompt, None) => {
                    if let (Phase::Turn(turn @ None), Some(id)) =
                        (&mut self.core.phase, result["turn"]["id"].as_str())
                    {
                        *turn = Some(id.to_string());
                        self.interrupt_if_asked(out);
                    }
                }
                (Asked::Other | Asked::Set, _) => {}
            }
            return;
        }
        let Some(method) = message["method"].as_str() else {
            return;
        };
        let params = &message["params"];
        if let Some(request) = message.get("id") {
            // Aprovar, aprovar até o fim da conversa, ou recusar.
            let offered = |decisions: [&str; 3]| {
                [Choice::AllowOnce, Choice::AllowAlways, Choice::Deny]
                    .into_iter()
                    .zip(decisions)
                    .map(|(choice, decision)| (choice, json!({"decision": decision})))
                    .collect::<Vec<_>>()
            };
            let answers = offered(["accept", "acceptForSession", "decline"]);
            match method {
                "item/commandExecution/requestApproval" | "item/fileChange/requestApproval" => {
                    let known = params["itemId"].as_str().and_then(|id| self.titles.get(id));
                    let title = known
                        .map(String::as_str)
                        .or(params["command"].as_str())
                        .or(params["reason"].as_str())
                        .unwrap_or(if method.starts_with("item/fileChange") {
                            crate::tr!("edit files", "alterar arquivos")
                        } else {
                            crate::tr!("run a command", "executar um comando")
                        })
                        .to_string();
                    self.core.approval(request, &title, answers, out);
                }
                _ => out.refuse(request),
            }
            return;
        }
        match method {
            "turn/started" => {
                if let (Phase::Turn(turn), Some(id)) =
                    (&mut self.core.phase, params["turn"]["id"].as_str())
                {
                    *turn = Some(id.to_string());
                    self.interrupt_if_asked(out);
                }
            }
            "item/agentMessage/delta" => out
                .events
                .extend(text_of(&params["delta"]).map(Event::Message)),
            "item/reasoning/textDelta" | "item/reasoning/summaryTextDelta" => {
                out.events
                    .extend(text_of(&params["delta"]).map(Event::Thought));
            }
            "item/started" => {
                if let Some(tool) = self.tool(&params["item"]) {
                    // O pedido de aprovação cita o item pelo identificador.
                    self.titles.insert(tool.id.clone(), tool.title.clone());
                    out.event(tool.started());
                }
            }
            "item/completed" => {
                if let Some(tool) = self.tool(&params["item"]) {
                    self.titles.remove(&tool.id);
                    out.event(Event::ToolUpdate {
                        id: tool.id,
                        status: Some(tool.status),
                        title: None,
                        detail: Some(tool.detail).filter(|detail| !detail.is_empty()),
                    });
                }
            }
            "thread/tokenUsage/updated" => out.event(Event::Usage {
                used: params["tokenUsage"]["last"]["totalTokens"].as_u64(),
                window: params["tokenUsage"]["modelContextWindow"].as_u64(),
            }),
            "turn/completed" => {
                let turn = &params["turn"];
                let stop = match turn["status"].as_str() {
                    Some("completed") => Stop::Completed,
                    Some("interrupted") => Stop::Cancelled,
                    _ => Stop::Failed(clean(
                        turn["error"]["message"]
                            .as_str()
                            .unwrap_or(crate::tr!("the turn failed", "o turno falhou")),
                        200,
                    )),
                };
                self.core.end_turn(stop, out);
            }
            _ => {}
        }
    }

    fn on_command(&mut self, command: Command, out: &mut Out) {
        match command {
            Command::Prompt(prompt) => {
                if self.core.may_prompt(out) {
                    self.core.phase = Phase::Turn(None);
                    self.interrupt = false;
                    let mut content = vec![json!({"type": "text", "text": prompt.text})];
                    content.extend(
                        prompt
                            .images
                            .iter()
                            .map(|image| json!({"type": "localImage", "path": image.path})),
                    );
                    let mut params = json!({"threadId": self.core.session, "input": content});
                    // O que foi escolhido desde o último turno vai com este,
                    // e o Codex o mantém nos seguintes.
                    for kind in std::mem::take(&mut self.changed) {
                        match kind {
                            SettingKind::Model => params["model"] = json!(self.model),
                            SettingKind::Effort => params["effort"] = json!(self.effort),
                            SettingKind::Mode => {
                                let sent = CODEX_MODES
                                    .iter()
                                    .find(|(value, _, _)| *value == self.sandbox);
                                if let Some((_, _, sent)) = sent {
                                    params["sandboxPolicy"] = json!({"type": sent});
                                }
                            }
                            SettingKind::Other => {}
                        }
                    }
                    self.core.ask(Asked::Prompt, "turn/start", params, out);
                }
            }
            Command::Cancel => {
                let Phase::Turn(turn) = self.core.phase.clone() else {
                    return;
                };
                for request in self.core.withdraw(out) {
                    out.reply(&request, json!({"decision": "cancel"}));
                }
                match turn {
                    Some(turn) => {
                        let params = json!({"threadId": self.core.session, "turnId": turn});
                        self.core.ask(Asked::Other, "turn/interrupt", params, out);
                    }
                    // Vai assim que o Codex disser qual é o turno.
                    None => self.interrupt = true,
                }
            }
            Command::Set { id, value } => {
                if self.core.may_set(out) {
                    self.set(&id, &value, out);
                }
            }
            Command::Answer { id, choice } => {
                if let Some((request, answer)) = self.core.answer(id, choice, out) {
                    out.reply(&request, answer);
                }
            }
        }
    }
}

// -- a conversa ligada a um processo --------------------------------------------

enum Input {
    Agent(Value),
    Command(Command),
    /// A saída do agente fechou.
    Ended,
    Close,
}

/// Uma conversa em andamento com um agente. Os eventos chegam a `sink`, em
/// outra linha de execução; o processo é encerrado quando isto é solto.
pub struct Conversation {
    inputs: Sender<Input>,
    worker: Option<JoinHandle<()>>,
}

impl Conversation {
    /// Abre o agente (com o ambiente limpo) e começa a conversa.
    pub fn open(
        provider: Provider,
        launch: &Launch,
        open: Open,
        sink: impl FnMut(Event) + Send + 'static,
    ) -> Result<Self, AcpError> {
        // O `claude` trabalha no diretório em que é aberto, e a conversa a
        // retomar é dita na linha de comando.
        let mut launch = launch.clone();
        if provider == Provider::Claude {
            launch.cwd = Some(open.cwd.clone());
            if let Some(session) = &open.resume {
                launch
                    .args
                    .extend(["--resume".to_string(), session.clone()]);
            }
        }
        Self::open_with(dialect(provider, open), &launch, sink)
    }

    /// Como [`Conversation::open`], com o dialeto dado.
    pub fn open_with(
        mut dialect: Box<dyn Dialect>,
        launch: &Launch,
        mut sink: impl FnMut(Event) + Send + 'static,
    ) -> Result<Self, AcpError> {
        let (inputs, received) = mpsc::channel();
        let (from_agent, at_end) = (inputs.clone(), inputs.clone());
        let mut wire = Wire::open(
            launch,
            |name| std::env::var_os(name),
            move |message| from_agent.send(Input::Agent(message)).is_ok(),
            move || {
                let _ = at_end.send(Input::Ended);
            },
        )?;
        let worker = thread::Builder::new()
            .name("clt-conversa".to_string())
            .spawn(move || {
                let mut out = Out::default();
                dialect.start(&mut out);
                loop {
                    let mut lost = false;
                    for message in out.send.drain(..) {
                        lost |= wire.send(&message).is_err();
                    }
                    let mut closed = false;
                    for event in out.events.drain(..) {
                        closed |= matches!(event, Event::Closed(_));
                        sink(event);
                    }
                    if closed {
                        break;
                    }
                    if lost {
                        sink(Event::Closed(
                            crate::tr!(
                                "the agent closed the connection",
                                "o agente encerrou a conexão"
                            )
                            .to_string(),
                        ));
                        break;
                    }
                    match received.recv() {
                        Ok(Input::Agent(message)) => dialect.on_agent(&message, &mut out),
                        Ok(Input::Command(command)) => dialect.on_command(command, &mut out),
                        Ok(Input::Ended) => {
                            sink(Event::Closed(
                                crate::tr!("the agent exited", "o agente encerrou").to_string(),
                            ));
                            break;
                        }
                        Ok(Input::Close) | Err(_) => break,
                    }
                }
                // Soltar o fio encerra o processo.
                drop(wire);
            })
            .map_err(|source| AcpError::Spawn {
                program: launch.program.display().to_string(),
                source,
            })?;
        Ok(Self {
            inputs,
            worker: Some(worker),
        })
    }

    /// Faz um pedido. O resultado vem pelos eventos.
    pub fn send(&self, command: Command) {
        // Sem quem receba, a conversa já acabou e o evento disso já saiu.
        let _ = self.inputs.send(Input::Command(command));
    }
}

impl Drop for Conversation {
    fn drop(&mut self) {
        let _ = self.inputs.send(Input::Close);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open() -> Open {
        Open {
            cwd: PathBuf::from("/projeto"),
            resume: None,
        }
    }

    fn reply(id: u64, result: Value) -> Value {
        json!({"jsonrpc": "2.0", "id": id, "result": result})
    }

    /// Leva o dialeto até a conversa aberta e devolve o que ele escreveu.
    fn opened(dialect: &mut dyn Dialect, session: Value) -> Vec<Value> {
        let mut out = Out::default();
        dialect.start(&mut out);
        dialect.on_agent(&reply(1, json!({"protocolVersion": 1})), &mut out);
        dialect.on_agent(&reply(2, session), &mut out);
        // O Codex ainda pergunta os modelos antes de dar a conversa por
        // aberta; para o ACP, esta resposta não é de pedido nenhum.
        let effort = |level: &str| json!({"reasoningEffort": level});
        let models = json!({"data": [
            {"model": "m1", "displayName": "Modelo 1", "defaultReasoningEffort": "medium",
             "supportedReasoningEfforts": [effort("low"), effort("medium"), effort("high")]},
            {"model": "m2", "displayName": "Modelo 2", "defaultReasoningEffort": "low",
             "supportedReasoningEfforts": [effort("low")]},
            {"model": "m3", "hidden": true},
        ]});
        dialect.on_agent(&reply(3, models), &mut out);
        assert!(
            matches!(out.events.last(), Some(Event::Ready { .. })),
            "{:?}",
            out.events
        );
        out.send
    }

    #[test]
    fn acp_offers_the_agent_no_files_and_no_terminals() {
        let mut out = Out::default();
        AcpDialect::new(open()).start(&mut out);
        let params = &out.send[0]["params"];
        assert_eq!(out.send[0]["method"], "initialize");
        assert_eq!(params["protocolVersion"], 1);
        assert_eq!(params["clientCapabilities"]["terminal"], false);
        assert_eq!(params["clientCapabilities"]["fs"]["writeTextFile"], false);
    }

    #[test]
    fn codex_is_opened_with_the_users_own_approval_settings() {
        let mut dialect = CodexDialect::new(open());
        let sent = opened(&mut dialect, json!({"thread": {"id": "t1"}}));
        assert_eq!(sent[1]["method"], "initialized");
        // Só o diretório: nada que afrouxe (ou mude) as aprovações.
        assert_eq!(sent[2]["method"], "thread/start");
        assert_eq!(sent[2]["params"], json!({"cwd": "/projeto"}));
    }

    #[test]
    fn a_request_nobody_answers_is_refused_not_ignored() {
        for dialect in [
            &mut AcpDialect::new(open()) as &mut dyn Dialect,
            &mut CodexDialect::new(open()),
        ] {
            opened(dialect, json!({"sessionId": "s1", "thread": {"id": "t1"}}));
            let mut out = Out::default();
            let request =
                json!({"jsonrpc": "2.0", "id": "x", "method": "fs/write_text_file", "params": {}});
            dialect.on_agent(&request, &mut out);
            assert_eq!(out.send.len(), 1);
            assert_eq!(out.send[0]["id"], "x");
            assert_eq!(out.send[0]["error"]["code"], -32601);
            assert!(out.events.is_empty());
        }
    }

    #[test]
    fn codex_waits_for_the_turn_to_exist_before_interrupting_it() {
        let mut dialect = CodexDialect::new(open());
        opened(&mut dialect, json!({"thread": {"id": "t1"}}));
        let mut out = Out::default();
        dialect.on_command(Command::Prompt("oi".into()), &mut out);
        assert_eq!(out.send[0]["method"], "turn/start");
        assert_eq!(out.send[0]["params"]["input"][0]["text"], "oi");

        // Antes de o Codex dizer qual é o turno, o pedido fica guardado.
        let mut early = Out::default();
        dialect.on_command(Command::Cancel, &mut early);
        assert!(early.send.is_empty() && early.events.is_empty());

        // Dito o turno, a interrupção segue sozinha.
        let mut out = Out::default();
        dialect.on_agent(&reply(4, json!({"turn": {"id": "turno-9"}})), &mut out);
        assert_eq!(out.send[0]["method"], "turn/interrupt");
        assert_eq!(
            out.send[0]["params"],
            json!({"threadId": "t1", "turnId": "turno-9"})
        );
    }

    #[test]
    fn acp_answers_a_permission_with_the_option_the_agent_named() {
        let mut dialect = AcpDialect::new(open());
        opened(&mut dialect, json!({"sessionId": "s1"}));
        let mut out = Out::default();
        dialect.on_command(Command::Prompt("oi".into()), &mut out);
        let request = json!({"jsonrpc": "2.0", "id": 77, "method": "session/request_permission", "params": {
            "toolCall": {"toolCallId": "t", "title": "rm -rf alvo"},
            "options": [
                {"optionId": "a", "kind": "allow_once"},
                {"optionId": "b", "kind": "allow_once"},
                {"optionId": "c", "kind": "reject_always"},
                {"optionId": "d", "kind": "coisa_nova"}]}});
        let mut out = Out::default();
        dialect.on_agent(&request, &mut out);
        assert_eq!(
            out.events,
            [Event::Approval {
                id: 1,
                title: "rm -rf alvo".into(),
                choices: vec![Choice::AllowOnce, Choice::DenyAlways],
            }]
        );
        let mut out = Out::default();
        dialect.on_command(
            Command::Answer {
                id: 1,
                choice: Choice::DenyAlways,
            },
            &mut out,
        );
        assert_eq!(
            out.send,
            [json!({"jsonrpc": "2.0", "id": 77,
                    "result": {"outcome": {"outcome": "selected", "optionId": "c"}}})]
        );
    }

    #[test]
    fn output_loses_its_fence_and_keeps_its_end() {
        assert_eq!(
            output("```console\num\ntrês\n```"),
            Some(Detail::Output("um\ntrês".into()))
        );
        assert_eq!(
            output("sem cerca\n"),
            Some(Detail::Output("sem cerca".into()))
        );
        assert_eq!(output("  \n"), None);
        // Caracteres de controle não passam; de uma saída longa fica o fim.
        assert_eq!(
            output("a\u{1b}[31mb\tc"),
            Some(Detail::Output("a [31mb c".into()))
        );
        let long: String = (0..500).map(|n| format!("linha {n}\n")).collect();
        let Some(Detail::Output(kept)) = output(&long) else {
            panic!("saída");
        };
        assert_eq!(kept.lines().count(), MAX_OUTPUT_LINES);
        assert_eq!(kept.lines().last(), Some("linha 499"));
    }

    #[test]
    fn a_diff_comes_from_two_texts_or_from_the_unified_format() {
        let lines = |detail: Detail| match detail {
            Detail::Diff { lines, .. } => lines
                .into_iter()
                .map(|(sign, text)| {
                    let mark = match sign {
                        Sign::Same => ' ',
                        Sign::Added => '+',
                        Sign::Removed => '-',
                    };
                    format!("{mark}{text}")
                })
                .collect::<Vec<_>>(),
            Detail::Output(_) => panic!("diff"),
        };
        assert_eq!(
            lines(diff_texts(
                "a".into(),
                "um\ndois\nquatro",
                "um\ntrês\nquatro\ncinco"
            )),
            [" um", "-dois", "+três", " quatro", "+cinco"]
        );
        // Um arquivo novo é todo acrescentado; um apagado, todo retirado.
        assert_eq!(
            lines(diff_texts("a".into(), "", "um\ndois\n")),
            ["+um", "+dois"]
        );
        assert_eq!(lines(diff_texts("a".into(), "um\n", "")), ["-um"]);
        assert_eq!(
            lines(diff_unified(
                "a".into(),
                "@@ -1,2 +1,2 @@\n um\n-dois\n+três\n"
            )),
            [" um", "-dois", "+três"]
        );
        // Fora do diretório de trabalho, o caminho fica inteiro.
        let cwd = std::path::Path::new("/projeto");
        assert_eq!(shown_path("/projeto/src/a.rs", cwd), "src/a.rs");
        assert_eq!(shown_path("/outro/a.rs", cwd), "/outro/a.rs");
    }

    #[test]
    fn codex_names_a_change_by_its_files_and_asks_approval_for_that() {
        let mut dialect = CodexDialect::new(open());
        opened(&mut dialect, json!({"thread": {"id": "t1"}}));
        let mut out = Out::default();
        dialect.on_command(Command::Prompt("crie".into()), &mut out);
        let item = json!({"type": "fileChange", "id": "f1", "status": "inProgress", "changes": [
            {"path": "/projeto/nota.txt", "kind": {"type": "add"}, "diff": "um\ndois\n"},
            {"path": "/projeto/velho.txt", "kind": {"type": "delete"}, "diff": "x\n"}]});
        let mut out = Out::default();
        dialect.on_agent(
            &json!({"method": "item/started", "params": {"item": item}}),
            &mut out,
        );
        // O pedido de aprovação só cita o item: o título vem do que se sabe dele.
        dialect.on_agent(
            &json!({"id": 9, "method": "item/fileChange/requestApproval",
                    "params": {"itemId": "f1", "reason": null}}),
            &mut out,
        );
        let [
            Event::Tool { title, detail, .. },
            Event::Approval { title: asked, .. },
        ] = out.events.as_slice()
        else {
            panic!("{:?}", out.events);
        };
        assert_eq!(title, "alterar nota.txt, velho.txt");
        assert_eq!(asked, title);
        assert_eq!(
            detail,
            &[
                Detail::Diff {
                    path: "nota.txt".into(),
                    lines: vec![(Sign::Added, "um".into()), (Sign::Added, "dois".into())],
                },
                Detail::Diff {
                    path: "velho.txt".into(),
                    lines: vec![(Sign::Removed, "x".into())],
                },
            ]
        );
    }

    fn setting(id: &str, kind: SettingKind, current: &str, choices: &[(&str, &str)]) -> Setting {
        Setting {
            id: id.into(),
            name: id.into(),
            kind,
            current: current.into(),
            choices: choices
                .iter()
                .map(|(value, name)| ((*value).to_string(), (*name).to_string()))
                .collect(),
        }
    }

    #[test]
    fn acp_offers_what_the_agent_announces_and_changes_it_by_request() {
        let options = |model: &str| {
            json!([
                {"id": "model", "name": "model", "category": "model", "type": "select",
                 "currentValue": model, "options": [
                    {"value": "a", "name": "Modelo A"},
                    // As escolhas também vêm em grupos.
                    {"name": "Outros", "options": [{"value": "b", "name": "Modelo B"}]}]},
                {"id": "mode", "name": "mode", "category": "mode", "type": "select",
                 "currentValue": "plan", "options": [{"value": "plan", "name": "Plan"},
                                                      {"value": "default", "name": "Manual"}]},
                // O que não é uma escolha entre valores fica de fora.
                {"id": "x", "name": "x", "type": "boolean", "currentValue": true},
            ])
        };
        let model = |current: &str| {
            setting(
                "model",
                SettingKind::Model,
                current,
                &[("a", "Modelo A"), ("b", "Modelo B")],
            )
        };
        let mode = |current: &str| {
            setting(
                "mode",
                SettingKind::Mode,
                current,
                &[("plan", "Plan"), ("default", "Manual")],
            )
        };

        let mut dialect = AcpDialect::new(open());
        let mut out = Out::default();
        dialect.start(&mut out);
        dialect.on_agent(&reply(1, json!({"protocolVersion": 1})), &mut out);
        dialect.on_agent(
            &reply(2, json!({"sessionId": "s1", "configOptions": options("a")})),
            &mut out,
        );
        // Os ajustes chegam antes de a conversa se dizer aberta.
        assert_eq!(
            out.events,
            [
                Event::Settings(vec![model("a"), mode("plan")]),
                Event::Ready {
                    session: "s1".into(),
                    restored: false
                },
            ]
        );

        let mut out = Out::default();
        let set = || Command::Set {
            id: "model".into(),
            value: "b".into(),
        };
        dialect.on_command(set(), &mut out);
        assert_eq!(out.send[0]["method"], "session/set_config_option");
        assert_eq!(
            out.send[0]["params"],
            json!({"sessionId": "s1", "configId": "model", "value": "b"})
        );
        // Só a resposta do agente muda o que vale.
        assert!(out.events.is_empty());
        dialect.on_agent(&reply(3, json!({"configOptions": options("b")})), &mut out);
        assert_eq!(
            out.events,
            [Event::Settings(vec![model("b"), mode("plan")])]
        );

        // Uma recusa do agente é dita, e nada muda.
        let mut out = Out::default();
        dialect.on_command(set(), &mut out);
        let refused = json!({"jsonrpc": "2.0", "id": 4, "error": {"code": -32602, "message": "modelo desconhecido"}});
        dialect.on_agent(&refused, &mut out);
        assert_eq!(out.events, [Event::Rejected("modelo desconhecido".into())]);

        // O agente troca de modo sozinho, ou reanuncia tudo.
        let update = |update: Value| json!({"jsonrpc": "2.0", "method": "session/update", "params": {"update": update}});
        let mut out = Out::default();
        dialect.on_agent(
            &update(json!({"sessionUpdate": "current_mode_update", "currentModeId": "default"})),
            &mut out,
        );
        assert_eq!(
            out.events,
            [Event::Settings(vec![model("b"), mode("default")])]
        );
        let mut out = Out::default();
        dialect.on_agent(
            &update(
                json!({"sessionUpdate": "config_option_update", "configOptions": options("a")}),
            ),
            &mut out,
        );
        assert_eq!(
            out.events,
            [Event::Settings(vec![model("a"), mode("plan")])]
        );

        // Durante um turno, nada se troca.
        let mut out = Out::default();
        dialect.on_command(Command::Prompt("oi".into()), &mut out);
        let mut out = Out::default();
        dialect.on_command(set(), &mut out);
        assert!(out.send.is_empty());
        assert!(matches!(out.events.as_slice(), [Event::Rejected(_)]));
    }

    #[test]
    fn codex_settings_come_from_its_models_and_travel_with_the_next_turn() {
        let mut dialect = CodexDialect::new(open());
        let mut out = Out::default();
        dialect.start(&mut out);
        dialect.on_agent(&reply(1, json!({})), &mut out);
        let started = json!({"thread": {"id": "t1"}, "model": "m1", "reasoningEffort": null,
                             "sandbox": {"type": "readOnly"}});
        dialect.on_agent(&reply(2, started), &mut out);
        // A conversa só abre com a lista de modelos em mãos.
        assert!(out.events.is_empty());
        assert_eq!(
            out.send.last().map(|sent| &sent["method"]),
            Some(&json!("model/list"))
        );
        let effort = |level: &str| json!({"reasoningEffort": level});
        let models = json!({"data": [
            {"model": "m1", "displayName": "Modelo 1", "defaultReasoningEffort": "medium",
             "supportedReasoningEfforts": [effort("low"), effort("medium"), effort("high")]},
            {"model": "m2", "displayName": "Modelo 2", "defaultReasoningEffort": "low",
             "supportedReasoningEfforts": [effort("low")]},
            {"model": "m3", "hidden": true}]});
        let mut out = Out::default();
        dialect.on_agent(&reply(3, models), &mut out);
        let model = |current: &str| {
            setting(
                "model",
                SettingKind::Model,
                current,
                &[("m1", "Modelo 1"), ("m2", "Modelo 2")],
            )
        };
        let modes = [
            ("read-only", "Somente leitura"),
            ("workspace-write", "Escrever no projeto"),
        ];
        let named = |mut setting: Setting, name: &str| {
            setting.name = name.into();
            setting
        };
        let all = |current_model: &str, effort: &str, efforts: &[(&str, &str)], mode: &str| {
            Event::Settings(vec![
                named(model(current_model), "Modelo"),
                named(
                    setting("effort", SettingKind::Effort, effort, efforts),
                    "Esforço",
                ),
                named(setting("mode", SettingKind::Mode, mode, &modes), "Modo"),
            ])
        };
        let three = [("low", "low"), ("medium", "medium"), ("high", "high")];
        // Sem esforço dito, vale o padrão do modelo.
        assert_eq!(
            out.events,
            [
                all("m1", "medium", &three, "read-only"),
                Event::Ready {
                    session: "t1".into(),
                    restored: false
                },
            ]
        );

        let set = |id: &str, value: &str| Command::Set {
            id: id.into(),
            value: value.into(),
        };
        let mut out = Out::default();
        dialect.on_command(set("effort", "high"), &mut out);
        // O modelo novo não aceita o esforço: volta ao padrão dele.
        dialect.on_command(set("model", "m2"), &mut out);
        dialect.on_command(set("mode", "workspace-write"), &mut out);
        assert!(out.send.is_empty(), "nada vai ao Codex antes do turno");
        assert_eq!(
            out.events.last(),
            Some(&all("m2", "low", &[("low", "low")], "workspace-write"))
        );

        // O que o CLT não oferece não se escolhe.
        for (id, value) in [
            ("mode", "danger-full-access"),
            ("model", "m3"),
            ("effort", "high"),
            ("x", "y"),
        ] {
            let mut out = Out::default();
            dialect.on_command(set(id, value), &mut out);
            assert!(
                matches!(out.events.as_slice(), [Event::Rejected(_)]),
                "{id} {value}"
            );
        }

        let mut out = Out::default();
        dialect.on_command(Command::Prompt("oi".into()), &mut out);
        assert_eq!(
            out.send[0]["params"],
            json!({"threadId": "t1", "input": [{"type": "text", "text": "oi"}],
                   "model": "m2", "effort": "low", "sandboxPolicy": {"type": "workspaceWrite"}})
        );
        // O Codex guarda a escolha: o turno seguinte não a repete.
        dialect.on_agent(
            &json!({"method": "turn/completed", "params": {"turn": {"status": "completed"}}}),
            &mut out,
        );
        let mut out = Out::default();
        dialect.on_command(Command::Prompt("de novo".into()), &mut out);
        assert_eq!(
            out.send[0]["params"],
            json!({"threadId": "t1", "input": [{"type": "text", "text": "de novo"}]})
        );
    }

    #[test]
    fn codex_shows_the_users_own_sandbox_without_offering_it_and_opens_without_models() {
        let mut dialect = CodexDialect::new(open());
        let mut out = Out::default();
        dialect.start(&mut out);
        dialect.on_agent(&reply(1, json!({})), &mut out);
        let started =
            json!({"thread": {"id": "t1"}, "model": "m9", "sandbox": {"type": "dangerFullAccess"}});
        dialect.on_agent(&reply(2, started), &mut out);
        let mut out = Out::default();
        let failed =
            json!({"jsonrpc": "2.0", "id": 3, "error": {"code": -32601, "message": "sem lista"}});
        dialect.on_agent(&failed, &mut out);
        let [Event::Settings(settings), Event::Ready { .. }] = out.events.as_slice() else {
            panic!("{:?}", out.events);
        };
        // Sem a lista: o modelo em uso e o modo; o esforço não se oferece.
        let kinds: Vec<SettingKind> = settings.iter().map(|setting| setting.kind).collect();
        assert_eq!(kinds, [SettingKind::Model, SettingKind::Mode]);
        assert_eq!(settings[0].choices, [("m9".to_string(), "m9".to_string())]);
        assert_eq!(settings[1].current, "dangerFullAccess");
        // O acesso total aparece como o que vale, e continua fora das trocas.
        let mut out = Out::default();
        dialect.on_command(
            Command::Set {
                id: "mode".into(),
                value: "dangerFullAccess".into(),
            },
            &mut out,
        );
        assert!(matches!(out.events.as_slice(), [Event::Rejected(_)]));
    }

    #[test]
    fn nothing_is_sent_before_the_conversation_is_open() {
        let mut dialect = AcpDialect::new(open());
        let mut out = Out::default();
        dialect.start(&mut out);
        let mut out = Out::default();
        dialect.on_command(Command::Prompt("oi".into()), &mut out);
        dialect.on_command(Command::Cancel, &mut out);
        assert!(out.send.is_empty());
        assert_eq!(
            out.events,
            [Event::Rejected("a conversa ainda está abrindo".into())]
        );
    }
}
