//! A conversa com o Claude Code pelo próprio `claude`, sem adaptador: o
//! modo de impressão com entrada e saída em JSON, uma mensagem por linha
//! (`-p --input-format stream-json --output-format stream-json`), que é o
//! que o SDK oficial usa por baixo. Não é ACP nem JSON-RPC: os pedidos de
//! controle vão e voltam como `control_request` e `control_response`
//! ([ADR-120](../../docs/DECISIONS.md#adr-120)).
//!
//! O CLT não passa opção que reduza as confirmações: os pedidos de
//! permissão vêm para quem conversa (`--permission-prompts host`).

use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

use super::chat::{
    Choice, Command, Core, Detail, Dialect, Event, Open, Out, Phase, Setting, SettingKind, Stop,
    ToolStatus, diff_texts, output, shown_path,
};
use crate::agents::usage::clean;

/// Os argumentos com que o `claude` é aberto para conversar.
pub const ARGS: [&str; 11] = [
    "-p",
    "--input-format",
    "stream-json",
    "--output-format",
    "stream-json",
    "--verbose",
    "--include-partial-messages",
    "--permission-prompts",
    "host",
    // Como o SDK oficial: os pedidos de permissão vêm pela saída padrão,
    // como `control_request`. Sem isto, o que pediria permissão é recusado.
    "--permission-prompt-tool",
    "stdio",
];

/// Os modos que o CLT oferece. Os que dispensam todas as confirmações
/// (`bypassPermissions`, `dontAsk`) não são oferecidos: se um deles é o que
/// o usuário tem configurado, aparece como o que vale, sem virar escolha.
const MODES: [(&str, crate::i18n::Text); 4] = [
    ("default", crate::tx!("Ask first", "Perguntar antes")),
    ("acceptEdits", crate::tx!("Accept edits", "Aceitar edições")),
    ("plan", crate::tx!("Plan", "Plano")),
    ("auto", crate::tx!("Automatic", "Automático")),
];

/// O que se espera de cada pedido de controle.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Asked {
    Initialize,
    /// O que vale agora (modelo e esforço).
    Settings,
    /// A troca do ajuste `id` para `value`.
    Set {
        id: String,
        value: String,
    },
    Interrupt,
}

struct Model {
    value: String,
    name: String,
    resolved: String,
    efforts: Vec<String>,
}

pub struct ClaudeDialect {
    core: Core,
    next: u64,
    asked: HashMap<String, Asked>,
    models: Vec<Model>,
    model: String,
    effort: String,
    mode: String,
    /// Tamanho da janela do modelo, quando o agente já o informou.
    window: Option<u64>,
    /// Os tokens em contexto da última mensagem do agente.
    used: Option<u64>,
    /// As ferramentas vistas, e se cada uma já mostra um diff.
    tools: HashSet<String>,
    diffs: HashSet<String>,
    /// O texto da resposta em andamento chegou em pedaços.
    streamed: bool,
    /// O usuário pediu a interrupção do turno.
    cancelling: bool,
}

impl ClaudeDialect {
    pub fn new(open: Open) -> Self {
        Self {
            core: Core::new(open),
            next: 0,
            asked: HashMap::new(),
            models: Vec::new(),
            model: String::new(),
            effort: String::new(),
            mode: String::new(),
            window: None,
            used: None,
            tools: HashSet::new(),
            diffs: HashSet::new(),
            streamed: false,
            cancelling: false,
        }
    }

    fn control(&mut self, what: Asked, request: Value, out: &mut Out) {
        self.next += 1;
        let id = format!("clt-{}", self.next);
        out.send
            .push(json!({"type": "control_request", "request_id": id, "request": request}));
        self.asked.insert(id, what);
    }

    /// O modelo em uso, entre os oferecidos.
    fn current_model(&self) -> Option<&Model> {
        self.models
            .iter()
            .find(|model| model.value == self.model)
            .or_else(|| self.models.iter().find(|model| model.value == "default"))
    }

    /// O nome de um modelo. O `default` é um apelido do CLI: aparece como o
    /// modelo que ele é.
    fn shown_name(&self, model: &Model) -> String {
        if model.value != "default" || model.resolved.is_empty() {
            return model.name.clone();
        }
        self.models
            .iter()
            .find(|other| other.value != "default" && other.resolved == model.resolved)
            .map_or_else(|| model.resolved.clone(), |other| other.name.clone())
    }

