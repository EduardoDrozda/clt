//! Uso das assinaturas, lido de cada agente sem enviar prompt algum.
//!
//! O Codex informa conta e cota pelo servidor do próprio CLI; o Claude
//! Code, pelo próprio `claude` (pedido de controle `get_usage`); o
//! Antigravity, pelo comando `agy usage`. Nada disto fala
//! com um modelo. O resultado não leva e-mail nem identificador de conta: do
//! login fica só o rótulo do plano. O que um agente não informa fica N/D.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{Client, Launch, Wire, launch};
use crate::agents::usage::{grouped, parse_rfc3339, percent, permille, span};
use crate::agents::{Provider, find_executable};

/// A partir de quanto uso um limite pede atenção e a partir de quanto está
/// quase no fim, em milésimos.
pub const WARN_PERMILLE: u16 = 800;
pub const CRITICAL_PERMILLE: u16 = 950;

const CALL: Duration = Duration::from_secs(45);
const SESSION: Duration = Duration::from_secs(120);
const AGY: Duration = Duration::from_secs(20);
/// Largura da barra de um limite na leitura em texto.
const BAR: usize = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Ok,
    Warn,
    Critical,
}

impl Level {
    pub fn of(used_permille: Option<u16>) -> Self {
        match used_permille {
            Some(used) if used >= CRITICAL_PERMILLE => Level::Critical,
            Some(used) if used >= WARN_PERMILLE => Level::Warn,
            _ => Level::Ok,
        }
    }

    /// O aviso em palavras, para valer também sem cor.
    pub fn warning(self) -> Option<&'static str> {
        match self {
            Level::Ok => None,
            Level::Warn => Some(crate::tr!("near the limit", "perto do limite")),
            Level::Critical => Some(crate::tr!("almost used up", "quase esgotado")),
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Level::Ok => "ok",
            Level::Warn => "warn",
            Level::Critical => "critical",
        }
    }
}

/// Um limite da assinatura.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Window {
    /// A que o limite se aplica (o plano, uma família de modelos).
    pub group: String,
    pub label: String,
    /// Quanto já foi usado, em milésimos.
    pub used_permille: Option<u16>,
    /// Quando o limite volta, em segundos desde 1970 (UTC).
    pub resets_at: Option<i64>,
}

impl Window {
    /// O nome do limite: a que se aplica e qual é.
    pub fn name(&self) -> String {
        match self.group.is_empty() {
            true => self.label.clone(),
            false => format!("{} · {}", self.group, self.label),
        }
    }
}

/// Quantas de `width` células de uma barra ficam cheias. Qualquer uso
/// acende ao menos uma; só o limite esgotado enche a barra.
pub fn bar_cells(used_permille: u16, width: usize) -> usize {
    let used = usize::from(used_permille.min(1000));
    match used {
        0 => 0,
        1000 => width,
        _ => (used * width / 1000).clamp(1, width.saturating_sub(1).max(1)),
    }
}

/// O que um agente informou.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentUsage {
    pub provider: Provider,
    /// De onde veio a leitura.
    pub source: Option<String>,
    pub plan: Option<String>,
    pub windows: Vec<Window>,
    pub credits: Option<String>,
    /// Situação do uso além do plano, quando o agente a informa.
    pub extra_usage: Option<String>,
    /// Por que falta alguma coisa.
    pub note: Option<String>,
}

impl AgentUsage {
    pub(super) fn missing(provider: Provider, why: impl Into<String>) -> Self {
        Self {
            provider,
            source: None,
            plan: None,
            windows: Vec::new(),
            credits: None,
            extra_usage: None,
            note: Some(brief(&why.into())),
        }
    }

    /// O limite mais próximo do fim.
    pub fn level(&self) -> Level {
        let worst = self
            .windows
            .iter()
            .filter_map(|window| window.used_permille)
            .max();
        Level::of(worst)
    }
}

/// Um motivo em uma linha curta: a mensagem de um agente que falhou pode
/// ser um despejo de erro com várias linhas e caminhos da máquina.
fn brief(text: &str) -> String {
    crate::agents::usage::clean(text.lines().next().unwrap_or(""), 160)
}

