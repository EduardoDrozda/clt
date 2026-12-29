//! Benchmark do motor de terminais e da interface do CLT.
//!
//! Uso: `cargo bench --bench terminals -- [--counts 1,10,30,50,100]`
//!
//! Cada medição roda em um processo próprio (este binário se reexecuta), para
//! que a memória de um cenário não contamine a do seguinte. Nenhum agente
//! real é usado: os terminais executam o simulador `clt sim`, de modo que os
//! números refletem o custo do CLT, não o dos agentes.
//!
//! Dois níveis de medição:
//! - **motor**: `App` + renderização em um terminal de teste, dentro deste
//!   processo (latências internas, vazão, memória do motor);
//! - **binário**: o `clt` real hospedado em um PTY, medido de fora
//!   (memória e CPU do processo, latências de ponta a ponta).

use std::collections::BTreeMap;
use std::fmt::Display;
use std::fs;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use clt::app::{Action, App, Setup};
use clt::config::settings::Settings;
use clt::storage::Store;
use clt::terminal::{
    Emulator, EmulatorHost, EngineConfig, Key, KeyInput, Mods, Palette, Snapshot, SpawnSpec,
    TermSize, Terminal, TerminalEvent, TerminalId, TerminalManager,
};
use clt::tui::layout;
use clt::tui::theme::{ColorDepth, Theme};
use clt::tui::view::{self, ViewState};
use ratatui::backend::TestBackend;
use tokio::sync::mpsc::Receiver;

const CLT: &str = env!("CARGO_BIN_EXE_clt");
/// Janela do "usuário" usada em todas as medições. Com a barra lateral e a
/// moldura do CLT, sobra um painel de 120×35 para os programas — o mesmo
/// tamanho medido na Fase 1, o que mantém os números comparáveis. Até a
/// Fase 6 a janela tinha 41 linhas; a moldura da área de entrada, da Fase 7,
/// ocupa mais duas.
const COLS: u16 = 148;
const ROWS: u16 = 44;
const CHILD_ENV: &str = "CLT_BENCH_CHILD";
const TIMEOUT: Duration = Duration::from_secs(120);
/// Pausa entre interações medidas, para não medir o limitador de quadros.
const HUMAN_PAUSE: Duration = Duration::from_millis(25);

fn main() {
    if let Ok(scenario) = std::env::var(CHILD_ENV) {
        let mut out = Metrics::default();
        match scenario.split_once(':') {
            Some(("engine", n)) => engine_scenario(n.parse().unwrap(), &mut out),
            Some(("idle", n)) => binary_idle_scenario(n.parse().unwrap(), &mut out),
            Some(("active", n)) => binary_active_scenario(n.parse().unwrap(), &mut out),
            Some(("working", n)) => binary_working_scenario(n.parse().unwrap(), &mut out),
            _ => match scenario.as_str() {
                "parser" => parser_scenario(&mut out),
                "pty" => pty_scenario(&mut out),
                "startup" => startup_scenario(&mut out),
                "store" => store_scenario(&mut out),
                other => panic!("cenário desconhecido: {other}"),
            },
        }
        out.print();
        return;
    }

    let args: Vec<String> = std::env::args().collect();
    let counts: Vec<usize> = args
        .iter()
        .position(|a| a == "--counts")
        .and_then(|i| args.get(i + 1))
        .map(|list| list.split(',').filter_map(|n| n.parse().ok()).collect())
        .unwrap_or_else(|| vec![1, 10, 30, 50, 100]);

    report(&counts);
}

// ---------------------------------------------------------------------------
// Relatório (processo pai)
// ---------------------------------------------------------------------------

type Row = BTreeMap<String, String>;

