//! Agente fictício, para os testes: fala ACP ou, com `app_server`, o
//! protocolo do servidor do Codex. Responde à conta, à cota e à abertura de
//! conversa com dados fixos, sem rede e sem conta, e conduz turnos conforme
//! o texto do prompt: `aprovar` (pede aprovação para um comando), `demorar`
//! (responde até ser interrompido), `falhar`, `recusar` e `repita` (devolve
//! o texto que recebeu, com o que o CLT pôs antes do prompt); uma linha
//! `responda: <texto>` diz a resposta (com `\n` por quebra de linha); qualquer
//! outro texto recebe "pong" em dois pedaços.
//!
//! É acionado por `clt sim acp`.

use std::io::{self, BufRead, Write};
use std::path::PathBuf;

use clap::ValueEnum;
use serde_json::{Value, json};

/// Como o agente fictício informa a cota.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum FakeQuota {
    /// Informa sempre: um limite semanal e um saldo de créditos.
    Always,
    /// Só com uma sessão aberta: limite do plano e uso extra desativado.
    Session,
    /// Anuncia a cota, mas responde sem nenhum limite.
    Empty,
    /// Não anuncia a cota.
    None,
}

/// A resposta pedida na última linha `responda:` do prompt. Uma camada de
/// escape é desfeita: a resposta pode levar outra linha dessas, para o agente
/// que a receber.
fn scripted(said: &str) -> Option<String> {
    let line = said
        .lines()
        .rev()
        .find_map(|line| line.strip_prefix("responda: "))?;
    let mut answer = String::new();
    let mut chars = line.chars();
    while let Some(ch) = chars.next() {
        match (ch, ch == '\\') {
            (_, true) => match chars.next() {
                Some('n') => answer.push('\n'),
                Some(other) => answer.push(other),
                None => {}
            },
            (ch, false) => answer.push(ch),
        }
    }
    Some(answer)
}

#[derive(Clone, Debug)]
pub struct FakeOptions {
    pub plan: String,
    pub quota: FakeQuota,
    /// Percentual usado do limite informado.
    pub used: f64,
    /// Versão do protocolo que o agente diz falar.
    pub protocol: u64,
    /// Sem login.
    pub logged_out: bool,
    /// Faz um pedido ao cliente antes de responder ao `session/new`.
    pub asks: bool,
    /// Grava aqui os nomes das variáveis de ambiente que recebeu.
    pub env_out: Option<PathBuf>,
    /// Fala como o servidor do Codex (`codex app-server`), não como ACP.
    pub app_server: bool,
    /// No modo do Codex: o login é por chave de API.
    pub api_key: bool,
    /// Fala como o `claude` no modo de conversa por JSON.
    pub claude: bool,
}

