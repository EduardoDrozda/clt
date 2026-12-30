//! Cliente do Agent Client Protocol (ACP), versão 1: JSON-RPC 2.0 pela
//! entrada e pela saída padrão do agente, uma mensagem por linha.
//!
//! O CLT não autentica ninguém: quem fala com o provedor é o executável do
//! agente, com o login que ele já tem. O que este módulo garante é que o
//! agente nasça num ambiente limpo, sem variável que troque a assinatura por
//! cobrança por uso (chave de API, gateway, provedor alternativo).
//!
//! Não depende da TUI.

pub mod appserver;
pub mod chat;
pub mod claude;
pub mod fake;
pub mod launch;
pub mod options;
pub mod usage;

use std::ffi::OsString;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// Versão do protocolo pedida no `initialize`.
pub const PROTOCOL_VERSION: u64 = 1;

/// Variáveis que mudam quem paga: chave de API, token avulso, gateway ou
/// provedor alternativo. Nenhuma delas chega ao agente.
pub const PAID_VARS: &[&str] = &[
    "OPENAI_API_KEY",
    "OPENAI_BASE_URL",
    "CODEX_API_KEY",
    "MODEL_PROVIDER",
    "DEFAULT_AUTH_REQUEST",
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_BASE_URL",
    "CLAUDE_CODE_OAUTH_TOKEN",
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
    "CLAUDE_CODE_USE_FOUNDRY",
    "AWS_BEARER_TOKEN_BEDROCK",
    "GEMINI_API_KEY",
    "GOOGLE_API_KEY",
    "GOOGLE_APPLICATION_CREDENTIALS",
    "GOOGLE_GENAI_USE_VERTEXAI",
];

/// O que o agente herda do ambiente do CLT. Todo o resto fica de fora: o
/// ambiente do agente é montado do zero.
pub const INHERITED_VARS: &[&str] = &[
    "HOME",
    "PATH",
    "TERM",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "USER",
    "LOGNAME",
    "SHELL",
    "TMPDIR",
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_CACHE_HOME",
    "XDG_RUNTIME_DIR",
    // Onde cada CLI guarda o próprio login.
    "CODEX_HOME",
    "CLAUDE_CONFIG_DIR",
    // Rede: proxy e certificados não mudam quem paga.
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
    "http_proxy",
    "https_proxy",
    "no_proxy",
    "SSL_CERT_FILE",
    "NODE_EXTRA_CA_CERTS",
];

/// As variáveis de `names` que mudam a cobrança.
pub fn paid_vars<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    names
        .into_iter()
        .filter(|name| PAID_VARS.contains(name))
        .map(str::to_string)
        .collect()
}

#[derive(Debug, thiserror::Error)]
pub enum AcpError {
    #[error("{}", crate::trf!(
        "variables that change billing cannot be passed to the agent: {}",
        "variáveis que mudam a cobrança não podem ir para o agente: {}",
        .0.join(", ")
    ))]
    Blocked(Vec<String>),
    #[error("{}", crate::trf!(
        "could not start {}: {}",
        "não foi possível abrir {}: {}",
        .program,
        .source
    ))]
    Spawn {
        program: String,
        source: std::io::Error,
    },
    #[error("{}", crate::tr!("the agent closed the connection", "o agente encerrou a conexão"))]
    Closed,
    #[error("{}", crate::trf!("no reply to {}", "sem resposta a {}", .0))]
    Timeout(String),
    #[error("{message}")]
    Agent { code: i64, message: String },
    #[error("{}", crate::trf!(
        "the agent speaks another protocol version ({})",
        "o agente fala outra versão do protocolo ({})",
        .0
    ))]
    Version(String),
}

/// Como abrir um agente ACP.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    pub program: PathBuf,
    pub args: Vec<String>,
    /// Variáveis a mais, além das herdadas.
    pub env: Vec<(String, String)>,
    /// O diretório em que o processo nasce. `None`: o do CLT.
    pub cwd: Option<PathBuf>,
}

impl Launch {
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            env: Vec::new(),
            cwd: None,
        }
    }
}

/// Uma notificação do agente (`session/update` e as demais).
#[derive(Clone, Debug, PartialEq)]
pub struct Notification {
    pub method: String,
    pub params: Value,
}

/// O que o agente declarou no `initialize`.
#[derive(Clone, Debug, PartialEq)]
pub struct Initialized {
    pub agent_name: Option<String>,
    pub agent_version: Option<String>,
    pub capabilities: Value,
    pub auth_methods: Vec<String>,
}

impl Initialized {
    /// O agente anuncia a capacidade em `path` (um objeto ou `true`).
    pub fn has(&self, path: &[&str]) -> bool {
        let found = path
            .iter()
            .try_fold(&self.capabilities, |value, key| value.get(key));
        found.is_some_and(|value| value.is_object() || value == &Value::Bool(true))
    }
}

