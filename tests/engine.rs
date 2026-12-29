//! Testes de integração do motor de terminais com processos reais em PTYs.

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use clt::terminal::{
    BlockKind, EngineConfig, HeldPrompt, Key, KeyInput, MAX_TITLE_BYTES, Mods, Palette,
    ProcessStatus, ReportedState, ScrollTarget, Snapshot, SpawnSpec, TermSize, Terminal,
    TerminalError, TerminalEvent, TerminalId, TerminalManager,
};
use common::*;
use tokio::sync::mpsc::Receiver;

fn engine() -> (TerminalManager, Receiver<TerminalEvent>) {
    TerminalManager::new(EngineConfig::default())
}

fn engine_with(config: EngineConfig) -> (TerminalManager, Receiver<TerminalEvent>) {
    TerminalManager::new(config)
}

/// Recolhe os eventos já emitidos, sem bloquear.
fn drain(events: &mut Receiver<TerminalEvent>) -> Vec<TerminalEvent> {
    let mut collected = Vec::new();
    while let Ok(event) = events.try_recv() {
        collected.push(event);
    }
    collected
}

#[test]
fn prompt_roundtrip_with_simulated_agent() {
    let (mut manager, _events) = engine();
    let id = manager
        .spawn(sim(&["agent"]), TermSize::new(80, 24))
        .unwrap();
    let terminal = manager.get(id).unwrap();

    wait_for_text(terminal, "sim>");
    type_line(terminal, "ola mundo");
    let text = wait_for_text(terminal, "resposta: OLA MUNDO");

    assert!(text.contains("✦ agente simulado pronto"), "{text}");
    assert!(text.contains("sim> ola mundo"), "eco da digitação: {text}");
    assert!(terminal.is_running());
    assert!(terminal.has_spoken());
    wait_until("a contagem de bytes", || terminal.bytes_read() > 0);
}

#[test]
fn the_byte_count_changes_after_the_screen_and_the_spoken_mark_before_it() {
    // Dois sinais, duas ordens. A marca "já escreveu" serve a quem olha a
    // tela primeiro: com o texto à vista, a marca já vale.
    let (mut manager, _events) = engine();
    let deadline = Instant::now() + TIMEOUT;
    let id = manager
        .spawn(sim(&["agent"]), TermSize::new(80, 24))
        .unwrap();
    let terminal = manager.get(id).unwrap();
    let mut snapshot = Snapshot::default();
    loop {
        terminal.snapshot(&mut snapshot);
        if snapshot.text().contains('✦') {
            break;
        }
        assert!(Instant::now() < deadline, "sem saída");
        std::hint::spin_loop();
    }
    assert!(terminal.has_spoken());
    wait_for_text(terminal, "sim>");

    // A contagem serve a quem espera a tela nova sem ficar olhando para
    // ela: quando a contagem muda, o que a fez mudar já está na tela. Uma
    // tecla por vez, sem pausa, para dar chance a qualquer inversão.
    for typed in 1..=1500usize {
        let before = terminal.bytes_read();
        terminal
            .send_key(&KeyInput::plain(Key::Char('x')))
            .expect("enviar tecla");
        while terminal.bytes_read() == before {
            assert!(Instant::now() < deadline, "sem eco da tecla {typed}");
            std::hint::spin_loop();
        }
        terminal.snapshot(&mut snapshot);
        let shown = snapshot.text().matches('x').count();
        assert_eq!(shown, typed, "a contagem mudou antes da tela");
    }
}

#[test]
fn colors_and_attributes_reach_the_snapshot() {
    let palette = Palette::default();
    let (mut manager, _events) = engine();
    let id = manager
        .spawn(sim(&["agent"]), TermSize::new(80, 24))
        .unwrap();
    let terminal = manager.get(id).unwrap();
    wait_for_text(terminal, "sim>");

    let mut snapshot = Snapshot::default();
    terminal.snapshot(&mut snapshot);
    // O simulador imprime "✦ agente simulado" em negrito magenta (SGR 1;35).
    let star = snapshot.cell(0, 0).unwrap();
    assert_eq!(star.ch, '✦');
    assert_eq!(star.fg, palette.ansi[5]);
    assert!(star.attrs.contains(clt::terminal::CellAttrs::BOLD));
    // "pronto" volta ao estilo padrão.
    let plain = snapshot.cell(18, 0).unwrap();
    assert_eq!(plain.ch, 'p');
    assert_eq!(plain.fg, palette.foreground);
    assert_eq!(plain.bg, palette.background);
    assert!(plain.attrs.is_empty());
}

#[test]
fn resize_reaches_the_child_process() {
    let (mut manager, _events) = engine();
    let id = manager
        .spawn(sim(&["agent"]), TermSize::new(80, 24))
        .unwrap();

    let terminal = manager.get(id).unwrap();
    wait_for_text(terminal, "sim>");
    type_line(terminal, "/size");
    wait_for_text(terminal, "SIZE 80x24");

    manager
        .get_mut(id)
        .unwrap()
        .resize(TermSize::new(100, 30))
        .unwrap();
    let terminal = manager.get(id).unwrap();
    assert_eq!(terminal.size(), TermSize::new(100, 30));
    type_line(terminal, "/size");
    wait_for_text(terminal, "SIZE 100x30");

    let mut snapshot = Snapshot::default();
    terminal.snapshot(&mut snapshot);
    assert_eq!((snapshot.cols, snapshot.rows), (100, 30));
}

#[test]
fn resize_signal_is_delivered_without_input() {
    // `sim size` reage apenas ao SIGWINCH/tamanho do PTY, sem ler a entrada.
    let (mut manager, _events) = engine();
    let id = manager
        .spawn(sim(&["size"]), TermSize::new(60, 20))
        .unwrap();
    wait_for_text(manager.get(id).unwrap(), "SIZE 60x20");
    for (cols, rows) in [(90, 33), (41, 12), (132, 50)] {
        manager
            .get_mut(id)
            .unwrap()
            .resize(TermSize::new(cols, rows))
            .unwrap();
        wait_for_text(manager.get(id).unwrap(), &format!("SIZE {cols}x{rows}"));
    }
}