/// Atende pedidos até a entrada fechar.
pub fn run(options: &FakeOptions) -> io::Result<i32> {
    if let Some(path) = &options.env_out {
        let mut names: Vec<String> = std::env::vars_os()
            .map(|(name, _)| name.to_string_lossy().into_owned())
            .collect();
        names.sort();
        std::fs::write(path, names.join("\n"))?;
    }
    if options.claude {
        return claude(options);
    }
    let (stdin, mut stdout) = (io::stdin(), io::stdout());
    let mut send = |message: Value| -> io::Result<()> {
        writeln!(stdout, "{message}")?;
        stdout.flush()
    };
    // Um aviso solto, que o cliente deve ignorar.
    send(Value::String("aviso que não é uma mensagem".into()))?;
    let mut session_open = false;
    // O que vale nos ajustes da conversa ACP: modelo, esforço e modo.
    let mut chosen = [
        "modelo-a".to_string(),
        "medium".to_string(),
        "default".to_string(),
    ];
    // O turno que ficou à espera: de uma aprovação ou de uma interrupção.
    let mut waiting: Option<Value> = None;
    let limits = |name: &str| {
        json!({"poolId": name, "label": "Plano", "state": "available", "meters": [
            {"meterId": "seven_day", "label": "Limite semanal", "usedPercent": options.used,
             "window": "P7D", "resetsAt": "2030-01-01T00:00:00Z"}]})
    };
    let update = |update: Value| {
        json!({"jsonrpc": "2.0", "method": "session/update",
               "params": {"sessionId": "sessao-ficticia", "update": update}})
    };
    let chunk = |kind: &str, text: &str| {
        update(json!({"sessionUpdate": kind, "content": {"type": "text", "text": text}}))
    };
    let note =
        |method: &str, params: Value| json!({"jsonrpc": "2.0", "method": method, "params": params});
    let ended = |status: &str| {
        let mut turn = json!({"id": "turno-1", "status": status});
        if status == "failed" {
            turn["error"] = json!({"message": "limite esgotado"});
        }
        note(
            "turn/completed",
            json!({"threadId": "conversa-ficticia", "turn": turn}),
        )
    };
    // Como o Codex: o comando vem com o shell em volta, e a saída no fim.
    let command = |status: &str| {
        let output = (status == "completed").then_some("ok\n");
        json!({"type": "commandExecution", "id": "cmd-1", "command": "/bin/sh -lc 'echo ok'",
               "commandActions": [{"type": "unknown", "command": "echo ok"}],
               "status": status, "aggregatedOutput": output})
    };
    // O diretório de trabalho pedido na abertura da conversa.
    let mut cwd = String::new();
    // O que os turnos disseram até aqui sobre modelo, esforço e sandbox.
    let mut given = [String::new(), String::new(), String::new()];
    for line in stdin.lock().lines() {
        let Ok(message) = serde_json::from_str::<Value>(&line?) else {
            continue;
        };
        let Some(method) = message["method"].as_str() else {
            // A resposta de quem conversa ao pedido de aprovação.
            if message["id"] != "aprovacao-1" {
                continue;
            }
            let Some(prompt) = waiting.take() else {
                continue;
            };
            if options.app_server {
                match message["result"]["decision"].as_str() {
                    Some("cancel") => send(ended("interrupted"))?,
                    decision => {
                        let allowed = matches!(decision, Some("accept" | "acceptForSession"));
                        let (status, said) = if allowed {
                            ("completed", "feito")
                        } else {
                            ("declined", "recusado")
                        };
                        send(note("item/completed", json!({"item": command(status)})))?;
                        send(note("item/agentMessage/delta", json!({"delta": said})))?;
                        send(ended("completed"))?;
                    }
                }
                continue;
            }
            let outcome = &message["result"]["outcome"];
            if outcome["outcome"] == "cancelled" {
                send(
                    json!({"jsonrpc": "2.0", "id": prompt, "result": {"stopReason": "cancelled"}}),
                )?;
                continue;
            }
            let allowed = matches!(outcome["optionId"].as_str(), Some("sim" | "sempre"));
            let (status, said) = if allowed {
                ("completed", "feito")
            } else {
                ("failed", "recusado")
            };
            send(update(
                json!({"sessionUpdate": "tool_call_update", "toolCallId": "ferramenta-1", "status": status,
                "content": if allowed {
                    json!([{"type": "content", "content": {"type": "text", "text": "```console\nok\n```"}}])
                } else {
                    Value::Null
                }}),
            ))?;
            send(chunk("agent_message_chunk", said))?;
            send(json!({"jsonrpc": "2.0", "id": prompt, "result": {"stopReason": "end_turn"}}))?;
            continue;
        };
        let Some(id) = message.get("id") else {
            // Notificações: só o cancelamento do ACP pede alguma coisa.
            if method == "session/cancel"
                && let Some(prompt) = waiting.take()
            {
                send(
                    json!({"jsonrpc": "2.0", "id": prompt, "result": {"stopReason": "cancelled"}}),
                )?;
            }
            continue;
        };
        if let Some(asked) = message["params"]["cwd"].as_str() {
            cwd = asked.to_string();
        }
        for (slot, field) in [
            &params_of(&message)["model"],
            &params_of(&message)["effort"],
            &params_of(&message)["sandboxPolicy"]["type"],
        ]
        .into_iter()
        .enumerate()
        {
            if let Some(value) = field.as_str().filter(|_| method == "turn/start") {
                given[slot] = value.to_string();
            }
        }
        let said = message["params"]["prompt"][0]["text"]
            .as_str()
            .or(message["params"]["input"][0]["text"].as_str())
            .unwrap_or("")
            .to_string();
        let seen =
            images_in(&message["params"]["prompt"]).max(images_in(&message["params"]["input"]));
        let result = match method {
            "initialize" if options.app_server => Ok(json!({"userAgent": "codex-ficticio"})),
            "account/read" if options.logged_out => Ok(json!({"account": null})),
            "account/read" if options.api_key => Ok(json!({"account": {"type": "apiKey"}})),
            "account/read" => Ok(json!({
                "account": {"type": "chatgpt", "email": "pessoa@example.com", "planType": options.plan},
                "userId": "user-ficticio",
            })),
            "account/rateLimits/read" => {
                let limit = json!({
                    "limitId": "codex", "limitName": null,
                    "primary": {"usedPercent": options.used, "windowDurationMins": 10080,
                                "resetsAt": 1_893_456_000},
                    "secondary": null,
                    "credits": {"hasCredits": true, "unlimited": false, "balance": "1234.4000"},
                });
                Ok(
                    json!({"rateLimits": limit, "rateLimitsByLimitId": {"codex": limit},
                          "accountId": "conta-ficticia"}),
                )
            }
            "thread/start" => Ok(
                json!({"thread": {"id": "conversa-ficticia", "turns": []}, "model": "modelo-ficticio",
                       "reasoningEffort": null, "sandbox": {"type": "readOnly", "networkAccess": false}}),
            ),
            "model/list" => {
                let efforts = |levels: &[&str]| -> Vec<Value> {
                    levels
                        .iter()
                        .map(|level| json!({"reasoningEffort": level, "description": ""}))
                        .collect()
                };
                Ok(json!({"nextCursor": null, "data": [
                    {"id": "modelo-ficticio", "model": "modelo-ficticio", "displayName": "Modelo Fictício",
                     "hidden": false, "isDefault": true, "defaultReasoningEffort": "medium",
                     "supportedReasoningEfforts": efforts(&["low", "medium", "high"])},
                    {"id": "modelo-b", "model": "modelo-b", "displayName": "Modelo B",
                     "hidden": false, "isDefault": false, "defaultReasoningEffort": "low",
                     "supportedReasoningEfforts": efforts(&["low", "medium"])},
                    {"id": "modelo-oculto", "model": "modelo-oculto", "displayName": "Oculto",
                     "hidden": true, "isDefault": false, "defaultReasoningEffort": "low",
                     "supportedReasoningEfforts": []},
                ]}))
            }
            "thread/resume" if message["params"]["threadId"] != "conversa-ficticia" => {
                Err(json!({"code": -32600, "message": "conversa não encontrada"}))
            }
            "thread/resume" => Ok(
                json!({"thread": {"id": "conversa-ficticia", "turns": [{"id": "turno-0", "items": [
                    {"type": "userMessage", "id": "u1", "content": [{"type": "text", "text": "olá"}]},
                    {"type": "reasoning", "id": "r1", "summary": [], "content": []},
                    {"type": "agentMessage", "id": "a1", "text": "oi"},
                    {"type": "commandExecution", "id": "c1", "command": "ls", "status": "completed"},
                ]}]}}),
            ),
            "turn/start" => {
                send(
                    json!({"jsonrpc": "2.0", "id": id, "result": {"turn": {"id": "turno-1", "status": "inProgress"}}}),
                )?;
                send(note("turn/started", json!({"turn": {"id": "turno-1"}})))?;
                if let Some(answer) = scripted(&said) {
                    send(note("item/agentMessage/delta", json!({"delta": answer})))?;
                    send(ended("completed"))?;
                } else if said.contains("repita") {
                    send(note("item/agentMessage/delta", json!({"delta": said})))?;
                    send(ended("completed"))?;
                } else if said.contains("aprovar") {
                    send(note("item/started", json!({"item": command("inProgress")})))?;
                    send(json!({"jsonrpc": "2.0", "id": "aprovacao-1",
                        "method": "item/commandExecution/requestApproval",
                        "params": {"threadId": "conversa-ficticia", "turnId": "turno-1", "itemId": "cmd-1",
                                   "command": "echo ok", "startedAtMs": 0}}))?;
                    waiting = Some(id.clone());
                } else if said.contains("demorar") {
                    send(note("item/agentMessage/delta", json!({"delta": "1\n"})))?;
                    waiting = Some(id.clone());
                } else if said.contains("ajustes") {
                    // O que os turnos pediram: só o que foi dito aparece.
                    let told = format!(
                        "model={} effort={} sandbox={}",
                        given[0], given[1], given[2]
                    );
                    send(note("item/agentMessage/delta", json!({"delta": told})))?;
                    send(ended("completed"))?;
                } else if said.contains("editar") {
                    let change = |status: &str| {
                        json!({"item": {"type": "fileChange", "id": "edit-1",
                        "status": status, "changes": [{"path": format!("{cwd}/nota.txt"),
                            "kind": {"type": "update", "move_path": null},
                            "diff": "@@ -1,2 +1,2 @@\n um\n-dois\n+três\n"}]}})
                    };
                    send(note("item/started", change("inProgress")))?;
                    send(note("item/completed", change("completed")))?;
                    send(note("item/agentMessage/delta", json!({"delta": "editado"})))?;
                    send(ended("completed"))?;
                } else if said.contains("falhar") {
                    send(ended("failed"))?;
                } else if seen > 0 {
                    let told = format!("vi {seen} imagem(ns)");
                    send(note("item/agentMessage/delta", json!({"delta": told})))?;
                    send(ended("completed"))?;
                } else {
                    send(note(
                        "item/reasoning/summaryTextDelta",
                        json!({"delta": "pensando"}),
                    ))?;
                    send(note(
                        "item/started",
                        json!({"item": {"type": "agentMessage", "id": "a2", "text": ""}}),
                    ))?;
                    send(note("item/agentMessage/delta", json!({"delta": "po"})))?;
                    send(note("item/agentMessage/delta", json!({"delta": "ng"})))?;
                    send(note(
                        "thread/tokenUsage/updated",
                        json!({"tokenUsage": {
                        "last": {"totalTokens": 1200}, "total": {"totalTokens": 1200},
                        "modelContextWindow": 200_000}}),
                    ))?;
                    send(ended("completed"))?;
                }
                continue;
            }
            "turn/interrupt" => {
                send(json!({"jsonrpc": "2.0", "id": id, "result": {}}))?;
                if waiting.take().is_some() {
                    send(ended("interrupted"))?;
                }
                continue;
            }
            "initialize" => {
                let mut capabilities = json!({
                    "auth": {"status": {}, "logout": {}},
                    "loadSession": true,
                    "promptCapabilities": {"image": true},
                    "sessionCapabilities": {"close": {}, "list": {}},
                });
                if options.quota != FakeQuota::None {
                    capabilities["quota"] = json!({});
                }
                Ok(json!({
                    "protocolVersion": options.protocol,
                    "agentInfo": {"name": "agente-ficticio", "version": "1.2.3"},
                    "agentCapabilities": capabilities,
                    "authMethods": [{"id": "api-key", "name": "API Key"}],
                }))
            }
            "auth/status" if options.logged_out => Ok(json!({"state": "unauthenticated"})),
            "auth/status" => Ok(json!({"state": "authenticated", "accounts": [{
                "label": options.plan, "active": true,
                "email": "pessoa@example.com", "organization": "Organização de pessoa@example.com",
            }]})),
            "quota/status" => Ok(match options.quota {
                FakeQuota::Always => json!({"pools": [
                    limits("codex"),
                    {"poolId": "credits", "label": "Credits", "state": "available",
                     "meters": [{"meterId": "balance", "remaining": 1234.4, "unit": "credits"}]},
                ]}),
                FakeQuota::Session if session_open => json!({"pools": [
                    limits("plan"),
                    {"poolId": "extra_usage", "label": "Extra usage", "state": "unavailable",
                     "description": "Disabled by your organization", "meters": []},
                ]}),
                _ => json!({"pools": []}),
            }),
            "session/new" => {
                send(update(json!({"sessionUpdate": "available_commands_update",
                    "availableCommands": [{"name": "status", "description": "Estado"}]})))?;
                if options.asks {
                    send(
                        json!({"jsonrpc": "2.0", "id": "pedido-1", "method": "fs/read_text_file",
                                "params": {"sessionId": "sessao-ficticia", "path": "/etc/hostname"}}),
                    )?;
                }
                session_open = true;
                Ok(
                    json!({"sessionId": "sessao-ficticia", "configOptions": config_options(&chosen)}),
                )
            }
            "session/set_config_option" => {
                let (id, value) = (&message["params"]["configId"], &message["params"]["value"]);
                let slot = CONFIG.iter().position(|(known, ..)| id == known);
                let valid =
                    slot.is_some_and(|slot| CONFIG[slot].3.iter().any(|(known, _)| value == known));
                match (slot, value.as_str()) {
                    (Some(slot), Some(value)) if valid => {
                        chosen[slot] = value.to_string();
                        Ok(json!({"configOptions": config_options(&chosen)}))
                    }
                    _ => Err(
                        json!({"code": -32602, "message": format!("valor inválido para {id}: {value}")}),
                    ),
                }
            }
            "session/prompt" if scripted(&said).is_some() => {
                let answer = scripted(&said).unwrap_or_default();
                send(chunk("agent_message_chunk", &answer))?;
                Ok(json!({"stopReason": "end_turn"}))
            }
            "session/prompt" if said.contains("ajustes") => {
                send(chunk("agent_message_chunk", &chosen.join(" · ")))?;
                Ok(json!({"stopReason": "end_turn"}))
            }
            // Como o Claude Code ao sair do plano: o agente troca de modo
            // sozinho e só avisa.
            "session/prompt" if said.contains("sair do plano") => {
                chosen[2] = "default".to_string();
                send(update(
                    json!({"sessionUpdate": "current_mode_update", "currentModeId": "default"}),
                ))?;
                Ok(json!({"stopReason": "end_turn"}))
            }
            "session/load" if message["params"]["sessionId"] != "sessao-ficticia" => {
                Err(json!({"code": -32002, "message": "sessão não encontrada"}))
            }
            "session/load" => {
                send(chunk("user_message_chunk", "olá"))?;
                send(chunk("agent_message_chunk", "oi"))?;
                session_open = true;
                Ok(json!({"configOptions": config_options(&chosen)}))
            }
            "session/prompt" if said.contains("repita") => {
                send(chunk("agent_message_chunk", &said))?;
                Ok(json!({"stopReason": "end_turn"}))
            }
            "session/prompt" if said.contains("aprovar") => {
                send(update(
                    json!({"sessionUpdate": "tool_call", "toolCallId": "ferramenta-1",
                    "title": "echo ok", "kind": "execute", "status": "pending"}),
                ))?;
                send(
                    json!({"jsonrpc": "2.0", "id": "aprovacao-1", "method": "session/request_permission",
                    "params": {"sessionId": "sessao-ficticia",
                        "toolCall": {"toolCallId": "ferramenta-1", "title": "echo ok"},
                        "options": [
                            {"optionId": "sim", "name": "Permitir", "kind": "allow_once"},
                            {"optionId": "sempre", "name": "Sempre", "kind": "allow_always"},
                            {"optionId": "nao", "name": "Recusar", "kind": "reject_once"}]}}),
                )?;
                waiting = Some(id.clone());
                continue;
            }
            "session/prompt" if said.contains("demorar") => {
                send(chunk("agent_message_chunk", "1\n"))?;
                waiting = Some(id.clone());
                continue;
            }
            "session/prompt" if said.contains("editar") => {
                // Como o Claude Code: o título e o diff chegam depois, em
                // atualizações que não dizem o estado.
                let tool = |fields: Value| {
                    let mut tool =
                        json!({"sessionUpdate": "tool_call_update", "toolCallId": "ferramenta-2"});
                    if let (Some(tool), Some(fields)) = (tool.as_object_mut(), fields.as_object()) {
                        tool.extend(fields.clone());
                    }
                    update(tool)
                };
                send(update(
                    json!({"sessionUpdate": "tool_call", "toolCallId": "ferramenta-2",
                    "title": "Preparing file…", "kind": "edit", "status": "pending", "content": []}),
                ))?;
                send(tool(json!({"title": "Write nota.txt"})))?;
                send(tool(
                    json!({"content": [{"type": "diff", "path": format!("{cwd}/nota.txt"),
                    "oldText": "um\ndois", "newText": "um\ntrês"}]}),
                ))?;
                send(tool(json!({})))?;
                send(tool(json!({"status": "completed", "rawOutput": "ok"})))?;
                send(chunk("agent_message_chunk", "editado"))?;
                Ok(json!({"stopReason": "end_turn"}))
            }
            "session/prompt" if said.contains("falhar") => {
                Err(json!({"code": -32003, "message": "limite esgotado"}))
            }
            "session/prompt" if said.contains("recusar") => Ok(json!({"stopReason": "refusal"})),
            "session/prompt" if seen > 0 => {
                send(chunk(
                    "agent_message_chunk",
                    &format!("vi {seen} imagem(ns)"),
                ))?;
                Ok(json!({"stopReason": "end_turn"}))
            }
            "session/prompt" => {
                send(chunk("agent_thought_chunk", "pensando"))?;
                send(chunk("agent_message_chunk", "po"))?;
                send(chunk("agent_message_chunk", "ng"))?;
                send(update(
                    json!({"sessionUpdate": "usage_update", "used": 1200, "size": 200_000}),
                ))?;
                Ok(json!({"stopReason": "end_turn"}))
            }
            "session/close" => {
                session_open = false;
                Ok(json!({}))
            }
            _ => Err(json!({"code": -32601, "message": format!("método desconhecido: {method}")})),
        };
        send(match result {
            Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            Err(error) => json!({"jsonrpc": "2.0", "id": id, "error": error}),
        })?;
    }
    Ok(0)
}