/// O processo de um agente e o caminho para escrever nele. O que o agente
/// escreve é entregue, mensagem por mensagem, a quem abriu. O processo é
/// encerrado quando isto é solto.
pub struct Wire {
    child: Child,
    stdin: Option<ChildStdin>,
}

impl Wire {
    /// Abre o agente com o ambiente limpo. `on_message` recebe cada
    /// mensagem JSON do agente, em outra linha de execução; `on_end` é
    /// chamado uma vez, quando a saída dele fecha.
    pub fn open(
        launch: &Launch,
        inherited: impl Fn(&str) -> Option<OsString>,
        mut on_message: impl FnMut(Value) -> bool + Send + 'static,
        on_end: impl FnOnce() + Send + 'static,
    ) -> Result<Self, AcpError> {
        let blocked = paid_vars(launch.env.iter().map(|(name, _)| name.as_str()));
        if !blocked.is_empty() {
            return Err(AcpError::Blocked(blocked));
        }
        let mut command = Command::new(&launch.program);
        command
            .args(&launch.args)
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            // O que o agente escreve no erro padrão pode trazer dados da
            // conta: não é lido nem guardado.
            .stderr(Stdio::null());
        for name in INHERITED_VARS {
            if let Some(value) = inherited(name).filter(|value| !value.is_empty()) {
                command.env(name, value);
            }
        }
        command.envs(launch.env.iter().map(|(name, value)| (name, value)));
        if let Some(cwd) = &launch.cwd {
            command.current_dir(cwd);
        }
        let spawn_error = |source| AcpError::Spawn {
            program: launch.program.display().to_string(),
            source,
        };
        let mut child = command.spawn().map_err(spawn_error)?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(AcpError::Closed);
        };
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                // O que não é JSON (um aviso solto na saída) é ignorado.
                if let Ok(value) = serde_json::from_str::<Value>(&line)
                    && !on_message(value)
                {
                    break;
                }
            }
            on_end();
        });
        Ok(Self {
            child,
            stdin: Some(stdin),
        })
    }

    /// Escreve uma mensagem para o agente.
    pub fn send(&mut self, message: &Value) -> Result<(), AcpError> {
        let stdin = self.stdin.as_mut().ok_or(AcpError::Closed)?;
        let mut line = message.to_string();
        line.push('\n');
        stdin
            .write_all(line.as_bytes())
            .and_then(|()| stdin.flush())
            .map_err(|_| AcpError::Closed)
    }
}