fn run_child(scenario: &str) -> Row {
    eprintln!("  medindo {scenario}…");
    let exe = std::env::current_exe().expect("caminho do benchmark");
    let output = Command::new(exe)
        .env(CHILD_ENV, scenario)
        .output()
        .expect("executar cenário");
    if !output.status.success() {
        eprintln!("{}", String::from_utf8_lossy(&output.stderr));
        panic!("o cenário {scenario} falhou");
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| line.split_once('='))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn cell(row: &Row, key: &str) -> String {
    row.get(key).cloned().unwrap_or_else(|| "—".to_string())
}

fn table(title: &str, header: &[&str], keys: &[&str], rows: &[(usize, Row)]) {
    println!("\n### {title}\n");
    println!("| Terminais | {} |", header.join(" | "));
    println!("|---:|{}", "---:|".repeat(header.len()));
    for (n, row) in rows {
        let cells: Vec<String> = keys.iter().map(|k| cell(row, k)).collect();
        println!("| {n} | {} |", cells.join(" | "));
    }
}

fn report(counts: &[usize]) {
    let command_output = |program: &str, args: &[&str]| {
        Command::new(program)
            .args(args)
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "desconhecido".to_string())
    };
    let proc_field = |path: &str, key: &str| {
        fs::read_to_string(path)
            .ok()
            .and_then(|text| {
                text.lines()
                    .find(|l| l.starts_with(key))
                    .and_then(|l| l.split_once(':'))
                    .map(|(_, v)| v.trim().to_string())
            })
            .unwrap_or_else(|| "desconhecido".to_string())
    };

    println!("## Ambiente\n");
    println!(
        "- Data: {}",
        command_output("date", &["-u", "+%Y-%m-%d %H:%M UTC"])
    );
    println!("- CPU: {}", proc_field("/proc/cpuinfo", "model name"));
    println!(
        "- Núcleos lógicos: {}",
        std::thread::available_parallelism().map_or(0, usize::from)
    );
    println!(
        "- Memória total: {}",
        proc_field("/proc/meminfo", "MemTotal")
    );
    println!(
        "- Kernel: {}",
        fs::read_to_string("/proc/sys/kernel/osrelease")
            .map(|s| s.trim().to_string())
            .unwrap_or_default()
    );
    println!("- Compilador: {}", command_output("rustc", &["-V"]));
    println!(
        "- CLT: {} (perfil de release, LTO)",
        env!("CARGO_PKG_VERSION")
    );
    let panel = layout::panel_size(COLS, ROWS, true);
    println!(
        "- Janela: {COLS}×{ROWS} (painel dos programas: {}×{}); scrollback padrão: {} linhas",
        panel.cols,
        panel.rows,
        EngineConfig::default().scrollback_lines
    );
    println!(
        "- Binário `clt`: {:.2} MiB",
        fs::metadata(CLT).map_or(0.0, |m| m.len() as f64 / 1048576.0)
    );

    let engine: Vec<(usize, Row)> = counts
        .iter()
        .map(|&n| (n, run_child(&format!("engine:{n}"))))
        .collect();
    let idle: Vec<(usize, Row)> = counts
        .iter()
        .map(|&n| (n, run_child(&format!("idle:{n}"))))
        .collect();
    let active: Vec<(usize, Row)> = counts
        .iter()
        .map(|&n| (n, run_child(&format!("active:{n}"))))
        .collect();
    let working: Vec<(usize, Row)> = counts
        .iter()
        .map(|&n| (n, run_child(&format!("working:{n}"))))
        .collect();
    let binary: Vec<(usize, Row)> = idle
        .into_iter()
        .zip(active)
        .zip(working)
        .map(|(((n, mut a), (_, b)), (_, c))| {
            a.extend(b);
            a.extend(c);
            (n, a)
        })
        .collect();

    println!("\n## Binário `clt` real (medido de fora, em um PTY)");
    table(
        "Memória e CPU do processo do CLT",
        &[
            "RSS em repouso (MiB)",
            "RSS com saída contínua (MiB)",
            "Threads",
            "CPU em repouso (%)",
            "CPU com indicadores piscando (%)",
            "CPU com saída contínua (%)",
        ],
        &[
            "rss_idle_mib",
            "rss_active_mib",
            "threads",
            "cpu_idle_pct",
            "cpu_blink_pct",
            "cpu_active_pct",
        ],
        &binary,
    );
    table(
        "Latência de ponta a ponta (ms)",
        &[
            "Tecla→tela p50",
            "Tecla→tela p99",
            "Tecla→tela máx.",
            "Troca de aba p50",
            "Troca de aba p99",
            "Troca de aba máx.",
            "Encerramento",
        ],
        &[
            "key_p50", "key_p99", "key_max", "tab_p50", "tab_p99", "tab_max", "quit_ms",
        ],
        &binary,
    );

    println!("\n## Motor (dentro do processo de medição)");
    table(
        "Memória do motor",
        &[
            "Criação de todos (ms)",
            "RSS em repouso (MiB)",
            "RSS com scrollback cheio (MiB)",
            "Por terminal, scrollback cheio (MiB)",
            "Threads",
            "Descritores",
            "RSS dos simuladores (MiB)",
        ],
        &[
            "spawn_ms",
            "rss_idle_mib",
            "rss_full_mib",
            "per_terminal_mib",
            "threads",
            "fds",
            "children_rss_mib",
        ],
        &engine,
    );
    table(
        "Vazão com todos os terminais emitindo ao mesmo tempo",
        &[
            "Volume (MiB)",
            "Tempo (s)",
            "Vazão (MiB/s)",
            "CPU do CLT (s)",
        ],
        &["flood_mib", "flood_s", "flood_mib_s", "flood_cpu_s"],
        &engine,
    );
    table(
        "Latências internas (ms)",
        &[
            "Quadro (média)",
            "Troca de aba p50",
            "Troca de aba p99",
            "Tecla→quadro p50",
            "Tecla→quadro p99",
            "Tecla→quadro sob carga p50",
            "Tecla→quadro sob carga p99",
        ],
        &[
            "frame_mean",
            "tab_p50",
            "tab_p99",
            "key_p50",
            "key_p99",
            "key_load_p50",
            "key_load_p99",
        ],
        &engine,
    );
    table(
        "Encerramento",
        &["Tempo para encerrar todos (ms)", "Processos remanescentes"],
        &["shutdown_ms", "leftover"],
        &engine,
    );

    let parser = run_child("parser");
    let pty = run_child("pty");
    let startup = run_child("startup");
    println!("\n## Um terminal\n");
    println!("| Medição | Resultado |");
    println!("|---|---:|");
    for (label, row, key) in [
        ("Emulador isolado, sem PTY (MiB/s)", &parser, "parser_mib_s"),
        ("Emulador isolado (linhas/s)", &parser, "parser_lines_s"),
        (
            "PTY + emulador, um processo emitindo (MiB/s)",
            &pty,
            "pty_mib_s",
        ),
        ("PTY + emulador (linhas/s)", &pty, "pty_lines_s"),
        ("`clt --version`, mediana (ms)", &startup, "version_ms"),
        (
            "Início até a primeira tela, mediana (ms)",
            &startup,
            "first_frame_ms",
        ),
        (
            "Início até a primeira tela, pior caso (ms)",
            &startup,
            "first_frame_max_ms",
        ),
        (
            "Primeira execução (cria o banco) até a primeira tela, mediana (ms)",
            &startup,
            "first_run_ms",
        ),
        (
            "Início com 20 sessões e 200 chats gravados, mediana (ms)",
            &startup,
            "first_frame_200_ms",
        ),
        (
            "Início até o prompt de um programa, mediana (ms)",
            &startup,
            "first_prompt_ms",
        ),
        (
            "Início com 200 chats, 60 abas guardadas e 2 000 prompts gravados, mediana (ms)",
            &startup,
            "first_frame_saved_ms",
        ),
    ] {
        println!("| {label} | {} |", cell(row, key));
    }

    let store = run_child("store");
    println!("\n## Gravações no banco (arquivo em disco, uma por evento)\n");
    println!("| Gravação | Mediana (ms) | p99 (ms) | Pior caso (ms) |");
    println!("|---|---:|---:|---:|");
    for (label, key) in [
        ("Prompt enviado (histórico do chat)", "prompt"),
        ("O que o agente informou (modelo, tokens)", "seen"),
        ("Aba de agente aberta e fechada", "tab"),
        ("Saída do CLT (30 abas, 10 chats, rascunhos)", "exit"),
    ] {
        println!(
            "| {label} | {} | {} | {} |",
            cell(&store, &format!("{key}_p50")),
            cell(&store, &format!("{key}_p99")),
            cell(&store, &format!("{key}_max"))
        );
    }
    println!(
        "\nModo de sincronização do SQLite nestas medições: `synchronous = {}`.",
        cell(&store, "synchronous")
    );
}