fn params_of(message: &Value) -> &Value {
    &message["params"]
}

/// Os ajustes do agente fictício ACP: identificador, nome, categoria e as
/// escolhas (valor e nome).
type FakeOption = (
    &'static str,
    &'static str,
    &'static str,
    &'static [(&'static str, &'static str)],
);
const CONFIG: [FakeOption; 3] = [
    (
        "model",
        "Model",
        "model",
        &[("modelo-a", "Modelo A"), ("modelo-b", "Modelo B")],
    ),
    (
        "effort",
        "Effort",
        "thought_level",
        &[("low", "Low"), ("medium", "Medium"), ("high", "High")],
    ),
    (
        "mode",
        "Mode",
        "mode",
        &[("default", "Manual"), ("plan", "Plan"), ("auto", "Auto")],
    ),
];

/// Quantas imagens vieram no conteúdo de um prompt, com o que as acompanha.
fn images_in(content: &Value) -> usize {
    let filled = |value: &Value| value.as_str().is_some_and(|text| !text.is_empty());
    content.as_array().map_or(0, |parts| {
        parts
            .iter()
            .filter(|part| match part["type"].as_str() {
                Some("localImage") => filled(&part["path"]),
                Some("image") => filled(&part["data"]) || filled(&part["source"]["data"]),
                _ => false,
            })
            .count()
    })
}

