//! Testes de ponta a ponta: o binário `clt` real, em um PTY.
//!
//! O "terminal do usuário" aqui é o próprio motor do projeto: ele hospeda o
//! `clt`, envia teclas e cliques como um emulador de terminal faria e lê a
//! tela resultante. Dentro do `clt` roda o simulador determinístico.

mod common;

use std::path::Path;
use std::process::{Command, Stdio};

use clt::terminal::{
    EngineConfig, Key, KeyInput, Mods, MouseButton, MouseInput, MouseKind, Snapshot, SpawnSpec,
    TermSize, Terminal, TerminalEvent, TerminalId, TerminalManager,
};
use common::*;
use tokio::sync::mpsc::Receiver;

/// Um terminal hospedeiro com o `clt` em execução.
struct Host {
    manager: TerminalManager,
    _events: Receiver<TerminalEvent>,
    id: TerminalId,
}

impl Host {
    /// Inicia `clt` com uma aba por comando informado.
    fn launch(commands: &[String], size: TermSize) -> Self {
        let args: Vec<String> = commands
            .iter()
            .flat_map(|command| ["--exec".to_string(), command.clone()])
            .collect();
        Self::launch_with(&args, &[], size)
    }

    /// Inicia `clt` com argumentos e variáveis de ambiente arbitrários, em
    /// um diretório novo e com uma pasta de dados nova.
    fn launch_with(args: &[String], env: &[(&str, String)], size: TermSize) -> Self {
        Self::launch_in(&temp_dir("e2e-home"), &temp_dir("e2e-cwd"), args, env, size)
    }

    /// Inicia `clt` no diretório `cwd`, guardando os dados em `home`. Usar
    /// os mesmos dois em execuções seguidas imita reiniciar o CLT.
    fn launch_in(
        home: &Path,
        cwd: &Path,
        args: &[String],
        env: &[(&str, String)],
        size: TermSize,
    ) -> Self {
        // O `PATH` de quem roda os testes pode ter os CLIs reais: o `clt`
        // em teste recebe um sem eles, a menos que o teste informe outro.
        // Os dados dos CLIs de agentes (arquivos de sessão) também são
        // procurados dentro da pasta do teste, nunca na de quem o roda.
        // O tema vem escolhido: sem isso, a primeira abertura de cada
        // teste começaria pela janela de temas (que tem o seu teste).
        // Estes testes conduzem os agentes pelo terminal do CLI: numa
        // pasta de dados nova, os perfis padrão (que nascem no chat do
        // CLT) passam para ele antes de a interface abrir.
        if !home.join("clt.db").exists() {
            for name in ["Codex", "Claude", "Antigravity"] {
                let _ = Command::new(clt_bin())
                    .args(["edit-agent", name, "--interface", "terminal"])
                    .env("CLT_HOME", home)
                    .env("CLT_LANG", "pt")
                    .env("PATH", PLAIN_PATH)
                    .current_dir(cwd)
                    .stdin(Stdio::null())
                    .output();
            }
        }
        let chosen = args.iter().any(|arg| arg == "--first-run");
        let theme: &[&str] = if chosen { &[] } else { &["--theme", "clt"] };
        let mut spec = SpawnSpec::new(clt_bin())
            .args(theme.iter().map(|arg| arg.to_string()))
            .args(args.iter().filter(|arg| *arg != "--first-run").cloned())
            .env("CLT_HOME", home.display().to_string())
            .env("CLT_LANG", "pt")
            .env(
                "CODEX_HOME",
                agent_data(home, "codex").display().to_string(),
            )
            .env(
                "CLAUDE_CONFIG_DIR",
                agent_data(home, "claude").display().to_string(),
            )
            .env("PATH", PLAIN_PATH)
            .cwd(cwd);
        for (key, value) in env {
            spec = spec.env(*key, value.clone());
        }
        let (mut manager, events) = TerminalManager::new(EngineConfig::default());
        let id = manager.spawn(spec, size).expect("iniciar o clt");
        let host = Self {
            manager,
            _events: events,
            id,
        };
        host.expect("CLT • Command Line Team");
        host
    }

    fn terminal(&self) -> &Terminal {
        self.manager.get(self.id).expect("terminal hospedeiro")
    }

    fn expect(&self, needle: &str) -> String {
        wait_for_text(self.terminal(), needle)
    }

    fn key(&self, key: Key, mods: Mods) {
        self.terminal()
            .send_key(&KeyInput::new(key, mods))
            .expect("enviar tecla");
    }

    fn press(&self, key: Key) {
        self.key(key, Mods::NONE);
    }

    /// O atalho que devolve o controle ao CLT.
    fn leave_terminal_mode(&self) {
        self.key(Key::Char(']'), Mods::CTRL);
        self.expect("NAVEGAÇÃO");
    }

    fn click(&self, col: u16, row: u16) {
        for kind in [MouseKind::Press, MouseKind::Release] {
            let sent = self
                .terminal()
                .send_mouse(&MouseInput {
                    kind,
                    button: Some(MouseButton::Left),
                    col,
                    row,
                    mods: Mods::NONE,
                })
                .expect("enviar clique");
            assert!(sent, "o clt deveria ter pedido eventos de mouse");
        }
    }

    fn resize(&mut self, size: TermSize) {
        self.manager
            .get_mut(self.id)
            .expect("terminal hospedeiro")
            .resize(size)
            .expect("redimensionar");
    }

    /// PID do processo da aba ativa, lido da barra de contexto.
    fn inner_pid(&self) -> u32 {
        let text = self.expect("PID: ");
        text.split("PID: ")
            .nth(1)
            .and_then(|rest| rest.split(|c: char| !c.is_ascii_digit()).next())
            .and_then(|digits| digits.parse().ok())
            .unwrap_or_else(|| panic!("pid não encontrado na tela:\n{text}"))
    }

    /// Texto da linha `row` da tela.
    fn row(&self, row: u16) -> String {
        let mut snapshot = Snapshot::default();
        self.terminal().snapshot(&mut snapshot);
        snapshot.row_text(row)
    }

    /// Espera a linha `row` satisfazer a condição e a devolve.
    fn expect_row(&self, row: u16, what: &str, condition: impl Fn(&str) -> bool) -> String {
        wait_until(what, || condition(&self.row(row)));
        self.row(row)
    }

    fn quit(&self) {
        self.press(Key::Char('q'));
        self.expect("Sair do CLT");
        self.confirm();
        assert!(self.terminal().wait_exit(TIMEOUT).is_some());
    }

    /// Responde "sim" a uma confirmação aberta, depois do tempo que o CLT
    /// exige para a resposta não ser o resto de uma palavra.
    fn confirm(&self) {
        std::thread::sleep(clt::app::CONFIRM_GUARD + std::time::Duration::from_millis(100));
        self.press(Key::Char('s'));
    }

    /// Sai sem processos em execução: não há o que confirmar.
    fn quit_idle(&self) {
        self.press(Key::Char('q'));
        let info = self
            .terminal()
            .wait_exit(TIMEOUT)
            .expect("o clt deveria sair");
        assert!(info.success(), "{info:?}");
    }

    /// Digita no campo em foco de um formulário do CLT.
    fn type_text(&self, text: &str) {
        type_text(self.terminal(), text);
    }

    /// Coluna em que `needle` começa na linha `row` da tela.
    fn column_of(&self, row: u16, needle: &str) -> u16 {
        let mut snapshot = Snapshot::default();
        self.terminal().snapshot(&mut snapshot);
        let line = snapshot.row_text(row);
        let byte = line
            .find(needle)
            .unwrap_or_else(|| panic!("{needle:?} não está na linha {row}: {line:?}"));
        line[..byte].chars().count() as u16
    }
}

#[test]
fn full_session_with_a_simulated_agent() {
    let mut host = Host::launch(&[sim_command("agent")], TermSize::new(100, 30));

    // O programa aparece no painel, e o CLT entra em modo Terminal.
    host.expect("✦ agente simulado pronto");
    let text = host.expect("TERMINAL");
    assert!(text.contains("● > clt"), "aba com indicador: {text}");
    assert!(text.contains("Processo: em execução   PID: "), "{text}");

    // Entrada do usuário chega ao programa e a resposta é desenhada.
    type_line(host.terminal(), "ola");
    host.expect("resposta: OLA");

    // O painel tem o tamanho da janela menos as 6 linhas de interface e as
    // 25 colunas da barra lateral.
    type_line(host.terminal(), "/size");
    host.expect("SIZE 75x17");
    host.resize(TermSize::new(90, 24));
    // O aviso de redimensionamento é um sinal, assíncrono em relação às
    // teclas: espera o CLT aplicá-lo antes de perguntar o tamanho ao programa.
    host.expect("68×13");
    type_line(host.terminal(), "/size");
    host.expect("SIZE 68x13");

    // Tela alternativa dentro do painel.
    type_line(host.terminal(), "/alt");
    let text = host.expect("ALT-SCREEN");
    assert!(!text.contains("resposta: OLA"), "{text}");
    type_line(host.terminal(), "");
    let text = host.expect("de volta à tela principal");
    assert!(text.contains("resposta: OLA"), "{text}");

    // Sair exige confirmação enquanto há processo vivo.
    let inner = host.inner_pid();
    assert!(process_alive(inner));
    host.leave_terminal_mode();
    host.press(Key::Char('q'));
    host.expect("Sair do CLT");
    // Enter não confirma: desfaz a janela, e o CLT continua.
    host.press(Key::Enter);
    wait_until("janela desfeita", || {
        !screen(host.terminal()).contains("Sair do CLT")
    });
    assert!(host.terminal().is_running(), "Enter não confirma a saída");
    // Um "s" emendado na tecla que abriu a janela também não: é assim que
    // chega o resto de uma palavra digitada no modo errado.
    host.press(Key::Char('q'));
    host.press(Key::Char('s'));
    host.expect("Sair do CLT");
    std::thread::sleep(std::time::Duration::from_millis(150));
    assert!(
        host.terminal().is_running(),
        "um \"s\" imediato não confirma"
    );
    host.confirm();

    let info = host
        .terminal()
        .wait_exit(TIMEOUT)
        .expect("o clt deveria sair");
    assert!(info.success(), "{info:?}");
    wait_until("processo do agente encerrado", || !group_alive(inner));

    // O terminal do usuário volta ao estado normal. O processo terminar e
    // o que ele escreveu por último ser lido são duas coisas: com a máquina
    // carregada, a leitura chega depois (este teste falhou assim, 1 vez em
    // 80, com oito baterias em paralelo).
    let mut snapshot = Snapshot::default();
    wait_until("a tela alternativa ser abandonada", || {
        host.terminal().snapshot(&mut snapshot);
        !snapshot.alt_screen
    });
    wait_until("os modos de entrada voltarem ao normal", || {
        let modes = host.terminal().input_modes();
        !modes.bracketed_paste && !modes.focus_events && modes.kitty == 0
    });
}

#[test]
fn esc_goes_to_the_program_and_ctrl_bracket_returns_to_clt() {
    let script = "stty raw -echo; echo PRONTO; exec cat -v".to_string();
    let host = Host::launch(&[script], TermSize::new(100, 30));
    host.expect("PRONTO");
    host.expect("TERMINAL");

    // Esc é a tecla com que os agentes são interrompidos: precisa chegar lá.
    host.press(Key::Esc);
    let text = host.expect("^[");
    assert!(text.contains("TERMINAL"), "Esc não muda o modo: {text}");

    // Teclas de navegação do CLT também são do programa neste modo.
    host.press(Key::Char('q'));
    host.press(Key::Left);
    let text = host.expect("^[q^[[D");
    assert!(!text.contains("Sair do CLT"), "{text}");

    host.leave_terminal_mode();
    host.press(Key::Enter);
    host.expect("TERMINAL");

    host.leave_terminal_mode();
    host.press(Key::Char('q'));
    host.expect("Sair do CLT");
    host.confirm();
    assert!(host.terminal().wait_exit(TIMEOUT).is_some());
}

#[test]
fn tabs_switch_by_mouse_and_keyboard_while_hidden_ones_keep_running() {
    let commands = [sim_command("agent"), sim_command("size")];
    let mut host = Host::launch(&commands, TermSize::new(100, 30));

    // Com mais de uma aba, a primeira fica selecionada.
    host.expect("sim>");
    // A linha dos nomes; a de cima é o respiro das abas.
    let tabs_row = 2;

    // Clique na segunda aba: o painel passa a mostrar o outro processo.
    let col = host.column_of(tabs_row, "clt 2");
    host.click(col, tabs_row);
    let text = host.expect("SIZE 75x17");
    assert!(!text.contains("agente simulado"), "{text}");

    // Volta pelo teclado; a tela da primeira aba foi preservada.
    host.leave_terminal_mode();
    host.press(Key::Left);
    let text = host.expect("✦ agente simulado pronto");
    assert!(!text.contains("SIZE 75x17"), "{text}");

    // Redimensiona com a segunda aba oculta: ela recebe o novo tamanho mesmo
    // sem estar na tela, e mostra isso quando volta a ser exibida.
    host.resize(TermSize::new(90, 24));
    host.press(Key::Char('2'));
    host.expect("SIZE 68x13");

    host.press(Key::Char('q'));
    host.expect("Sair do CLT");
    let text = host.expect("processos em execução");
    assert!(text.contains("2 processos"), "{text}");
    host.confirm();
    assert!(host.terminal().wait_exit(TIMEOUT).is_some());
}