// ---------------------------------------------------------------------------
// Utilitários de medição
// ---------------------------------------------------------------------------

#[derive(Default)]
struct Metrics(Vec<(String, String)>);

impl Metrics {
    fn put(&mut self, key: &str, value: impl Display) {
        self.0.push((key.to_string(), value.to_string()));
    }

    fn put_stats(&mut self, prefix: &str, samples: &mut [Duration]) {
        samples.sort();
        let at = |q: f64| samples[((samples.len() - 1) as f64 * q).round() as usize];
        self.put(&format!("{prefix}_p50"), ms(at(0.50)));
        self.put(&format!("{prefix}_p99"), ms(at(0.99)));
        self.put(&format!("{prefix}_max"), ms(at(1.0)));
    }

    fn print(&self) {
        for (key, value) in &self.0 {
            println!("{key}={value}");
        }
    }
}

fn ms(duration: Duration) -> String {
    format!("{:.2}", duration.as_secs_f64() * 1000.0)
}

fn mib(kb: u64) -> String {
    format!("{:.1}", kb as f64 / 1024.0)
}

fn proc_dir(pid: Option<u32>) -> String {
    pid.map_or_else(|| "/proc/self".to_string(), |pid| format!("/proc/{pid}"))
}

fn status_field(pid: Option<u32>, key: &str) -> u64 {
    fs::read_to_string(format!("{}/status", proc_dir(pid)))
        .ok()
        .and_then(|text| {
            text.lines()
                .find(|l| l.starts_with(key))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|v| v.parse().ok())
        })
        .unwrap_or(0)
}

fn rss_kb(pid: Option<u32>) -> u64 {
    status_field(pid, "VmRSS:")
}

fn threads(pid: Option<u32>) -> u64 {
    status_field(pid, "Threads:")
}

fn fd_count() -> usize {
    fs::read_dir("/proc/self/fd").map_or(0, Iterator::count)
}

/// Tempo de CPU consumido por todas as threads do processo, em nanossegundos
/// (soma de `schedstat`; resolução muito melhor que os ticks de `stat`).
fn cpu_ns(pid: Option<u32>) -> u64 {
    let Ok(tasks) = fs::read_dir(format!("{}/task", proc_dir(pid))) else {
        return 0;
    };
    tasks
        .flatten()
        .filter_map(|task| fs::read_to_string(task.path().join("schedstat")).ok())
        .filter_map(|text| text.split_whitespace().next()?.parse::<u64>().ok())
        .sum()
}

fn cpu_percent(pid: Option<u32>, window: Duration, mut during: impl FnMut()) -> String {
    let (cpu, started) = (cpu_ns(pid), Instant::now());
    while started.elapsed() < window {
        during();
    }
    let used = cpu_ns(pid).saturating_sub(cpu) as f64;
    format!("{:.2}", used / started.elapsed().as_nanos() as f64 * 100.0)
}

fn group_alive(pgid: u32) -> bool {
    rustix::process::Pid::from_raw(pgid as i32)
        .is_some_and(|pid| rustix::process::test_kill_process_group(pid).is_ok())
}

fn wait_until(what: &str, mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + TIMEOUT;
    while !condition() {
        assert!(Instant::now() < deadline, "tempo esgotado: {what}");
        std::thread::sleep(Duration::from_micros(50));
    }
}

fn screen(terminal: &Terminal) -> String {
    let mut snapshot = Snapshot::default();
    terminal.snapshot(&mut snapshot);
    snapshot.text()
}