#[test]
fn alternate_screen_preserves_the_main_screen() {
    let (mut manager, _events) = engine();
    let id = manager
        .spawn(sim(&["agent"]), TermSize::new(80, 24))
        .unwrap();
    let terminal = manager.get(id).unwrap();
    wait_for_text(terminal, "sim>");

    type_line(terminal, "/alt");
    let text = wait_for_text(terminal, "ALT-SCREEN");
    assert!(
        !text.contains("agente simulado"),
        "tela principal oculta: {text}"
    );
    assert!(terminal.input_modes().alt_screen);
    let mut snapshot = Snapshot::default();
    terminal.snapshot(&mut snapshot);
    assert!(snapshot.alt_screen);

    type_line(terminal, "");
    let text = wait_for_text(terminal, "de volta à tela principal");
    assert!(text.contains("✦ agente simulado pronto"), "{text}");
    assert!(!text.contains("ALT-SCREEN"), "{text}");
    assert!(!terminal.input_modes().alt_screen);
}

#[test]
fn exit_code_is_detected_and_reported() {
    let (mut manager, mut events) = engine();
    let id = manager
        .spawn(sim(&["agent"]), TermSize::new(80, 24))
        .unwrap();
    let terminal = manager.get(id).unwrap();
    wait_for_text(terminal, "sim>");
    assert_eq!(terminal.status(), ProcessStatus::Running);

    type_line(terminal, "/exit 7");
    let info = terminal
        .wait_exit(TIMEOUT)
        .expect("o processo deveria sair");
    assert_eq!((info.code, info.signal.as_deref()), (7, None));
    assert!(!info.success());
    assert!(!terminal.is_running());
    // A tela continua disponível depois da saída. O fim do processo e a
    // leitura da sua última saída são percebidos por threads diferentes, em
    // qualquer ordem: por isso o texto é aguardado, não lido de imediato.
    wait_for_text(terminal, "até logo");

    let mut exited = None;
    wait_until("evento de saída", || {
        exited = drain(&mut events)
            .into_iter()
            .find_map(|event| match event {
                TerminalEvent::Exited(event_id, info) => Some((event_id, info)),
                _ => None,
            });
        exited.is_some()
    });
    let (event_id, event_info) = exited.unwrap();
    assert_eq!(event_id, id);
    assert_eq!(event_info.code, 7);
}

#[test]
fn title_and_bell_are_reported() {
    let (mut manager, mut events) = engine();
    let id = manager
        .spawn(sim(&["agent"]), TermSize::new(80, 24))
        .unwrap();
    let terminal = manager.get(id).unwrap();
    wait_for_text(terminal, "sim>");
    assert_eq!(terminal.title(), None);

    type_line(terminal, "/title Revisão do PR");
    wait_until("título", || {
        terminal.title().as_deref() == Some("Revisão do PR")
    });
    type_line(terminal, "/bell");
    wait_until("campainha", || terminal.take_bell());
    assert!(!terminal.take_bell(), "a campainha é consumida ao ser lida");

    let seen = drain(&mut events);
    assert!(seen.contains(&TerminalEvent::TitleChanged(id)), "{seen:?}");
    assert!(seen.contains(&TerminalEvent::Bell(id)), "{seen:?}");
}

#[test]
fn terminal_queries_are_answered() {
    // O programa pergunta a posição do cursor (DSR 6n) e os atributos do
    // terminal (DA1) e só termina com sucesso se receber as respostas.
    let (mut manager, _events) = engine();
    let id = manager
        .spawn(sim(&["query"]), TermSize::new(80, 24))
        .unwrap();
    let terminal = manager.get(id).unwrap();
    let info = terminal
        .wait_exit(TIMEOUT)
        .expect("o processo deveria sair");
    let text = wait_for_text(terminal, "REPLY");
    assert_eq!(info.code, 0, "{text}");
    // Cursor na linha 1, coluna 3 (depois de "ab").
    assert!(text.contains("REPLY ESC[1;3R"), "{text}");
}

#[test]
fn title_changes_are_coalesced_until_the_host_has_seen_them() {
    let (mut manager, mut events) = engine();
    let id = manager
        .spawn(sim(&["agent"]), TermSize::new(80, 24))
        .unwrap();
    let terminal = manager.get(id).unwrap();
    wait_for_text(terminal, "sim>");
    let mut titles = move || {
        drain(&mut events)
            .into_iter()
            .filter(|event| *event == TerminalEvent::TitleChanged(id))
            .count()
    };

    // Duas trocas de título, um aviso: o hospedeiro ainda não viu a
    // primeira. (A resposta ao marcador vem depois dos títulos.)
    type_line(terminal, "/title um");
    type_line(terminal, "/title dois");
    type_line(terminal, "marca");
    wait_for_text(terminal, "resposta: MARCA");
    assert_eq!(terminal.title().as_deref(), Some("dois"));
    assert_eq!(titles(), 1);
    // Ler o título não é ver o aviso; vê-lo é uma chamada à parte.
    assert!(terminal.take_title_changed());
    assert!(!terminal.take_title_changed());
    // Visto o aviso, a troca seguinte avisa de novo.
    type_line(terminal, "/title três");
    type_line(terminal, "outra");
    wait_for_text(terminal, "resposta: OUTRA");
    assert_eq!(terminal.title().as_deref(), Some("três"));
    assert_eq!(titles(), 1);
}

#[test]
fn a_flood_of_titles_is_one_event_and_a_bounded_title() {
    // Um título muito maior do que qualquer tela, com um caractere de dois
    // bytes atravessado no limite; depois, duas mil trocas de título
    // (empilhar e desempilhar) em seguida.
    let long = format!("x{}", "ç".repeat(3_000));
    let script = format!(
        "printf '\\033]0;%s\\007' '{long}'; i=0; \
         while [ $i -lt 2000 ]; do printf '\\033[22t\\033[23t'; i=$((i+1)); done; \
         echo FIM; sleep 30"
    );
    let (mut manager, mut events) = engine();
    let id = manager
        .spawn(SpawnSpec::shell_command(&script), TermSize::new(80, 24))
        .unwrap();
    let terminal = manager.get(id).unwrap();
    wait_for_text(terminal, "FIM");

    let title = terminal.title().expect("um título");
    assert!(title.len() <= MAX_TITLE_BYTES, "{}", title.len());
    assert_eq!(title, format!("x{}", "ç".repeat(511)));
    let seen = drain(&mut events);
    let titles = seen
        .iter()
        .filter(|event| **event == TerminalEvent::TitleChanged(id))
        .count();
    assert_eq!(titles, 1, "{} eventos ao todo", seen.len());
}