/// Nome curto do agente, para a leitura em texto.
pub fn name(provider: Provider) -> &'static str {
    match provider {
        Provider::Codex => "Codex",
        Provider::Claude => "Claude Code",
        Provider::Antigravity => "Antigravity",
    }
}

/// Uma leitura dos três agentes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    /// Quando foi lido, em segundos desde 1970 (UTC).
    pub read_at: i64,
    pub agents: Vec<AgentUsage>,
}

/// De onde ler cada agente.
#[derive(Clone, Debug, Default)]
pub struct Sources {
    /// O servidor do próprio Codex ([`super::appserver`]), sem adaptador.
    pub codex: Option<Launch>,
    /// O próprio `claude`, no modo de conversa por JSON, sem adaptador.
    pub claude: Option<Launch>,
    /// O executável `agy`.
    pub antigravity: Option<PathBuf>,
    /// Pasta neutra onde abrir uma sessão quando o agente só informa a cota
    /// com uma sessão aberta. Sem ela, nenhuma sessão é aberta.
    pub probe_dir: Option<PathBuf>,
}

impl Sources {
    /// O que há em `path`.
    pub fn detect(path: Option<&OsStr>, probe_dir: Option<PathBuf>) -> Self {
        Self {
            codex: launch::detect(Provider::Codex, path),
            claude: launch::chat(Provider::Claude, path),
            antigravity: find_executable(&[launch::adapter_name(Provider::Antigravity)], path),
            probe_dir,
        }
    }
}

/// Lê os três agentes ao mesmo tempo: um que demore não atrasa os outros.
pub fn read_all(sources: &Sources, now: i64) -> Snapshot {
    let found = sources.codex.clone();
    let codex = thread::spawn(move || match found {
        Some(launch) => super::appserver::read(&launch),
        None => AgentUsage::missing(
            Provider::Codex,
            crate::tr!("codex not found", "codex não encontrado"),
        ),
    });
    let (found, probe) = (sources.claude.clone(), sources.probe_dir.clone());
    let claude = thread::spawn(move || match found {
        Some(launch) => read_claude(&launch, probe.as_deref()),
        None => AgentUsage::missing(
            Provider::Claude,
            crate::tr!("claude not found", "claude não encontrado"),
        ),
    });
    let agy = sources.antigravity.clone();
    let antigravity = thread::spawn(move || match agy {
        Some(program) => read_agy(&program),
        None => AgentUsage::missing(
            Provider::Antigravity,
            crate::tr!("agy not found", "agy não encontrado"),
        ),
    });
    let done = |job: thread::JoinHandle<AgentUsage>, provider| {
        job.join().unwrap_or_else(|_| {
            AgentUsage::missing(provider, crate::tr!("the read failed", "a leitura falhou"))
        })
    };
    Snapshot {
        read_at: now,
        agents: vec![
            done(codex, Provider::Codex),
            done(claude, Provider::Claude),
            done(antigravity, Provider::Antigravity),
        ],
    }
}