#[test]
fn input_is_not_lost_when_it_races_with_a_resize() {
    // Regressão: com a fonte de eventos padrão do crossterm (mio, por borda),
    // uma tecla que chega junto com o SIGWINCH só era lida na tecla seguinte.
    let mut host = Host::launch(&[sim_command("echo")], TermSize::new(100, 30));
    host.expect("TERMINAL");
    host.expect(clt::sim::ECHO_READY);
    let mut expected = String::new();
    for round in 0..40u16 {
        let ch = char::from(b'a' + (round % 26) as u8);
        host.resize(TermSize::new(100 - round % 7, 30 - round % 5));
        host.press(Key::Char(ch));
        expected.push(ch);
        // Cada tecla precisa aparecer sem depender da próxima.
        let needle = &expected[expected.len().saturating_sub(12)..];
        host.expect(needle);
    }
    host.key(Key::Char('d'), Mods::CTRL);
    host.expect("NAVEGAÇÃO");
    // O programa encerrou sozinho: por um instante o CLT descarta as teclas,
    // que podiam ser o resto do que se digitava para ele.
    host.press(Key::Char('q'));
    std::thread::sleep(std::time::Duration::from_millis(150));
    assert!(
        host.terminal().is_running(),
        "tecla no embalo não é comando"
    );
    std::thread::sleep(clt::app::TYPEAHEAD_GAP);
    host.press(Key::Char('q'));
    assert!(host.terminal().wait_exit(TIMEOUT).is_some());
}

#[test]
fn launcher_and_help_open_from_navigation() {
    let host = Host::launch(&[], TermSize::new(100, 30));
    let text = host.expect("█▀▀ █   ▀█▀");
    assert!(text.contains("NAVEGAÇÃO"), "{text}");
    assert!(text.contains("nenhum terminal aberto"), "{text}");

    host.press(Key::Char('?'));
    let text = host.expect("voltar à navegação");
    for section in ["Navegação", "Entrada", "Terminal", "Mouse"] {
        assert!(text.contains(section), "faltou {section}: {text}");
    }
    host.press(Key::Esc);

    host.press(Key::Char('n'));
    let text = host.expect("Novo terminal");
    // Um perfil por provedor e o shell. Com o `PATH` dos testes nenhum CLI
    // de agente existe, e o seletor diz isso de cada um.
    for label in [
        "1 ⌘ Codex",
        "indisponível: `codex` não encontrado no PATH",
        "2 ✳ Claude",
        "indisponível: `claude` não encontrado no PATH",
        "3 ✦ Antigravity",
        "indisponível: `agy` não encontrado no PATH",
        "4 > Shell",
    ] {
        assert!(text.contains(label), "faltou {label}: {text}");
    }
    host.press(Key::Esc);
    wait_until("seletor fechado", || {
        !screen(host.terminal()).contains("Novo terminal")
    });

    // Sem processos, sair é imediato.
    host.press(Key::Char('q'));
    let info = host
        .terminal()
        .wait_exit(TIMEOUT)
        .expect("o clt deveria sair");
    assert!(info.success());
}

/// Onde o `clt` em teste procura os dados do CLI `provider`.
fn agent_data(home: &Path, provider: &str) -> std::path::PathBuf {
    home.join("dados-dos-clis").join(provider)
}

/// Diretório com um `codex` falso que executa o simulador. Permite testar o
/// caminho completo dos adaptadores de agente sem os CLIs reais.
fn fake_agents_path() -> String {
    use std::os::unix::fs::PermissionsExt;
    let bin = temp_dir("fake-agents");
    let codex = bin.join("codex");
    let script = format!("#!/bin/sh\nexec '{}' sim agent\n", clt_bin());
    std::fs::write(&codex, script).unwrap();
    std::fs::set_permissions(&codex, std::fs::Permissions::from_mode(0o755)).unwrap();
    bin.display().to_string()
}

#[test]
fn agent_tab_shows_unavailable_metrics_as_nd() {
    let host = Host::launch_with(
        &["--open".to_string(), "codex".to_string()],
        &[("PATH", fake_agents_path())],
        TermSize::new(160, 30),
    );
    host.expect("✦ agente simulado pronto");
    let text = host.expect("Processo: em execução");
    assert!(text.contains("● ⌘ Codex"), "aba do agente: {text}");
    // Nenhuma métrica é inventada: sem fonte de dados, aparece N/D.
    assert!(
        text.contains("Modelo: N/D   Esforço: N/D   Contexto: N/D   Tokens: N/D"),
        "{text}"
    );

    type_line(host.terminal(), "oi");
    host.expect("resposta: OI");
    host.leave_terminal_mode();
    host.press(Key::Char('q'));
    host.expect("Sair do CLT");
    host.confirm();
    assert!(host.terminal().wait_exit(TIMEOUT).is_some());
}

#[test]
fn launcher_opens_installed_agents_and_refuses_missing_ones() {
    let host = Host::launch_with(&[], &[("PATH", fake_agents_path())], TermSize::new(120, 30));
    host.expect("nenhum terminal aberto");

    host.press(Key::Char('n'));
    let text = host.expect("Novo terminal");
    assert!(
        text.contains("indisponível: `claude` não encontrado no PATH"),
        "{text}"
    );
    assert!(
        text.contains("indisponível: `agy` não encontrado no PATH"),
        "{text}"
    );

    // Escolher um agente não instalado só mostra o motivo; nada é aberto.
    host.press(Key::Char('2'));
    let text = host.expect("Claude: indisponível");
    assert!(text.contains("nenhum terminal aberto"), "{text}");

    // O instalado abre em uma aba e recebe o foco.
    host.press(Key::Char('1'));
    host.expect("✦ agente simulado pronto");
    let text = host.expect("TERMINAL");
    assert!(text.contains("● ⌘ Codex"), "{text}");

    // Um segundo agente do mesmo provedor é uma instância independente.
    host.leave_terminal_mode();
    host.press(Key::Char('n'));
    host.expect("Novo terminal");
    host.press(Key::Enter);
    host.expect("⌘ Codex 2");

    host.leave_terminal_mode();
    host.press(Key::Char('q'));
    host.expect("2 processos");
    host.confirm();
    assert!(host.terminal().wait_exit(TIMEOUT).is_some());
}

#[test]
fn sigterm_stops_children_and_restores_the_terminal() {
    let host = Host::launch(&[sim_command("agent")], TermSize::new(100, 30));
    host.expect("sim>");
    let inner = host.inner_pid();
    let clt_pid = host.terminal().pid().expect("pid do clt");

    let pid = rustix::process::Pid::from_raw(clt_pid as i32).unwrap();
    rustix::process::kill_process(pid, rustix::process::Signal::TERM).unwrap();

    let info = host
        .terminal()
        .wait_exit(TIMEOUT)
        .expect("o clt deveria sair");
    assert!(info.success(), "encerramento limpo: {info:?}");
    wait_until("processo do agente encerrado", || !group_alive(inner));
    // O que o CLT escreveu por último pode ser lido depois de ele terminar.
    let mut snapshot = Snapshot::default();
    wait_until("a tela alternativa ser abandonada", || {
        host.terminal().snapshot(&mut snapshot);
        !snapshot.alt_screen
    });
}

#[test]
fn agents_subcommand_reports_what_is_installed() {
    use std::os::unix::fs::PermissionsExt;
    let bin = temp_dir("fake-bin");
    let codex = bin.join("codex");
    std::fs::write(&codex, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&codex, std::fs::Permissions::from_mode(0o755)).unwrap();
    // Um arquivo sem permissão de execução não conta como instalado.
    std::fs::write(bin.join("claude"), "").unwrap();

    let output = Command::new(clt_bin())
        .env("CLT_LANG", "pt")
        .arg("agents")
        .env("PATH", &bin)
        .output()
        .unwrap();
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    let line = |name: &str| {
        text.lines()
            .find(|l| l.contains(name))
            .unwrap_or_else(|| panic!("{name} ausente: {text}"))
            .to_string()
    };
    assert!(line("OpenAI Codex CLI").contains(" disponível"), "{text}");
    assert!(line("OpenAI Codex CLI").contains(&codex.display().to_string()));
    assert!(
        line("Anthropic Claude Code").contains("indisponível"),
        "{text}"
    );
    assert!(
        line("Google Antigravity CLI").contains("indisponível"),
        "{text}"
    );
}

#[test]
fn profiles_are_managed_from_the_command_line() {
    let home = temp_dir("perfis-cli");
    let clt = |args: &[&str]| {
        let output = Command::new(clt_bin())
            .env("CLT_LANG", "pt")
            .args(args)
            .env("CLT_HOME", &home)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&output.stderr));
        (output.status.code(), text)
    };

    // Criar, com as formas curtas e as longas.
    let (code, text) = clt(&[
        "create-agent",
        "-n",
        "Tech Lead",
        "-p",
        "claude",
        "--role",
        "Líder técnico",
        "--prompt",
        "Quebre a feature em tarefas.",
    ]);
    assert_eq!(code, Some(0), "{text}");
    assert!(text.contains("Perfil criado: Tech Lead"), "{text}");
    // O que o comando guardou é o que outra execução lê.
    let (code, text) = clt(&["list-agents"]);
    assert_eq!(code, Some(0), "{text}");
    assert!(
        text.contains("Tech Lead\n  CLI: Anthropic Claude Code"),
        "{text}"
    );
    assert!(text.contains("Role: Líder técnico"), "{text}");

    // Um pedido recusado sai com código 2 e não guarda nada.
    let (code, text) = clt(&[
        "create-agent",
        "--name",
        "Solto",
        "--provider",
        "codex",
        "--args=--dangerously-bypass-approvals-and-sandbox",
    ]);
    assert_eq!(code, Some(2), "{text}");
    assert!(text.contains("--allow-unattended"), "{text}");
    let (code, text) = clt(&["create-agent", "-n", "Outro", "-p", "gpt"]);
    assert_eq!(code, Some(2), "{text}");
    assert!(text.contains("codex, claude, antigravity"), "{text}");
    let (_, text) = clt(&["list-agents"]);
    assert!(!text.contains("Solto") && !text.contains("Outro"), "{text}");

    // Editar só muda o que veio; remover pede --yes.
    let (code, text) = clt(&["edit-agent", "tech lead", "--model", "opus"]);
    assert_eq!(code, Some(0), "{text}");
    assert!(text.contains("Modelo: opus"), "{text}");
    assert!(text.contains("Role: Líder técnico"), "{text}");
    let (code, text) = clt(&["remove-agent", "Tech Lead"]);
    assert_eq!(code, Some(2), "{text}");
    assert!(text.contains("--yes"), "{text}");
    let (code, text) = clt(&["remove-agent", "Tech Lead", "--yes"]);
    assert_eq!(code, Some(0), "{text}");
    let (_, text) = clt(&["list-agents"]);
    assert!(!text.contains("Tech Lead"), "{text}");
}

#[test]
fn refuses_to_start_without_an_interactive_terminal() {
    let output = Command::new(clt_bin())
        .env("CLT_LANG", "pt")
        .env("CLT_HOME", temp_dir("no-tty"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("terminal interativo"), "{stderr}");
    assert!(output.stdout.is_empty(), "nada é escrito na saída padrão");
}

#[test]
fn rejects_an_invalid_working_directory() {
    let output = Command::new(clt_bin())
        .env("CLT_LANG", "pt")
        .args(["--cwd", "/caminho/que/nao/existe"])
        .env("CLT_HOME", temp_dir("bad-cwd"))
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("diretório inválido"), "{stderr}");
}

/// Primeira linha de texto da área de entrada em uma janela de 30 linhas: a
/// linha 29 é o rodapé, a 28 a borda de baixo da caixa, e a caixa tem três
/// linhas de texto (25 a 27).
const INPUT_ROW: u16 = 25;

