//! O cliente ACP e a leitura de uso, contra o agente fictício do simulador
//! (`clt sim acp`). Nenhum agente real é aberto e nenhum prompt é enviado.

mod common;

use std::time::Duration;

use clt::acp::usage::{Level, Sources, read_acp, read_all};
use clt::acp::{AcpError, Client, Launch, appserver};
use clt::agents::Provider;
use serde_json::json;

const LIMIT: Duration = Duration::from_secs(15);

fn fake(args: &[&str]) -> Launch {
    let mut launch = Launch::new(common::clt_bin());
    launch.args = ["sim", "acp"]
        .iter()
        .chain(args)
        .map(|arg| arg.to_string())
        .collect();
    launch
}

#[test]
fn the_client_negotiates_version_one_and_reads_the_capabilities() {
    let mut client = Client::start(&fake(&[])).expect("abrir");
    let init = client.initialize(LIMIT).expect("initialize");
    assert_eq!(init.agent_name.as_deref(), Some("agente-ficticio"));
    assert_eq!(init.agent_version.as_deref(), Some("1.2.3"));
    assert_eq!(init.auth_methods, ["api-key"]);
    assert!(init.has(&["auth", "status"]));
    assert!(init.has(&["quota"]));
    assert!(!init.has(&["sessionCapabilities", "fork"]));
}

#[test]
fn another_protocol_version_is_refused() {
    let mut client = Client::start(&fake(&["--protocol", "2"])).expect("abrir");
    assert!(matches!(client.initialize(LIMIT), Err(AcpError::Version(version)) if version == "2"));
}

#[test]
fn an_unknown_method_comes_back_as_the_agents_error() {
    let mut client = Client::start(&fake(&[])).expect("abrir");
    client.initialize(LIMIT).expect("initialize");
    match client.call("nao/existe", json!({}), LIMIT) {
        Err(AcpError::Agent { code, message }) => {
            assert_eq!(code, -32601);
            assert!(message.contains("nao/existe"));
        }
        other => panic!("esperava o erro do agente, veio {other:?}"),
    }
}

#[test]
fn notifications_are_kept_and_agent_requests_are_refused_by_default() {
    let mut client = Client::start(&fake(&["--asks"])).expect("abrir");
    client.initialize(LIMIT).expect("initialize");
    let session = client
        .call(
            "session/new",
            json!({"cwd": "/tmp", "mcpServers": []}),
            LIMIT,
        )
        .expect("session/new");
    assert_eq!(session["sessionId"], "sessao-ficticia");
    let notes = client.take_notifications();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].method, "session/update");
    assert_eq!(
        notes[0].params["update"]["sessionUpdate"],
        "available_commands_update"
    );
    assert!(client.take_notifications().is_empty());
}

#[test]
fn agent_requests_reach_the_handler() {
    let mut client = Client::start(&fake(&["--asks"])).expect("abrir");
    client.initialize(LIMIT).expect("initialize");
    let mut asked = Vec::new();
    client
        .call_with(
            "session/new",
            json!({"cwd": "/tmp", "mcpServers": []}),
            LIMIT,
            |method, params| {
                asked.push((method.to_string(), params["path"].clone()));
                Some(json!({"content": ""}))
            },
        )
        .expect("session/new");
    assert_eq!(
        asked,
        [("fs/read_text_file".to_string(), json!("/etc/hostname"))]
    );
}

#[test]
fn the_agent_is_born_in_a_clean_environment() {
    let dir = common::temp_dir("acp-env");
    let out = dir.join("env.txt");
    let mut launch = fake(&["--env-out", out.to_str().expect("caminho")]);
    launch.env.push(("CODEX_PATH".into(), "/bin/true".into()));
    // O ambiente do CLT tem uma chave de API, um token e uma variável
    // qualquer: nenhum deles chega ao agente.
    let mut client = Client::start_with(&launch, |name| match name {
        "HOME" => Some("/casa".into()),
        "PATH" => std::env::var_os("PATH"),
        _ => None,
    })
    .expect("abrir");
    client.initialize(LIMIT).expect("initialize");
    let names = std::fs::read_to_string(&out).expect("ler");
    let names: Vec<&str> = names.lines().collect();
    assert_eq!(names, ["CODEX_PATH", "HOME", "PATH"]);
}

#[test]
fn nothing_from_the_real_environment_leaks_beyond_the_allowed_names() {
    let dir = common::temp_dir("acp-env-real");
    let out = dir.join("env.txt");
    let mut client =
        Client::start(&fake(&["--env-out", out.to_str().expect("caminho")])).expect("abrir");
    client.initialize(LIMIT).expect("initialize");
    let names = std::fs::read_to_string(&out).expect("ler");
    for name in names.lines() {
        assert!(
            clt::acp::INHERITED_VARS.contains(&name),
            "{name} não devia chegar ao agente"
        );
    }
}