#[test]
fn control_keys_reach_the_program() {
    // `sim echo` devolve os bytes recebidos em modo bruto e sai com Ctrl+D.
    let (mut manager, _events) = engine();
    let id = manager
        .spawn(sim(&["echo"]), TermSize::new(80, 24))
        .unwrap();
    let terminal = manager.get(id).unwrap();
    // Antes de o programa entrar em modo bruto, quem ecoa é o sistema, e o
    // Ctrl+D seria fim de linha, não um byte: espera-se o programa.
    wait_for_text(terminal, clt::sim::ECHO_READY);
    type_text(terminal, "abc");
    wait_for_text(terminal, "abc");
    terminal
        .send_key(&KeyInput::new(Key::Char('d'), Mods::CTRL))
        .unwrap();
    let info = terminal.wait_exit(TIMEOUT).expect("Ctrl+D encerra o eco");
    assert!(info.success());
}

#[test]
fn paste_is_bracketed_when_the_program_asks() {
    let script = "stty raw -echo; printf '\\033[?2004hPRONTO'; exec cat -v";
    let (mut manager, _events) = engine();
    let id = manager
        .spawn(SpawnSpec::shell_command(script), TermSize::new(80, 24))
        .unwrap();
    let terminal = manager.get(id).unwrap();
    wait_for_text(terminal, "PRONTO");
    wait_until("modo de colagem", || terminal.input_modes().bracketed_paste);

    terminal.send_paste("ola\nmundo").unwrap();
    let text = wait_for_text(terminal, "^[[201~");
    assert!(text.contains("^[[200~ola"), "{text}");
    assert!(text.contains("mundo^[[201~"), "{text}");
}

#[test]
fn terminate_hangs_up_the_process() {
    let (mut manager, _events) = engine();
    let id = manager
        .spawn(sim(&["agent"]), TermSize::new(80, 24))
        .unwrap();
    let terminal = manager.get(id).unwrap();
    wait_for_text(terminal, "sim>");
    let pid = terminal.pid().unwrap();

    terminal.terminate();
    let info = terminal
        .wait_exit(TIMEOUT)
        .expect("SIGHUP encerra o processo");
    assert_eq!(info.signal.as_deref(), Some("Hangup"));
    wait_until("grupo de processos vazio", || !group_alive(pid));
}

/// Processo que ignora os sinais de encerramento educados e mantém um filho.
fn stubborn() -> SpawnSpec {
    SpawnSpec::shell_command("trap '' HUP TERM INT; echo TEIMOSO; while :; do sleep 1; done")
}

#[test]
fn shutdown_escalates_to_sigkill() {
    let (mut manager, _events) = engine_with(EngineConfig {
        kill_grace: Duration::from_millis(250),
        ..EngineConfig::default()
    });
    let id = manager.spawn(stubborn(), TermSize::new(80, 24)).unwrap();
    wait_for_text(manager.get(id).unwrap(), "TEIMOSO");
    let pid = manager.get(id).unwrap().pid().unwrap();
    assert!(group_alive(pid));

    let started = Instant::now();
    manager.shutdown();
    let elapsed = started.elapsed();

    assert!(manager.is_empty());
    assert!(
        elapsed >= Duration::from_millis(200),
        "a carência deve ser respeitada: {elapsed:?}"
    );
    assert!(
        elapsed < Duration::from_secs(3),
        "demorou demais: {elapsed:?}"
    );
    wait_until("grupo de processos encerrado", || !group_alive(pid));
}

#[test]
fn stopping_ends_the_process_and_keeps_the_terminal() {
    let (mut manager, _events) = engine_with(EngineConfig {
        kill_grace: Duration::from_millis(250),
        ..EngineConfig::default()
    });
    // Um programa bem-comportado termina com o pedido (SIGHUP).
    let id = manager
        .spawn(sim(&["agent"]), TermSize::new(80, 24))
        .unwrap();
    wait_for_text(manager.get(id).unwrap(), "sim>");
    let terminal = manager.get(id).unwrap();
    let pid = terminal.pid().unwrap();
    let started = Instant::now();
    terminal.stop();
    assert!(
        started.elapsed() < Duration::from_millis(150),
        "encerrar não pode travar a interface: {:?}",
        started.elapsed()
    );
    let info = terminal.wait_exit(TIMEOUT).expect("o processo termina");
    assert_eq!(info.signal.as_deref(), Some("Hangup"));
    wait_until("grupo de processos vazio", || !group_alive(pid));
    // O terminal continua no gerenciador, com a tela legível.
    let terminal = manager.get(id).expect("o terminal fica");
    assert!(!terminal.is_running());
    assert!(screen(terminal).contains("sim>"));
    // Pedir de novo não faz nada.
    terminal.stop();
    assert_eq!(manager.len(), 1);

    // Um que ignora o pedido é morto depois da carência — nem antes, nem
    // nunca.
    let id = manager.spawn(stubborn(), TermSize::new(80, 24)).unwrap();
    wait_for_text(manager.get(id).unwrap(), "TEIMOSO");
    let terminal = manager.get(id).unwrap();
    let pid = terminal.pid().unwrap();
    let started = Instant::now();
    terminal.stop();
    let info = terminal.wait_exit(TIMEOUT).expect("o processo é morto");
    assert!(
        started.elapsed() >= Duration::from_millis(200),
        "a carência deve ser respeitada: {:?}",
        started.elapsed()
    );
    assert!(info.signal.is_some(), "{info:?}");
    assert_ne!(info.signal.as_deref(), Some("Hangup"));
    assert!(screen(terminal).contains("TEIMOSO"));
    wait_until("grupo de processos encerrado", || !group_alive(pid));
}

#[test]
fn closing_a_terminal_never_blocks_and_still_kills() {
    let (mut manager, _events) = engine_with(EngineConfig {
        kill_grace: Duration::from_millis(250),
        ..EngineConfig::default()
    });
    let id = manager.spawn(stubborn(), TermSize::new(80, 24)).unwrap();
    wait_for_text(manager.get(id).unwrap(), "TEIMOSO");
    let pid = manager.get(id).unwrap().pid().unwrap();

    let started = Instant::now();
    assert!(manager.close(id));
    assert!(
        started.elapsed() < Duration::from_millis(150),
        "fechar não pode travar a interface: {:?}",
        started.elapsed()
    );
    assert!(manager.get(id).is_none());
    wait_until("grupo de processos encerrado", || !group_alive(pid));
}