#[test]
fn prompt_written_in_the_input_area_reaches_the_agent() {
    let host = Host::launch(&[sim_command("composer")], TermSize::new(100, 30));
    host.expect("compositor>");
    host.expect("TERMINAL");
    let row = host.row(INPUT_ROW);
    assert!(row.contains("> Tecle i para escrever um prompt"), "{row:?}");
    // A borda da caixa diz para quem o prompt vai.
    let border = host.row(INPUT_ROW - 1);
    assert!(border.contains("╭ Prompt para > clt ─"), "{border:?}");

    // Navegação → Entrada. O que se digita fica no CLT até o Enter.
    host.leave_terminal_mode();
    host.press(Key::Char('i'));
    host.expect(" ENTRADA ");
    type_text(host.terminal(), "primeira linha");
    host.key(Key::Enter, Mods::ALT);
    type_text(host.terminal(), "segunda linha");
    // A área de entrada cresceu para duas linhas, acima do rodapé.
    host.expect_row(INPUT_ROW, "primeira linha do rascunho", |row| {
        row.contains("> primeira linha")
    });
    host.expect_row(INPUT_ROW + 1, "segunda linha do rascunho", |row| {
        row.contains("  segunda linha")
    });
    assert!(!screen(host.terminal()).contains("ENVIADO"));

    // Enter envia tudo de uma vez: a quebra de linha faz parte do prompt.
    host.press(Key::Enter);
    host.expect("ENVIADO 1 [2 linha(s)]: primeira linha⏎segunda linha");
    host.expect_row(INPUT_ROW, "área de entrada vazia", |row| {
        row.contains("> Digite o prompt")
    });

    // Texto colado no terminal do usuário entra no rascunho, com as quebras.
    host.terminal()
        .send_paste("colado\ncom quebra")
        .expect("colar");
    host.expect_row(INPUT_ROW + 1, "texto colado", |row| {
        row.contains("  com quebra")
    });
    host.press(Key::Enter);
    let text = host.expect("ENVIADO 2 [2 linha(s)]: colado⏎com quebra");
    assert!(!text.contains("ENTER sem texto"), "{text}");

    // ↑ traz o último prompt de volta; Ctrl+C limpa o rascunho.
    host.press(Key::Up);
    host.expect_row(INPUT_ROW + 1, "histórico", |row| {
        row.contains("  com quebra")
    });
    host.key(Key::Char('c'), Mods::CTRL);
    host.expect_row(INPUT_ROW, "rascunho limpo", |row| {
        row.contains("> Digite o prompt")
    });
    assert!(
        host.terminal().is_running(),
        "Ctrl+C não encerra o CLT aqui"
    );

    // Enter com o rascunho vazio não manda nada ao agente.
    host.press(Key::Enter);
    host.press(Key::Esc);
    let text = host.expect("NAVEGAÇÃO");
    assert!(!text.contains("ENTER sem texto"), "{text}");
    assert!(!text.contains("ENVIADO 3"), "{text}");
    host.quit();
}

#[test]
fn focus_moves_with_tab_and_with_the_mouse() {
    let host = Host::launch(&[sim_command("agent")], TermSize::new(100, 30));
    host.expect("sim>");
    host.expect("TERMINAL");

    // Tab: navegação → entrada → terminal. No terminal, Tab é do programa.
    host.leave_terminal_mode();
    host.press(Key::Tab);
    host.expect(" ENTRADA ");
    host.press(Key::Tab);
    host.expect(" TERMINAL ");
    host.press(Key::Tab);
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert!(screen(host.terminal()).contains(" TERMINAL "));

    // Mouse: cada região traz o foco para si.
    host.click(40, INPUT_ROW);
    host.expect(" ENTRADA ");
    host.click(40, 10);
    host.expect(" TERMINAL ");
    host.click(3, 20);
    host.expect(" NAVEGAÇÃO ");

    // Esc volta da entrada para a navegação.
    host.press(Key::Char('i'));
    host.expect(" ENTRADA ");
    host.press(Key::Esc);
    host.expect(" NAVEGAÇÃO ");
    host.quit();
}

#[test]
fn chats_are_created_and_selected_from_the_sidebar() {
    let host = Host::launch_with(
        &[
            "--open".to_string(),
            "codex".to_string(),
            "--exec".to_string(),
            sim_command("size"),
        ],
        // O `codex` falso vem primeiro; o restante do PATH serve ao `sh` que
        // executa o comando de `--exec`.
        &[("PATH", format!("{}:/usr/bin:/bin", fake_agents_path()))],
        TermSize::new(120, 30),
    );
    // Com mais de uma aba, a primeira (o agente) fica selecionada.
    host.expect("✦ agente simulado pronto");
    // Chat 01: ícone do agente antes do nome, "+1" pelo terminal comum. O
    // indicador é o de quem está em execução sem informar estado.
    let chat_one = host.expect_row(3, "linha do chat 01", |row| row.contains("● 01 Novo chat"));
    assert!(chat_one.contains("+1"), "{chat_one:?}");

    type_line(host.terminal(), "ola do um");
    host.expect("resposta: OLA DO UM");

    // Novo chat: `c` abre o formulário e Enter aceita o padrão (nome
    // "Novo chat", no diretório da sessão). Vazio, selecionado, com o
    // painel inicial.
    host.leave_terminal_mode();
    host.press(Key::Char('c'));
    host.expect("Novo chat em");
    host.press(Key::Enter);
    let text = host.expect("█▀▀ █   ▀█▀");
    assert!(!text.contains("OLA DO UM"), "{text}");
    let chat_two = host.row(4);
    assert!(chat_two.contains("○ 02 Novo chat"), "{chat_two:?}");
    assert!(chat_two.starts_with('▌'), "o novo chat fica selecionado");

    // Um agente no chat 02; o ícone aparece na linha dele.
    host.press(Key::Char('n'));
    host.expect("Novo terminal");
    host.press(Key::Enter);
    host.expect("✦ agente simulado pronto");
    host.expect_row(4, "ícone no chat 02", |row| row.contains("● 02 Novo chat"));

    // ↑ volta ao chat 01, com a tela dele preservada.
    host.leave_terminal_mode();
    host.press(Key::Up);
    host.expect("resposta: OLA DO UM");
    assert!(host.row(3).starts_with('▌'));

    // Clique na linha do chat 02.
    host.click(6, 4);
    wait_until("chat 02 na tela", || {
        !screen(host.terminal()).contains("OLA DO UM")
    });
    assert!(host.row(4).starts_with('▌'));
    let text = host.expect("NAVEGAÇÃO");
    assert!(text.contains("● ⌘ Codex"), "{text}");

    host.quit();
}

#[test]
fn hiding_the_sidebar_gives_its_columns_to_the_program() {
    let host = Host::launch(&[sim_command("size")], TermSize::new(100, 30));
    host.expect("SIZE 75x17");
    host.expect("SESSÕES");

    host.leave_terminal_mode();
    host.press(Key::Char('b'));
    let text = host.expect("SIZE 100x17");
    assert!(!text.contains("SESSÕES"), "{text}");
    // Sem a barra lateral, o chat selecionado aparece no cabeçalho.
    assert!(
        host.row(0).contains("chat 01 · Novo chat"),
        "{:?}",
        host.row(0)
    );

    host.press(Key::Char('b'));
    host.expect("SESSÕES");
    wait_until("programa de volta ao tamanho menor", || {
        screen(host.terminal())
            .lines()
            .rfind(|line| line.contains("SIZE "))
            .is_some_and(|line| line.contains("SIZE 75x17"))
    });
    host.quit();
}

#[test]
fn narrow_window_starts_without_the_sidebar() {
    let mut host = Host::launch(&[sim_command("size")], TermSize::new(60, 20));
    let text = host.expect("SIZE 60x9");
    assert!(!text.contains("SESSÕES"), "{text}");

    // Ao alargar a janela a barra lateral aparece e o programa é avisado.
    host.resize(TermSize::new(100, 30));
    host.expect("SESSÕES");
    host.expect("SIZE 75x17");
    host.leave_terminal_mode();
    host.quit();
}

#[test]
fn prompt_enter_is_held_while_the_agent_shows_a_dialog() {
    let host = Host::launch(&[sim_command("composer")], TermSize::new(100, 30));
    host.expect("compositor>");
    host.leave_terminal_mode();
    host.press(Key::Char('i'));
    host.expect(" ENTRADA ");
    // `/dialogo` é um comando do programa, não do CLT: vai com duas barras.
    type_text(host.terminal(), "//dialogo");
    host.press(Key::Enter);
    host.expect("Permitir a ação?");

    // Um prompt enviado com o pedido aberto não o confirma.
    type_text(host.terminal(), "siga em frente");
    host.press(Key::Enter);
    let text = host.expect("Enter não enviado");
    assert!(!text.contains("DIALOGO CONFIRMADO"), "{text}");

    // O usuário vai ao terminal e decide por conta própria.
    host.press(Key::Tab);
    host.expect(" TERMINAL ");
    host.press(Key::Char('n'));
    let text = host.expect("DIALOGO RECUSADO");
    assert!(!text.contains("DIALOGO CONFIRMADO"), "{text}");
    host.leave_terminal_mode();
    host.quit();
}

// -- sessões e chats -----------------------------------------------------------

#[test]
fn chats_keep_their_numbers_and_names_across_restarts() {
    let home = temp_dir("e2e-persist-home");
    let cwd = temp_dir("e2e-persist-cwd");
    let size = TermSize::new(110, 30);
    {
        let host = Host::launch_in(&home, &cwd, &[], &[], size);
        host.expect_row(3, "chat 01", |row| row.starts_with("▌○ 01 Novo chat"));

        host.press(Key::Char('c'));
        host.expect("Novo chat em");
        host.type_text("Pagamentos");
        host.press(Key::Enter);
        host.expect_row(4, "chat 02", |row| row.starts_with("▌○ 02 Pagamentos"));

        // Renomear o chat 01: Ctrl+U apaga o nome atual.
        host.press(Key::Up);
        host.expect_row(3, "chat 01 selecionado", |row| row.starts_with('▌'));
        host.press(Key::Char('r'));
        host.expect("Renomear o chat 01");
        host.key(Key::Char('u'), Mods::CTRL);
        host.type_text("Cadastro");
        host.press(Key::Enter);
        host.expect_row(3, "chat renomeado", |row| row.contains("01 Cadastro"));

        // Remover o chat 02: só com a resposta explícita.
        host.press(Key::Down);
        host.expect_row(4, "chat 02 selecionado", |row| row.starts_with('▌'));
        host.press(Key::Char('d'));
        host.expect("Remover o chat 02 · Pagamentos?");
        host.press(Key::Enter);
        wait_until("janela desfeita", || {
            !screen(host.terminal()).contains("Remover o chat 02")
        });
        assert!(host.row(4).contains("02 Pagamentos"), "Enter não confirma");
        host.press(Key::Char('d'));
        host.expect("Remover o chat 02 · Pagamentos?");
        host.confirm();
        host.expect_row(4, "chat 02 removido", |row| !row.contains("02"));

        // O número do chat removido não volta.
        host.press(Key::Char('c'));
        host.expect("Novo chat em");
        host.press(Key::Enter);
        host.expect_row(4, "chat 03", |row| row.starts_with("▌○ 03 Novo chat"));
        host.quit_idle();
    }
    assert!(
        home.join("clt.db").is_file(),
        "o banco fica na pasta de dados"
    );

    // Reinício: mesma pasta de dados, mesmo diretório.
    let host = Host::launch_in(&home, &cwd, &[], &[], size);
    host.expect_row(3, "chat 01 restaurado", |row| row.contains("○ 01 Cadastro"));
    // Volta selecionado o chat usado por último.
    host.expect_row(4, "chat 03 restaurado", |row| {
        row.starts_with("▌○ 03 Novo chat")
    });
    assert!(!screen(host.terminal()).contains("Pagamentos"));
    host.press(Key::Char('c'));
    host.expect("Novo chat em");
    host.press(Key::Enter);
    host.expect_row(5, "chat 04", |row| row.starts_with("▌○ 04 Novo chat"));
    host.quit_idle();
}