fn temp_dir(name: &str) -> std::path::PathBuf {
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("bench-{name}-{}", std::process::id()));
    fs::create_dir_all(&dir).expect("criar diretório temporário");
    dir
}

// ---------------------------------------------------------------------------
// Cenário: motor (App + renderização em terminal de teste)
// ---------------------------------------------------------------------------

struct Engine {
    app: App,
    events: Receiver<TerminalEvent>,
    display: ratatui::Terminal<TestBackend>,
    theme: Theme,
    view: ViewState,
    runtime: tokio::runtime::Runtime,
}

impl Engine {
    fn new() -> Self {
        // Banco em memória: a medição não deixa nada no disco.
        let (app, events) = App::new(Setup {
            engine: EngineConfig::default(),
            store: Store::open_in_memory().expect("banco em memória"),
            start_dir: fs::canonicalize(temp_dir("engine")).expect("caminho canônico"),
            worktrees_dir: temp_dir("engine-worktrees"),
            // A medição só abre o simulador, por comando; nenhum perfil.
            agent_path: Some(std::ffi::OsString::new()),
            agent_home: Some(temp_dir("engine-home")),
            settings: Settings::default(),
            config_file: None,
            panel: layout::panel_size(COLS, ROWS, true),
        })
        .expect("iniciar a aplicação");
        Self {
            app,
            events: events.terminals,
            display: ratatui::Terminal::new(TestBackend::new(COLS, ROWS)).unwrap(),
            theme: Theme::new(ColorDepth::TrueColor),
            view: ViewState::default(),
            runtime: tokio::runtime::Builder::new_current_thread()
                .enable_time()
                .build()
                .unwrap(),
        }
    }

    /// Um quadro: cópia da tela do terminal ativo, pintura e comparação.
    fn render(&mut self) {
        let (app, theme, view) = (&self.app, &self.theme, &mut self.view);
        self.display
            .draw(|frame| view::render(frame, app, theme, view))
            .unwrap();
    }

    fn pump(&mut self) {
        while let Ok(event) = self.events.try_recv() {
            self.app.on_terminal_event(event);
        }
    }

    /// Bloqueia até o terminal `id` avisar que tem saída nova.
    fn wait_output(&mut self, id: TerminalId) {
        let (events, app) = (&mut self.events, &mut self.app);
        self.runtime.block_on(async {
            loop {
                let event = tokio::time::timeout(TIMEOUT, events.recv())
                    .await
                    .expect("tempo esgotado esperando saída")
                    .expect("canal de eventos fechado");
                let done = event == TerminalEvent::Output(id);
                app.on_terminal_event(event);
                if done {
                    break;
                }
            }
        });
    }

    fn terminals(&self) -> Vec<TerminalId> {
        self.app.tabs().iter().map(|tab| tab.terminal).collect()
    }

    fn total_bytes(&self) -> u64 {
        self.terminals()
            .iter()
            .filter_map(|id| self.app.terminal(*id))
            .map(Terminal::bytes_read)
            .sum()
    }

    /// Latência de uma tecla até o quadro com o eco estar pronto.
    fn key_latency(&mut self, samples: usize) -> Vec<Duration> {
        let id = self.app.active_tab().unwrap().terminal;
        (0..samples)
            .map(|_| {
                self.pump();
                self.render();
                let started = Instant::now();
                self.app.apply(Action::Key(KeyInput::plain(Key::Char('x'))));
                self.wait_output(id);
                self.render();
                started.elapsed()
            })
            .collect()
    }
}

