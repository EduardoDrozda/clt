//! Ponto de entrada do `clt`.

#![forbid(unsafe_code)]

use std::fs::{self, OpenOptions};
use std::io::{self, IsTerminal};
use std::process::ExitCode;
use std::sync::{Arc, Mutex};

use anyhow::Context;
use clap::Parser;
use clt::agents;
use clt::app::{self, App, Setup};
use clt::cli::{Cli, Command, LogLevel, ThemeName};
use clt::config;
use clt::config::settings::{Key, Overrides, Settings, Source, Value};
use clt::profile_cli;
use clt::sim;
use clt::storage::Store;
use clt::terminal::{EngineConfig, Palette};
use clt::tui::layout::Side;
use clt::tui::{Ui, UiOptions};

fn main() -> ExitCode {
    clt::i18n::start_program();
    let mut cli = Cli::parse();
    let result = match cli.command.take() {
        Some(Command::Sim(args)) => sim::run(args).map_err(anyhow::Error::from),
        Some(Command::Agents) => {
            list_agents();
            Ok(0)
        }
        Some(Command::ListAgents) => profiles(|store| profile_cli::list(store)),
        Some(Command::CreateAgent(args)) => profiles(|store| profile_cli::create(store, &args)),
        Some(Command::EditAgent(args)) => profiles(|store| profile_cli::edit(store, &args)),
        Some(Command::RemoveAgent(args)) => profiles(|store| profile_cli::remove(store, &args)),
        Some(Command::Usage(args)) => usage(&args),
        None => run_tui(&cli).map(|()| 0),
    };
    match result {
        Ok(code) => ExitCode::from(u8::try_from(code).unwrap_or(1)),
        Err(error) => {
            eprintln!("clt: {error:#}");
            ExitCode::FAILURE
        }
    }
}

/// Intervalo mínimo entre duas leituras de uso: os limites mudam devagar.
const USAGE_WATCH_FLOOR: u64 = 60;

/// Lê o uso das assinaturas, mostra e guarda em `~/.clt/usage.json`. Com
/// `--watch`, repete em primeiro plano até ser interrompido.
fn usage(args: &clt::cli::UsageArgs) -> anyhow::Result<i32> {
    use std::io::IsTerminal;

    let home = config::clt_home();
    let sources = clt::acp::usage::Sources::detect(
        std::env::var_os("PATH").as_deref(),
        home.as_ref().map(|home| home.join("usage-probe")),
    );
    let file = home
        .filter(|_| !args.no_file)
        .map(|home| home.join("usage.json"));
    let color = std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none();
    loop {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| {
                i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
            });
        let snapshot = clt::acp::usage::read_all(&sources, now);
        if args.json {
            println!("{:#}", snapshot.to_json());
        } else {
            print!("{}", snapshot.render(color));
        }
        if let Some(file) = &file {
            snapshot.write(file).with_context(|| {
                clt::trf!("writing {}", "gravar {}", config::display_path(file))
            })?;
            if !args.json {
                println!(
                    "\n{}",
                    clt::trf!("Saved to {}", "Guardado em {}", config::display_path(file))
                );
            }
        }
        let Some(seconds) = args.watch else {
            return Ok(0);
        };
        std::thread::sleep(std::time::Duration::from_secs(
            seconds.max(USAGE_WATCH_FLOOR),
        ));
        if !args.json {
            println!();
        }
    }
}

/// Executa um comando de perfis sobre o banco do CLT e mostra o resultado.
/// Um pedido recusado sai com código 2, sem nada guardado.
fn profiles(run: impl FnOnce(&mut Store) -> Result<String, String>) -> anyhow::Result<i32> {
    let Some(database) = config::database_path() else {
        anyhow::bail!(clt::tr!(
            "nowhere to store the data: set HOME or CLT_HOME",
            "não há onde guardar os dados: defina HOME ou CLT_HOME"
        ));
    };
    let mut store = Store::open(&database)
        .with_context(|| clt::trf!("opening {}", "abrir {}", config::display_path(&database)))?;
    use_stored_language(&store);
    match run(&mut store) {
        Ok(text) => {
            println!("{text}");
            Ok(0)
        }
        Err(message) => {
            eprintln!("clt: {message}");
            Ok(2)
        }
    }
}