/// Conta e cota do Claude Code, pedidas ao próprio `claude` no modo de
/// conversa por JSON: `initialize` (a conta) e `get_usage` (os limites do
/// plano). Nenhum prompt é enviado. O processo abre em `probe_dir`, uma
/// pasta vazia do CLT, para não ler configuração de projeto algum.
pub fn read_claude(launch: &Launch, probe_dir: Option<&Path>) -> AgentUsage {
    let provider = Provider::Claude;
    let mut launch = launch.clone();
    if let Some(dir) = probe_dir
        && std::fs::create_dir_all(dir).is_ok()
    {
        launch.cwd = Some(dir.to_path_buf());
    }
    let (sender, incoming) = mpsc::channel();
    let opened = Wire::open(
        &launch,
        |name| std::env::var_os(name),
        move |value| sender.send(value).is_ok(),
        || {},
    );
    let mut wire = match opened {
        Ok(wire) => wire,
        Err(error) => return AgentUsage::missing(provider, error.to_string()),
    };
    // Um pedido de controle e a resposta dele; o resto do que o `claude`
    // escreve nesse meio-tempo não interessa aqui.
    let mut ask = |id: &str, request: Value| -> Result<Value, String> {
        wire.send(&json!({"type": "control_request", "request_id": id, "request": request}))
            .map_err(|error| error.to_string())?;
        let until = Instant::now() + CALL;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            let message = incoming.recv_timeout(left).map_err(|_| {
                crate::tr!("no reply from claude", "sem resposta do claude").to_string()
            })?;
            let answer = &message["response"];
            if message["type"] != "control_response" || answer["request_id"] != id {
                continue;
            }
            return match answer["subtype"].as_str() {
                Some("success") => Ok(answer["response"].clone()),
                _ => Err(answer["error"]
                    .as_str()
                    .unwrap_or(crate::tr!("refused", "recusado"))
                    .to_string()),
            };
        }
    };
    let hello = match ask("clt-uso-1", json!({"subtype": "initialize", "hooks": null})) {
        Ok(hello) => hello,
        Err(error) => return AgentUsage::missing(provider, format!("initialize: {error}")),
    };
    let mut usage = AgentUsage::missing(provider, "");
    usage.source = Some("claude".to_string());
    usage.note = None;
    // Só a assinatura tem limites de plano: outra forma de login não é
    // lida como se fosse.
    let account = &hello["account"];
    let first_party = account["apiProvider"].as_str().unwrap_or("firstParty") == "firstParty";
    let plan = account["subscriptionType"]
        .as_str()
        .map(|plan| crate::agents::usage::clean(plan, 30))
        .filter(|plan| !plan.is_empty());
    let Some(plan) = plan.filter(|_| first_party) else {
        usage.note = Some(
            crate::tr!(
                "Claude Code is not signed in with a subscription",
                "o login do Claude Code não é o de uma assinatura"
            )
            .to_string(),
        );
        return usage;
    };
    let mut letters = plan.chars();
    usage.plan = letters
        .next()
        .map(|first| format!("Claude {}{}", first.to_uppercase(), letters.as_str()));
    match ask(
        "clt-uso-2",
        json!({"subtype": "get_usage", "skip_behaviors": true}),
    ) {
        Ok(answer) => {
            read_claude_limits(&answer, &mut usage);
            if usage.windows.is_empty() {
                usage.note = Some(
                    crate::tr!(
                        "claude reported no limits",
                        "o claude não informou nenhum limite"
                    )
                    .to_string(),
                );
            }
        }
        Err(error) => usage.note = Some(brief(&crate::trf!("quota: {error}", "cota: {error}"))),
    }
    usage
}

/// Preenche `usage` com os limites da resposta de `get_usage`.
fn read_claude_limits(answer: &Value, usage: &mut AgentUsage) {
    let limits = &answer["rate_limits"];
    let mut push = |group: &str, label: &str, window: &Value| {
        let used = window["utilization_precise"]
            .as_f64()
            .or_else(|| window["utilization"].as_f64());
        let Some(used) = used else {
            return;
        };
        usage.windows.push(Window {
            group: group.to_string(),
            label: label.to_string(),
            used_permille: permille(used, 100.0),
            resets_at: window["resets_at"].as_str().and_then(parse_rfc3339),
        });
    };
    push(
        crate::tr!("Plan", "Plano"),
        crate::tr!("5 h limit", "limite de 5 h"),
        &limits["five_hour"],
    );
    push(
        crate::tr!("Plan", "Plano"),
        crate::tr!("weekly limit", "limite semanal"),
        &limits["seven_day"],
    );
    // O limite semanal de cada modelo: a lista, quando vem; senão, os
    // campos de Opus e Sonnet.
    match limits["model_scoped"]
        .as_array()
        .filter(|rows| !rows.is_empty())
    {
        Some(rows) => {
            for row in rows {
                let name =
                    crate::agents::usage::clean(row["display_name"].as_str().unwrap_or(""), 30);
                if !name.is_empty() {
                    push(&name, crate::tr!("weekly limit", "limite semanal"), row);
                }
            }
        }
        None => {
            push(
                "Opus",
                crate::tr!("weekly limit", "limite semanal"),
                &limits["seven_day_opus"],
            );
            push(
                "Sonnet",
                crate::tr!("weekly limit", "limite semanal"),
                &limits["seven_day_sonnet"],
            );
        }
    }
    if let Some(enabled) = limits["extra_usage"]["is_enabled"].as_bool() {
        usage.extra_usage = Some(
            if enabled {
                crate::tr!("on", "ativado")
            } else {
                crate::tr!("off", "desativado")
            }
            .to_string(),
        );
    }
}