#[test]
fn shutdown_finishes_what_a_recent_close_started() {
    // Fechar uma aba (ou remover um chat) e sair logo em seguida: a thread
    // que escalaria para SIGKILL morreria com o CLT, e um processo que
    // ignora SIGHUP ficaria órfão. O encerramento precisa cuidar dele.
    let (mut manager, _events) = engine_with(EngineConfig {
        kill_grace: Duration::from_millis(400),
        ..EngineConfig::default()
    });
    let id = manager.spawn(stubborn(), TermSize::new(80, 24)).unwrap();
    wait_for_text(manager.get(id).unwrap(), "TEIMOSO");
    let pid = manager.get(id).unwrap().pid().unwrap();

    assert!(manager.close(id));
    assert!(manager.is_empty());
    assert!(group_alive(pid), "o processo ignora o SIGHUP");

    // Sem terminais abertos, o encerramento antigo voltava na hora e deixava
    // o processo para trás. Agora ele espera a carência e força o fim.
    let started = Instant::now();
    manager.shutdown();
    let elapsed = started.elapsed();
    assert!(
        elapsed >= Duration::from_millis(300),
        "o encerramento não esperou pelo processo fechado: {elapsed:?}"
    );
    assert!(
        elapsed < Duration::from_secs(3),
        "demorou demais: {elapsed:?}"
    );
    // O shell já foi colhido; o `sleep` dele morre com o mesmo SIGKILL, mas
    // de forma assíncrona.
    assert!(
        !std::path::Path::new(&format!("/proc/{pid}")).exists(),
        "o processo fechado sobreviveu ao encerramento"
    );
    wait_until("grupo de processos encerrado", || !group_alive(pid));
}

#[test]
fn many_terminals_run_at_the_same_time() {
    const COUNT: u64 = 16;
    let (mut manager, _events) = engine();
    let ids: Vec<(TerminalId, u64)> = (0..COUNT)
        .map(|n| {
            let lines = 300 + n * 37;
            let spec = sim(&["stream", "--lines", &lines.to_string(), "--delay-us", "20"]);
            (manager.spawn(spec, TermSize::new(100, 30)).unwrap(), lines)
        })
        .collect();
    // Todos estão vivos ao mesmo tempo logo após a criação.
    assert_eq!(manager.len(), COUNT as usize);
    assert!(manager.running_count() > 1);

    for (id, lines) in ids {
        let terminal = manager.get(id).unwrap();
        let info = terminal.wait_exit(TIMEOUT).expect("fluxo deveria terminar");
        assert!(info.success(), "terminal {id}: {info:?}");
        // Cada terminal mantém a sua própria tela, sem misturar saídas.
        let text = wait_for_text(terminal, &format!("STREAM-END {lines}"));
        assert!(text.contains(&format!("linha {:08}", lines - 1)), "{text}");
    }
    assert_eq!(manager.running_count(), 0);
}

#[test]
fn unseen_output_is_coalesced_into_one_event() {
    let (mut manager, mut events) = engine();
    let id = manager
        .spawn(sim(&["stream", "--lines", "20000"]), TermSize::new(100, 30))
        .unwrap();
    let terminal = manager.get(id).unwrap();
    terminal.wait_exit(TIMEOUT).expect("fluxo deveria terminar");
    wait_for_text(terminal, "STREAM-END 20000");

    // Ninguém consumiu o aviso de saída (aba oculta): 20 mil linhas geram um
    // único evento, em vez de inundar o laço da interface.
    let outputs = drain(&mut events)
        .into_iter()
        .filter(|event| *event == TerminalEvent::Output(id))
        .count();
    assert_eq!(outputs, 1);
    assert!(terminal.take_dirty());
    assert!(!terminal.take_dirty());
}

#[test]
fn scrollback_is_bounded_and_scrollable() {
    let (mut manager, _events) = engine_with(EngineConfig {
        scrollback_lines: 100,
        ..EngineConfig::default()
    });
    let id = manager
        .spawn(sim(&["stream", "--lines", "5000"]), TermSize::new(100, 30))
        .unwrap();
    let terminal = manager.get(id).unwrap();
    terminal.wait_exit(TIMEOUT).expect("fluxo deveria terminar");
    wait_for_text(terminal, "STREAM-END 5000");

    assert_eq!(terminal.with_emulator(|emulator| emulator.history()), 100);

    terminal.scroll(ScrollTarget::Top);
    let mut snapshot = Snapshot::default();
    terminal.snapshot(&mut snapshot);
    assert_eq!(snapshot.display_offset, 100);
    // 5000 linhas + "STREAM-END" + a linha do cursor = 5002 linhas, das quais
    // ficam as últimas 130 (30 visíveis + 100 de histórico): a primeira é a 4872.
    assert!(
        snapshot.row_text(0).starts_with("linha 00004872"),
        "{}",
        snapshot.row_text(0)
    );

    terminal.scroll(ScrollTarget::Bottom);
    terminal.snapshot(&mut snapshot);
    assert_eq!(snapshot.display_offset, 0);
    assert!(snapshot.text().contains("STREAM-END 5000"));
}

#[test]
fn a_program_that_does_not_read_cannot_block_the_ui() {
    let (mut manager, _events) = engine();
    let id = manager
        .spawn(SpawnSpec::new("sleep").arg("60"), TermSize::new(80, 24))
        .unwrap();
    let terminal = manager.get(id).unwrap();

    // Linhas completas enchem o buffer do PTY; depois disso a fila limitada
    // do CLT enche e o envio falha na hora, sem bloquear quem chamou.
    let line = format!("{}\n", "x".repeat(1023)).into_bytes();
    let started = Instant::now();
    let mut error = None;
    for _ in 0..20_000 {
        if let Err(e) = terminal.write_bytes(line.clone()) {
            error = Some(e);
            break;
        }
    }
    assert!(
        matches!(error, Some(TerminalError::InputQueueFull)),
        "esperava fila cheia, obteve {error:?}"
    );
    assert!(started.elapsed() < Duration::from_secs(5));

    // Mesmo com a escritora bloqueada, o encerramento funciona.
    terminal.terminate();
    assert!(terminal.wait_exit(TIMEOUT).is_some());
}

#[test]
fn spawn_failure_is_an_error_not_a_panic() {
    let (mut manager, _events) = engine();
    let spec = SpawnSpec::new("/caminho/que/nao/existe/agente");
    let error = manager.spawn(spec, TermSize::new(80, 24)).unwrap_err();
    assert!(matches!(error, TerminalError::Spawn { .. }), "{error:?}");
    assert!(manager.is_empty());
}