#[test]
fn worktree_chat_runs_in_its_own_folder_and_survives_its_removal() {
    let home = temp_dir("e2e-wt-home");
    let repo = git_repo("e2e-wt-repo");
    // Um shell previsível para a aba do chat.
    let env = [("SHELL", "/bin/sh".to_string())];
    let host = Host::launch_in(&home, &repo, &[], &env, TermSize::new(120, 30));

    host.press(Key::Char('c'));
    let text = host.expect("Onde trabalhar");
    assert!(
        text.contains("(•) Diretório da sessão · branch main"),
        "{text}"
    );
    host.type_text("Login");
    for _ in 0..4 {
        host.press(Key::Down);
    }
    host.expect("(•) Criar um worktree isolado");
    host.type_text("feature/login");
    host.expect("branch nova, criada a partir de main");
    host.press(Key::Enter);
    host.expect_row(4, "chat do worktree", |row| row.starts_with("▌○ 02 Login"));
    host.expect("worktree   Branch: feature/login");
    let project = repo.file_name().unwrap().to_string_lossy().into_owned();
    let worktree = home
        .join("worktrees")
        .join(format!("{project}-1"))
        .join("feature-login");
    assert!(worktree.join("LEIAME.md").is_file());

    // Um shell aberto no chat começa no worktree, não no projeto.
    host.press(Key::Char('n'));
    host.expect("Novo terminal");
    host.press(Key::Char('4'));
    host.expect("TERMINAL");
    type_line(host.terminal(), "touch marca.txt; echo pronto-$((40+2))");
    host.expect("pronto-42");
    assert!(worktree.join("marca.txt").is_file());
    assert!(!repo.join("marca.txt").exists());
    assert_eq!(git(&repo, &["branch", "--show-current"]), "main");

    // Remover o chat encerra o shell, mas não toca no worktree nem na branch.
    host.leave_terminal_mode();
    host.press(Key::Char('d'));
    let text = host.expect("Ficam como estão: o worktree em");
    assert!(
        text.contains("1 processo em execução será encerrado."),
        "{text}"
    );
    host.confirm();
    host.expect_row(4, "chat 02 removido", |row| !row.contains("02"));
    assert!(worktree.join("marca.txt").is_file());
    assert!(git(&repo, &["branch", "--list"]).contains("feature/login"));
    assert!(git(&repo, &["worktree", "list"]).contains("feature-login"));
    host.quit_idle();
}