fn engine_scenario(n: usize, out: &mut Metrics) {
    let base_rss = rss_kb(None);
    let mut engine = Engine::new();

    // Criação: N agentes simulados, todos prontos para receber entrada.
    let started = Instant::now();
    for _ in 0..n {
        engine
            .app
            .open_command(&format!("{CLT} sim agent"))
            .expect("abrir terminal");
    }
    let ids = engine.terminals();
    wait_until("prompts", || {
        ids.iter()
            .all(|id| screen(engine.app.terminal(*id).unwrap()).contains("sim>"))
    });
    out.put("spawn_ms", ms(started.elapsed()));
    engine.pump();
    engine.render();
    std::thread::sleep(Duration::from_millis(300));

    out.put("rss_idle_mib", mib(rss_kb(None).saturating_sub(base_rss)));
    out.put("threads", threads(None));
    out.put("fds", fd_count());
    let pids: Vec<u32> = ids
        .iter()
        .filter_map(|id| engine.app.terminal(*id).unwrap().pid())
        .collect();
    out.put(
        "children_rss_mib",
        mib(pids.iter().map(|pid| rss_kb(Some(*pid))).sum()),
    );

    // Vazão: todos os terminais emitem o máximo possível ao mesmo tempo.
    let lines = (400_000 / n).max(20_000);
    let (bytes, cpu, started) = (engine.total_bytes(), cpu_ns(None), Instant::now());
    for id in &ids {
        let command = format!("/stream {lines} 100\r").into_bytes();
        engine
            .app
            .terminal(*id)
            .unwrap()
            .write_bytes(command)
            .unwrap();
    }
    let marker = format!("STREAM-END {lines}");
    let mut last_frame = Instant::now();
    wait_until("fim da emissão", || {
        engine.pump();
        if last_frame.elapsed() >= Duration::from_millis(16) {
            engine.render();
            last_frame = Instant::now();
        }
        ids.iter()
            .all(|id| screen(engine.app.terminal(*id).unwrap()).contains(&marker))
    });
    let elapsed = started.elapsed().as_secs_f64();
    let volume = (engine.total_bytes() - bytes) as f64 / 1048576.0;
    out.put("flood_mib", format!("{volume:.1}"));
    out.put("flood_s", format!("{elapsed:.2}"));
    out.put("flood_mib_s", format!("{:.1}", volume / elapsed));
    out.put(
        "flood_cpu_s",
        format!("{:.2}", (cpu_ns(None) - cpu) as f64 / 1e9),
    );

    // Memória com o scrollback de todos os terminais cheio.
    let full = rss_kb(None).saturating_sub(base_rss);
    out.put("rss_full_mib", mib(full));
    out.put(
        "per_terminal_mib",
        format!("{:.2}", full as f64 / 1024.0 / n as f64),
    );

    // Custo de um quadro com o painel cheio de texto colorido.
    engine.pump();
    engine.render();
    let started = Instant::now();
    const FRAMES: u32 = 500;
    for _ in 0..FRAMES {
        engine.render();
    }
    out.put("frame_mean", ms(started.elapsed() / FRAMES));

    // Troca de abas: seleção + quadro completo da outra aba.
    let mut switches: Vec<Duration> = (0..300)
        .map(|_| {
            let started = Instant::now();
            engine.app.apply(Action::NextTab);
            engine.render();
            started.elapsed()
        })
        .collect();
    out.put_stats("tab", &mut switches);

    // Tecla → eco → quadro, com os demais terminais parados…
    out.put_stats("key", &mut engine.key_latency(300));

    // …e com todos os outros emitindo sem parar.
    if n > 1 {
        let active = engine.app.active_tab().unwrap().terminal;
        for id in ids.iter().filter(|id| **id != active) {
            let command = b"/stream 3000000 100\r".to_vec();
            engine
                .app
                .terminal(*id)
                .unwrap()
                .write_bytes(command)
                .unwrap();
        }
        std::thread::sleep(Duration::from_millis(200));
        out.put_stats("key_load", &mut engine.key_latency(300));
    }

    // Encerramento de tudo (inclusive dos que ainda estão emitindo).
    let started = Instant::now();
    engine.app.shutdown();
    out.put("shutdown_ms", ms(started.elapsed()));
    std::thread::sleep(Duration::from_millis(100));
    out.put(
        "leftover",
        pids.iter().filter(|pid| group_alive(**pid)).count(),
    );
}

// ---------------------------------------------------------------------------
// Cenários: binário real hospedado em um PTY
// ---------------------------------------------------------------------------

struct Hosted {
    manager: TerminalManager,
    _events: Receiver<TerminalEvent>,
    id: TerminalId,
}

impl Hosted {
    fn launch(commands: &[String]) -> Self {
        let mut spec = SpawnSpec::new(CLT)
            .env("CLT_HOME", temp_dir("home").display().to_string())
            .cwd(temp_dir("cwd"));
        for command in commands {
            spec = spec.arg("--exec").arg(command);
        }
        let (mut manager, events) = TerminalManager::new(EngineConfig::default());
        let id = manager
            .spawn(spec, TermSize::new(COLS, ROWS))
            .expect("iniciar o clt");
        let hosted = Self {
            manager,
            _events: events,
            id,
        };
        hosted.expect("CLT • Command Line Team");
        hosted
    }

    fn terminal(&self) -> &Terminal {
        self.manager.get(self.id).unwrap()
    }

    fn pid(&self) -> Option<u32> {
        self.terminal().pid()
    }

    fn expect(&self, needle: &str) {
        wait_until(needle, || screen(self.terminal()).contains(needle));
    }

    fn key(&self, key: Key, mods: Mods) {
        self.terminal().send_key(&KeyInput::new(key, mods)).unwrap();
    }

    /// Espera ativa (sem dormir, para não somar a granularidade do relógio
    /// à medição) até a condição valer. A condição só é reavaliada quando
    /// chegam bytes novos do `clt`.
    fn spin_until_output(&self, mut condition: impl FnMut() -> bool) {
        let deadline = Instant::now() + TIMEOUT;
        let mut seen = u64::MAX;
        loop {
            let bytes = self.terminal().bytes_read();
            if bytes != seen {
                seen = bytes;
                if condition() {
                    return;
                }
            }
            if Instant::now() >= deadline {
                let mut snapshot = Snapshot::default();
                self.terminal().snapshot(&mut snapshot);
                panic!(
                    "tempo esgotado na espera ativa; cursor {:?}; tela:\n{}",
                    snapshot.cursor,
                    snapshot.text()
                );
            }
            std::hint::spin_loop();
        }
    }

    /// Sai pelo caminho normal (navegação → sair → confirmar) e mede o tempo.
    fn quit(&self) -> Duration {
        self.key(Key::Char(']'), Mods::CTRL);
        self.expect("NAVEGAÇÃO");
        self.key(Key::Char('q'), Mods::NONE);
        self.expect("Sair do CLT");
        // A confirmação só vale depois de uma pausa (ADR-034); o tempo de
        // saída é medido a partir do "sim".
        std::thread::sleep(clt::app::CONFIRM_GUARD + Duration::from_millis(100));
        let started = Instant::now();
        self.key(Key::Char('s'), Mods::NONE);
        self.terminal()
            .wait_exit(TIMEOUT)
            .expect("o clt deveria sair");
        started.elapsed()
    }
}