#[test]
fn child_sees_a_clean_terminal_identity() {
    let script =
        "echo TERM=$TERM COLORTERM=$COLORTERM PROG=$TERM_PROGRAM TMUX=[$TMUX] X=$CLT_TESTE";
    let (mut manager, _events) = engine();
    let spec = SpawnSpec::shell_command(script).env("CLT_TESTE", "42");
    let id = manager.spawn(spec, TermSize::new(100, 24)).unwrap();
    let terminal = manager.get(id).unwrap();
    let text = wait_for_text(terminal, "X=42");
    assert!(
        text.contains("TERM=xterm-256color COLORTERM=truecolor PROG=clt TMUX=[]"),
        "{text}"
    );
}

#[test]
fn working_directory_is_applied() {
    let dir = temp_dir("cwd");
    let (mut manager, _events) = engine();
    let spec = SpawnSpec::shell_command("pwd -P; echo FIM").cwd(&dir);
    let id = manager.spawn(spec, TermSize::new(200, 24)).unwrap();
    let terminal = manager.get(id).unwrap();
    let text = wait_for_text(terminal, "FIM");
    let real = std::fs::canonicalize(&dir).unwrap();
    assert!(text.contains(&real.display().to_string()), "{text}");
}

#[test]
fn shared_palette_is_used_by_every_terminal() {
    let mut palette = Palette::default();
    palette.ansi[2] = clt::terminal::Rgb::new(1, 2, 3);
    let (mut manager, _events) = engine_with(EngineConfig {
        palette: Arc::new(palette),
        ..EngineConfig::default()
    });
    let spec = SpawnSpec::shell_command("printf '\\033[32mverde\\033[0m FIM'");
    let id = manager.spawn(spec, TermSize::new(80, 24)).unwrap();
    let terminal = manager.get(id).unwrap();
    wait_for_text(terminal, "FIM");
    let mut snapshot = Snapshot::default();
    terminal.snapshot(&mut snapshot);
    assert_eq!(
        snapshot.cell(0, 0).unwrap().fg,
        clt::terminal::Rgb::new(1, 2, 3)
    );
}

#[test]
fn submit_delivers_a_multiline_prompt_as_one_message() {
    let (mut manager, _events) = engine();
    let id = manager
        .spawn(sim(&["composer"]), TermSize::new(100, 20))
        .expect("iniciar compositor");
    let terminal = manager.get(id).expect("terminal");
    wait_for_text(terminal, "compositor>");
    wait_until("o programa pedir colagem delimitada", || {
        terminal.input_modes().bracketed_paste
    });

    terminal
        .submit("primeira linha\nsegunda linha")
        .expect("enviar prompt");
    // As duas linhas chegam em um único envio: a quebra faz parte do texto,
    // e só o Enter final (depois da pausa) envia.
    let screen = wait_for_text(terminal, "ENVIADO 1 [2 linha(s)]");
    assert!(
        screen.contains("primeira linha⏎segunda linha"),
        "tela:\n{screen}"
    );
    assert!(!screen.contains("ENTER sem texto"), "tela:\n{screen}");

    // O segundo envio não se mistura com o primeiro.
    terminal.submit("outro prompt").expect("enviar prompt");
    let screen = wait_for_text(terminal, "ENVIADO 2 [1 linha(s)]: outro prompt");
    assert!(!screen.contains("ENVIADO 3"), "tela:\n{screen}");
}

#[test]
fn submit_without_bracketed_paste_sends_each_line() {
    let (mut manager, _events) = engine();
    let id = manager
        .spawn(sim(&["agent"]), TermSize::new(80, 20))
        .expect("iniciar agente simulado");
    let terminal = manager.get(id).expect("terminal");
    wait_for_text(terminal, "sim>");
    assert!(!terminal.input_modes().bracketed_paste);

    // Sem colagem delimitada o texto chega como se fosse digitado: cada
    // quebra de linha é um Enter, como em qualquer terminal.
    terminal.submit("um\ndois").expect("enviar prompt");
    let screen = wait_for_text(terminal, "resposta: DOIS");
    assert!(screen.contains("resposta: UM"), "tela:\n{screen}");
}

#[test]
fn submit_to_a_finished_process_is_refused() {
    let (mut manager, _events) = engine();
    let id = manager
        .spawn(SpawnSpec::shell_command("exit 0"), TermSize::new(40, 5))
        .expect("iniciar");
    let terminal = manager.get(id).expect("terminal");
    terminal.wait_exit(TIMEOUT).expect("processo encerrado");
    assert!(matches!(
        terminal.submit("tarde demais"),
        Err(TerminalError::Closed)
    ));
}

#[test]
fn submit_holds_the_enter_when_a_dialog_ignores_the_text() {
    let (mut manager, mut events) = engine_with(EngineConfig {
        submit_reaction_timeout: Duration::from_millis(300),
        ..EngineConfig::default()
    });
    let id = manager
        .spawn(sim(&["composer"]), TermSize::new(100, 20))
        .expect("iniciar compositor");
    let terminal = manager.get(id).expect("terminal");
    wait_for_text(terminal, "compositor>");
    wait_until("o programa pedir colagem delimitada", || {
        terminal.input_modes().bracketed_paste
    });

    // O programa abre um pedido de confirmação cuja opção padrão é "sim".
    terminal.submit("/dialogo").expect("enviar comando");
    wait_for_text(terminal, "Permitir a ação?");
    drain(&mut events);

    // Um prompt enviado agora chegaria como texto ignorado seguido de um
    // Enter que confirma o pedido. O motor entrega o texto, vê que nada
    // mudou na tela e não envia o Enter.
    let started = Instant::now();
    terminal
        .submit("um prompt qualquer")
        .expect("enviar prompt");
    wait_until("aviso de Enter retido", || {
        drain(&mut events)
            .iter()
            .any(|event| matches!(event, TerminalEvent::PromptHeld(held, HeldPrompt::NoReaction, _) if *held == id))
    });
    assert!(started.elapsed() >= Duration::from_millis(300));
    std::thread::sleep(Duration::from_millis(200));
    let text = screen(terminal);
    assert!(!text.contains("DIALOGO CONFIRMADO"), "tela:\n{text}");
    assert!(!text.contains("ENVIADO"), "tela:\n{text}");

    // A decisão continua com o usuário; depois dela, os prompts voltam a
    // ser entregues normalmente.
    terminal.write_bytes(b"n".to_vec()).expect("recusar");
    wait_for_text(terminal, "DIALOGO RECUSADO");
    terminal.submit("agora sim").expect("enviar prompt");
    let text = wait_for_text(terminal, "ENVIADO 1 [1 linha(s)]: agora sim");
    assert!(!text.contains("um prompt qualquer"), "tela:\n{text}");
    assert!(
        !drain(&mut events)
            .iter()
            .any(|event| matches!(event, TerminalEvent::PromptHeld(..))),
        "prompt aceito não gera aviso"
    );
}