#[test]
fn usage_comes_with_plan_limit_and_credits_but_no_account_data() {
    let usage = read_acp(
        Provider::Codex,
        &fake(&["--plan", "ChatGPT Pro", "--used", "85"]),
        None,
    );
    assert_eq!(usage.plan.as_deref(), Some("ChatGPT Pro"));
    assert_eq!(usage.source.as_deref(), Some("ACP · agente-ficticio 1.2.3"));
    assert_eq!(usage.windows.len(), 1);
    assert_eq!(usage.windows[0].used_permille, Some(850));
    assert_eq!(usage.level(), Level::Warn);
    assert_eq!(usage.credits.as_deref(), Some("1 234"));
    assert_eq!(usage.note, None);
    assert!(!format!("{usage:?}").contains("example.com"));
}

#[test]
fn a_quota_that_needs_a_session_opens_one_only_with_a_probe_folder() {
    let launch = fake(&["--quota", "session", "--used", "31.5"]);
    let without = read_acp(Provider::Claude, &launch, None);
    assert!(without.windows.is_empty());
    assert_eq!(
        without.note.as_deref(),
        Some("o agente não informou nenhum limite")
    );

    let dir = common::temp_dir("acp-probe").join("usage-probe");
    let with = read_acp(Provider::Claude, &launch, Some(&dir));
    assert!(dir.is_dir());
    assert_eq!(with.windows.len(), 1);
    assert_eq!(with.windows[0].used_permille, Some(315));
    assert_eq!(
        with.extra_usage.as_deref(),
        Some("desativado (Disabled by your organization)")
    );
    assert_eq!(with.note, None);
}

#[test]
fn what_the_agent_does_not_report_is_noted() {
    let none = read_acp(Provider::Codex, &fake(&["--quota", "none"]), None);
    assert_eq!(none.note.as_deref(), Some("o agente não informa a cota"));
    assert!(none.plan.is_some());

    let out = read_acp(Provider::Codex, &fake(&["--logged-out"]), None);
    assert_eq!(out.plan, None);
    assert!(out.note.is_some_and(|note| note.contains("sem login")));

    let wrong = read_acp(Provider::Codex, &fake(&["--protocol", "9"]), None);
    assert!(
        wrong
            .note
            .is_some_and(|note| note.starts_with("initialize:"))
    );
}

#[test]
fn claude_reports_plan_and_limits_by_itself_without_an_adapter() {
    use clt::acp::usage::read_claude;
    let dir = common::temp_dir("acp-claude-uso");
    let usage = read_claude(&fake(&["--claude", "--plan", "max"]), Some(&dir));
    assert_eq!(usage.note, None);
    assert_eq!(usage.source.as_deref(), Some("claude"));
    assert_eq!(usage.plan.as_deref(), Some("Claude Max"));
    let seen: Vec<(String, Option<u16>)> = usage
        .windows
        .iter()
        .map(|window| (window.name(), window.used_permille))
        .collect();
    assert_eq!(
        seen,
        [
            ("Plano · limite de 5 h".to_string(), Some(125)),
            ("Plano · limite semanal".to_string(), Some(900)),
            ("Modelo B · limite semanal".to_string(), Some(30)),
        ]
    );
    assert!(usage.windows[0].resets_at.is_some());
    assert_eq!(usage.extra_usage.as_deref(), Some("desativado"));
    assert_eq!(usage.level(), Level::Warn);

    // Um login que não é o da assinatura não tem limites de plano a ler.
    let other = read_claude(&fake(&["--claude", "--api-key"]), Some(&dir));
    assert!(other.windows.is_empty());
    assert!(
        other
            .note
            .as_deref()
            .is_some_and(|note| note.contains("não é o de uma assinatura"))
    );
}