/// Instala um hook `post-checkout` no repositório de teste.
fn install_hook(repo: &Path, script: &str) {
    use std::os::unix::fs::PermissionsExt;
    let hook = repo.join(".git/hooks/post-checkout");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(&hook, format!("#!/bin/sh\n{script}\n")).unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn a_git_operation_that_never_ends_is_interrupted_with_esc() {
    let home = temp_dir("e2e-hang-home");
    let repo = git_repo("e2e-hang-repo");
    // O hook não termina: sem a interrupção, a interface ficaria presa. Ele
    // avisa que começou: é o que garante que a branch já foi trocada quando
    // a interrupção chega (com a máquina carregada, o Git podia ser
    // interrompido antes da troca, e a branch esperada adiante não existia).
    let started = home.join("hook-started");
    install_hook(&repo, &format!(": > '{}'; sleep 30", started.display()));
    let host = Host::launch_in(&home, &repo, &[], &[], TermSize::new(120, 30));

    host.press(Key::Char('c'));
    host.expect("Onde trabalhar");
    host.type_text("Lento");
    for _ in 0..3 {
        host.press(Key::Down);
    }
    host.expect("(•) Criar uma nova branch");
    host.type_text("feature/lenta");
    host.press(Key::Enter);
    host.expect("criando a branch…");
    let text = host.expect("Esc Interromper");
    assert!(text.contains("o Git está trabalhando"), "{text}");
    wait_until("o hook começar", || started.exists());

    // Nada passa por baixo do formulário: nem texto, nem confirmar de novo.
    host.press(Key::Char('q'));
    host.press(Key::Enter);
    // O primeiro pedido (Ctrl+C vale como Esc) só explica o risco; o Git
    // continua. O segundo interrompe.
    host.key(Key::Char('c'), Mods::CTRL);
    host.expect("Esc de novo interrompe");
    host.press(Key::Esc);
    let text = host.expect("operação interrompida");
    assert!(text.contains("`git worktree list`"), "{text}");
    assert!(
        text.contains("Novo chat em"),
        "o formulário continua aberto"
    );
    // O hook roda depois da troca: a branch ficou criada, sem o chat. É o
    // "pela metade" do aviso, e a barra de contexto mostra o estado real.
    host.expect("Branch: feature/lenta");
    assert_eq!(git(&repo, &["branch", "--show-current"]), "feature/lenta");

    // A interface voltou a responder e nenhum chat foi criado.
    host.press(Key::Esc);
    host.expect_row(3, "só o primeiro chat", |row| {
        row.starts_with("▌○ 01 Novo chat")
    });
    assert!(!host.row(4).contains("Lento"));
    host.quit_idle();
}

#[test]
fn what_a_git_hook_writes_on_the_terminal_does_not_stay_on_screen() {
    let home = temp_dir("e2e-hook-home");
    let repo = git_repo("e2e-hook-repo");
    // O hook escreve direto no terminal, por cima do cabeçalho — um trecho
    // que a interface não teria motivo para redesenhar.
    install_hook(&repo, "printf '\\033[1;1HRABISCO-DO-HOOK' > /dev/tty");
    let host = Host::launch_in(&home, &repo, &[], &[], TermSize::new(120, 30));
    let header = host.row(0);

    host.press(Key::Char('c'));
    host.expect("Onde trabalhar");
    host.type_text("Hook");
    for _ in 0..3 {
        host.press(Key::Down);
    }
    host.type_text("feature/hook");
    host.press(Key::Enter);
    host.expect_row(4, "chat criado", |row| row.starts_with("▌○ 02 Hook"));
    let text = host.expect("Branch: feature/hook");
    assert!(!text.contains("RABISCO"), "{text}");
    assert_eq!(host.row(0).split('│').next(), header.split('│').next());
    host.quit_idle();
}

#[test]
fn a_second_session_is_created_and_removed_from_the_interface() {
    let other = std::fs::canonicalize(temp_dir("e2e-outra")).unwrap();
    let host = Host::launch_with(&[], &[], TermSize::new(120, 30));
    host.expect_row(3, "chat 01", |row| row.starts_with("▌○ 01 Novo chat"));

    // O formulário começa pelo nome; Enter leva ao diretório, que falta.
    host.press(Key::Char('S'));
    host.expect("Diretório do projeto");
    host.type_text("Loja");
    host.press(Key::Enter);
    host.expect("> Loja");
    host.type_text(&other.display().to_string());
    host.press(Key::Enter);
    host.expect_row(5, "sessão nova selecionada", |row| {
        row.starts_with("▌ LOJA")
    });
    let text = host.expect("novo chat nesta sessão");
    assert!(text.contains("Chats      nenhum"), "{text}");

    // Enter em uma sessão sem chats oferece criar o primeiro.
    host.press(Key::Enter);
    host.expect("Novo chat em Loja");
    host.press(Key::Enter);
    host.expect_row(6, "chat da sessão nova", |row| {
        row.starts_with("▌○ 02 Novo chat")
    });

    host.press(Key::Up);
    host.expect_row(5, "sessão selecionada", |row| row.starts_with("▌ LOJA"));
    host.press(Key::Char('d'));
    host.expect("Remover a sessão \"Loja\" e o chat dela?");
    host.confirm();
    host.expect_row(5, "sessão removida", |row| !row.contains("LOJA"));
    assert!(!screen(host.terminal()).contains("02 Novo chat"));
    assert!(other.is_dir(), "o diretório do projeto não é tocado");
    host.quit_idle();
}

#[test]
fn a_session_created_without_a_directory_stays_where_clt_was_opened() {
    let home = temp_dir("e2e-semdir-home");
    let cwd = std::fs::canonicalize(temp_dir("e2e-semdir-cwd")).unwrap();
    let folder = cwd.file_name().unwrap().to_string_lossy().into_owned();
    let size = TermSize::new(120, 30);
    {
        let host = Host::launch_in(&home, &cwd, &[], &[], size);
        host.expect_row(3, "chat 01", |row| row.starts_with("▌○ 01 Novo chat"));

        // O comando traz o nome; o diretório, em branco, mostra o que vale.
        host.press(Key::Char('/'));
        host.expect(" COMANDOS ");
        host.type_text("create-session Scalare");
        host.press(Key::Enter);
        let text = host.expect("em branco: ");
        assert!(text.contains("> Scalare"), "{text}");
        let default = text
            .lines()
            .find(|line| line.contains("em branco: "))
            .unwrap();
        assert!(default.contains(&format!("/{folder} ")), "{default}");

        // Enter: a sessão nova fica nesse diretório, ao lado da que já
        // existia para ele.
        host.press(Key::Enter);
        host.expect_row(5, "sessão nova selecionada", |row| {
            row.starts_with("▌ SCALARE")
        });
        let text = host.expect("novo chat nesta sessão");
        assert!(text.contains("Chats      nenhum"), "{text}");
        assert!(
            host.row(2).contains(&folder[..8].to_uppercase()),
            "{:?}",
            host.row(2)
        );

        host.press(Key::Enter);
        host.expect("Novo chat em Scalare");
        host.type_text("Relatório");
        host.press(Key::Enter);
        host.expect_row(6, "chat da sessão nova", |row| {
            row.starts_with("▌○ 02 Relatório")
        });
        host.quit_idle();
    }
    {
        // Abrir de novo no mesmo diretório: nenhuma sessão é criada, e a
        // seleção volta para a sessão usada por último.
        let host = Host::launch_in(&home, &cwd, &[], &[], size);
        host.expect_row(6, "chat 02 selecionado", |row| {
            row.starts_with("▌○ 02 Relatório")
        });
        assert!(host.row(5).contains("SCALARE"), "{:?}", host.row(5));
        assert!(host.row(3).contains("01 Novo chat"), "{:?}", host.row(3));
        // (Uma sessão criada na partida viria com o seu primeiro chat.)
        assert!(!screen(host.terminal()).contains("03 Novo chat"));
        host.quit_idle();
    }
}

// -- perfis de agentes --------------------------------------------------------

/// `PATH` do `clt` em teste: só os utilitários do sistema. Nenhum teste
/// daqui executa um agente de verdade — o teste abaixo confere que este
/// caminho não alcança nenhum.
const PLAIN_PATH: &str = "/usr/bin:/bin";

#[test]
fn the_test_path_reaches_no_real_agent_cli() {
    for dir in PLAIN_PATH.split(':') {
        for name in ["codex", "claude", "agy"] {
            let file = Path::new(dir).join(name);
            assert!(
                !file.exists(),
                "{} existe: os testes de ponta a ponta poderiam executar um agente real",
                file.display()
            );
        }
    }
}

#[test]
fn a_profile_created_in_the_interface_opens_its_cli_and_survives_a_restart() {
    let fake = FakeCli::new("codex");
    let home = temp_dir("e2e-profile-home");
    let cwd = temp_dir("e2e-profile-cwd");
    // Larga o bastante para a barra de contexto mostrar todos os campos.
    let size = TermSize::new(200, 34);
    let env = [("PATH", PLAIN_PATH.to_string())];
    {
        let host = Host::launch_in(&home, &cwd, &[], &env, size);
        host.press(Key::Char('n'));
        let text = host.expect("Novo terminal");
        assert!(text.contains("a novo perfil"), "{text}");
        host.press(Key::Char('a'));
        host.expect("Novo perfil de agente");

        // Nome → (Provedor) → Interface → Modelo → (Esforço) → Role →
        // Instruções. O perfil novo nasce no chat; este é do terminal.
        host.type_text("Codex Backend");
        host.press(Key::Tab);
        host.press(Key::Tab);
        host.press(Key::Right);
        host.expect("‹ terminal do CLI ›");
        host.press(Key::Tab);
        host.type_text("modelo-x");
        host.press(Key::Tab);
        host.press(Key::Tab);
        host.type_text("Arquiteto");
        host.press(Key::Tab);
        host.type_text("Escreva testes.");
        host.key(Key::Enter, Mods::ALT);
        host.type_text("Seja breve.");
        // Sandbox: uma vez → é "read-only".
        host.press(Key::Tab);
        host.press(Key::Right);
        let text = host.expect("‹ read-only ›");
        assert!(text.contains("Seja breve."), "{text}");
        // (Aprovação) → (Argumentos) → (Ambiente) → Executável.
        for _ in 0..4 {
            host.press(Key::Tab);
        }
        host.type_text(&fake.path());
        host.press(Key::Enter);

        // Salvo: o seletor volta com o perfil escolhido e o que ele pede.
        let text = host.expect("OpenAI Codex CLI · Arquiteto · modelo-x · read-only");
        assert!(text.contains("⌘ Codex Backend"), "{text}");
        host.press(Key::Enter);
        host.expect("✦ agente simulado pronto");
        let text = host.expect("Processo: em execução");
        assert!(text.contains("● ⌘ Codex Backend"), "aba do agente: {text}");
        assert!(
            text.contains("Modelo: modelo-x (perfil)   Esforço: N/D   Contexto: N/D   Tokens: N/D"),
            "{text}"
        );
        assert!(text.contains("Role: Arquiteto"), "{text}");
        assert_eq!(
            fake.args(0),
            [
                "--model",
                "modelo-x",
                "--sandbox",
                "read-only",
                "--config",
                "developer_instructions=\"Papel: Arquiteto\\n\\nEscreva testes.\\nSeja breve.\"",
                // O que o CLT acrescenta para acompanhar o consumo.
                "--config",
                CODEX_TITLE,
            ]
        );

        // O prompt escrito no CLT chega ao agente aberto pelo perfil.
        type_line(host.terminal(), "oi");
        host.expect("resposta: OI");
        host.leave_terminal_mode();
        host.quit();
    }

    // Reinício: o perfil continua lá e abre pelo nome na linha de comando.
    // A aba da execução anterior volta guardada — sem processo —, e a
    // pedida agora é a que fica à vista.
    let args = ["--open".to_string(), "codex backend".to_string()];
    let host = Host::launch_in(&home, &cwd, &args, &env, size);
    host.expect("✦ agente simulado pronto");
    let text = host.expect("● ⌘ Codex Backend 2");
    assert!(text.contains("Modelo: modelo-x (perfil)"), "{text}");
    assert!(text.contains("⌘ Codex Backend  "), "a aba guardada: {text}");
    assert_eq!(fake.args(1), fake.args(0));
    assert_eq!(fake.launches(), 2, "a aba guardada não iniciou processo");
    host.leave_terminal_mode();
    host.press(Key::Char('n'));
    host.expect("OpenAI Codex CLI · Arquiteto · modelo-x · read-only");
    host.press(Key::Esc);

    // A aba guardada diz o que ficou da execução anterior e o que Enter
    // faz; Enter retoma a conversa no lugar, com o que o perfil pede.
    host.press(Key::Left);
    let text = host.expect("conversa guardada — o processo não está em execução");
    assert!(
        text.contains("Perfil     Codex Backend · OpenAI Codex CLI"),
        "{text}"
    );
    assert!(text.contains("Modelo     modelo-x (perfil)"), "{text}");
    assert!(text.contains("Tokens     N/D"), "{text}");
    assert!(text.contains("Conversa   N/D"), "{text}");
    assert!(
        text.contains("O CLI não informou qual era a conversa desta aba: Enter pede a"),
        "{text}"
    );
    assert!(
        text.contains("sessão mais recente do Codex neste diretório."),
        "{text}"
    );
    assert!(
        text.contains("Enter  retomar a conversa nesta aba"),
        "{text}"
    );
    assert_eq!(fake.launches(), 2);
    host.press(Key::Enter);
    host.expect("Codex Backend: o CLI não informou a conversa desta aba — pedida a sessão mais");
    host.expect(" TERMINAL ");
    assert_eq!(
        fake.args(2),
        [
            "resume",
            "--last",
            "--model",
            "modelo-x",
            "--sandbox",
            "read-only",
            "--config",
            "developer_instructions=\"Papel: Arquiteto\\n\\nEscreva testes.\\nSeja breve.\"",
            "--config",
            CODEX_TITLE,
        ]
    );
    host.leave_terminal_mode();
    host.quit();
}

#[test]
fn a_profile_that_reduces_confirmations_is_only_saved_with_an_explicit_yes() {
    let fake = FakeCli::new("claude");
    let env = [("PATH", PLAIN_PATH.to_string())];
    let host = Host::launch_with(&[], &env, TermSize::new(160, 34));
    host.press(Key::Char('n'));
    host.expect("Novo terminal");
    host.press(Key::Char('a'));
    host.expect("Novo perfil de agente");
    host.type_text("Claude Solto");
    // Provedor: → leva do Codex ao Claude Code.
    host.press(Key::Tab);
    host.press(Key::Right);
    host.expect("‹ Anthropic Claude Code ›");
    // Interface: o perfil é do terminal do CLI.
    host.press(Key::Tab);
    host.press(Key::Right);
    host.expect("‹ terminal do CLI ›");
    // Modelo, Esforço, Papel, Instruções e então o Modo: ← vai ao último
    // valor, o que desliga as verificações.
    for _ in 0..5 {
        host.press(Key::Tab);
    }
    host.press(Key::Left);
    let text = host.expect("‹ bypassPermissions ›");
    assert!(
        text.contains("reduz confirmações: --permission-mode bypassPermissions"),
        "{text}"
    );
    // Argumentos, Ambiente, Executável.
    for _ in 0..3 {
        host.press(Key::Tab);
    }
    host.type_text(&fake.path());
    host.press(Key::Enter);

    // O CLT não aceita isso sozinho: pergunta, e Enter não é "sim".
    let text = host.expect("Salvar perfil");
    assert!(
        text.contains("· --permission-mode bypassPermissions"),
        "{text}"
    );
    host.press(Key::Enter);
    let text = host.expect("Novo perfil de agente");
    assert!(
        text.contains("bypassPermissions"),
        "o formulário volta como estava: {text}"
    );
    host.press(Key::Enter);
    host.expect("Salvar perfil");
    host.confirm();

    let text = host.expect("confirmações reduzidas");
    assert!(text.contains("Claude Solto"), "{text}");
    host.press(Key::Enter);
    host.expect("✦ agente simulado pronto");
    let text = host.expect("Confirmações: reduzidas");
    assert!(text.contains("● ✳ Claude Solto"), "{text}");
    // Além do que o perfil pede, o identificador de sessão escolhido pelo
    // CLT, para saber qual transcrito é o desta aba.
    let mut args = fake.args(0);
    let session = take_session_id(&mut args);
    assert_eq!(session.len(), 36, "{session}");
    assert_eq!(args, ["--permission-mode=bypassPermissions"]);

    host.leave_terminal_mode();
    host.quit();
}

#[test]
fn a_shell_opens_with_one_key_next_to_the_agents() {
    let env = [
        ("PATH", fake_agents_path()),
        ("SHELL", "/bin/sh".to_string()),
    ];
    let host = Host::launch_with(&[], &env, TermSize::new(120, 30));
    host.expect("nenhum terminal aberto");
    host.press(Key::Char('/'));
    host.expect(" COMANDOS ");
    host.type_text("create-terminal");
    host.press(Key::Enter);
    let text = host.expect("TERMINAL");
    assert!(text.contains("● > sh"), "{text}");
    // O shell é um terminal de verdade.
    type_line(host.terminal(), "echo clt-$((40 + 2))");
    host.expect("clt-42");

    // Um agente entra ao lado, no mesmo chat.
    host.leave_terminal_mode();
    host.press(Key::Char('n'));
    host.expect("Novo terminal");
    host.press(Key::Char('1'));
    host.expect("✦ agente simulado pronto");
    let text = host.expect("⌘ Codex");
    assert!(text.contains("> sh"), "{text}");

    host.leave_terminal_mode();
    host.press(Key::Char('q'));
    host.expect("2 processos");
    host.confirm();
    assert!(host.terminal().wait_exit(TIMEOUT).is_some());
}

#[test]
fn opening_an_unknown_profile_from_the_command_line_is_reported() {
    let args = ["--open".to_string(), "Inexistente".to_string()];
    let env = [("PATH", PLAIN_PATH.to_string())];
    let host = Host::launch_with(&args, &env, TermSize::new(120, 30));
    // O motivo aparece na interface ao abrir…
    let text = host.expect("nenhum perfil chamado \"Inexistente\"");
    assert!(text.contains("nenhum terminal aberto"), "{text}");
    assert!(text.contains("NAVEGAÇÃO"), "{text}");
    host.quit_idle();
    // …e de novo na saída de erro, ao terminar.
    let text = host.expect("clt: nenhum perfil chamado \"Inexistente\"");
    assert!(text.contains("Codex, Claude, Antigravity"), "{text}");
}

#[test]
fn the_command_library_opens_with_a_slash_and_runs_commands() {
    let host = Host::launch(&[sim_command("composer")], TermSize::new(100, 30));
    host.expect("compositor>");

    // No modo Terminal a barra é do programa: nada de biblioteca.
    type_text(host.terminal(), "/do programa");
    host.press(Key::Enter);
    let text = host.expect("ENVIADO 1 [1 linha(s)]: /do programa");
    assert!(!text.contains("COMANDOS"), "{text}");

    // Na navegação, `/` abre a biblioteca, com todos os comandos à vista.
    host.leave_terminal_mode();
    host.press(Key::Char('/'));
    let text = host.expect(" COMANDOS ");
    for shown in [
        "╭ Comandos ",
        "/help [comando]",
        "/create-session [nome]",
        "Cria uma sessão para um projeto",
        "↓ +25",
        "Lista os comandos ou detalha um.",
    ] {
        assert!(text.contains(shown), "faltou {shown:?}: {text}");
    }

    // Digitar filtra; Tab completa; o pé explica o argumento da vez.
    host.type_text("create-c");
    host.expect("Cria um chat na sessão selecionada.");
    host.press(Key::Tab);
    host.expect("nome: nome do chat; sem ele, abre o formulário.");
    host.type_text("Pelo comando");
    host.press(Key::Enter);
    host.expect("chat 02 · Pelo comando criado");
    let row = host.expect_row(4, "linha do chat 02", |row| row.contains("02 Pelo comando"));
    assert!(
        row.starts_with('▌'),
        "o chat novo fica selecionado: {row:?}"
    );

    // Um apelido faz o mesmo que o comando convencional.
    host.press(Key::Char('/'));
    host.expect(" COMANDOS ");
    host.type_text("create-chat Reunião de equipe");
    host.press(Key::Enter);
    host.expect_row(5, "linha do chat 03", |row| {
        row.contains("03 Reunião de equipe")
    });

    // O que é destrutivo continua pedindo confirmação.
    host.press(Key::Char('/'));
    host.expect(" COMANDOS ");
    host.type_text("remove-chat 2");
    host.press(Key::Enter);
    let text = host.expect("Remover o chat 02 · Pelo comando?");
    assert!(text.contains(" CONFIRMAR "), "{text}");
    host.confirm();
    host.expect("chat 02 · Pelo comando removido");

    // Um comando recusado deixa a biblioteca aberta, com o motivo.
    host.press(Key::Char('/'));
    host.expect(" COMANDOS ");
    host.type_text("memory cite 1");
    host.press(Key::Enter);
    host.expect("não há resultados: faça uma busca com /memory search <termos>");
    // Esc fecha a biblioteca sem executar nada.
    host.press(Key::Esc);
    wait_until("biblioteca fechada", || {
        !screen(host.terminal()).contains("╭ Comandos ")
    });

    // A ajuda lista a biblioteca em uma janela que rola.
    host.press(Key::Char('/'));
    host.expect(" COMANDOS ");
    host.type_text("help");
    host.press(Key::Enter);
    let text = host.expect(" CONSULTA ");
    assert!(text.contains("/remove-session [sessão]"), "{text}");
    assert!(text.contains("↓ +"), "{text}");
    host.press(Key::End);
    host.expect("//texto envia /texto ao agente");
    host.press(Key::Esc);

    // Sair por comando, com um processo em execução no chat 01: confirmação.
    host.press(Key::Char('/'));
    host.expect(" COMANDOS ");
    host.type_text("quit");
    host.press(Key::Enter);
    host.expect("Sair do CLT");
    host.confirm();
    let info = host
        .terminal()
        .wait_exit(TIMEOUT)
        .expect("o clt deveria sair");
    assert!(info.success(), "{info:?}");
}

#[test]
fn slash_commands_work_from_the_prompt_and_double_slash_reaches_the_agent() {
    let host = Host::launch(&[sim_command("composer")], TermSize::new(100, 30));
    host.expect("compositor>");
    host.leave_terminal_mode();
    host.press(Key::Char('i'));
    host.expect(" ENTRADA ");

    // A barra no início do prompt abre a biblioteca; a segunda barra devolve
    // o texto ao prompt, e o agente o recebe com uma barra só.
    host.type_text("/");
    host.expect(" COMANDOS ");
    host.type_text("/status");
    host.expect_row(INPUT_ROW, "texto de volta ao prompt", |row| {
        row.contains("> //status")
    });
    let text = host.expect(" ENTRADA ");
    assert!(!text.contains("╭ Comandos "), "{text}");
    host.press(Key::Enter);
    host.expect("ENVIADO 1 [1 linha(s)]: /status");

    // Um comando do CLT escrito no prompt é executado, e não enviado.
    host.type_text("/list-agents");
    host.press(Key::Enter);
    let text = host.expect("Agentes abertos");
    assert!(
        text.contains("Nenhum. /add-agent abre um no chat selecionado."),
        "{text}"
    );
    assert!(
        text.contains("indisponível: `codex` não encontrado no PATH"),
        "{text}"
    );
    host.press(Key::Esc);
    let text = host.expect(" ENTRADA ");
    assert!(!text.contains("ENVIADO 2"), "{text}");

    // ↑ recupera o comando, como qualquer prompt do histórico.
    host.press(Key::Up);
    host.expect_row(INPUT_ROW, "comando no histórico", |row| {
        row.contains("> /list-agents")
    });
    host.key(Key::Char('c'), Mods::CTRL);

    // Um caminho no início do prompt não é comando: vai para o agente.
    host.type_text("/etc/hosts está certo?");
    host.press(Key::Enter);
    host.expect("ENVIADO 2 [1 linha(s)]: /etc/hosts está certo?");
    host.press(Key::Esc);
    host.expect("NAVEGAÇÃO");
    host.quit();
}

#[test]
fn a_chat_is_named_by_its_first_tab_and_renamed_by_command() {
    let home = temp_dir("e2e-nome-home");
    let cwd = temp_dir("e2e-nome-cwd");
    let size = TermSize::new(120, 30);
    let env = [("PATH", fake_agents_path())];
    let command = |host: &Host, line: &str| {
        host.press(Key::Char('/'));
        host.expect(" COMANDOS ");
        host.type_text(line);
        host.press(Key::Enter);
    };
    {
        let host = Host::launch_in(&home, &cwd, &[], &env, size);
        host.expect_row(3, "chat 01", |row| row.starts_with("▌○ 01 Novo chat"));

        // O agente (simulado) dá um título ao terminal, com o indicador
        // animado na frente: o chat passa a se chamar como ele.
        command(&host, "add-agent co");
        host.expect("✦ agente simulado pronto");
        host.type_text("/title ⠋ Corrigir o login");
        host.press(Key::Enter);
        host.expect_row(3, "chat com o nome da aba", |row| {
            row.contains("01 Corrigir o login")
        });
        host.type_text("/title ⠙ Revisar o PR");
        host.press(Key::Enter);
        host.expect_row(3, "o nome acompanha o título", |row| {
            row.contains("01 Revisar o PR")
        });

        // Renomear fixa o nome: o título seguinte não o troca.
        host.leave_terminal_mode();
        command(&host, "rename-chat Login");
        host.expect("chat 01 renomeado: Login");
        host.expect_row(3, "chat renomeado", |row| row.contains("01 Login"));
        host.press(Key::Enter);
        host.expect(" TERMINAL ");
        host.type_text("/title Outro assunto");
        host.press(Key::Enter);
        // A resposta seguinte do agente aparece depois de o título novo ter
        // chegado ao CLT: o nome ficou.
        host.type_text("eco");
        host.press(Key::Enter);
        host.expect("resposta: ECO");
        assert!(host.row(3).contains("01 Login"), "{}", host.row(3));

        // Um segundo chat, sem nome, para conferir depois do reinício.
        host.leave_terminal_mode();
        command(&host, "create-chat");
        host.expect("Novo chat em");
        host.expect("em branco: o nome que a primeira aba der");
        host.press(Key::Enter);
        host.expect_row(4, "chat 02", |row| row.starts_with("▌○ 02 Novo chat"));
        command(&host, "add-agent co");
        host.expect("✦ agente simulado pronto");
        host.type_text("/title Segundo assunto");
        host.press(Key::Enter);
        host.expect_row(4, "chat 02 com o nome da aba", |row| {
            row.contains("02 Segundo assunto")
        });

        host.leave_terminal_mode();
        host.press(Key::Char('q'));
        host.expect("Sair do CLT");
        host.confirm();
        assert!(host.terminal().wait_exit(TIMEOUT).is_some());
    }

    // Reinício: os dois nomes foram gravados.
    let host = Host::launch_in(&home, &cwd, &[], &env, size);
    // Cada chat volta com a aba do agente guardada (sem processo): o
    // indicador é o de quem está encerrado, e o nome é o que foi gravado.
    host.expect_row(3, "chat 01 restaurado", |row| row.contains("■ 01 Login"));
    host.expect_row(4, "chat 02 restaurado", |row| {
        row.contains("■ 02 Segundo assunto")
    });
    assert!(
        screen(host.terminal()).contains("conversa guardada — o processo não está em execução"),
        "{}",
        screen(host.terminal())
    );
    host.quit_idle();
}

#[test]
fn an_agent_is_hired_fired_and_resumed_by_command() {
    let host = Host::launch_with(&[], &[("PATH", fake_agents_path())], TermSize::new(120, 30));
    host.expect("nenhum terminal aberto");

    // /add-agent, com o nome do perfil completado pela lista.
    host.press(Key::Char('/'));
    host.expect(" COMANDOS ");
    host.type_text("add-agent co");
    host.expect("OpenAI Codex CLI");
    host.press(Key::Enter);
    host.expect("✦ agente simulado pronto");
    let text = host.expect("TERMINAL");
    assert!(text.contains("● ⌘ Codex"), "{text}");

    // /stop-agent encerra o processo, com confirmação, e deixa a aba.
    host.leave_terminal_mode();
    host.press(Key::Char('/'));
    host.expect(" COMANDOS ");
    host.type_text("stop-agent");
    host.press(Key::Enter);
    let text = host.expect("Encerrar agente");
    assert!(
        text.contains("O processo de Codex será encerrado."),
        "{text}"
    );
    assert!(text.contains("A aba fica aberta"), "{text}");
    host.confirm();
    let text = host.expect("Codex: encerrado a pedido");
    assert!(text.contains("⌘ Codex"), "a aba continua: {text}");
    assert!(
        text.contains("✦ agente simulado pronto"),
        "a tela continua: {text}"
    );

    // /resume-agent retoma a conversa na própria aba: o processo volta, e
    // nenhuma aba nova aparece. O CLI falso não informa o identificador da
    // conversa, e o aviso diz o que foi pedido no lugar.
    host.press(Key::Char('/'));
    host.expect(" COMANDOS ");
    host.type_text("resume-agent");
    host.press(Key::Enter);
    let text = host.expect(
        "Codex: o CLI não informou a conversa desta aba — pedida a sessão mais recente do Codex",
    );
    assert!(!text.contains("⌘ Codex 2"), "retomada no lugar: {text}");
    host.expect("Processo: em execução");

    host.leave_terminal_mode();
    host.press(Key::Char('q'));
    host.expect("Sair do CLT");
    host.confirm();
    assert!(host.terminal().wait_exit(TIMEOUT).is_some());
}

#[test]
fn a_flood_of_title_changes_does_not_freeze_the_interface() {
    // Achado da revisão da Fase 5, reproduzido com o binário antes da
    // correção: um título de dezenas de KiB e, depois, uma rajada sem fim de
    // trocas de título (empilhar e desempilhar) deixavam o CLT sem teclado,
    // sem desenho e sem atender a sinais enquanto a rajada durasse — cada
    // troca custava à interface um exame do título inteiro, para dar nome
    // ao chat.
    let script = "big=$(head -c 40000 /dev/zero | tr '\\0' a); \
                  printf '\\033]0;%s\\007' \"$big\"; echo RAJADA; \
                  yes \"$(printf '\\033[22t\\033[23t')\" | tr -d '\\n'";
    let host = Host::launch(&[script.to_string()], TermSize::new(100, 30));
    host.expect("RAJADA");
    let inner = host.inner_pid();

    // O teclado continua sendo atendido, e a tela, desenhada.
    host.leave_terminal_mode();
    host.press(Key::Char('?'));
    host.expect(" AJUDA ");
    host.press(Key::Esc);
    host.expect(" NAVEGAÇÃO ");
    // O nome do chat veio do título, com o tamanho de um nome.
    let row = host.expect_row(3, "chat com nome limitado", |row| row.contains("01 aaaa"));
    assert!(row.chars().count() <= 100, "{row}");

    // Os sinais também: o CLT sai, e leva a rajada junto.
    let clt_pid = host.terminal().pid().expect("pid do clt");
    let pid = rustix::process::Pid::from_raw(clt_pid as i32).unwrap();
    rustix::process::kill_process(pid, rustix::process::Signal::TERM).unwrap();
    let info = host
        .terminal()
        .wait_exit(TIMEOUT)
        .expect("o clt deveria sair");
    assert!(info.success(), "encerramento limpo: {info:?}");
    wait_until("rajada encerrada", || !group_alive(inner));
}

// -- estados e notificações ------------------------------------------------------

/// Diretório com um `codex` falso que informa o próprio estado ao terminal,
/// como os agentes que seguem o protocolo de estado.
fn reporting_agents_path() -> String {
    use std::os::unix::fs::PermissionsExt;
    let bin = temp_dir("reporting-agents");
    let codex = bin.join("codex");
    let script = format!("#!/bin/sh\nexec '{}' sim agent --status\n", clt_bin());
    std::fs::write(&codex, script).unwrap();
    std::fs::set_permissions(&codex, std::fs::Permissions::from_mode(0o755)).unwrap();
    bin.display().to_string()
}

#[test]
fn the_state_an_agent_reports_reaches_the_screen_and_approval_stays_with_the_user() {
    let host = Host::launch_with(
        &["--open".to_string(), "codex".to_string()],
        &[("PATH", reporting_agents_path())],
        TermSize::new(160, 30),
    );
    host.expect("✦ agente simulado pronto");
    // O estado é o que o agente informa: nada de "Processo: em execução".
    let text = host.expect("Estado: ocioso");
    assert!(!text.contains("Processo:"), "{text}");
    assert!(!text.contains("aguardando ·"), "{text}");

    // Trabalhando: o indicador do chat pisca de verdade — cheio e vazado.
    type_line(host.terminal(), "/work");
    host.expect("Estado: trabalhando");
    host.expect_row(3, "indicador apagado", |row| row.contains("○ 01 "));
    host.expect_row(3, "indicador aceso", |row| row.contains("● 01 "));
    host.expect_row(3, "indicador apagado de novo", |row| row.contains("○ 01 "));
    host.press(Key::Enter);
    host.expect("Estado: concluído");
    // Concluído é fixo.
    host.expect_row(3, "indicador fixo", |row| row.contains("● 01 "));

    // O agente pede uma aprovação: a marca do chat muda, o cabeçalho avisa.
    type_line(host.terminal(), "/approve");
    host.expect("Estado: aguardando aprovação");
    host.expect("▲ 1 aguardando · a");
    host.expect_row(3, "marca de aprovação", |row| row.contains("▲ 01 "));

    // De outro chat, `a` leva ao agente e para na navegação.
    host.leave_terminal_mode();
    host.press(Key::Char('c'));
    host.expect("Novo chat em");
    host.press(Key::Enter);
    host.expect("█▀▀ █   ▀█▀");
    host.press(Key::Char('a'));
    host.expect("Codex: aguardando aprovação · Enter abre o terminal");
    host.expect(" NAVEGAÇÃO ");

    // Um prompt escrito na área de entrada não é enviado ao agente.
    host.press(Key::Char('i'));
    host.expect(" ENTRADA ");
    host.expect("Codex aguardando aprovação: responda no terminal dele");
    host.type_text("s");
    host.press(Key::Enter);
    host.expect("prompt não enviado; responda no terminal (Tab)");
    std::thread::sleep(std::time::Duration::from_millis(300));
    let text = screen(host.terminal());
    assert!(
        !text.contains("APROVADO") && !text.contains("NEGADO"),
        "{text}"
    );
    assert!(text.contains("Estado: aguardando aprovação"), "{text}");

    // Quem responde é o usuário, no terminal do agente.
    host.press(Key::Tab);
    host.expect(" TERMINAL ");
    type_line(host.terminal(), "n");
    host.expect("NEGADO");
    let text = host.expect("Estado: concluído");
    assert!(!text.contains("aguardando ·"), "{text}");
    host.leave_terminal_mode();
    host.quit();
}

#[test]
fn a_program_that_floods_the_status_query_does_not_fill_the_log() {
    // O programa pede a resposta do protocolo de estado sem parar e nunca lê
    // a entrada: a fila de respostas enche e as seguintes são descartadas —
    // centenas de milhares por segundo. Uma linha de log por descarte encheu
    // o disco à razão de 2 GB por minuto no experimento da revisão.
    let home = temp_dir("e2e-home");
    let cwd = temp_dir("e2e-cwd");
    let script = "stty raw -echo; printf 'RAJADA\\r\\n'; \
                  yes \"$(printf '\\033]7501;?\\007')\" | tr -d '\\n'";
    let args = vec!["--exec".to_string(), script.to_string()];
    let host = Host::launch_in(&home, &cwd, &args, &[], TermSize::new(100, 30));
    host.expect("RAJADA");
    let inner = host.inner_pid();

    let log = home.join("logs").join("clt.log");
    let dropped = || {
        std::fs::read_to_string(&log)
            .unwrap_or_default()
            .lines()
            .filter(|line| line.contains("descartada"))
            .count()
    };
    wait_until("o primeiro descarte no log", || dropped() > 0);
    std::thread::sleep(std::time::Duration::from_millis(1500));
    assert_eq!(
        dropped(),
        1,
        "um registro por terminal, não um por descarte"
    );
    let size = std::fs::metadata(&log).expect("log").len();
    assert!(size < 16 * 1024, "log com {size} bytes");

    // A interface continua respondendo, e sair leva a rajada junto.
    host.leave_terminal_mode();
    host.quit();
    wait_until("rajada encerrada", || !group_alive(inner));
}

#[test]
fn model_tokens_and_usage_come_from_what_the_cli_reports() {
    let models = r#"{"models":[
      {"slug":"gpt-a","display_name":"GPT A","description":"Rápido.","visibility":"list"},
      {"slug":"gpt-b","display_name":"GPT B","visibility":"list"}]}"#;
    // O `/usage` também pergunta ao servidor do próprio Codex pela
    // assinatura; este CLI falso não fala o protocolo e só termina.
    let server = "app-server --forced-login-method chatgpt";
    let fake = FakeCli::answering("codex", &[("debug models", models, 0), (server, "", 0)]);
    let bin = fake.script.parent().expect("pasta do CLI falso");
    let home = temp_dir("e2e-uso-home");
    let host = Host::launch_in(
        &home,
        &temp_dir("e2e-uso-cwd"),
        &["--open".to_string(), "codex".to_string()],
        // O CLI falso usa comandos do sistema; nenhum CLI real está neles.
        &[("PATH", format!("{}:{PLAIN_PATH}", bin.display()))],
        TermSize::new(200, 30),
    );
    host.expect("✦ agente simulado pronto");
    // O CLT pediu ao Codex o título com os números do consumo.
    assert_eq!(fake.args(0), ["--config", CODEX_TITLE]);
    let text = host.expect("Processo: em execução");
    assert!(
        text.contains("Modelo: N/D   Esforço: N/D   Contexto: N/D   Tokens: N/D"),
        "{text}"
    );

    // O agente passa a informar: a barra mostra, e o chat ganha o nome que o
    // CLI deu à conversa.
    let id = "01a2be76-daf6-7cd3-8b04-b1322a445aac";
    type_line(
        host.terminal(),
        &format!(
            "/title GPT-6.3 Astra | low | {}... | Context 12% used | 4.5K used | 12.3K in | \
             950 out | 5h 80% left | weekly 61% left | Corrigir o login",
            &id[..29]
        ),
    );
    let text = host.expect("Tokens: 12.3K entrada · 950 saída");
    assert!(
        text.contains("Modelo: GPT-6.3 Astra   Esforço: low   Contexto: 12 %   "),
        "{text}"
    );
    assert!(text.contains("01 Corrigir o login"), "{text}");

    // A janela de uso, pelo apelido.
    host.leave_terminal_mode();
    host.press(Key::Char('/'));
    host.expect(" COMANDOS ");
    host.type_text("usage");
    host.press(Key::Enter);
    let text = host.expect("╭ Uso — Codex ");
    for expected in [
        "GPT-6.3 Astra (informado pelo CLI)",
        "12.3K (arredondado pelo CLI)",
        "12 % em uso (conta do CLI)",
        "Consumo de tokens",
    ] {
        assert!(text.contains(expected), "faltou {expected:?}:\n{text}");
    }
    host.press(Key::Esc);
    wait_until("janela de uso fechada", || {
        !screen(host.terminal()).contains("╭ Uso — Codex ")
    });

    // Com o arquivo de sessão que o Codex grava, os números exatos.
    let rollout = agent_data(&home, "codex")
        .join("sessions/2026/12/28")
        .join(format!("rollout-2026-12-28T17-56-03-{id}.jsonl"));
    std::fs::create_dir_all(rollout.parent().unwrap()).unwrap();
    std::fs::write(
        &rollout,
        "{\"type\":\"event_msg\",\"payload\":{\"type\":\"token_count\",\"info\":{\
         \"total_token_usage\":{\"input_tokens\":93030,\"cached_input_tokens\":81058,\
         \"output_tokens\":3322,\"total_tokens\":96352},\
         \"last_token_usage\":{\"total_tokens\":22459},\"model_context_window\":258400}}}\n",
    )
    .unwrap();
    host.press(Key::Char('/'));
    host.expect(" COMANDOS ");
    host.type_text("usage");
    host.press(Key::Enter);
    let text = host.expect("93 030");
    assert!(text.contains("81 058"), "{text}");
    host.press(Key::Esc);
    wait_until("janela de uso fechada", || {
        !screen(host.terminal()).contains("╭ Uso — Codex ")
    });

    // O modelo é escolhido na lista que o próprio CLI fornece, e vale para
    // a próxima abertura do perfil.
    host.press(Key::Char('/'));
    host.expect(" COMANDOS ");
    host.type_text("model");
    host.press(Key::Enter);
    let text = host.expect("GPT A · Rápido.");
    assert!(text.contains("deixa a escolha com o CLI"), "{text}");
    host.type_text("gpt-b");
    host.press(Key::Enter);
    // Escolhido o modelo, a lista seguinte é a do esforço: Esc fica só com
    // o modelo.
    host.expect("/model gpt-b ");
    host.press(Key::Esc);
    host.expect("Codex: modelo gpt-b · vale ao reabrir: /resume-agent");
    assert_eq!(fake.questions(), [server, "debug models"]);
    assert_eq!(fake.launches(), 1, "nenhum agente foi aberto para isso");

    host.press(Key::Char('/'));
    host.expect(" COMANDOS ");
    host.type_text("resume-agent");
    host.press(Key::Enter);
    wait_until("o agente reaberto", || fake.launches() == 2);
    assert_eq!(
        fake.args(1),
        [
            "resume",
            "--last",
            "--model",
            "gpt-b",
            "--config",
            CODEX_TITLE
        ]
    );
    host.leave_terminal_mode();
    host.quit();
}