fn config_options(chosen: &[String; 3]) -> Value {
    let options: Vec<Value> = CONFIG
        .iter()
        .zip(chosen)
        .map(|((id, name, category, choices), current)| {
            let choices: Vec<Value> = choices
                .iter()
                .map(|(value, name)| json!({"value": value, "name": name}))
                .collect();
            json!({"id": id, "name": name, "category": category, "type": "select",
                   "currentValue": current, "options": choices})
        })
        .collect();
    json!(options)
}

/// O `claude` fictício, no modo de conversa por JSON: pedidos de controle
/// (`initialize`, `get_settings`, as trocas, `interrupt`) e turnos conforme
/// o texto do prompt, como no ACP fictício.
fn claude(options: &FakeOptions) -> io::Result<i32> {
    const SESSION: &str = "sessao-claude";
    let (stdin, mut stdout) = (io::stdin(), io::stdout());
    let mut send = |mut message: Value| -> io::Result<()> {
        message["session_id"] = json!(SESSION);
        writeln!(stdout, "{message}")?;
        stdout.flush()
    };
    let cwd = std::env::current_dir()
        .map(|dir| dir.display().to_string())
        .unwrap_or_default();
    // Modelo, esforço e modo em uso.
    let mut chosen = [
        "default".to_string(),
        "medium".to_string(),
        "default".to_string(),
    ];
    let efforts = |model: &str| -> &[&str] {
        if model == "modelo-b" {
            &["low", "medium"]
        } else {
            &["low", "medium", "high"]
        }
    };
    let delta = |kind: &str, field: &str, text: &str| {
        json!({"type": "stream_event", "parent_tool_use_id": null,
               "event": {"type": "content_block_delta", "index": 0,
                         "delta": {"type": kind, field: text}}})
    };
    let text = |text: &str| delta("text_delta", "text", text);
    let assistant = |content: Value| {
        json!({"type": "assistant", "parent_tool_use_id": null, "message": {"role": "assistant",
            "content": content, "usage": {"input_tokens": 1000, "output_tokens": 200}}})
    };
    let tool_result = |id: &str, said: &str, failed: bool| {
        json!({"type": "user", "parent_tool_use_id": null, "message": {"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": id, "content": said, "is_error": failed}]}})
    };
    let result = |subtype: &str, failed: bool, said: &str| {
        json!({"type": "result", "subtype": subtype, "is_error": failed, "result": said,
               "modelUsage": {"modelo-a": {"contextWindow": 200_000}}})
    };
    let mut waiting = false;
    send(json!({"type": "system", "subtype": "hook_started"}))?;
    for line in stdin.lock().lines() {
        let Ok(message) = serde_json::from_str::<Value>(&line?) else {
            continue;
        };
        match message["type"].as_str() {
            Some("control_request") => {
                let id = &message["request_id"];
                let request = &message["request"];
                let answer = match request["subtype"].as_str() {
                    Some("initialize") => {
                        let mut account = json!({"email": "pessoa@example.com",
                            "apiProvider": "firstParty"});
                        if !options.api_key {
                            account["subscriptionType"] = json!(options.plan);
                        }
                        let model = |value: &str, name: &str, resolved: &str| {
                            json!({"value": value, "displayName": name, "resolvedModel": resolved,
                                   "supportedEffortLevels": efforts(value)})
                        };
                        Ok(
                            json!({"account": account, "current_permission_mode": chosen[2],
                            "commands": [{"name": "status", "description": "Estado"}],
                            "models": [model("default", "Padrão", "modelo-a"),
                                       model("modelo-b", "Modelo B", "modelo-b")]}),
                        )
                    }
                    Some("get_settings") => {
                        let mut effective = json!({});
                        if chosen[0] != "default" {
                            effective["model"] = json!(chosen[0]);
                        }
                        Ok(json!({"effective": effective,
                                  "applied": {"model": "modelo-a", "effort": chosen[1]}}))
                    }
                    Some("set_model") => match request["model"].as_str() {
                        Some(model @ ("default" | "modelo-b")) => {
                            chosen[0] = model.to_string();
                            if !efforts(model).contains(&chosen[1].as_str()) {
                                chosen[1] = "low".to_string();
                            }
                            Ok(json!({"model": model}))
                        }
                        other => Err(format!("Model '{}' not found", other.unwrap_or(""))),
                    },
                    Some("set_permission_mode") => {
                        chosen[2] = request["mode"].as_str().unwrap_or("default").to_string();
                        Ok(json!({"mode": chosen[2]}))
                    }
                    Some("apply_flag_settings") => {
                        if let Some(level) = request["settings"]["effortLevel"].as_str() {
                            chosen[1] = level.to_string();
                        }
                        Ok(json!({}))
                    }
                    Some("interrupt") => Ok(json!({})),
                    // O uso do plano, como em `/usage`.
                    Some("get_usage") => Ok(json!({
                        "session": {"total_cost_usd": 0},
                        "subscription_type": options.plan,
                        "rate_limits_available": true,
                        "rate_limits": {
                            "five_hour": {"utilization": 12, "utilization_precise": 12.5,
                                          "resets_at": "2030-01-01T05:00:00Z"},
                            "seven_day": {"utilization": 90, "resets_at": null},
                            "seven_day_opus": null,
                            "model_scoped": [{"display_name": "Modelo B", "utilization": 3,
                                              "resets_at": null}],
                            "extra_usage": {"is_enabled": false}}})),
                    other => Err(format!(
                        "Unsupported control request subtype: {}",
                        other.unwrap_or("")
                    )),
                };
                let interrupted = request["subtype"] == "interrupt";
                send(match answer {
                    Ok(response) => json!({"type": "control_response", "response": {
                        "subtype": "success", "request_id": id, "response": response}}),
                    Err(error) => json!({"type": "control_response", "response": {
                        "subtype": "error", "request_id": id, "error": error}}),
                })?;
                if interrupted && std::mem::take(&mut waiting) {
                    send(result("error_during_execution", true, "interrompido"))?;
                }
            }
            // A resposta ao pedido de permissão.
            Some("control_response") if std::mem::take(&mut waiting) => {
                let allowed = message["response"]["response"]["behavior"] == "allow";
                let said = if allowed { "feito" } else { "recusado" };
                send(tool_result(
                    "ferramenta-1",
                    if allowed { "ok" } else { said },
                    !allowed,
                ))?;
                send(text(said))?;
                send(result("success", false, said))?;
            }
            Some("user") => {
                let said = message["message"]["content"][0]["text"]
                    .as_str()
                    .unwrap_or("");
                if let Some(answer) = scripted(said) {
                    send(text(&answer))?;
                    send(result("success", false, &answer))?;
                } else if said.contains("repita") {
                    send(text(said))?;
                    send(result("success", false, said))?;
                } else if said.contains("aprovar") {
                    let input = json!({"command": "echo ok"});
                    send(assistant(json!([{"type": "tool_use", "id": "ferramenta-1",
                        "name": "Bash", "input": input}])))?;
                    send(
                        json!({"type": "control_request", "request_id": "aprovacao-1",
                        "request": {"subtype": "can_use_tool", "tool_name": "Bash",
                            "input": input, "tool_use_id": "ferramenta-1",
                            "permission_suggestions": [{"type": "addRules"}]}}),
                    )?;
                    waiting = true;
                } else if said.contains("demorar") {
                    send(text("1\n"))?;
                    waiting = true;
                } else if said.contains("editar") {
                    send(assistant(
                        json!([{"type": "tool_use", "id": "edit-1", "name": "Edit",
                        "input": {"file_path": format!("{cwd}/nota.txt"),
                                  "old_string": "um\ndois", "new_string": "um\ntrês"}}]),
                    ))?;
                    send(tool_result("edit-1", "arquivo atualizado", false))?;
                    send(text("editado"))?;
                    send(result("success", false, "editado"))?;
                } else if said.contains("ajustes") {
                    send(text(&chosen.join(" · ")))?;
                    send(result("success", false, ""))?;
                } else if said.contains("falhar") {
                    send(result("success", true, "limite esgotado"))?;
                } else if images_in(&message["message"]["content"]) > 0 {
                    let seen = images_in(&message["message"]["content"]);
                    send(text(&format!("vi {seen} imagem(ns)")))?;
                    send(result("success", false, ""))?;
                } else {
                    send(delta("thinking_delta", "thinking", "pensando"))?;
                    send(text("po"))?;
                    send(text("ng"))?;
                    // A mensagem inteira repete o que já veio em pedaços.
                    send(assistant(json!([{"type": "text", "text": "pong"}])))?;
                    send(result("success", false, "pong"))?;
                }
            }
            _ => {}
        }
    }
    Ok(0)
}