fn binary_idle_scenario(n: usize, out: &mut Metrics) {
    let commands = vec![format!("{CLT} sim agent"); n];
    let hosted = Hosted::launch(&commands);
    hosted.expect("sim>");
    std::thread::sleep(Duration::from_millis(1500 + 20 * n as u64));

    out.put("rss_idle_mib", mib(rss_kb(hosted.pid())));
    out.put("threads", threads(hosted.pid()));
    out.put(
        "cpu_idle_pct",
        cpu_percent(hosted.pid(), Duration::from_secs(5), || {
            std::thread::sleep(Duration::from_millis(50))
        }),
    );

    // Tecla → programa → eco → quadro do CLT → tela do terminal hospedeiro.
    // O eco é detectado pelo avanço do cursor, que o CLT posiciona ao final
    // de cada quadro.
    let mut snapshot = Snapshot::default();
    // Na última coluna o cursor não anda (quebra pendente), então o texto
    // da linha do cursor também entra na comparação.
    let mut cursor = |hosted: &Hosted| {
        hosted.terminal().snapshot(&mut snapshot);
        snapshot
            .cursor
            .map(|c| (c.col, c.row, snapshot.row_text(c.row).chars().count()))
    };
    let mut keys: Vec<Duration> = (0..200)
        .map(|_| {
            std::thread::sleep(HUMAN_PAUSE);
            let before = cursor(&hosted);
            let started = Instant::now();
            hosted.key(Key::Char('x'), Mods::NONE);
            hosted.spin_until_output(|| {
                let now = cursor(&hosted);
                now.is_some() && now != before
            });
            started.elapsed()
        })
        .collect();
    out.put_stats("key", &mut keys);

    // Troca de aba: tecla → seleção → quadro completo → tela do hospedeiro.
    if n > 1 {
        hosted.key(Key::Char(']'), Mods::CTRL);
        hosted.expect("NAVEGAÇÃO");
        let label = |index: usize| match index {
            0 => "> clt │".to_string(),
            index => format!("> clt {} │", index + 1),
        };
        let mut snapshot = Snapshot::default();
        let mut switches: Vec<Duration> = (1..=150usize)
            .map(|step| {
                std::thread::sleep(HUMAN_PAUSE);
                let wanted = label(step % n);
                let started = Instant::now();
                hosted.key(Key::Right, Mods::NONE);
                hosted.spin_until_output(|| {
                    hosted.terminal().snapshot(&mut snapshot);
                    // A barra de contexto fica acima da área de entrada
                    // (uma linha de texto e a moldura) e do rodapé.
                    snapshot
                        .row_text(ROWS - 3 - layout::INPUT_FRAME_ROWS)
                        .contains(&wanted)
                });
                started.elapsed()
            })
            .collect();
        out.put_stats("tab", &mut switches);
        hosted.key(Key::Enter, Mods::NONE);
        hosted.expect("TERMINAL");
    }

    out.put("quit_ms", ms(hosted.quit()));
}

fn binary_active_scenario(n: usize, out: &mut Metrics) {
    // Cada terminal emite 50 linhas por segundo, indefinidamente: um ritmo
    // de agente em plena resposta, em todos os terminais ao mesmo tempo.
    let command = format!("{CLT} sim stream --lines 100000000 --width 100 --delay-us 20000");
    let hosted = Hosted::launch(&vec![command; n]);
    hosted.expect("linha 0000");
    std::thread::sleep(Duration::from_millis(2000 + 20 * n as u64));

    out.put(
        "cpu_active_pct",
        cpu_percent(hosted.pid(), Duration::from_secs(5), || {
            // O hospedeiro precisa consumir os quadros, como um terminal real.
            hosted.terminal().take_dirty();
            std::thread::sleep(Duration::from_millis(5));
        }),
    );
    out.put("rss_active_mib", mib(rss_kb(hosted.pid())));
    hosted.quit();
}

fn binary_working_scenario(n: usize, out: &mut Metrics) {
    // Cada terminal informa, pelo protocolo de estado, que está trabalhando
    // e depois fica calado: o único movimento na tela é o dos indicadores,
    // que piscam enquanto o estado durar.
    let command = format!("printf '\\033]7501;state=working\\033\\\\'; exec {CLT} sim agent");
    let hosted = Hosted::launch(&vec![command; n]);
    hosted.expect("sim>");
    hosted.expect("Estado: trabalhando");
    std::thread::sleep(Duration::from_millis(1500 + 20 * n as u64));

    out.put(
        "cpu_blink_pct",
        cpu_percent(hosted.pid(), Duration::from_secs(5), || {
            // O hospedeiro precisa consumir os quadros, como um terminal real.
            hosted.terminal().take_dirty();
            std::thread::sleep(Duration::from_millis(50));
        }),
    );
    hosted.quit();
}

// ---------------------------------------------------------------------------
// Cenários de um único terminal
// ---------------------------------------------------------------------------

struct Discard;

impl EmulatorHost for Discard {
    fn pty_write(&self, _: Vec<u8>) {}
    fn title_changed(&self, _: Option<String>) {}
    fn bell(&self) {}
}

