//! Utilitários compartilhados pelos testes de integração.
//!
//! Os testes nunca executam agentes reais: usam o simulador determinístico
//! embutido no próprio binário (`clt sim …`).

#![allow(dead_code)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use clt::terminal::{Key, KeyInput, Snapshot, SpawnSpec, Terminal};

/// Tempo máximo de espera por uma condição. Generoso para não falhar em
/// máquinas carregadas; os testes normalmente terminam em milissegundos.
pub const TIMEOUT: Duration = Duration::from_secs(15);

/// Caminho do binário `clt` compilado para este teste.
pub fn clt_bin() -> &'static str {
    env!("CARGO_BIN_EXE_clt")
}

/// Especificação para executar um cenário do simulador.
pub fn sim(scenario: &[&str]) -> SpawnSpec {
    SpawnSpec::new(clt_bin())
        .arg("sim")
        .args(scenario.iter().copied())
}

/// Linha de comando (para `sh -c`) de um cenário do simulador.
pub fn sim_command(scenario: &str) -> String {
    format!("{} sim {scenario}", clt_bin())
}

/// Diretório temporário exclusivo de um teste.
pub fn temp_dir(name: &str) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).expect("criar diretório temporário");
    dir
}

/// Executa o `git` em `dir` e devolve a saída padrão. Falha o teste se o
/// comando falhar.
pub fn git(dir: &std::path::Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=Teste",
            "-c",
            "user.email=teste@exemplo.invalid",
        ])
        .args(args)
        .output()
        .expect("executar o git");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

/// Repositório Git temporário com um commit na branch `main`, em forma
/// canônica (como o CLT guarda os diretórios).
pub fn git_repo(name: &str) -> PathBuf {
    let dir = std::fs::canonicalize(temp_dir(name)).expect("caminho canônico");
    git(&dir, &["init", "-q", "-b", "main"]);
    std::fs::write(dir.join("LEIAME.md"), "projeto de teste\n").expect("escrever arquivo");
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-q", "-m", "início"]);
    dir
}

/// Texto visível do terminal.
pub fn screen(terminal: &Terminal) -> String {
    let mut snapshot = Snapshot::default();
    terminal.snapshot(&mut snapshot);
    snapshot.text()
}