// -- persistência ------------------------------------------------------------------

/// Abre a biblioteca de comandos pela navegação, digita `line` e confirma.
fn run_command(host: &Host, line: &str) {
    host.press(Key::Char('/'));
    host.expect(" COMANDOS ");
    host.type_text(line.strip_prefix('/').expect("comandos começam com /"));
    host.press(Key::Enter);
}

#[test]
fn a_broken_config_file_is_reported_and_does_not_stop_clt() {
    let home = temp_dir("e2e-config-home");
    let cwd = temp_dir("e2e-config-cwd");
    let size = TermSize::new(110, 30);
    let file = home.join("config.toml");

    // Um arquivo que não é TOML: o CLT abre com os padrões e diz onde parou.
    std::fs::write(&file, "[interface]\nsidebar_width = 40\n[terminal\n").unwrap();
    {
        let host = Host::launch_in(&home, &cwd, &[], &[], size);
        host.expect("config.toml: linha 3");
        // A largura pedida no arquivo não valeu: ele foi ignorado inteiro.
        assert_ne!(host.column_of(1, "│"), 39);
        run_command(&host, "/settings");
        let text = host.expect("╭ Configurações ");
        assert!(text.contains("terminal.scrollback"), "{text}");
        assert!(text.contains("2000 linhas · padrão"), "{text}");
        host.press(Key::End);
        let text = host.expect("Problema: config.toml: linha 3");
        assert!(text.contains("o arquivo foi ignorado"), "{text}");
        host.press(Key::Esc);
        host.quit_idle();
    }

    // Corrigido, vale desde a abertura — e uma chave que não existe é
    // apontada sem derrubar as outras.
    let written =
        "[interface]\nsidebar_width = 40\ncor = \"azul\"\n\n[terminal]\nscrollback = 50\n";
    std::fs::write(&file, written).unwrap();
    {
        let host = Host::launch_in(&home, &cwd, &[], &[], size);
        host.expect("config.toml: chave desconhecida: interface.cor — veja /settings");
        assert_eq!(host.column_of(1, "│"), 39);
        // O que o arquivo define não muda por dentro do CLT.
        run_command(&host, "/settings terminal.scrollback 100");
        host.expect("terminal.scrollback: definida no config.toml — mude no arquivo");
        host.press(Key::Esc);
        // O resto é guardado no banco, e vale na hora.
        run_command(&host, "/settings interface.sidebar não");
        host.expect("interface.sidebar: não");
        host.expect_row(1, "barra lateral oculta", |row| !row.contains("SESSÕES"));
        host.quit_idle();
    }
    // O CLT não escreveu no arquivo do usuário.
    assert_eq!(std::fs::read_to_string(&file).unwrap(), written);

    // Reaberto: a mudança guardada continua valendo, e a linha de comando
    // vale por cima do arquivo só nesta execução.
    let args = ["--scrollback".to_string(), "7".to_string()];
    let host = Host::launch_in(&home, &cwd, &args, &[], size);
    host.expect_row(1, "barra lateral oculta", |row| !row.contains("SESSÕES"));
    run_command(&host, "/settings");
    let text = host.expect("╭ Configurações ");
    assert!(text.contains("7 linhas · linha de comando"), "{text}");
    host.press(Key::Esc);
    run_command(&host, "/settings interface.sidebar");
    // Sem valor, a lista volta com os que há para escolher.
    host.expect("em uso");
    host.press(Key::Esc);
    run_command(&host, "/settings interface.sidebar padrão");
    host.expect("interface.sidebar: sim (padrão)");
    host.expect_row(1, "barra lateral de volta", |row| row.contains("SESSÕES"));
    assert_eq!(host.column_of(1, "│"), 39);
    host.quit_idle();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), written);
}