fn parser_scenario(out: &mut Metrics) {
    const LINES: u64 = 400_000;
    let mut data = Vec::new();
    for n in 0..LINES {
        data.extend_from_slice(clt::sim::stream_line(n, 100).as_bytes());
        data.extend_from_slice(b"\r\n");
    }
    let mut emulator = Emulator::new(
        layout::panel_size(COLS, ROWS, true),
        EngineConfig::default().scrollback_lines,
        Arc::new(Palette::default()),
        Box::new(Discard),
    );
    let started = Instant::now();
    for chunk in data.chunks(64 * 1024) {
        emulator.advance(chunk);
    }
    let elapsed = started.elapsed().as_secs_f64();
    out.put(
        "parser_mib_s",
        format!("{:.0}", data.len() as f64 / 1048576.0 / elapsed),
    );
    out.put("parser_lines_s", format!("{:.0}", LINES as f64 / elapsed));
}

fn pty_scenario(out: &mut Metrics) {
    const LINES: u64 = 1_000_000;
    let (mut manager, _events) = TerminalManager::new(EngineConfig::default());
    let spec = SpawnSpec::new(CLT).args([
        "sim".to_string(),
        "stream".to_string(),
        "--lines".to_string(),
        LINES.to_string(),
        "--width".to_string(),
        "100".to_string(),
    ]);
    let started = Instant::now();
    let id = manager
        .spawn(spec, layout::panel_size(COLS, ROWS, true))
        .unwrap();
    let terminal = manager.get(id).unwrap();
    terminal
        .wait_exit(TIMEOUT)
        .expect("o fluxo deveria terminar");
    wait_until("fim do fluxo", || {
        screen(terminal).contains(&format!("STREAM-END {LINES}"))
    });
    let elapsed = started.elapsed().as_secs_f64();
    out.put(
        "pty_mib_s",
        format!("{:.0}", terminal.bytes_read() as f64 / 1048576.0 / elapsed),
    );
    out.put("pty_lines_s", format!("{:.0}", LINES as f64 / elapsed));
}

fn startup_scenario(out: &mut Metrics) {
    let median = |mut samples: Vec<Duration>| {
        samples.sort();
        (samples[samples.len() / 2], samples[samples.len() - 1])
    };

    let version = (0..30)
        .map(|_| {
            let started = Instant::now();
            Command::new(CLT).arg("--version").output().unwrap();
            started.elapsed()
        })
        .collect();
    out.put("version_ms", ms(median(version).0));

    let launch_in = |home: &std::path::Path, commands: &[String], needle: &str| -> Duration {
        let mut spec = SpawnSpec::new(CLT)
            .env("CLT_HOME", home.display().to_string())
            .cwd(temp_dir("cwd"));
        for command in commands {
            spec = spec.arg("--exec").arg(command);
        }
        let (mut manager, _events) = TerminalManager::new(EngineConfig::default());
        let started = Instant::now();
        let id = manager.spawn(spec, TermSize::new(COLS, ROWS)).unwrap();
        let terminal = manager.get(id).unwrap();
        wait_until(needle, || screen(terminal).contains(needle));
        started.elapsed()
    };
    // Mesma pasta de dados em todas as execuções: o banco já existe (a
    // primeira, que o cria, fica como aquecimento e não entra na amostra).
    let home = temp_dir("home");
    let launch = |commands: &[String], needle: &str| launch_in(&home, commands, needle);
    launch(&[], "NAVEGAÇÃO");

    // Primeira execução de todas: a pasta de dados está vazia e o banco é
    // criado, com o esquema, a sessão do diretório e o primeiro chat.
    let (first_run, _) = median(
        (0..20)
            .map(|n| launch_in(&temp_dir(&format!("home-novo-{n}")), &[], "NAVEGAÇÃO"))
            .collect(),
    );
    out.put("first_run_ms", ms(first_run));

    // Um banco com uso acumulado: 20 sessões e 200 chats.
    let busy = temp_dir("home-cheio");
    {
        let mut store = Store::open(&busy.join("clt.db")).expect("abrir o banco");
        let now = clt::sessions::Timestamp::now();
        for s in 0..20 {
            let dir = std::path::PathBuf::from(format!("/projetos/exemplo-{s}"));
            let session = store
                .create_session(&format!("exemplo-{s}"), &dir, now)
                .expect("criar sessão");
            for c in 0..10 {
                store
                    .create_chat(
                        &clt::storage::NewChat {
                            session: session.id,
                            name: format!("chat {c}"),
                            auto_name: false,
                            work_dir: dir.clone(),
                            branch: None,
                            worktree: false,
                        },
                        now,
                    )
                    .expect("criar chat");
            }
        }
    }
    let (first_frame_200, _) = median(
        (0..20)
            .map(|_| launch_in(&busy, &[], "NAVEGAÇÃO"))
            .collect(),
    );
    out.put("first_frame_200_ms", ms(first_frame_200));

    // O mesmo banco, com o que a Fase 8 guarda: 60 abas de agentes que
    // voltam guardadas e 200 prompts em cada um de 10 chats.
    {
        let mut store = Store::open(&busy.join("clt.db")).expect("abrir o banco");
        let now = clt::sessions::Timestamp::now();
        let chats = store.chats().expect("ler os chats");
        for (index, chat) in chats.iter().take(60).enumerate() {
            let id = store
                .create_instance(&bench_instance(chat.id, index), None)
                .expect("registrar a execução");
            store
                .end_instance(id, now, &clt::agents::Ending::Closed)
                .expect("encerrar");
        }
        for chat in chats.iter().take(10) {
            for n in 0..200 {
                store
                    .add_prompt(chat.id, &format!("prompt de exemplo número {n}"), now, 200)
                    .expect("guardar o prompt");
            }
        }
    }
    let (first_frame_saved, _) = median(
        (0..20)
            .map(|_| launch_in(&busy, &[], "NAVEGAÇÃO"))
            .collect(),
    );
    out.put("first_frame_saved_ms", ms(first_frame_saved));

    let (first_frame, worst) = median((0..20).map(|_| launch(&[], "NAVEGAÇÃO")).collect());
    out.put("first_frame_ms", ms(first_frame));
    out.put("first_frame_max_ms", ms(worst));
    let agent = [format!("{CLT} sim agent")];
    let (first_prompt, _) = median((0..20).map(|_| launch(&agent, "sim>")).collect());
    out.put("first_prompt_ms", ms(first_prompt));
}