/// Conta e cota de um agente pelo ACP.
pub fn read_acp(provider: Provider, launch: &Launch, probe_dir: Option<&Path>) -> AgentUsage {
    let mut client = match Client::start(launch) {
        Ok(client) => client,
        Err(error) => return AgentUsage::missing(provider, error.to_string()),
    };
    let init = match client.initialize(CALL) {
        Ok(init) => init,
        Err(error) => return AgentUsage::missing(provider, format!("initialize: {error}")),
    };
    let mut usage = AgentUsage::missing(provider, "");
    let mut notes = Vec::new();
    usage.source = Some(match (&init.agent_name, &init.agent_version) {
        (Some(name), Some(version)) => format!("ACP · {name} {version}"),
        (Some(name), None) => format!("ACP · {name}"),
        _ => "ACP".to_string(),
    });

    if init.has(&["auth", "status"]) {
        let mut status = client
            .call("auth/status", json!({}), CALL)
            .unwrap_or(Value::Null);
        // A primeira resposta pode ser "unknown", com a checagem em curso.
        for _ in 0..5 {
            if status["state"] != "unknown" {
                break;
            }
            thread::sleep(Duration::from_secs(1));
            status = client
                .call("auth/status", json!({}), CALL)
                .unwrap_or(Value::Null);
        }
        match status["state"].as_str() {
            Some("authenticated") => usage.plan = plan_label(&status),
            Some("unauthenticated") => notes.push(
                crate::tr!(
                    "not signed in: use the agent's CLI",
                    "sem login: entre pelo CLI do agente"
                )
                .to_string(),
            ),
            _ => notes.push(
                crate::tr!(
                    "the agent reported no account",
                    "o agente não informou a conta"
                )
                .to_string(),
            ),
        }
    } else {
        notes.push(
            crate::tr!(
                "the agent does not report the account",
                "o agente não informa a conta"
            )
            .to_string(),
        );
    }

    if init.has(&["quota"]) {
        let mut quota = client.call("quota/status", json!({}), CALL);
        let empty =
            |quota: &Result<Value, _>| quota.as_ref().is_ok_and(|value| pools(value).is_empty());
        // Há agente que só informa a cota com uma sessão aberta. A sessão
        // não recebe prompt e é fechada em seguida.
        if empty(&quota)
            && let Some(dir) = probe_dir
            && std::fs::create_dir_all(dir).is_ok()
        {
            let opened = client.call(
                "session/new",
                json!({"cwd": dir, "mcpServers": []}),
                SESSION,
            );
            if let Ok(session) = opened {
                quota = client.call("quota/status", json!({}), CALL);
                if init.has(&["sessionCapabilities", "close"]) {
                    let _ = client.call(
                        "session/close",
                        json!({"sessionId": session["sessionId"]}),
                        CALL,
                    );
                }
            }
        }
        match quota {
            Ok(value) => {
                read_pools(&value, &mut usage);
                if usage.windows.is_empty() {
                    notes.push(
                        crate::tr!(
                            "the agent reported no limits",
                            "o agente não informou nenhum limite"
                        )
                        .to_string(),
                    );
                }
            }
            Err(error) => notes.push(brief(&crate::trf!("quota: {error}", "cota: {error}"))),
        }
    } else {
        notes.push(
            crate::tr!(
                "the agent does not report quota",
                "o agente não informa a cota"
            )
            .to_string(),
        );
    }
    usage.note = (!notes.is_empty()).then(|| notes.join("; "));
    usage
}

/// O rótulo do plano da conta ativa. O e-mail e a organização ficam de fora.
fn plan_label(status: &Value) -> Option<String> {
    let accounts = status["accounts"].as_array()?;
    let account = accounts
        .iter()
        .find(|account| account["active"] == true)
        .or(accounts.first())?;
    let label = account["label"].as_str()?.trim();
    // Um rótulo com cara de e-mail não é um plano.
    (!label.is_empty() && !label.contains('@')).then(|| crate::agents::usage::clean(label, 40))
}

fn pools(quota: &Value) -> &[Value] {
    quota["pools"].as_array().map_or(&[], Vec::as_slice)
}

