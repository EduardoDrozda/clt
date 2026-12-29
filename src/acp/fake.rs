//! Agente ACP fictício, para os testes: responde ao `initialize`, à conta, à
//! cota e à abertura de sessão com dados fixos, sem rede e sem conta.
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
    let (stdin, mut stdout) = (io::stdin(), io::stdout());
    let mut send = |message: Value| -> io::Result<()> {
        writeln!(stdout, "{message}")?;
        stdout.flush()
    };
    // Um aviso solto, que o cliente deve ignorar.
    send(Value::String("aviso que não é uma mensagem".into()))?;
    let mut session_open = false;
    let limits = |name: &str| {
        json!({"poolId": name, "label": "Plano", "state": "available", "meters": [
            {"meterId": "seven_day", "label": "Limite semanal", "usedPercent": options.used,
             "window": "P7D", "resetsAt": "2030-01-01T00:00:00Z"}]})
    };
    for line in stdin.lock().lines() {
        let Ok(message) = serde_json::from_str::<Value>(&line?) else {
            continue;
        };
        let (Some(method), Some(id)) = (message["method"].as_str(), message.get("id")) else {
            continue;
        };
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
            "initialize" => {
                let mut capabilities = json!({
                    "auth": {"status": {}, "logout": {}},
                    "loadSession": true,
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
                send(
                    json!({"jsonrpc": "2.0", "method": "session/update", "params": {
                        "sessionId": "sessao-ficticia",
                        "update": {"sessionUpdate": "available_commands_update",
                                   "availableCommands": [{"name": "status", "description": "Estado"}]},
                    }}),
                )?;
                if options.asks {
                    send(
                        json!({"jsonrpc": "2.0", "id": "pedido-1", "method": "fs/read_text_file",
                                "params": {"sessionId": "sessao-ficticia", "path": "/etc/hostname"}}),
                    )?;
                }
                session_open = true;
                Ok(json!({"sessionId": "sessao-ficticia"}))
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