/// Uma execução de agente como as que a aplicação registra.
fn bench_instance(chat: clt::chats::ChatId, index: usize) -> clt::agents::NewInstance {
    clt::agents::NewInstance {
        chat,
        profile: clt::agents::ProfileId(1),
        profile_name: "Codex".to_string(),
        provider: clt::agents::Provider::Codex,
        icon: "⌘".to_string(),
        label: format!("Codex {index}"),
        mode: clt::agents::LaunchMode::New,
        model: Some("modelo-x".to_string()),
        effort: None,
        started_at: clt::sessions::Timestamp::now(),
        seen: clt::agents::Seen::default(),
    }
}

/// O custo de cada gravação que a Fase 8 faz na thread da interface, em um
/// banco em arquivo (o diretório de trabalho do Cargo, em disco — não um
/// sistema de arquivos em memória, onde sincronizar não custa nada).
fn store_scenario(out: &mut Metrics) {
    use clt::agents::{Seen, usage::Tokens};
    use clt::sessions::Timestamp;

    const SAMPLES: usize = 400;
    let home = temp_dir("banco");
    let mut store = Store::open(&home.join("clt.db")).expect("abrir o banco");
    let dir = std::path::PathBuf::from("/projetos/exemplo");
    let now = Timestamp::now();
    let session = store
        .create_session("exemplo", &dir, now)
        .expect("criar sessão");
    let mut chats = Vec::new();
    for c in 0..10 {
        let chat = store
            .create_chat(
                &clt::storage::NewChat {
                    session: session.id,
                    name: format!("chat {c}"),
                    auto_name: false,
                    work_dir: dir.clone(),
                    branch: None,
                    worktree: false,
                },
                now,
            )
            .expect("criar chat");
        chats.push(chat.id);
    }
    let mut tabs = Vec::new();
    for (index, chat) in chats.iter().cycle().take(30).enumerate() {
        let id = store
            .create_instance(&bench_instance(*chat, index), None)
            .expect("registrar a execução");
        tabs.push((*chat, id));
    }
    let seen = |n: u64| Seen {
        session: Some("01a2be76-daf6-7cd3-8b04-b1322a445aac".to_string()),
        session_whole: true,
        model: Some("modelo-x".to_string()),
        effort: Some("high".to_string()),
        tokens: Some(Tokens {
            input: 90_000 + n,
            output: 3_000 + n,
            cache_read: Some(80_000),
            cache_write: Some(0),
            reasoning: Some(120),
        }),
    };
    let timed = |work: &mut dyn FnMut(usize)| -> Vec<Duration> {
        (0..SAMPLES)
            .map(|n| {
                let started = Instant::now();
                work(n);
                started.elapsed()
            })
            .collect()
    };

    let prompt = "corrigir o teste de login que falha quando a sessão expira no meio do envio";
    let mut samples = timed(&mut |n| {
        store
            .add_prompt(chats[n % chats.len()], &format!("{prompt} {n}"), now, 200)
            .expect("guardar o prompt");
    });
    out.put_stats("prompt", &mut samples);

    let mut samples = timed(&mut |n| {
        store
            .update_instance(tabs[n % tabs.len()].1, &seen(n as u64))
            .expect("guardar o que o agente informou");
    });
    out.put_stats("seen", &mut samples);

    let mut samples = timed(&mut |n| {
        let id = store
            .create_instance(&bench_instance(chats[n % chats.len()], n), None)
            .expect("registrar a execução");
        store.close_instance(id, now).expect("fechar a aba");
    });
    out.put_stats("tab", &mut samples);

    let mut samples = timed(&mut |n| {
        let state = clt::storage::ExitState {
            instances: tabs
                .iter()
                .map(|(_, id)| (*id, seen(n as u64), true))
                .collect(),
            tabs: chats
                .iter()
                .map(|chat| {
                    let order: Vec<_> = tabs
                        .iter()
                        .filter(|(owner, _)| owner == chat)
                        .map(|(_, id)| *id)
                        .collect();
                    let active = order.first().copied();
                    (*chat, order, active)
                })
                .collect(),
            drafts: chats
                .iter()
                .map(|chat| (*chat, format!("rascunho {n}")))
                .collect(),
            owner: None,
        };
        store.save_exit(&state, now).expect("gravar a saída");
    });
    out.put_stats("exit", &mut samples);
    out.put("synchronous", store.synchronous().expect("ler o modo"));
}