    fn settings(&self) -> Vec<Setting> {
        let mut settings = Vec::new();
        if !self.models.is_empty() {
            settings.push(Setting {
                id: "model".into(),
                name: crate::tr!("Model", "Modelo").into(),
                kind: SettingKind::Model,
                current: self.model.clone(),
                choices: self
                    .models
                    .iter()
                    .map(|model| (model.value.clone(), self.shown_name(model)))
                    .collect(),
            });
        }
        let efforts = self
            .current_model()
            .map(|model| model.efforts.as_slice())
            .unwrap_or_default();
        if !efforts.is_empty() {
            settings.push(Setting {
                id: "effort".into(),
                name: crate::tr!("Effort", "Esforço").into(),
                kind: SettingKind::Effort,
                current: self.effort.clone(),
                choices: efforts
                    .iter()
                    .map(|level| (level.clone(), level.clone()))
                    .collect(),
            });
        }
        settings.push(Setting {
            id: "mode".into(),
            name: crate::tr!("Mode", "Modo").into(),
            kind: SettingKind::Mode,
            current: self.mode.clone(),
            choices: MODES
                .iter()
                .map(|(value, name)| (value.to_string(), name.to_string()))
                .collect(),
        });
        settings
    }

    fn initialized(&mut self, response: &Value, out: &mut Out) {
        // A conversa só segue pela assinatura do usuário: com chave de API
        // ou outro provedor, o CLT para antes de qualquer prompt.
        let account = &response["account"];
        let subscribed = account["subscriptionType"]
            .as_str()
            .is_some_and(|plan| !plan.trim().is_empty());
        let provider = account["apiProvider"].as_str().unwrap_or("firstParty");
        if !subscribed || provider != "firstParty" {
            self.core.fail(
                crate::tr!(
                    "claude is not using a subscription (API key sign-in or another \
                     provider): CLT does not chat this way",
                    "o claude não está usando uma assinatura (login por chave de API ou outro \
                     provedor): o CLT não conversa assim"
                )
                .to_string(),
                out,
            );
            return;
        }
        self.models = response["models"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|model| {
                let value = model["value"].as_str()?.to_string();
                Some(Model {
                    name: clean(model["displayName"].as_str().unwrap_or(&value), 60),
                    resolved: model["resolvedModel"].as_str().unwrap_or("").to_string(),
                    efforts: model["supportedEffortLevels"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|level| level.as_str().map(str::to_string))
                        .collect(),
                    value,
                })
            })
            .collect();
        self.mode = response["current_permission_mode"]
            .as_str()
            .unwrap_or("default")
            .to_string();
        let commands: Vec<String> = response["commands"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|command| command["name"].as_str().map(str::to_string))
            .collect();
        if !commands.is_empty() {
            out.event(Event::Commands(commands));
        }
        self.control(Asked::Settings, json!({"subtype": "get_settings"}), out);
    }

    /// O que vale agora chegou: anuncia e, na abertura, libera a conversa.
    fn told(&mut self, response: &Value, out: &mut Out) {
        let chosen = response["effective"]["model"].as_str().unwrap_or("default");
        let resolved = response["applied"]["model"].as_str().unwrap_or("");
        self.model = self
            .models
            .iter()
            .find(|model| model.value == chosen)
            .or_else(|| {
                self.models
                    .iter()
                    .find(|model| !resolved.is_empty() && model.resolved == resolved)
            })
            .map(|model| model.value.clone())
            .unwrap_or_else(|| chosen.to_string());
        if let Some(effort) = response["applied"]["effort"].as_str() {
            self.effort = effort.to_string();
        }
        out.event(Event::Settings(self.settings()));
        self.ready(out);
    }

    fn ready(&mut self, out: &mut Out) {
        if self.core.phase == Phase::Opening {
            self.core.phase = Phase::Idle;
            out.event(Event::Ready {
                session: self.core.session.clone(),
                restored: self.core.open.resume.is_some(),
            });
        }
    }