/// Preenche `usage` com o que `quota/status` respondeu.
fn read_pools(quota: &Value, usage: &mut AgentUsage) {
    let text = |value: &Value| {
        value
            .as_str()
            .map(|text| crate::agents::usage::clean(text, 60))
            .filter(|text| !text.is_empty())
    };
    for pool in pools(quota) {
        let id = pool["poolId"].as_str().unwrap_or("");
        let meters = pool["meters"].as_array().map_or(&[][..], Vec::as_slice);
        match id {
            "credits" => {
                usage.credits = meters.iter().find_map(|meter| {
                    let left = meter["remaining"]
                        .as_f64()
                        .filter(|left| left.is_finite())?;
                    Some(grouped(left.max(0.0).round() as u64))
                });
            }
            "extra_usage" => {
                usage.extra_usage = Some(if pool["state"] == "unavailable" {
                    match text(&pool["description"]) {
                        Some(why) => crate::trf!("off ({why})", "desativado ({why})"),
                        None => crate::tr!("off", "desativado").to_string(),
                    }
                } else {
                    crate::tr!("on", "ativado").to_string()
                });
            }
            _ => {}
        }
        if id == "credits" {
            continue;
        }
        let group = text(&pool["label"]).or_else(|| text(&pool["poolId"]));
        for meter in meters {
            let Some(used) = meter["usedPercent"].as_f64() else {
                continue;
            };
            usage.windows.push(Window {
                group: group.clone().unwrap_or_default(),
                label: text(&meter["label"])
                    .or_else(|| text(&meter["meterId"]))
                    .unwrap_or_default(),
                used_permille: permille(used, 100.0),
                resets_at: meter["resetsAt"].as_str().and_then(parse_rfc3339),
            });
        }
    }
}

/// Os limites impressos por `agy usage`: uma linha por limite, com o grupo,
/// o nome, quanto resta e quando volta, separados por tabulações.
pub fn parse_agy(text: &str) -> Vec<Window> {
    text.lines()
        .filter_map(|line| {
            let cells: Vec<&str> = line.split('\t').map(str::trim).collect();
            let [group, label, left, rest @ ..] = cells.as_slice() else {
                return None;
            };
            let left = left.strip_suffix('%')?.trim().parse::<f64>().ok()?;
            Some(Window {
                group: crate::agents::usage::clean(group, 60),
                // O nome fala em quanto resta; o que se mostra é o usado.
                label: crate::agents::usage::clean(
                    label.strip_suffix(" Remaining").unwrap_or(label),
                    60,
                ),
                used_permille: permille(100.0 - left, 100.0),
                resets_at: rest.first().and_then(|at| parse_rfc3339(at)),
            })
        })
        .collect()
}

/// Os limites do Antigravity, pelo próprio `agy`.
pub fn read_agy(program: &Path) -> AgentUsage {
    let mut usage = AgentUsage::missing(Provider::Antigravity, "");
    let mut command = Command::new(program);
    command
        .arg("usage")
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    for name in super::INHERITED_VARS {
        if let Some(value) = std::env::var_os(name).filter(|value| !value.is_empty()) {
            command.env(name, value);
        }
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            usage.note = Some(brief(&crate::trf!(
                "could not start agy: {error}",
                "não foi possível abrir o agy: {error}"
            )));
            return usage;
        }
    };
    // A saída é curta e cabe no cano: dá para esperar o fim antes de ler.
    let deadline = std::time::Instant::now() + AGY;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if std::time::Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(20));
            }
            _ => break None,
        }
    };
    if !status.is_some_and(|status| status.success()) {
        let _ = child.kill();
        let _ = child.wait();
        usage.note = Some(match status {
            Some(status) => crate::trf!(
                "agy usage ended with {status}",
                "agy usage terminou com {status}"
            ),
            None => crate::tr!(
                "agy usage did not answer in time",
                "agy usage não respondeu a tempo"
            )
            .to_string(),
        });
        return usage;
    }
    let mut bytes = Vec::new();
    if let Some(stdout) = child.stdout.take() {
        use std::io::Read;
        let _ = stdout.take(64 * 1024).read_to_end(&mut bytes);
    }
    usage.source = Some("agy usage".to_string());
    usage.windows = parse_agy(&String::from_utf8_lossy(&bytes));
    usage.note = Some(if usage.windows.is_empty() {
        crate::tr!("agy reported no limits", "o agy não informou nenhum limite").to_string()
    } else {
        crate::tr!(
            "agy does not report plan or credits",
            "o agy não informa o plano nem os créditos"
        )
        .to_string()
    });
    usage
}