#[test]
fn prompts_and_the_draft_come_back_after_a_restart() {
    let home = temp_dir("e2e-historico-home");
    let cwd = temp_dir("e2e-historico-cwd");
    let size = TermSize::new(100, 30);
    let args = ["--exec".to_string(), sim_command("composer")];
    {
        let host = Host::launch_in(&home, &cwd, &args, &[], size);
        host.expect("compositor>");
        host.leave_terminal_mode();
        host.press(Key::Char('i'));
        host.expect(" ENTRADA ");
        host.type_text("corrigir o login");
        host.press(Key::Enter);
        host.expect("ENVIADO 1 [1 linha(s)]: corrigir o login");
        host.type_text("rodar os testes");
        host.press(Key::Enter);
        host.expect("ENVIADO 2 [1 linha(s)]: rodar os testes");
        // Algo fica escrito, sem enviar.
        host.type_text("revisar depois");
        host.press(Key::Esc);
        host.expect("NAVEGAÇÃO");
        host.quit();
    }

    // Reaberto: o rascunho está onde ficou, e as setas percorrem o que foi
    // enviado antes. A aba do programa não era de um agente: não volta.
    let host = Host::launch_in(&home, &cwd, &args, &[], size);
    host.expect("compositor>");
    host.expect_row(INPUT_ROW, "rascunho restaurado", |row| {
        row.contains("> revisar depois")
    });
    host.leave_terminal_mode();
    host.press(Key::Char('i'));
    host.expect(" ENTRADA ");
    host.key(Key::Char('c'), Mods::CTRL);
    host.expect_row(INPUT_ROW, "rascunho apagado", |row| {
        !row.contains("revisar depois")
    });
    host.press(Key::Up);
    host.expect_row(INPUT_ROW, "último prompt", |row| {
        row.contains("> rodar os testes")
    });
    host.press(Key::Up);
    host.expect_row(INPUT_ROW, "prompt anterior", |row| {
        row.contains("> corrigir o login")
    });
    // Recuperado e enviado de novo, chega ao programa como antes.
    host.press(Key::Enter);
    host.expect("ENVIADO 1 [1 linha(s)]: corrigir o login");
    host.press(Key::Esc);
    host.expect("NAVEGAÇÃO");
    host.quit();
}

// -- memória -----------------------------------------------------------------------