    /// O título e o tipo de uma ferramenta, e o diff dela quando é uma
    /// edição.
    fn tool(&self, name: &str, input: &Value) -> (String, &'static str, Vec<Detail>) {
        let cwd = &self.core.open.cwd;
        let path = || {
            let path = input["file_path"]
                .as_str()
                .or(input["path"].as_str())
                .or(input["notebook_path"].as_str())
                .unwrap_or("");
            shown_path(path, cwd)
        };
        let first_line = |text: &str| text.lines().next().unwrap_or("").to_string();
        match name {
            "Bash" => (
                first_line(
                    input["command"]
                        .as_str()
                        .unwrap_or(crate::tr!("command", "comando")),
                ),
                "execute",
                Vec::new(),
            ),
            "Read" => (crate::trf!("Read {}", "Ler {}", path()), "read", Vec::new()),
            "Edit" => {
                let diff = diff_texts(
                    path(),
                    input["old_string"].as_str().unwrap_or(""),
                    input["new_string"].as_str().unwrap_or(""),
                );
                (
                    crate::trf!("Edit {}", "Editar {}", path()),
                    "edit",
                    vec![diff],
                )
            }
            "Write" => {
                let diff = diff_texts(path(), "", input["content"].as_str().unwrap_or(""));
                (
                    crate::trf!("Write {}", "Escrever {}", path()),
                    "edit",
                    vec![diff],
                )
            }
            "MultiEdit" | "NotebookEdit" => (
                crate::trf!("Edit {}", "Editar {}", path()),
                "edit",
                Vec::new(),
            ),
            "Grep" | "Glob" => (
                crate::trf!(
                    "Search {}",
                    "Buscar {}",
                    input["pattern"].as_str().unwrap_or("")
                ),
                "search",
                Vec::new(),
            ),
            other => {
                let about = input["description"]
                    .as_str()
                    .or(input["prompt"].as_str())
                    .or(input["query"].as_str())
                    .or(input["url"].as_str())
                    .map(first_line)
                    .filter(|about| !about.is_empty());
                let title = match about {
                    Some(about) => format!("{other}: {about}"),
                    None => other.to_string(),
                };
                (title, "other", Vec::new())
            }
        }
    }

    /// Uma mensagem inteira do agente: o texto (se não veio em pedaços) e
    /// as ferramentas que ele começa a usar.
    fn assistant(&mut self, message: &Value, out: &mut Out) {
        for block in message["content"].as_array().into_iter().flatten() {
            match block["type"].as_str() {
                Some("text") if !self.streamed => {
                    if let Some(text) = block["text"].as_str().filter(|text| !text.is_empty()) {
                        out.event(Event::Message(text.to_string()));
                    }
                }
                Some("thinking") if !self.streamed => {
                    if let Some(text) = block["thinking"].as_str().filter(|text| !text.is_empty()) {
                        out.event(Event::Thought(text.to_string()));
                    }
                }
                Some("tool_use") => {
                    let Some(id) = block["id"].as_str() else {
                        continue;
                    };
                    let name = block["name"]
                        .as_str()
                        .unwrap_or(crate::tr!("tool", "ferramenta"));
                    let (title, kind, detail) = self.tool(name, &block["input"]);
                    if !self.tools.insert(id.to_string()) {
                        continue;
                    }
                    if !detail.is_empty() {
                        self.diffs.insert(id.to_string());
                    }
                    out.event(Event::Tool {
                        id: id.to_string(),
                        title: clean(&title, 200),
                        kind: kind.to_string(),
                        status: ToolStatus::Running,
                        detail,
                    });
                }
                _ => {}
            }
        }
        self.streamed = false;
        let usage = &message["usage"];
        let used: u64 = [
            "input_tokens",
            "cache_creation_input_tokens",
            "cache_read_input_tokens",
            "output_tokens",
        ]
        .iter()
        .filter_map(|field| usage[*field].as_u64())
        .sum();
        if used > 0 {
            self.used = Some(used);
            out.event(Event::Usage {
                used: Some(used),
                window: self.window,
            });
        }
    }