/// Espera até a condição ser verdadeira.
pub fn wait_until(what: &str, mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + TIMEOUT;
    while !condition() {
        assert!(
            Instant::now() < deadline,
            "tempo esgotado esperando: {what}"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Espera o texto aparecer na tela e devolve a tela daquele momento.
pub fn wait_for_text(terminal: &Terminal, needle: &str) -> String {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        let text = screen(terminal);
        if text.contains(needle) {
            return text;
        }
        assert!(
            Instant::now() < deadline,
            "tempo esgotado esperando {needle:?}; tela:\n{text}"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Digita o texto tecla a tecla, como um usuário.
pub fn type_text(terminal: &Terminal, text: &str) {
    for ch in text.chars() {
        terminal
            .send_key(&KeyInput::plain(Key::Char(ch)))
            .expect("enviar tecla");
    }
}

/// Digita o texto e pressiona Enter.
pub fn type_line(terminal: &Terminal, text: &str) {
    type_text(terminal, text);
    terminal
        .send_key(&KeyInput::plain(Key::Enter))
        .expect("enviar Enter");
}

/// Indica se ainda existe algum processo no grupo `pgid`.
pub fn group_alive(pgid: u32) -> bool {
    let Some(pid) = rustix::process::Pid::from_raw(pgid as i32) else {
        return false;
    };
    rustix::process::test_kill_process_group(pid).is_ok()
}

/// Indica se o processo `pid` ainda existe.
pub fn process_alive(pid: u32) -> bool {
    let Some(pid) = rustix::process::Pid::from_raw(pid as i32) else {
        return false;
    };
    rustix::process::test_kill_process(pid).is_ok()
}

/// Um "CLI de agente" falso: grava os argumentos, as variáveis de ambiente e
/// o diretório com que foi chamado e passa a ser o simulador. Permite conferir
/// a linha de comando que um perfil produz sem executar um agente real.
pub struct FakeCli {
    /// O executável a apontar no perfil.
    pub script: PathBuf,
    dir: PathBuf,
}

impl FakeCli {
    pub fn new(name: &str) -> Self {
        Self::running(name, "agent")
    }

    /// Um CLI falso que informa o próprio estado ao terminal, como os
    /// agentes que seguem o protocolo de estado.
    pub fn reporting(name: &str) -> Self {
        Self::running(name, "agent --status")
    }

    /// Um CLI falso que faz tarefas de um plano de equipe: recebe o pedido
    /// como os agentes reais, informa o próprio estado e escreve o arquivo
    /// de resultado (`clt sim worker`).
    pub fn worker(name: &str) -> Self {
        Self::running(name, "worker")
    }

    /// Um CLI falso que fica em execução sem escrever nada.
    pub fn silent(name: &str) -> Self {
        Self::running(name, "silent")
    }

    /// Um CLI falso que também responde a perguntas: chamado com exatamente
    /// os argumentos de uma das `answers`, escreve a resposta dela e termina
    /// com o código dado, sem virar o simulador. As perguntas ficam fora da
    /// contagem de [`Self::launches`]; quem as conta é [`Self::questions`].
    pub fn answering(name: &str, answers: &[(&str, &str, i32)]) -> Self {
        let cli = Self::running(name, "agent");
        let mut cases = String::new();
        for (index, (args, output, code)) in answers.iter().enumerate() {
            let file = cli.dir.join(format!("resposta.{index}"));
            std::fs::write(&file, output).expect("gravar a resposta");
            assert!(!args.contains('\''), "argumentos sem aspas simples");
            cases.push_str(&format!(
                "  '{args}') echo \"$*\" >> '{log}'; cat '{file}'; exit {code};;\n",
                log = cli.dir.join("perguntas").display(),
                file = file.display(),
            ));
        }
        // O `case` entra logo depois da primeira linha, antes do registro
        // da chamada.
        let body = std::fs::read_to_string(&cli.script).expect("ler o CLI falso");
        let (first, rest) = body.split_once('\n').expect("um script com linhas");
        let body = format!("{first}\ncase \"$*\" in\n{cases}esac\n{rest}");
        std::fs::write(&cli.script, body).expect("gravar o CLI falso");
        cli
    }

    /// As perguntas a que o CLI falso respondeu, na ordem.
    pub fn questions(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir.join("perguntas"))
            .map(|text| text.lines().map(String::from).collect())
            .unwrap_or_default()
    }

    fn running(name: &str, scenario: &str) -> Self {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir(&format!("fake-{name}"));
        let records = dir.join("chamadas");
        std::fs::create_dir_all(&records).expect("criar a pasta de registros");
        let script = dir.join(name);
        // Cada chamada grava em arquivos numerados. Duas chamadas podem
        // coincidir, então o número é reservado pelo próprio shell, criando
        // um arquivo que não pode existir (`set -C`: no dash, `O_EXCL`). Não
        // com `mkdir`: o do uutils coreutils (o padrão do Ubuntu recente)
        // termina com sucesso quando outro processo cria o diretório entre a
        // conferência e a criação, e as duas chamadas ficavam com o mesmo
        // número. A reserva fica em um subshell porque um redirecionamento
        // que falha em um comando embutido especial encerra o shell. Os
        // argumentos são separados por NUL: podem conter quebras de linha.
        let body = format!(
            "#!/bin/sh\n\
             case \"$*\" in 'debug models'|'models') exit 1;; esac\n\
             dir='{records}'\n\
             n=0\n\
             while ! ( set -C; : > \"$dir/vez.$n\" ) 2>/dev/null; do n=$((n+1)); done\n\
             for a in \"$@\"; do printf '%s\\0' \"$a\"; done > \"$dir/tmp.$n\"\n\
             env > \"$dir/env.$n\"\n\
             pwd > \"$dir/cwd.$n\"\n\
             mv \"$dir/tmp.$n\" \"$dir/args.$n\"\n\
             exec '{clt}' sim {scenario}\n",
            records = records.display(),
            clt = clt_bin()
        );
        std::fs::write(&script, body).expect("gravar o CLI falso");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
            .expect("tornar o CLI falso executável");
        Self {
            script,
            dir: records,
        }
    }

    /// Caminho do executável, como texto.
    pub fn path(&self) -> String {
        self.script.display().to_string()
    }

    /// Quantas vezes o CLI foi chamado.
    pub fn launches(&self) -> usize {
        std::fs::read_dir(&self.dir)
            .expect("ler os registros")
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().starts_with("args."))
            .count()
    }

    /// Espera a chamada de número `n` (a primeira é 0) e devolve os
    /// argumentos dela.
    pub fn args(&self, n: usize) -> Vec<String> {
        let file = self.dir.join(format!("args.{n}"));
        wait_until("o CLI falso ser chamado", || file.exists());
        let raw = std::fs::read(&file).expect("ler os argumentos");
        let text = String::from_utf8(raw).expect("argumentos em UTF-8");
        let mut args: Vec<String> = text.split('\0').map(String::from).collect();
        // O último separador deixa um item vazio no fim.
        args.pop();
        args
    }

    /// Variáveis de ambiente da chamada `n`, uma `NOME=valor` por linha.
    pub fn env(&self, n: usize) -> String {
        self.args(n);
        std::fs::read_to_string(self.dir.join(format!("env.{n}"))).expect("ler o ambiente")
    }

    /// Diretório em que a chamada `n` foi feita.
    pub fn cwd(&self, n: usize) -> PathBuf {
        self.args(n);
        let text = std::fs::read_to_string(self.dir.join(format!("cwd.{n}"))).expect("ler o cwd");
        PathBuf::from(text.trim_end())
    }
}

/// O pedido de título que o CLT acrescenta à abertura de um Codex, para
/// acompanhar o consumo dele (vem depois de `--config`).
pub const CODEX_TITLE: &str = "tui.terminal_title=[\"model\",\"reasoning\",\"thread-id\",\
     \"context-used\",\"used-tokens\",\"total-input-tokens\",\"total-output-tokens\",\
     \"five-hour-limit\",\"weekly-limit\",\"thread-title\"]";

/// Tira de `args` o identificador de sessão que o CLT acrescenta à abertura
/// de um Claude Code (`--session-id=<uuid>`) e o devolve.
pub fn take_session_id(args: &mut Vec<String>) -> String {
    let at = args
        .iter()
        .position(|arg| arg.starts_with("--session-id="))
        .unwrap_or_else(|| panic!("sem --session-id em {args:?}"));
    let id = args.remove(at).split_off("--session-id=".len());
    assert!(
        id.len() == 36 && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-'),
        "não é um UUID: {id}"
    );
    id
}

/// `PATH` de busca dos CLIs de agentes para a aplicação em teste: um
/// diretório que não existe. Com ele, um perfil só encontra o executável que
/// o próprio teste indicar por caminho — nenhum teste abre um agente real,
/// mesmo que o `PATH` de quem roda os testes tenha `codex`, `claude` ou `agy`.
pub fn no_agents_path() -> std::ffi::OsString {
    std::ffi::OsString::from("/clt-testes/sem-cli-de-agente")
}

/// Uma pasta de executáveis com um `codex` fictício: o simulador falando
/// como `codex app-server`, com `args`. É o único "agente" que há nela.
pub fn fake_codex_path(name: &str, args: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let dir = temp_dir(name);
    let script = dir.join("codex");
    let run = format!(
        "#!/bin/sh\nexec '{}' sim acp --app-server {args}\n",
        clt_bin()
    );
    std::fs::write(&script, run).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    dir
}

/// Uma pasta de executáveis com os agentes fictícios que conversam: um
/// `codex` (o simulador como `codex app-server`) e um `agy` (o simulador
/// como servidor ACP).
#[allow(dead_code)]
pub fn fake_chat_path(name: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let dir = temp_dir(name);
    for (program, mode) in [
        ("codex", "--app-server"),
        ("agy", ""),
        ("claude", "--claude"),
    ] {
        let script = dir.join(program);
        let run = format!("#!/bin/sh\nexec '{}' sim acp {mode}\n", clt_bin());
        std::fs::write(&script, run).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    dir
}