#[test]
fn reaction_check_can_be_turned_off() {
    let (mut manager, _events) = engine_with(EngineConfig {
        submit_reaction_timeout: Duration::ZERO,
        ..EngineConfig::default()
    });
    let id = manager
        .spawn(sim(&["composer"]), TermSize::new(100, 20))
        .expect("iniciar compositor");
    let terminal = manager.get(id).expect("terminal");
    wait_for_text(terminal, "compositor>");
    wait_until("o programa pedir colagem delimitada", || {
        terminal.input_modes().bracketed_paste
    });
    terminal.submit("/dialogo").expect("enviar comando");
    wait_for_text(terminal, "Permitir a ação?");
    // Sem a verificação, o comportamento é o de qualquer terminal: o Enter
    // segue o texto e responde ao diálogo.
    terminal
        .submit("um prompt qualquer")
        .expect("enviar prompt");
    wait_for_text(terminal, "DIALOGO CONFIRMADO");
}

// -- estado informado pelo programa (OSC 7501 e afins) --------------------------

/// O estado que o programa informa, com o motivo do bloqueio.
fn reported(terminal: &Terminal) -> Option<(ReportedState, Option<BlockKind>)> {
    terminal
        .program_status()
        .map(|status| (status.state, status.kind))
}

fn wait_for_state(terminal: &Terminal, state: ReportedState, kind: Option<BlockKind>) {
    wait_until(&format!("estado {state:?} {kind:?}"), || {
        reported(terminal) == Some((state, kind))
    });
}

#[test]
fn a_program_that_reports_its_state_is_heard() {
    let (mut manager, _events) = engine();
    let id = manager
        .spawn(sim(&["agent", "--status"]), TermSize::new(80, 24))
        .unwrap();
    let terminal = manager.get(id).unwrap();
    wait_for_text(terminal, "sim>");
    wait_for_state(terminal, ReportedState::Idle, None);
    assert_eq!(
        terminal.program_status().unwrap().app.as_deref(),
        Some(clt::sim::SIM_APP)
    );

    // Trabalhando até a próxima linha; depois, concluído.
    type_line(terminal, "/work");
    wait_for_text(terminal, "TRABALHANDO");
    wait_for_state(terminal, ReportedState::Working, None);
    type_line(terminal, "");
    wait_for_text(terminal, "PRONTO");
    wait_for_state(terminal, ReportedState::Done, None);
    // O resultado fica marcado até o hospedeiro dizer que foi visto.
    assert!(terminal.acknowledge_status());
    assert_eq!(reported(terminal), Some((ReportedState::Idle, None)));
    assert!(!terminal.acknowledge_status());

    // Um pedido de aprovação e uma pergunta: bloqueado, com o motivo.
    type_line(terminal, "/approve");
    wait_for_text(terminal, "Permitir");
    wait_for_state(
        terminal,
        ReportedState::Blocked,
        Some(BlockKind::Permission),
    );
    type_line(terminal, "n");
    wait_for_text(terminal, "NEGADO");
    wait_for_state(terminal, ReportedState::Done, None);
    type_line(terminal, "/ask");
    wait_for_text(terminal, "Qual branch");
    wait_for_state(terminal, ReportedState::Blocked, Some(BlockKind::Question));
    type_line(terminal, "main");
    wait_for_text(terminal, "RESPOSTA: main");
    wait_for_state(terminal, ReportedState::Done, None);
    type_line(terminal, "/fail");
    wait_for_state(terminal, ReportedState::Error, None);

    // As sequências de estado não aparecem na tela.
    let text = screen(terminal);
    assert!(!text.contains("7501"), "{text}");
}

#[test]
fn a_program_that_reports_nothing_has_no_state() {
    // Um processo em execução, com a tela mudando, não é "trabalhando".
    let (mut manager, mut events) = engine();
    let id = manager
        .spawn(sim(&["agent"]), TermSize::new(80, 24))
        .unwrap();
    let terminal = manager.get(id).unwrap();
    wait_for_text(terminal, "sim>");
    type_line(terminal, "um prompt qualquer");
    wait_for_text(terminal, "resposta: UM PROMPT QUALQUER");
    assert_eq!(terminal.program_status(), None);
    assert!(!terminal.acknowledge_status());
    let seen = drain(&mut events);
    assert!(
        !seen.contains(&TerminalEvent::StatusChanged(id)),
        "{seen:?}"
    );
}

#[test]
fn the_status_query_is_answered_before_what_follows_it() {
    // O programa pergunta se o terminal entende o protocolo e, em seguida,
    // os atributos dele (DA1). Se a resposta do DA1 chegasse primeiro, ele
    // concluiria que não há suporte. A resposta repete o terminador usado.
    let expected =
        "ESC]7501;?:states=idle,working,done,blocked,error:kinds=permission,question,auth";
    for (args, terminator) in [
        (&["status-query"][..], "BEL"),
        (&["status-query", "--st"][..], "ESC\\"),
    ] {
        let (mut manager, _events) = engine();
        let id = manager.spawn(sim(args), TermSize::new(200, 24)).unwrap();
        let terminal = manager.get(id).unwrap();
        let info = terminal
            .wait_exit(TIMEOUT)
            .expect("o processo deveria sair");
        let text = wait_for_text(terminal, "STATUS-");
        assert_eq!(info.code, 0, "{text}");
        assert!(
            text.contains(&format!("STATUS-REPLY {expected}{terminator}ESC[?")),
            "{text}"
        );
    }
}