/// Os comandos de perfis seguem o idioma das configurações, como a interface.
fn use_stored_language(store: &Store) {
    let stored = store.settings().unwrap_or_default();
    let settings = Settings::read(
        config::config_path().as_deref(),
        &stored,
        &Overrides::default(),
    );
    if let (Value::Choice(code), source) = settings.value(Key::Language)
        && source != Source::Default
    {
        clt::i18n::choose(Some(code));
    }
}

/// Informa quais CLIs de agentes estão instalados.
fn list_agents() {
    for detected in agents::detect_all() {
        let adapter = detected.provider.adapter();
        match &detected.executable {
            Some(path) => println!(
                "{} {:<24} {}    {}",
                adapter.icon(),
                adapter.display_name(),
                clt::tr!("available", "disponível"),
                path.display()
            ),
            None => println!(
                "{} {:<24} {}",
                adapter.icon(),
                adapter.display_name(),
                clt::trf!(
                    "unavailable  `{}` not found in PATH",
                    "indisponível  `{}` não encontrado no PATH",
                    adapter.executables().join("` / `")
                )
            ),
        }
    }
}

fn run_tui(cli: &Cli) -> anyhow::Result<()> {
    // A forma canônica é a que identifica a sessão do diretório.
    let cwd = match &cli.cwd {
        Some(dir) => dir.clone(),
        None => std::env::current_dir().context(clt::tr!(
            "getting the current directory",
            "obter o diretório atual"
        ))?,
    };
    let cwd = fs::canonicalize(&cwd).with_context(|| {
        clt::trf!(
            "invalid directory: {}",
            "diretório inválido: {}",
            cwd.display()
        )
    })?;
    anyhow::ensure!(
        cwd.is_dir(),
        clt::trf!(
            "not a directory: {}",
            "não é um diretório: {}",
            cwd.display()
        )
    );

    anyhow::ensure!(
        io::stdin().is_terminal() && io::stdout().is_terminal(),
        clt::tr!(
            "the interface needs an interactive terminal (standard input and output)",
            "a interface precisa de um terminal interativo (entrada e saída padrão)"
        )
    );

    // O banco é aberto antes de a interface tomar o terminal: uma falha
    // aqui ainda pode ser lida normalmente.
    let (Some(database), Some(worktrees_dir)) = (config::database_path(), config::worktrees_dir())
    else {
        anyhow::bail!(clt::tr!(
            "nowhere to store the data: set HOME or CLT_HOME",
            "não há onde guardar os dados: defina HOME ou CLT_HOME"
        ));
    };
    let store = Store::open(&database)
        .with_context(|| clt::trf!("opening {}", "abrir {}", config::display_path(&database)))?;

    // As configurações: a linha de comando, o `config.toml` (só lido) e o
    // que foi mudado de dentro do CLT, nessa ordem. Um arquivo com erro não
    // impede a abertura: o problema é mostrado na interface.
    let config_file = config::config_path();
    // Sem conseguir ler o que foi guardado, o CLT abre com o arquivo e os
    // padrões, e diz isso.
    let (stored, unread) = match store.settings() {
        Ok(stored) => (stored, None),
        Err(error) => (Vec::new(), Some(error)),
    };
    let mut settings = Settings::read(
        config_file.as_deref(),
        &stored,
        &Overrides {
            theme: cli.theme.map(ThemeName::key),
            scrollback: cli.scrollback,
            mouse: cli.no_mouse.then_some(false),
            log_level: cli.log_level.map(LogLevel::key),
        },
    );
    if let Some(error) = &unread {
        settings.report(clt::trf!(
            "settings saved by /settings could not be read: {error}",
            "as configurações guardadas pelo /settings não puderam ser lidas: {error}"
        ));
    }
    // O nível do log é uma configuração: o registro começa depois de lê-las.
    init_logging(settings.log_level());
    if let Some(error) = unread {
        tracing::warn!(%error, "configurações guardadas não lidas");
    }

    let config = EngineConfig {
        scrollback_lines: settings.scrollback(),
        submit_pause: settings.submit_pause(),
        submit_reaction_timeout: settings.reaction_timeout(),
        palette: Arc::new(Palette::default()),
        // Diagnóstico: `CLT_PTY_DUMP=<dir>` grava a saída bruta de cada PTY.
        dump_dir: std::env::var_os("CLT_PTY_DUMP")
            .filter(|v| !v.is_empty())
            .map(Into::into),
        ..EngineConfig::default()
    };

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context(clt::tr!(
            "starting the async runtime",
            "iniciar o runtime assíncrono"
        ))?;

    let mut ui = Ui::init(UiOptions {
        mouse: settings.mouse(),
    })
    .context(clt::tr!("setting up the terminal", "preparar o terminal"))?;
    // O tamanho inicial dos PTYs já conta com a barra lateral, como as
    // configurações a pedem.
    let side = Side {
        enabled: settings.sidebar(),
        width: settings.sidebar_width(),
        right: settings.sidebar_right(),
    };
    let panel = ui.panel_size(side).context(clt::tr!(
        "getting the terminal size",
        "obter o tamanho do terminal"
    ))?;
    let (mut app, events) = App::new(Setup {
        engine: config,
        store,
        start_dir: cwd,
        worktrees_dir,
        agent_path: None,
        agent_home: None,
        settings,
        config_file,
        panel,
    })
    .context(clt::tr!(
        "loading sessions, chats and profiles",
        "carregar sessões, chats e perfis"
    ))?;

    // Falhas ao abrir os terminais pedidos na linha de comando não impedem
    // a interface de subir; são reunidas e mostradas ao sair.
    let mut failures = Vec::new();
    if !(cli.open.is_empty() && cli.exec.is_empty())
        && let Err(message) = app.ensure_chat()
    {
        failures.push(message);
    }
    // As abas guardadas da última vez vêm antes das pedidas agora.
    let kept = app.tabs().len();
    for name in &cli.open {
        if let Err(message) = app.open_named(name) {
            failures.push(message);
        }
    }
    for command in &cli.exec {
        if let Err(message) = app.open_command(command) {
            failures.push(format!("{command}: {message}"));
        }
    }
    // De várias abas pedidas na linha de comando, fica à vista a primeira.
    if app.tabs().len() > kept + 1 {
        app.apply(app::Action::SelectTab(kept));
    }
    // A falha aparece já na interface; a lista completa sai ao terminar.
    if let Some(first) = failures.first() {
        app.report_startup_failure(first);
    }

    let outcome = runtime.block_on(app::run(&mut app, &mut ui, events));

    // Ordem importa: primeiro devolve o terminal ao usuário, depois encerra
    // os processos (o que pode levar até a carência configurada).
    drop(ui);
    let running = app.running_count();
    if running > 0 {
        eprintln!(
            "clt: {}",
            clt::trf!(
                "closing {running} process(es)…",
                "encerrando {running} processo(s)…"
            )
        );
    }
    app.shutdown();
    for failure in failures {
        eprintln!("clt: {failure}");
    }
    outcome
}

/// Grava logs estruturados em `~/.clt/logs/clt.log`. A saída padrão pertence
/// à interface, então sem diretório de logs o CLT simplesmente não registra.
fn init_logging(level: &str) {
    let Some(dir) = config::logs_dir() else {
        return;
    };
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    let Ok(file) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("clt.log"))
    else {
        return;
    };
    let level = match level {
        "error" => tracing::Level::ERROR,
        "warn" => tracing::Level::WARN,
        "debug" => tracing::Level::DEBUG,
        "trace" => tracing::Level::TRACE,
        _ => tracing::Level::INFO,
    };
    let _ = tracing_subscriber::fmt()
        .with_max_level(level)
        .with_ansi(false)
        .with_writer(Mutex::new(file))
        .try_init();
}