impl Drop for Wire {
    fn drop(&mut self) {
        // Fechar a entrada é o pedido educado; o encerramento garante.
        self.stdin = None;
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Uma conexão com um agente, para perguntas com resposta.
pub struct Client {
    wire: Wire,
    incoming: Receiver<Value>,
    next_id: u64,
    notifications: Vec<Notification>,
}

impl Client {
    /// Abre o agente com o ambiente limpo.
    pub fn start(launch: &Launch) -> Result<Self, AcpError> {
        Self::start_with(launch, |name| std::env::var_os(name))
    }

    /// Como [`Client::start`], lendo o ambiente por `inherited`.
    pub fn start_with(
        launch: &Launch,
        inherited: impl Fn(&str) -> Option<OsString>,
    ) -> Result<Self, AcpError> {
        let (sender, incoming) = mpsc::channel();
        let wire = Wire::open(
            launch,
            inherited,
            move |value| sender.send(value).is_ok(),
            || {},
        )?;
        Ok(Self {
            wire,
            incoming,
            next_id: 0,
            notifications: Vec::new(),
        })
    }

    fn send(&mut self, message: &Value) -> Result<(), AcpError> {
        self.wire.send(message)
    }

    /// Envia uma notificação (sem resposta), como `session/cancel`.
    pub fn notify(&mut self, method: &str, params: Value) -> Result<(), AcpError> {
        self.send(&json!({"jsonrpc": "2.0", "method": method, "params": params}))
    }

    /// Faz um pedido e espera a resposta dele. Pedidos do agente ao cliente
    /// que chegarem no meio são recusados; as notificações ficam guardadas.
    pub fn call(
        &mut self,
        method: &str,
        params: Value,
        limit: Duration,
    ) -> Result<Value, AcpError> {
        self.call_with(method, params, limit, |_, _| None)
    }

    /// Como [`Client::call`], com `answer` respondendo aos pedidos do agente
    /// (`session/request_permission`, por exemplo): `Some(resultado)` atende,
    /// `None` recusa como método desconhecido.
    pub fn call_with(
        &mut self,
        method: &str,
        params: Value,
        limit: Duration,
        mut answer: impl FnMut(&str, &Value) -> Option<Value>,
    ) -> Result<Value, AcpError> {
        self.next_id += 1;
        let id = self.next_id;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))?;
        let deadline = Instant::now() + limit;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let message = match self.incoming.recv_timeout(left) {
                Ok(message) => message,
                Err(RecvTimeoutError::Timeout) => {
                    return Err(AcpError::Timeout(method.to_string()));
                }
                Err(RecvTimeoutError::Disconnected) => return Err(AcpError::Closed),
            };
            let asked = message.get("method").and_then(Value::as_str);
            match (asked, message.get("id")) {
                (None, Some(reply)) if reply == &json!(id) => {
                    return match message.get("error") {
                        Some(error) => Err(AcpError::Agent {
                            code: error["code"].as_i64().unwrap_or(0),
                            message: error["message"]
                                .as_str()
                                .unwrap_or(crate::tr!("error", "erro"))
                                .to_string(),
                        }),
                        None => Ok(message.get("result").cloned().unwrap_or(Value::Null)),
                    };
                }
                (Some(asked), Some(request)) => {
                    let reply = match answer(asked, &message["params"]) {
                        Some(result) => json!({"jsonrpc": "2.0", "id": request, "result": result}),
                        None => json!({"jsonrpc": "2.0", "id": request,
                            "error": {"code": -32601, "message": "método não atendido pelo CLT"}}),
                    };
                    self.send(&reply)?;
                }
                (Some(asked), None) => self.notifications.push(Notification {
                    method: asked.to_string(),
                    params: message.get("params").cloned().unwrap_or(Value::Null),
                }),
                // Resposta a um pedido que já não se espera.
                (None, _) => {}
            }
        }
    }

    /// As notificações recebidas desde a última retirada.
    pub fn take_notifications(&mut self) -> Vec<Notification> {
        std::mem::take(&mut self.notifications)
    }

    /// Negocia a versão 1 do protocolo. O CLT não oferece ao agente acesso a
    /// arquivos nem a terminais.
    pub fn initialize(&mut self, limit: Duration) -> Result<Initialized, AcpError> {
        let result = self.call(
            "initialize",
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "clientCapabilities": {
                    "fs": {"readTextFile": false, "writeTextFile": false},
                    "terminal": false,
                },
                "clientInfo": {"name": "clt", "title": "CLT", "version": env!("CARGO_PKG_VERSION")},
            }),
            limit,
        )?;
        if result["protocolVersion"] != json!(PROTOCOL_VERSION) {
            return Err(AcpError::Version(result["protocolVersion"].to_string()));
        }
        let text = |value: &Value| value.as_str().map(str::to_string);
        Ok(Initialized {
            agent_name: text(&result["agentInfo"]["name"]),
            agent_version: text(&result["agentInfo"]["version"]),
            capabilities: result["agentCapabilities"].clone(),
            auth_methods: result["authMethods"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|method| text(&method["id"]))
                .collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paid_vars_names_only_what_changes_billing() {
        let found = paid_vars(["HOME", "OPENAI_API_KEY", "PATH", "ANTHROPIC_BASE_URL"]);
        assert_eq!(found, ["OPENAI_API_KEY", "ANTHROPIC_BASE_URL"]);
        assert!(paid_vars(["HOME", "CODEX_HOME"]).is_empty());
    }

    #[test]
    fn nothing_inherited_changes_billing() {
        assert!(paid_vars(INHERITED_VARS.iter().copied()).is_empty());
    }

    #[test]
    fn a_launch_with_a_paid_variable_is_refused_before_anything_runs() {
        let mut launch = Launch::new("/nao/existe");
        launch.env.push(("ANTHROPIC_API_KEY".into(), "x".into()));
        match Client::start(&launch) {
            Err(AcpError::Blocked(names)) => assert_eq!(names, ["ANTHROPIC_API_KEY"]),
            _ => panic!("devia ter sido recusado"),
        }
    }

    #[test]
    fn a_missing_program_is_reported_by_name() {
        let error = Client::start(&Launch::new("/nao/existe/agente"))
            .err()
            .map(|e| e.to_string());
        assert!(error.is_some_and(|text| text.contains("/nao/existe/agente")));
    }

    #[test]
    fn capabilities_are_read_by_path() {
        let init = Initialized {
            agent_name: None,
            agent_version: None,
            capabilities: json!({"auth": {"status": {}}, "loadSession": true, "x": false}),
            auth_methods: Vec::new(),
        };
        assert!(init.has(&["auth", "status"]));
        assert!(init.has(&["loadSession"]));
        assert!(!init.has(&["x"]));
        assert!(!init.has(&["quota"]));
    }
}