#[test]
fn reports_that_break_the_protocol_change_nothing() {
    let (mut manager, _events) = engine();
    let id = manager
        .spawn(sim(&["agent", "--status"]), TermSize::new(100, 24))
        .unwrap();
    let terminal = manager.get(id).unwrap();
    wait_for_text(terminal, "sim>");
    wait_for_state(terminal, ReportedState::Idle, None);

    // Estado desconhecido, `id` malformado, texto que não decodifica: cada
    // relato é ignorado inteiro. Um relato válido, no fim, marca até onde o
    // terminal já leu.
    for body in [
        "state=flying",
        "state=working:id=a//b",
        "state=working:msg=YQpi",
        "app=sim",
    ] {
        type_line(terminal, &format!("/report {body}"));
    }
    type_line(terminal, "/report state=idle:progress=10:kind=permission");
    type_line(terminal, "marca");
    wait_for_text(terminal, "resposta: MARCA");
    // A resposta ao marcador passa por trabalhando e termina em concluído.
    wait_for_state(terminal, ReportedState::Done, None);
    assert!(terminal.acknowledge_status());
    let status = terminal.program_status().unwrap();
    assert_eq!(
        (status.state, status.kind, status.progress),
        (ReportedState::Idle, None, None)
    );

    // Um registro ao lado da raiz, com texto: vence por pedir o usuário, e
    // sai quando o programa o limpa.
    type_line(
        terminal,
        "/report state=blocked:kind=auth:id=login/sso:msg=RmHDp2EgbG9naW4=",
    );
    wait_for_state(terminal, ReportedState::Blocked, Some(BlockKind::Auth));
    let status = terminal.program_status().unwrap();
    assert_eq!(status.msg.as_deref(), Some("Faça login"));
    assert_eq!(status.app.as_deref(), Some(clt::sim::SIM_APP));
    type_line(terminal, "/report state=clear:id=login");
    wait_for_state(terminal, ReportedState::Idle, None);
}

#[test]
fn state_changes_are_coalesced_until_the_host_has_seen_them() {
    // Vinte mil relatos em seguida: um aviso só, e a fila de eventos livre.
    let script = "i=0; while [ $i -lt 20000 ]; do \
                  printf '\\033]7501;state=working:progress=%d\\033\\\\' $((i%100)); \
                  i=$((i+1)); done; \
                  printf '\\033]7501;state=blocked:kind=permission\\007'; echo FIM; sleep 30";
    let (mut manager, mut events) = engine();
    let id = manager
        .spawn(SpawnSpec::shell_command(script), TermSize::new(80, 24))
        .unwrap();
    let terminal = manager.get(id).unwrap();
    wait_for_text(terminal, "FIM");
    wait_for_state(
        terminal,
        ReportedState::Blocked,
        Some(BlockKind::Permission),
    );
    let seen = drain(&mut events);
    let changes = seen
        .iter()
        .filter(|event| **event == TerminalEvent::StatusChanged(id))
        .count();
    assert_eq!(changes, 1, "{} eventos ao todo", seen.len());
    // Visto o aviso, a mudança seguinte avisa de novo.
    assert!(terminal.take_status_changed());
    assert!(!terminal.take_status_changed());
}

#[test]
fn when_the_process_ends_only_its_results_remain() {
    let (mut manager, _events) = engine();
    for (last, expected) in [
        ("state=working", None),
        ("state=blocked:kind=permission", None),
        ("state=idle", None),
        ("state=done", Some((ReportedState::Done, None))),
        ("state=error", Some((ReportedState::Error, None))),
    ] {
        let id = manager
            .spawn(sim(&["agent"]), TermSize::new(80, 24))
            .unwrap();
        let terminal = manager.get(id).unwrap();
        wait_for_text(terminal, "sim>");
        type_line(terminal, &format!("/report {last}"));
        type_line(terminal, "/exit");
        terminal
            .wait_exit(TIMEOUT)
            .expect("o processo deveria sair");
        wait_for_text(terminal, "até logo");
        // Ninguém trabalha nem espera em um processo que terminou.
        wait_until(&format!("depois de {last}"), || {
            reported(terminal) == expected
        });
    }
}

#[test]
fn progress_and_notifications_are_reported() {
    let (mut manager, mut events) = engine();
    let id = manager
        .spawn(sim(&["agent"]), TermSize::new(80, 24))
        .unwrap();
    let terminal = manager.get(id).unwrap();
    wait_for_text(terminal, "sim>");

    // Progresso (OSC 9;4): na falta de relatos, diz "ocupado" e quanto.
    type_line(terminal, "/progress 1;40");
    wait_for_state(terminal, ReportedState::Working, None);
    assert_eq!(terminal.program_status().unwrap().progress, Some(40));
    type_line(terminal, "/progress 0");
    wait_until("fim do progresso", || terminal.program_status().is_none());

    // Notificação (OSC 9): um aviso, com o texto do programa.
    assert_eq!(terminal.take_notification(), None);
    type_line(terminal, "/notify Compilação concluída");
    wait_until("notificação", || {
        drain(&mut events).contains(&TerminalEvent::Notified(id))
    });
    assert_eq!(
        terminal.take_notification().as_deref(),
        Some("Compilação concluída")
    );
    assert_eq!(terminal.take_notification(), None);

    // Depois de um relato de verdade, o progresso não o substitui.
    type_line(terminal, "/report state=blocked:kind=question");
    wait_for_state(terminal, ReportedState::Blocked, Some(BlockKind::Question));
    type_line(terminal, "/progress 1;99");
    type_line(terminal, "marca");
    wait_for_text(terminal, "resposta: MARCA");
    assert_eq!(
        reported(terminal),
        Some((ReportedState::Blocked, Some(BlockKind::Question)))
    );
    // O prompt de um shell (OSC 133;A) diz que o programa anterior acabou.
    type_line(terminal, "/prompt-mark");
    wait_until("prompt do shell", || terminal.program_status().is_none());
    // Nada disso foi parar na tela.
    let text = screen(terminal);
    assert!(!text.contains("9;4"), "{text}");
}

// ---------------------------------------------------------------------------
// O prompt e o pedido que aparece depois dele
// ---------------------------------------------------------------------------

/// Um programa que lê tecla a tecla (sem eco) e mostra `PRONTO` quando pode
/// receber. `body` é o que ele faz em seguida.
fn raw_reader(body: &str) -> SpawnSpec {
    SpawnSpec::shell_command(format!(
        "stty -icanon -echo; printf PRONTO; {body}; sleep 30"
    ))
}

const REPORT_BLOCKED: &str = r"printf '\033]7501;state=blocked:kind=permission\033\\'";