impl Snapshot {
    /// A leitura como JSON, para o arquivo e para `--json`.
    pub fn to_json(&self) -> Value {
        let agents: serde_json::Map<String, Value> = self
            .agents
            .iter()
            .map(|agent| {
                let windows: Vec<Value> = agent
                    .windows
                    .iter()
                    .map(|window| {
                        json!({
                            "group": window.group,
                            "label": window.label,
                            "used_percent": window.used_permille.map(|used| f64::from(used) / 10.0),
                            "resets_at": window.resets_at,
                            "level": Level::of(window.used_permille).key(),
                        })
                    })
                    .collect();
                let value = json!({
                    "source": agent.source,
                    "plan": agent.plan,
                    "level": agent.level().key(),
                    "windows": windows,
                    "credits": agent.credits,
                    "extra_usage": agent.extra_usage,
                    "note": agent.note,
                });
                (agent.provider.key().to_string(), value)
            })
            .collect();
        json!({"schema": 1, "read_at": self.read_at, "prompts_sent": 0, "agents": agents})
    }

    /// A leitura em texto, com uma barra por limite. Com `color`, a barra
    /// é verde, amarela perto do fim e vermelha quase esgotada; sem cor, o
    /// aviso é dito em palavras.
    pub fn render(&self, color: bool) -> String {
        let paint = |code: &str, text: &str| match color {
            true => format!("\x1b[{code}m{text}\x1b[0m"),
            false => text.to_string(),
        };
        let width = self
            .agents
            .iter()
            .flat_map(|agent| &agent.windows)
            .map(|window| window.name().chars().count())
            .max()
            .unwrap_or(0);
        let mut out = format!(
            "\n  {}\n",
            paint(
                "1;35",
                crate::tr!("SUBSCRIPTION USAGE", "USO DAS ASSINATURAS")
            )
        );
        for agent in &self.agents {
            let tone = match agent.level() {
                Level::Ok if agent.windows.is_empty() => "2",
                Level::Ok => "32",
                Level::Warn => "33",
                Level::Critical => "31",
            };
            out.push_str(&format!(
                "\n  {} {}",
                paint(tone, "●"),
                paint("1", name(agent.provider))
            ));
            if let Some(plan) = &agent.plan {
                out.push_str(&paint("2", &format!("  {plan}")));
            }
            out.push('\n');
            for window in &agent.windows {
                let label = window.name();
                let pad = " ".repeat(width - label.chars().count());
                let level = Level::of(window.used_permille);
                let tone = match level {
                    Level::Ok => "32",
                    Level::Warn => "33",
                    Level::Critical => "31",
                };
                let (bar, used) = match window.used_permille {
                    Some(used) => {
                        let full = bar_cells(used, BAR);
                        let bar = format!(
                            "{}{}",
                            paint(tone, &"█".repeat(full)),
                            paint("2", &"░".repeat(BAR - full))
                        );
                        (bar, percent(used))
                    }
                    None => (
                        paint("2", &"░".repeat(BAR)),
                        crate::tr!("N/A", "N/D").to_string(),
                    ),
                };
                let mut line = format!(
                    "    {label}{pad}  {bar}  {}",
                    paint(tone, &format!("{used:>7}"))
                );
                if let Some(at) = window.resets_at {
                    line.push_str(&paint(
                        "2",
                        &crate::trf!("  resets in {}", "  volta em {}", span(at - self.read_at)),
                    ));
                }
                if let Some(warning) = level.warning() {
                    line.push_str(&paint(&format!("1;{tone}"), &format!("  {warning}")));
                }
                out.push_str(&line);
                out.push('\n');
            }
            let mut detail = |label: &str, value: &str| {
                out.push_str(&format!("    {} {value}\n", paint("2", label)));
            };
            if let Some(credits) = &agent.credits {
                detail(crate::tr!("credits", "créditos"), credits);
            }
            if let Some(extra) = &agent.extra_usage {
                detail(crate::tr!("extra usage", "uso extra"), extra);
            }
            if let Some(note) = &agent.note {
                out.push_str(&format!(
                    "    {}\n",
                    paint("2", &crate::trf!("N/A: {note}", "N/D: {note}"))
                ));
            }
        }
        out
    }