#[test]
fn the_project_memory_reaches_the_agent_as_a_pointer_and_clear_restarts_it() {
    // Um `codex` falso no PATH: o perfil padrão do Codex o encontra.
    let fake = FakeCli::new("codex");
    let bin = fake.script.parent().expect("pasta do CLI falso");
    let home = temp_dir("e2e-memoria-home");
    let cwd = std::fs::canonicalize(temp_dir("e2e-memoria-cwd")).expect("caminho canônico");
    let env = [("PATH", format!("{}:{PLAIN_PATH}", bin.display()))];
    let command = |host: &Host, line: &str| {
        host.press(Key::Char('/'));
        host.expect(" COMANDOS ");
        host.type_text(line);
        host.press(Key::Enter);
    };
    // Larga o bastante para a barra de contexto mostrar o PID do agente.
    let host = Host::launch_in(&home, &cwd, &[], &env, TermSize::new(180, 34));

    // O projeto começa sem memória, e olhar não cria nada.
    command(&host, "memory");
    host.expect("Este projeto ainda não tem memória.");
    host.press(Key::Esc);
    assert!(!cwd.join(".clt").exists());
    // A primeira nota cria os arquivos.
    command(&host, "memory add o deploy exige VPN ligada");
    host.expect("nota guardada em ");
    let notes = std::fs::read_to_string(cwd.join(".clt/memory/KNOWLEDGE.md")).expect("a nota");
    assert!(
        notes.ends_with("(usuário): o deploy exige VPN ligada\n"),
        "{notes}"
    );

    // O agente aberto agora recebe onde a memória está — não o que ela diz.
    command(&host, "add-agent co");
    host.expect("✦ agente simulado pronto");
    let first = host.inner_pid();
    let args = fake.args(0);
    let delivered = args
        .iter()
        .find(|arg| arg.starts_with("developer_instructions="))
        .unwrap_or_else(|| panic!("sem o aviso em {args:?}"));
    assert!(
        delivered.contains(
            "Este projeto tem uma memória compartilhada entre os agentes, em .clt/memory:"
        ),
        "{delivered}"
    );
    // O agente trabalha no diretório do projeto: o caminho dele não vai.
    assert!(
        !delivered.contains(&cwd.display().to_string()),
        "{delivered}"
    );
    assert!(delivered.contains("- KNOWLEDGE.md — "), "{delivered}");
    assert!(!delivered.contains("VPN"), "conteúdo copiado: {delivered}");
    assert_eq!(fake.cwd(0), cwd);

    // A busca mostra a seção; a referência vai para o prompt, sem ser enviada.
    host.leave_terminal_mode();
    command(&host, "memory search vpn");
    let text = host.expect("Nada foi enviado a nenhum agente.");
    assert!(text.contains("1 · KNOWLEDGE.md"), "{text}");
    assert!(text.contains("o deploy exige VPN ligada"), "{text}");
    host.press(Key::Esc);
    command(&host, "memory cite 1");
    let text = host.expect("referência no prompt: KNOWLEDGE.md");
    assert!(
        text.contains("> Consulte .clt/memory/KNOWLEDGE.md, linhas"),
        "{text}"
    );
    assert!(!text.contains("resposta: "), "nada foi ao agente: {text}");

    // O que o agente recebeu ao abrir.
    command(&host, "usage");
    let opening = host.expect("╭ Uso — ");
    // A janela é longa: desce-se até o bloco aparecer inteiro.
    for _ in 0..30 {
        host.press(Key::Down);
    }
    let text = host.expect("Aviso da memória");
    assert!(text.contains("fala de 1 arquivo"), "{text}");
    let row = opening
        .lines()
        .find(|line| line.contains("│  Contexto "))
        .expect("a linha do contexto");
    assert!(row.contains("N/D"), "{row}");
    host.press(Key::Esc);

    // Limpar o contexto: outro processo na mesma aba, com o aviso de novo.
    // As consultas do `/usage` também executam o CLI falso.
    let before = fake.launches();
    command(&host, "clear");
    host.expect("Limpar o contexto");
    host.confirm();
    host.expect("agente reiniciado, com uma conversa nova");
    wait_until("o agente novo", || fake.launches() > before);
    wait_until("o processo anterior terminar", || !process_alive(first));
    let again = fake.args(before);
    assert!(
        again
            .iter()
            .any(|arg| arg.starts_with("developer_instructions=")
                && arg.contains("Este projeto tem uma memória")),
        "{again:?}"
    );
    assert!(!again.iter().any(|arg| arg == "resume"), "{again:?}");
    host.expect("✦ agente simulado pronto");
    // A mesma aba, com o agente novo já em execução. (A marca da aba muda
    // quando a aplicação trata a primeira saída do agente: sob carga, a
    // tela pode mostrar essa saída um quadro antes da marca.)
    host.expect("● ⌘ Codex");
    assert_ne!(host.inner_pid(), first);
    // A memória continua como estava.
    assert_eq!(
        std::fs::read_to_string(cwd.join(".clt/memory/KNOWLEDGE.md")).expect("a nota"),
        notes
    );
    host.leave_terminal_mode();
    host.quit();
}

// -- equipe ------------------------------------------------------------------------

#[test]
fn a_team_plan_runs_from_the_interface_and_approval_stays_with_the_user() {
    // Um `codex` falso no PATH, que faz as tarefas: o perfil padrão do
    // Codex o encontra.
    let fake = FakeCli::worker("codex");
    let bin = fake.script.parent().expect("pasta do CLI falso");
    // Uma equipe pede um segundo agente; este plano não o usa.
    std::fs::copy(&fake.script, bin.join("claude")).expect("copiar o CLI falso");
    let home = temp_dir("e2e-equipe-home");
    let cwd = std::fs::canonicalize(temp_dir("e2e-equipe-cwd")).expect("caminho canônico");
    let env = [("PATH", format!("{}:{PLAIN_PATH}", bin.display()))];
    let team = cwd.join(".clt/chats/01");
    std::fs::create_dir_all(&team).expect("criar a pasta da equipe");
    std::fs::write(
        team.join("plan.toml"),
        "[[task]]\nid = \"escrita\"\nprofile = \"Codex\"\nprompt = \"\"\"\nEscreva o arquivo.\nsim: aprovar\n\"\"\"\n\n\
         [[task]]\nid = \"revisao\"\nprofile = \"Codex\"\nneeds = [\"escrita\"]\nprompt = \"Revise.\"\n",
    )
    .expect("gravar o plano");
    let host = Host::launch_in(&home, &cwd, &[], &env, TermSize::new(160, 34));
    host.expect("Trabalhar em equipe em");
    host.press(Key::Esc);

    // A janela mostra o plano; iniciar pede confirmação.
    run_command(&host, "/team");
    let text = host.expect("pronto: 2 tarefas");
    assert!(text.contains("Equipe — chat 01"), "{text}");
    host.press(Key::Esc);
    run_command(&host, "/team run");
    host.expect("Iniciar o plano de equipe deste chat, com 2 tarefas?");
    host.confirm();
    // O agente da primeira tarefa abre em uma aba do chat — e quem estava
    // na navegação continua nela.
    host.expect("✦ agente de equipe simulado pronto");
    host.expect(" NAVEGAÇÃO ");
    // O pedido chega pelo terminal; o agente pede uma aprovação, e o CLT
    // avisa em vez de responder.
    host.expect("Permitir a escrita? [s/n]");
    host.expect("▲ 1 aguardando");
    std::thread::sleep(std::time::Duration::from_millis(1500));
    let text = screen(host.terminal());
    assert!(
        !text.contains("RESULTADO") && !text.contains("RECUSADO"),
        "{text}"
    );
    assert!(!team.join("run-1/escrita.md").exists());
    assert_eq!(fake.launches(), 1, "a revisão espera a tarefa anterior");

    // Quem responde é o usuário, no terminal do agente.
    host.press(Key::Enter);
    host.expect(" TERMINAL ");
    type_line(host.terminal(), "s");
    host.expect("RESULTADO escrito em .clt/chats/01/run-1/escrita.md");
    // A segunda tarefa abre outro agente, ao fundo, e o plano termina.
    let text = host.expect("plano concluído: 2 tarefas em ");
    assert!(text.contains("Codex 2"), "{text}");
    assert!(text.contains(" TERMINAL "), "o foco não mudou: {text}");
    let report = std::fs::read_to_string(team.join("run-1/REPORT.md")).expect("o relatório");
    assert!(
        report.contains("| escrita | Codex | — | concluída |"),
        "{report}"
    );
    assert!(
        report.contains("| revisao | Codex | escrita | concluída |"),
        "{report}"
    );
    let review = std::fs::read_to_string(team.join("run-1/revisao.md")).expect("a revisão");
    assert!(
        review.contains("li .clt/chats/01/run-1/escrita.md: # Resultado simulado"),
        "{review}"
    );
    assert_eq!(fake.launches(), 2);
    // Os pedidos não passaram pela linha de comando dos agentes.
    for n in 0..2 {
        let args = fake.args(n).join(" ");
        assert!(
            !args.contains("Escreva") && !args.contains("Revise"),
            "{args}"
        );
    }

    host.leave_terminal_mode();
    run_command(&host, "/team");
    let text = host.expect("concluída — 2 de 2 tarefas concluídas");
    assert!(text.contains(".clt/chats/01/run-1/REPORT.md"), "{text}");
    host.press(Key::Esc);
    host.quit();
}

#[test]
fn the_first_run_offers_a_theme_and_the_choice_is_kept() {
    let home = temp_dir("e2e-tema-home");
    let cwd = temp_dir("e2e-tema-cwd");
    let size = TermSize::new(100, 30);
    // Sem `--theme`: como alguém que acabou de instalar.
    let first = ["--first-run".to_string()];
    {
        let host = Host::launch_in(&home, &cwd, &first, &[], size);
        let text = host.expect("Tema de cores");
        for name in ["1 CLT (padrão)", "2 Roxo", "3 Verde", "4 Azul", "5 Drácula"] {
            assert!(text.contains(name), "faltou {name}: {text}");
        }
        host.press(Key::Down);
        host.press(Key::Enter);
        host.expect("interface.theme: roxo");
        host.quit_idle();
    }
    {
        // Da segunda vez em diante a janela não aparece: o tema já foi
        // escolhido, e é o que está em uso.
        let host = Host::launch_in(&home, &cwd, &first, &[], size);
        let text = host.expect("NAVEGAÇÃO");
        assert!(!text.contains("Tema de cores"), "{text}");
        host.press(Key::Char('/'));
        host.expect(" COMANDOS ");
        host.type_text("settings interface.theme");
        host.press(Key::Enter);
        // A mesma janela da primeira abertura.
        host.expect("Tema de cores");
        host.press(Key::Esc);
        host.quit_idle();
    }
}

#[test]
fn a_prompt_on_the_home_screen_opens_the_default_agent() {
    let env = [("PATH", fake_agents_path())];
    let host = Host::launch_with(&[], &env, TermSize::new(120, 30));
    // Sem abas: a marca, a caixa do prompt e, abaixo dela, o agente que
    // ela abre — o primeiro perfil instalado.
    let text = host.expect("⌘ Codex · OpenAI Codex CLI");
    assert!(text.contains("█▀▀ █   ▀█▀"), "{text}");
    assert!(text.contains("Prompt para ⌘ Codex"), "{text}");
    host.press(Key::Char('i'));
    host.expect("tab agentes");
    host.type_text("ola do inicio");
    host.press(Key::Enter);
    // O agente abre e, pronto, recebe o prompt.
    host.expect("✦ agente simulado pronto");
    host.expect("resposta: OLA DO INICIO");
    host.leave_terminal_mode();
    host.quit();
}

/// A aba de chat no CLT de verdade, num terminal: o perfil novo nasce no
/// chat, a conversa é desenhada pelo CLT, as teclas aprovam e Esc
/// interrompe. O agente é o fictício.
#[test]
fn a_chat_profile_talks_to_its_agent_inside_the_clt() {
    let agents = common::fake_chat_path("e2e-chat-bin");
    let home = temp_dir("e2e-chat-home");
    let cwd = temp_dir("e2e-chat-cwd");
    let env = [("PATH", format!("{}:{PLAIN_PATH}", agents.display()))];
    let host = Host::launch_in(&home, &cwd, &[], &env, TermSize::new(110, 30));
    // Há mais de um agente: o projeto novo pergunta pela equipe. Não.
    host.expect("Trabalhar em equipe em");
    host.press(Key::Esc);
    host.press(Key::Char('n'));
    host.expect("Novo terminal");
    host.press(Key::Char('a'));
    let form = host.expect("Novo perfil de agente");
    assert!(form.contains("Interface    chat do CLT"), "{form}");
    host.type_text("Tech Lead");
    host.press(Key::Enter);
    host.expect("⌘ Tech Lead");
    host.press(Key::Enter);

    // Aberta, a aba já aceita o prompt na área de entrada do CLT.
    host.type_text("oi");
    host.press(Key::Enter);
    let screen = host.expect("pong");
    assert!(screen.contains("você"), "{screen}");
    assert!(screen.contains("pensando"), "{screen}");

    // O agente pede aprovação: o pedido aparece com as teclas, e `p`
    // permite — depois de o pedido estar na tela há um instante.
    host.type_text("aprovar");
    host.press(Key::Enter);
    host.expect("[p] permitir  [s] sempre  [r] recusar");
    std::thread::sleep(std::time::Duration::from_millis(900));
    host.press(Key::Char('p'));
    let screen = host.expect("feito");
    assert!(
        screen.contains("Aprovação · echo ok · permitido"),
        "{screen}"
    );

    // Esc interrompe o agente que está respondendo.
    host.type_text("demorar");
    host.press(Key::Enter);
    host.expect("demorar");
    std::thread::sleep(std::time::Duration::from_millis(300));
    host.press(Key::Esc);
    host.expect("· interrompido");
}