#[test]
fn the_enter_of_a_prompt_never_confirms_a_request_that_opened_after_the_text() {
    // O programa abre um pedido de aprovação ao receber a primeira letra do
    // prompt, e o que vier com Enter confirma o pedido. O Enter sai 150 ms
    // depois do texto: é nesse instante que o motor precisa olhar o estado,
    // e não só quando o prompt entrou na fila.
    let (mut manager, mut events) = engine();
    let body = format!(
        "dd bs=1 count=1 >/dev/null 2>&1; {REPORT_BLOCKED}; IFS= read -r resto; \
         echo \"CONFIRMADO:$resto\""
    );
    let id = manager
        .spawn(raw_reader(&body), TermSize::new(80, 10))
        .expect("iniciar");
    let terminal = manager.get(id).expect("terminal");
    wait_for_text(terminal, "PRONTO");
    assert_eq!(terminal.program_status(), None);

    terminal.submit("abc").expect("enviar o prompt");
    wait_until("aviso de Enter retido", || {
        drain(&mut events).iter().any(|event| {
            matches!(event, TerminalEvent::PromptHeld(held, HeldPrompt::AwaitingUser, _) if *held == id)
        })
    });
    std::thread::sleep(Duration::from_millis(300));
    let text = screen(terminal);
    assert!(!text.contains("CONFIRMADO"), "tela:\n{text}");
    assert_eq!(
        reported(terminal),
        Some((ReportedState::Blocked, Some(BlockKind::Permission)))
    );

    // Quem responde é o usuário: o Enter dele chega.
    terminal.write_bytes(b"\r".to_vec()).expect("responder");
    wait_for_text(terminal, "CONFIRMADO:bc");
}

#[test]
fn a_prompt_is_not_written_to_a_program_that_is_waiting_for_the_user() {
    // Quem chama `submit` sem conferir o estado (ou conferiu um instante
    // antes de ele mudar) não escreve nada no pedido aberto.
    let (mut manager, mut events) = engine();
    let body = format!("{REPORT_BLOCKED}; IFS= read -r linha; echo \"LIDO:$linha\"");
    let id = manager
        .spawn(raw_reader(&body), TermSize::new(80, 10))
        .expect("iniciar");
    let terminal = manager.get(id).expect("terminal");
    wait_for_text(terminal, "PRONTO");
    wait_for_state(
        terminal,
        ReportedState::Blocked,
        Some(BlockKind::Permission),
    );

    terminal.submit("abc").expect("enfileirar o prompt");
    wait_until("aviso de prompt não enviado", || {
        drain(&mut events).iter().any(
            |event| matches!(event, TerminalEvent::PromptHeld(held, HeldPrompt::NotSent, _) if *held == id),
        )
    });
    std::thread::sleep(Duration::from_millis(300));
    assert!(!screen(terminal).contains("LIDO"));

    // Só o que o usuário digitar chega: a linha lida não tem o "abc".
    terminal.write_bytes(b"n\r".to_vec()).expect("responder");
    wait_for_text(terminal, "LIDO:n");
    assert!(!screen(terminal).contains("abc"));
}

// ---------------------------------------------------------------------------
// Avisos que não couberam na fila
// ---------------------------------------------------------------------------

#[test]
fn events_that_did_not_fit_in_the_queue_are_recovered_from_the_terminals() {
    // Fila de um aviso só: de três coisas que o programa faz de uma vez
    // (escrever, trocar o título, informar o estado), duas não cabem.
    let (mut manager, mut events) = engine_with(EngineConfig {
        event_queue: 1,
        ..EngineConfig::default()
    });
    let id = manager
        .spawn(
            SpawnSpec::shell_command(format!(
                r"printf 'texto\033]0;titulo\007'; {REPORT_BLOCKED}; sleep 30"
            )),
            TermSize::new(80, 10),
        )
        .expect("iniciar");
    let terminal = manager.get(id).expect("terminal");
    wait_for_text(terminal, "texto");
    wait_for_state(
        terminal,
        ReportedState::Blocked,
        Some(BlockKind::Permission),
    );
    wait_until("o título", || {
        terminal.title().as_deref() == Some("titulo")
    });

    let arrived = drain(&mut events);
    assert_eq!(arrived.len(), 1, "{arrived:?}");
    let lost = manager.take_lost_events();
    for wanted in [
        TerminalEvent::Output(id),
        TerminalEvent::TitleChanged(id),
        TerminalEvent::StatusChanged(id),
    ] {
        assert!(
            arrived.contains(&wanted) || lost.contains(&wanted),
            "{wanted:?} sumiu: chegaram {arrived:?}, recuperados {lost:?}"
        );
    }
    assert!(lost.len() >= 2, "{lost:?}");
    // A perda é entregue uma vez.
    assert_eq!(manager.take_lost_events(), []);

    // Recolhido o que estava pendente, o terminal volta a avisar sozinho.
    let terminal = manager.get(id).expect("terminal");
    terminal.take_dirty();
    terminal.take_title_changed();
    terminal.take_status_changed();
    terminal.kill();
    wait_until("o fim do processo", || {
        drain(&mut events)
            .iter()
            .any(|event| matches!(event, TerminalEvent::Exited(exited, _) if *exited == id))
    });
}

#[test]
fn a_storm_of_bells_is_one_pending_event() {
    let (mut manager, mut events) = engine();
    let id = manager
        .spawn(
            SpawnSpec::shell_command(
                r"i=0; while [ $i -lt 5000 ]; do printf '\a'; i=$((i+1)); done; printf FIM; \
                  IFS= read -r x; printf '\a'; printf OUTRA; sleep 30",
            ),
            TermSize::new(80, 10),
        )
        .expect("iniciar");
    let terminal = manager.get(id).expect("terminal");
    wait_for_text(terminal, "FIM");
    let bells = |events: &mut Receiver<TerminalEvent>| {
        drain(events)
            .iter()
            .filter(|event| **event == TerminalEvent::Bell(id))
            .count()
    };
    // Cinco mil campainhas que ninguém recolheu: um aviso.
    assert_eq!(bells(&mut events), 1);
    // Recolhida, a próxima volta a avisar.
    assert!(terminal.take_bell());
    terminal.write_bytes(b"\r".to_vec()).expect("seguir");
    wait_for_text(terminal, "OUTRA");
    wait_until("a campainha seguinte", || terminal.take_bell());
    assert_eq!(bells(&mut events), 1);
}