    /// Grava a leitura em `path` de uma vez: quem lê o arquivo nunca vê
    /// metade dele.
    pub fn write(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut text = serde_json::to_string_pretty(&self.to_json()).unwrap_or_default();
        text.push('\n');
        let temp = path.with_extension("json.tmp");
        std::fs::write(&temp, text)?;
        std::fs::rename(&temp, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(used: u16) -> Window {
        Window {
            group: "Plano".into(),
            label: "Semanal".into(),
            used_permille: Some(used),
            resets_at: Some(1_000 + 3 * 3_600),
        }
    }

    fn agent(windows: Vec<Window>) -> AgentUsage {
        AgentUsage {
            windows,
            plan: Some("Plano Fictício".into()),
            note: None,
            ..AgentUsage::missing(Provider::Codex, "")
        }
    }

    #[test]
    fn a_failure_dump_becomes_one_short_line() {
        let dump = format!(
            "processo saiu com 1:\nfile:///caminho/da/maquina.js:108\n{}",
            "x".repeat(400)
        );
        let usage = AgentUsage::missing(Provider::Codex, format!("initialize: {dump}"));
        assert_eq!(
            usage.note.as_deref(),
            Some("initialize: processo saiu com 1:")
        );
        assert!(brief(&"y".repeat(400)).chars().count() <= 160);
    }

    #[test]
    fn levels_follow_the_thresholds() {
        assert_eq!(Level::of(None), Level::Ok);
        assert_eq!(Level::of(Some(799)), Level::Ok);
        assert_eq!(Level::of(Some(800)), Level::Warn);
        assert_eq!(Level::of(Some(949)), Level::Warn);
        assert_eq!(Level::of(Some(950)), Level::Critical);
        assert_eq!(
            agent(vec![window(10), window(960), window(820)]).level(),
            Level::Critical
        );
        assert_eq!(agent(Vec::new()).level(), Level::Ok);
    }

    #[test]
    fn agy_lines_become_windows() {
        let text = "Gemini Models\tWeekly Limit Remaining\t99%\t2026-12-29T23:51:15Z\n\
                    Claude and GPT models\tFive Hour Limit Remaining\t100%\t\n\
                    linha solta\n\
                    A\tB\tnão é número\t\n";
        let windows = parse_agy(text);
        assert_eq!(windows.len(), 2);
        assert_eq!(windows[0].group, "Gemini Models");
        assert_eq!(windows[0].label, "Weekly Limit");
        assert_eq!(windows[0].used_permille, Some(10));
        assert_eq!(windows[0].resets_at, parse_rfc3339("2026-12-29T23:51:15Z"));
        assert_eq!(
            (windows[1].used_permille, windows[1].resets_at),
            (Some(0), None)
        );
    }

    #[test]
    fn pools_become_windows_credits_and_extra_usage() {
        let quota = json!({"pools": [
            {"poolId": "codex", "meters": [
                {"meterId": "primary", "label": "Weekly limit", "usedPercent": 42,
                 "resetsAt": "2027-01-05T01:28:29.000Z"}]},
            {"poolId": "credits", "label": "Credits", "meters": [
                {"meterId": "balance", "remaining": 98765.6, "unit": "credits"}]},
            {"poolId": "extra_usage", "label": "Extra usage", "state": "unavailable",
             "description": "Disabled by your organization", "meters": []},
        ]});
        let mut usage = AgentUsage::missing(Provider::Codex, "");
        read_pools(&quota, &mut usage);
        assert_eq!(usage.windows.len(), 1);
        assert_eq!(usage.windows[0].group, "codex");
        assert_eq!(usage.windows[0].label, "Weekly limit");
        assert_eq!(usage.windows[0].used_permille, Some(420));
        assert_eq!(usage.credits.as_deref(), Some("98 766"));
        assert_eq!(
            usage.extra_usage.as_deref(),
            Some("desativado (Disabled by your organization)")
        );

        let mut on = AgentUsage::missing(Provider::Claude, "");
        read_pools(
            &json!({"pools": [{"poolId": "extra_usage", "state": "available"}]}),
            &mut on,
        );
        assert_eq!(on.extra_usage.as_deref(), Some("ativado"));
    }

    #[test]
    fn the_plan_label_never_carries_an_email() {
        let status = json!({"accounts": [
            {"label": "outra", "active": false},
            {"label": "ChatGPT Pro", "active": true, "email": "pessoa@example.com"}]});
        assert_eq!(plan_label(&status).as_deref(), Some("ChatGPT Pro"));
        let odd = json!({"accounts": [{"label": "pessoa@example.com", "active": true}]});
        assert_eq!(plan_label(&odd), None);
        assert_eq!(plan_label(&json!({})), None);
    }

    #[test]
    fn a_limit_near_the_end_is_said_in_words_and_in_yellow() {
        let snapshot = Snapshot {
            read_at: 1_000,
            agents: vec![agent(vec![window(315), window(850), window(990)])],
        };
        let plain = snapshot.render(false);
        assert!(
            plain.starts_with("\n  USO DAS ASSINATURAS\n\n  ● Codex  Plano Fictício\n"),
            "{plain}"
        );
        let bar = |full: usize| format!("{}{}", "█".repeat(full), "░".repeat(20 - full));
        let lines: Vec<&str> = plain.lines().collect();
        assert_eq!(
            lines[4],
            format!(
                "    Plano · Semanal  {}   31,5 %  volta em 3 h 00 min",
                bar(6)
            )
        );
        assert_eq!(
            lines[5],
            format!(
                "    Plano · Semanal  {}     85 %  volta em 3 h 00 min  perto do limite",
                bar(17)
            )
        );
        assert_eq!(
            lines[6],
            format!(
                "    Plano · Semanal  {}     99 %  volta em 3 h 00 min  quase esgotado",
                bar(19)
            )
        );
        assert!(!plain.contains('\x1b'));

        let colored = snapshot.render(true);
        // A barra e o percentual de cada limite levam a cor dele; o aviso,
        // a mesma cor em negrito.
        assert_eq!(colored.matches("\x1b[33m").count(), 2);
        assert_eq!(colored.matches("\x1b[1;33m").count(), 1);
        assert_eq!(colored.matches("\x1b[1;31m").count(), 1);
        // O ponto do agente segue o limite mais perto do fim.
        assert!(colored.contains("\x1b[31m●\x1b[0m"), "{colored:?}");
        // Nada é pintado de branco.
        assert!(!colored.contains("[37m") && !colored.contains("[97m"));
    }

    #[test]
    fn a_bar_lights_one_cell_for_any_use_and_fills_only_when_spent() {
        assert_eq!(bar_cells(0, 20), 0);
        assert_eq!(bar_cells(1, 20), 1);
        assert_eq!(bar_cells(500, 20), 10);
        assert_eq!(bar_cells(999, 20), 19);
        assert_eq!(bar_cells(1000, 20), 20);
        assert_eq!(bar_cells(2000, 20), 20);
        assert_eq!(bar_cells(500, 1), 1);
    }

    #[test]
    fn what_is_missing_is_shown_as_unavailable() {
        let snapshot = Snapshot {
            read_at: 0,
            agents: vec![AgentUsage::missing(
                Provider::Claude,
                "claude não encontrado",
            )],
        };
        let text = snapshot.render(false);
        assert!(
            text.contains("● Claude Code\n    N/D: claude não encontrado\n"),
            "{text}"
        );
        let json = snapshot.to_json();
        assert_eq!(json["agents"]["claude"]["plan"], Value::Null);
        assert_eq!(json["agents"]["claude"]["level"], "ok");
        assert_eq!(json["prompts_sent"], 0);
    }

    #[test]
    fn the_json_carries_percentages_and_levels() {
        let snapshot = Snapshot {
            read_at: 7,
            agents: vec![agent(vec![window(315), window(850)])],
        };
        let json = snapshot.to_json();
        let windows = &json["agents"]["codex"]["windows"];
        assert_eq!(windows[0]["used_percent"], 31.5);
        assert_eq!(windows[0]["level"], "ok");
        assert_eq!(windows[1]["level"], "warn");
        assert_eq!(json["agents"]["codex"]["level"], "warn");
        assert_eq!(
            (json["schema"].clone(), json["read_at"].clone()),
            (json!(1), json!(7))
        );
    }
}