    /// O resultado das ferramentas, que chega como mensagem do usuário.
    fn results(&mut self, message: &Value, out: &mut Out) {
        for block in message["content"].as_array().into_iter().flatten() {
            if block["type"] != "tool_result" {
                continue;
            }
            let Some(id) = block["tool_use_id"]
                .as_str()
                .filter(|id| self.tools.contains(*id))
            else {
                continue;
            };
            let failed = block["is_error"].as_bool().unwrap_or(false);
            let text = match &block["content"] {
                Value::String(text) => text.clone(),
                Value::Array(parts) => parts
                    .iter()
                    .filter_map(|part| part["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("\n"),
                _ => String::new(),
            };
            // Uma edição já mostra o diff: o texto de confirmação não o
            // substitui, a menos que ela tenha falhado.
            let detail = if self.diffs.contains(id) && !failed {
                None
            } else {
                output(&text).map(|detail| vec![detail])
            };
            out.event(Event::ToolUpdate {
                id: id.to_string(),
                status: Some(if failed {
                    ToolStatus::Failed
                } else {
                    ToolStatus::Done
                }),
                title: None,
                detail,
            });
        }
    }

    fn permission(&mut self, id: &Value, request: &Value, out: &mut Out) {
        let input = &request["input"];
        let name = request["tool_name"]
            .as_str()
            .unwrap_or(crate::tr!("tool", "ferramenta"));
        let title = match request["title"].as_str().filter(|title| !title.is_empty()) {
            Some(title) => title.to_string(),
            None => self.tool(name, input).0,
        };
        let mut answers = vec![(
            Choice::AllowOnce,
            json!({"behavior": "allow", "updatedInput": input}),
        )];
        // "Sempre" só existe quando o agente diz que regra isso criaria.
        let suggestions = &request["permission_suggestions"];
        if suggestions
            .as_array()
            .is_some_and(|rules| !rules.is_empty())
        {
            answers.push((
                Choice::AllowAlways,
                json!({"behavior": "allow", "updatedInput": input,
                       "updatedPermissions": suggestions}),
            ));
        }
        answers.push((
            Choice::Deny,
            json!({"behavior": "deny", "message": crate::tr!("Denied by the user.", "Recusado pelo usuário.")}),
        ));
        self.core.approval(id, &title, answers, out);
    }

    fn result(&mut self, message: &Value, out: &mut Out) {
        if let Some(window) = message["modelUsage"]
            .as_object()
            .into_iter()
            .flat_map(|models| models.values())
            .filter_map(|model| model["contextWindow"].as_u64())
            .max()
        {
            // A janela só vem no fim do turno: o uso é dito de novo com ela.
            if self.window != Some(window) && self.used.is_some() {
                out.event(Event::Usage {
                    used: self.used,
                    window: Some(window),
                });
            }
            self.window = Some(window);
        }
        let said = || {
            clean(
                message["result"]
                    .as_str()
                    .unwrap_or(crate::tr!("the turn failed", "o turno falhou")),
                200,
            )
        };
        let failed = message["is_error"].as_bool().unwrap_or(false);
        let stop = match message["subtype"].as_str() {
            _ if std::mem::take(&mut self.cancelling) => Stop::Cancelled,
            Some("success") if message["stop_reason"] == "refusal" => Stop::Refused,
            Some("success") if !failed => Stop::Completed,
            Some("error_max_turns" | "error_max_budget_usd") => Stop::Limit,
            _ => Stop::Failed(said()),
        };
        self.streamed = false;
        self.core.end_turn(stop, out);
    }

    fn answered(&mut self, response: &Value, out: &mut Out) {
        let Some(asked) = response["request_id"]
            .as_str()
            .and_then(|id| self.asked.remove(id))
        else {
            return;
        };
        let error = (response["subtype"] != "success").then(|| {
            clean(
                response["error"]
                    .as_str()
                    .unwrap_or(crate::tr!("error", "erro")),
                200,
            )
        });
        match (asked, error) {
            (Asked::Initialize, Some(error)) => self.core.fail(error, out),
            (Asked::Initialize, None) => self.initialized(&response["response"], out),
            // Sem saber o que vale, a conversa abre mesmo assim.
            (Asked::Settings, Some(_)) => {
                out.event(Event::Settings(self.settings()));
                self.ready(out);
            }
            (Asked::Settings, None) => self.told(&response["response"], out),
            (Asked::Set { .. }, Some(error)) => out.event(Event::Rejected(error)),
            (Asked::Set { id, value }, None) => {
                match id.as_str() {
                    "model" => self.model = value,
                    "effort" => self.effort = value,
                    _ => self.mode = value,
                }
                // O modelo novo pode ter outro esforço: pergunta-se o que
                // vale, e a resposta anuncia os ajustes.
                self.control(Asked::Settings, json!({"subtype": "get_settings"}), out);
            }
            (Asked::Interrupt, _) => {}
        }
    }
}

impl Dialect for ClaudeDialect {
    fn start(&mut self, out: &mut Out) {
        self.control(
            Asked::Initialize,
            json!({"subtype": "initialize", "hooks": null}),
            out,
        );
    }

    fn on_agent(&mut self, message: &Value, out: &mut Out) {
        if self.core.phase == Phase::Closed {
            return;
        }
        if let Some(session) = message["session_id"].as_str().filter(|id| !id.is_empty())
            && self.core.session.is_empty()
        {
            self.core.session = session.to_string();
        }
        // O que um subagente diz fica dentro da ferramenta que o chamou.
        let nested = !message["parent_tool_use_id"].is_null();
        match message["type"].as_str() {
            Some("control_response") => self.answered(&message["response"], out),
            Some("control_request") => {
                let id = &message["request_id"];
                let request = &message["request"];
                if request["subtype"] == "can_use_tool" {
                    self.permission(id, request, out);
                } else {
                    out.send
                        .push(json!({"type": "control_response", "response": {
                        "subtype": "error", "request_id": id,
                        "error": "pedido não atendido pelo CLT"}}));
                }
            }
            // O agente desistiu de um pedido de permissão.
            Some("control_cancel_request") => {
                let id = &message["request_id"];
                let withdrawn: Vec<u64> = self
                    .core
                    .approvals
                    .iter()
                    .filter(|(_, (request, _))| request == id)
                    .map(|(approval, _)| *approval)
                    .collect();
                for approval in withdrawn {
                    self.core.approvals.remove(&approval);
                    out.event(Event::ApprovalWithdrawn { id: approval });
                }
            }
            Some("stream_event") if !nested => {
                let delta = &message["event"]["delta"];
                match delta["type"].as_str() {
                    Some("text_delta") => {
                        if let Some(text) = delta["text"].as_str().filter(|text| !text.is_empty()) {
                            self.streamed = true;
                            out.event(Event::Message(text.to_string()));
                        }
                    }
                    Some("thinking_delta") => {
                        if let Some(text) =
                            delta["thinking"].as_str().filter(|text| !text.is_empty())
                        {
                            self.streamed = true;
                            out.event(Event::Thought(text.to_string()));
                        }
                    }
                    _ => {}
                }
            }
            Some("assistant") if !nested => self.assistant(&message["message"], out),
            Some("user") if !nested => self.results(&message["message"], out),
            Some("result") => self.result(message, out),
            Some("system") => {
                // O agente pode mudar de modo sozinho (ao sair do plano).
                if let Some(mode) = message["permissionMode"]
                    .as_str()
                    .filter(|mode| *mode != self.mode && !self.mode.is_empty())
                {
                    self.mode = mode.to_string();
                    out.event(Event::Settings(self.settings()));
                }
            }
            _ => {}
        }
    }

    fn on_command(&mut self, command: Command, out: &mut Out) {
        match command {
            Command::Prompt(prompt) => {
                if self.core.may_prompt(out) {
                    self.core.phase = Phase::Turn(None);
                    self.streamed = false;
                    self.cancelling = false;
                    let mut content = vec![json!({"type": "text", "text": prompt.text})];
                    content.extend(prompt.images.iter().map(|image| {
                        json!({"type": "image", "source": {"type": "base64",
                            "media_type": image.mime, "data": image.data}})
                    }));
                    out.send.push(json!({"type": "user",
                        "message": {"role": "user", "content": content},
                        "parent_tool_use_id": null, "session_id": self.core.session}));
                }
            }
            Command::Cancel => {
                if matches!(self.core.phase, Phase::Turn(_)) && !self.cancelling {
                    self.cancelling = true;
                    self.control(Asked::Interrupt, json!({"subtype": "interrupt"}), out);
                }
            }
            Command::Answer { id, choice } => {
                if let Some((request, answer)) = self.core.answer(id, choice, out) {
                    out.send
                        .push(json!({"type": "control_response", "response": {
                        "subtype": "success", "request_id": request, "response": answer}}));
                }
            }
            Command::Set { id, value } => {
                if !self.core.may_set(out) {
                    return;
                }
                let offered = self
                    .settings()
                    .into_iter()
                    .find(|setting| setting.id == id)
                    .is_some_and(|setting| {
                        setting.choices.iter().any(|(choice, _)| *choice == value)
                    });
                if !offered {
                    out.event(Event::Rejected(crate::trf!(
                        "Claude Code does not offer {value} here",
                        "o Claude Code não oferece {value} aqui"
                    )));
                    return;
                }
                let request = match id.as_str() {
                    "model" => json!({"subtype": "set_model", "model": value}),
                    "effort" => json!({"subtype": "apply_flag_settings",
                        "settings": {"effortLevel": value}}),
                    _ => json!({"subtype": "set_permission_mode", "mode": value}),
                };
                self.control(Asked::Set { id, value }, request, out);
            }
        }
    }
}