#[test]
fn a_reading_covers_the_three_agents_and_goes_to_a_file() {
    let dir = common::temp_dir("acp-all");
    let agy = dir.join("agy");
    std::fs::write(&agy, "#!/bin/sh\nprintf 'Gemini Models\\tWeekly Limit Remaining\\t3%%\\t2030-01-01T00:00:00Z\\n'\n")
        .expect("escrever");
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&agy, std::fs::Permissions::from_mode(0o755)).expect("permissão");
    }
    let sources = Sources {
        codex: Some(fake(&["--app-server", "--plan", "pro"])),
        claude: None,
        antigravity: Some(agy),
        probe_dir: None,
    };
    let snapshot = read_all(&sources, 1_000);
    let providers: Vec<Provider> = snapshot.agents.iter().map(|agent| agent.provider).collect();
    assert_eq!(providers, Provider::ALL);
    assert_eq!(snapshot.agents[0].plan.as_deref(), Some("ChatGPT Pro"));
    assert!(
        snapshot.agents[1]
            .note
            .as_deref()
            .is_some_and(|note| note.contains("claude não encontrado"))
    );
    assert_eq!(snapshot.agents[2].windows[0].used_permille, Some(970));
    assert_eq!(snapshot.agents[2].level(), Level::Critical);

    let file = dir.join("dados").join("usage.json");
    snapshot.write(&file).expect("gravar");
    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&file).expect("ler")).expect("json");
    assert_eq!(saved, snapshot.to_json());
    assert_eq!(saved["agents"]["antigravity"]["level"], "critical");
    assert!(!dir.join("dados").join("usage.json.tmp").exists());
    assert!(!saved.to_string().contains("example.com"));
}

#[test]
fn the_usage_command_prints_and_saves_without_agents_installed() {
    let dir = common::temp_dir("acp-cli");
    let empty = dir.join("bin");
    std::fs::create_dir_all(&empty).expect("criar");
    let output = std::process::Command::new(common::clt_bin())
        .arg("usage")
        .env_clear()
        .env("PATH", &empty)
        .env("CLT_HOME", dir.join("clt"))
        .env("CLT_LANG", "pt")
        .output()
        .expect("rodar");
    assert!(output.status.success());
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.starts_with("\n  USO DAS ASSINATURAS\n"), "{text}");
    assert!(
        text.contains("● Codex\n    N/D: codex não encontrado\n"),
        "{text}"
    );
    assert!(
        text.contains("● Antigravity\n    N/D: agy não encontrado"),
        "{text}"
    );
    assert!(!text.contains('\x1b'));
    assert!(dir.join("clt").join("usage.json").is_file());

    let json = std::process::Command::new(common::clt_bin())
        .args(["usage", "--json", "--no-file"])
        .env_clear()
        .env("PATH", &empty)
        .env("CLT_HOME", dir.join("outro"))
        .output()
        .expect("rodar");
    let value: serde_json::Value = serde_json::from_slice(&json.stdout).expect("json");
    assert_eq!(value["schema"], 1);
    assert!(!dir.join("outro").exists());
}

// -- Codex pelo servidor do próprio CLI ---------------------------------------

#[test]
fn codex_is_read_from_its_own_server_without_an_adapter() {
    let usage = appserver::read(&fake(&["--app-server", "--plan", "pro", "--used", "96"]));
    assert_eq!(usage.source.as_deref(), Some("codex app-server"));
    assert_eq!(usage.plan.as_deref(), Some("ChatGPT Pro"));
    assert_eq!(usage.windows.len(), 1);
    assert_eq!(usage.windows[0].name(), "codex · limite semanal");
    assert_eq!(usage.windows[0].used_permille, Some(960));
    assert_eq!(usage.windows[0].resets_at, Some(1_893_456_000));
    assert_eq!(usage.level(), Level::Critical);
    assert_eq!(usage.credits.as_deref(), Some("1 234"));
    assert_eq!(usage.note, None);
    assert!(!format!("{usage:?}").contains("example.com"));
    assert!(!format!("{usage:?}").contains("ficticia"));
}

#[test]
fn a_codex_login_by_api_key_is_not_shown_as_a_subscription() {
    let usage = appserver::read(&fake(&["--app-server", "--api-key"]));
    assert_eq!(usage.plan, None);
    assert!(usage.windows.is_empty());
    assert_eq!(usage.credits, None);
    assert_eq!(
        usage.note.as_deref(),
        Some("o login do Codex não é o do ChatGPT (apiKey)")
    );

    let out = appserver::read(&fake(&["--app-server", "--logged-out"]));
    assert_eq!(
        out.note.as_deref(),
        Some("sem login: entre com `codex login`")
    );
}

#[test]
fn the_real_codex_arguments_are_accepted_by_the_stand_in() {
    // O que a detecção acrescenta ao `codex` de verdade não atrapalha o
    // fictício, que é chamado do mesmo jeito.
    let mut launch = fake(&["--app-server", "--plan", "plus"]);
    launch
        .args
        .extend(appserver::ARGS.iter().map(|arg| arg.to_string()));
    assert_eq!(
        appserver::read(&launch).plan.as_deref(),
        Some("ChatGPT Plus")
    );
}
