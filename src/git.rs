//! Git: leitura do repositório e as poucas operações que o CLT faz nele.
//!
//! A branch atual é lida direto dos arquivos, sem executar nada — a consulta
//! se repete enquanto a tela é atualizada. As demais operações usam o binário
//! `git` do usuário, com comandos documentados; nenhuma delas apaga branches,
//! worktrees ou arquivos. As que alteram o repositório podem ser
//! interrompidas de outra thread ([`Interrupt`]).

use std::fs;
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::time::Duration;

use rustix::process::{Pid, Signal, kill_process_group};

/// Variáveis que apontam o Git para outro repositório. Se o CLT for aberto
/// de um shell que as exporta (um hook, um `rebase --exec`, um gerenciador de
/// dotfiles), `-C <dir>` deixaria de valer e a operação cairia em outro
/// lugar.
const LOCATION_VARS: &[&str] = &[
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
    "GIT_PREFIX",
];

/// Intervalo máximo entre duas verificações de que o `git` terminou.
const WAIT_POLL: Duration = Duration::from_millis(20);

/// Quanto esperar pelo fim da saída de erro depois de o `git` terminar. Um
/// processo deixado em segundo plano por um hook pode segurar o pipe aberto
/// indefinidamente; a operação não espera por ele.
const STDERR_GRACE: Duration = Duration::from_millis(200);

/// Falha em uma operação do Git.
#[derive(Debug, thiserror::Error)]
pub enum GitError {
    Unavailable(#[from] std::io::Error),
    /// O Git recusou a operação; o texto é a explicação dele.
    Failed(String),
    InvalidBranch(String),
}

impl std::fmt::Display for GitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable(error) => f.write_str(&crate::trf!(
                "could not run `git`: {error}",
                "não foi possível executar o `git`: {error}"
            )),
            Self::Failed(why) => f.write_str(why),
            Self::InvalidBranch(name) => f.write_str(&crate::trf!(
                "\"{name}\" is not a valid branch name",
                "\"{name}\" não é um nome de branch válido"
            )),
        }
    }
}

/// Raiz do repositório que contém `dir`, ou `None` se `dir` não está em um
/// repositório com diretório de trabalho.
pub fn repository_root(dir: &Path) -> Result<Option<PathBuf>, GitError> {
    let output = git(dir).args(["rev-parse", "--show-toplevel"]).output()?;
    if !output.status.success() {
        // Fora de um repositório, falhar é o esperado. Mas se existe um
        // `.git` acima de `dir` e mesmo assim o Git recusa (dono do diretório
        // não confiável, repositório danificado), "não é um repositório"
        // seria uma afirmação falsa: vale a explicação do Git.
        return match enclosing_root(dir) {
            Some(_) => Err(GitError::Failed(failure_reason(
                &String::from_utf8_lossy(&output.stderr),
                output.status.code(),
            ))),
            None => Ok(None),
        };
    }
    let root = String::from_utf8_lossy(&output.stdout).trim().to_string();
    Ok((!root.is_empty()).then(|| PathBuf::from(root)))
}

/// Um arquivo mudado em relação ao último commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub path: String,
    /// `M` modificado, `A` novo no índice, `D` apagado, `?` não rastreado.
    pub status: char,
    /// Linhas acrescentadas e tiradas; `None` em um arquivo binário (ou
    /// grande demais para contar).
    pub lines: Option<(u64, u64)>,
}

/// Até quanto de um arquivo não rastreado é lido.
const UNTRACKED_LIMIT: u64 = 1_000_000;

/// O que só lê o repositório, sem travar o índice.
fn reading(dir: &Path) -> Command {
    let mut command = git(dir);
    command.args(["--no-optional-locks", "-c", "core.quotepath=false"]);
    command
}

/// Com o que comparar: o último commit ou, num repositório sem nenhum, a
/// árvore vazia.
fn base(dir: &Path) -> &'static str {
    let head = run(reading(dir).args(["rev-parse", "--verify", "--quiet", "HEAD"]));
    match head {
        Ok(_) => "HEAD",
        Err(_) => "4b825dc642cb6eb9a060e54bf8d69288fbee4904",
    }
}

/// O conteúdo de um arquivo não rastreado, se é texto de tamanho razoável.
fn untracked_text(path: &Path) -> Option<String> {
    let about = fs::symlink_metadata(path).ok()?;
    if !about.is_file() || about.len() > UNTRACKED_LIMIT {
        return None;
    }
    let text = fs::read_to_string(path).ok()?;
    (!text.contains('\0')).then_some(text)
}

/// Os arquivos mudados no repositório de `dir`, com caminhos a partir da
/// raiz. `None`: `dir` não está em um repositório.
pub fn changes(dir: &Path) -> Result<Option<Vec<Change>>, GitError> {
    let Some(root) = repository_root(dir)? else {
        return Ok(None);
    };
    let status = run(reading(&root).args([
        "status",
        "--porcelain=v1",
        "-z",
        "--untracked-files=all",
        "--no-renames",
    ]))?;
    let counts = run(reading(&root).args([
        "diff",
        "--numstat",
        "-z",
        "--no-renames",
        "--no-ext-diff",
        "--no-textconv",
        base(&root),
        "--",
    ]))?;
    let counts: std::collections::HashMap<&str, (u64, u64)> = counts
        .split('\0')
        .filter_map(|entry| {
            let mut fields = entry.splitn(3, '\t');
            let added = fields.next()?.parse().ok()?;
            let removed = fields.next()?.parse().ok()?;
            Some((fields.next()?, (added, removed)))
        })
        .collect();
    let found = status
        .split('\0')
        .filter_map(|entry| {
            let (code, path) = (entry.get(..2)?, entry.get(3..)?);
            let status = match code {
                "??" => '?',
                code if code.contains('D') => 'D',
                code if code.contains('A') => 'A',
                _ => 'M',
            };
            let lines = match status {
                '?' => {
                    untracked_text(&root.join(path)).map(|text| (text.lines().count() as u64, 0))
                }
                _ => counts.get(path).copied(),
            };
            Some(Change {
                path: path.to_string(),
                status,
                lines,
            })
        })
        .collect();
    Ok(Some(found))
}

/// As linhas do diff de um arquivo, `change.path` a partir da raiz.
pub fn file_diff(dir: &Path, change: &Change) -> Result<String, GitError> {
    let Some(root) = repository_root(dir)? else {
        return Ok(String::new());
    };
    if change.status == '?' {
        let text = untracked_text(&root.join(&change.path)).unwrap_or_default();
        return Ok(text.lines().map(|line| format!("+{line}\n")).collect());
    }
    run(reading(&root)
        .args([
            "--literal-pathspecs",
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            base(&root),
            "--",
        ])
        .arg(&change.path))
}

/// Branches locais do repositório, em ordem alfabética.
pub fn branches(dir: &Path) -> Result<Vec<String>, GitError> {
    // `lstrip=2` tira só o `refs/heads/`. A forma `short` devolveria
    // `heads/x` para uma branch `x` que tem uma tag de mesmo nome.
    let listing = run(git(dir).args([
        "for-each-ref",
        "--format=%(refname:lstrip=2)",
        "refs/heads/",
    ]))?;
    Ok(listing.lines().map(str::to_string).collect())
}

/// Existe uma branch local com esse nome?
pub fn branch_exists(dir: &Path, branch: &str) -> Result<bool, GitError> {
    let reference = format!("refs/heads/{branch}");
    let status = git(dir)
        .args(["show-ref", "--verify", "--quiet", &reference])
        .stderr(Stdio::null())
        .status()?;
    Ok(status.success())
}

/// Confere, com o próprio Git, se `branch` é um nome de branch aceitável.
pub fn check_branch_name(dir: &Path, branch: &str) -> Result<(), GitError> {
    let invalid = || GitError::InvalidBranch(branch.to_string());
    let output = git(dir)
        .args(["check-ref-format", "--branch", branch])
        .output()?;
    // `--branch` também expande atalhos como `@{-1}`; só vale o nome literal.
    let literal = String::from_utf8_lossy(&output.stdout).trim() == branch;
    if output.status.success() && literal {
        Ok(())
    } else {
        Err(invalid())
    }
}

/// Troca o diretório de trabalho para uma branch local que já existe.
pub fn switch_branch(dir: &Path, branch: &str, interrupt: &Interrupt) -> Result<(), GitError> {
    check_branch_name(dir, branch)?;
    run_interruptible(git(dir).args(["switch", "--no-guess", branch]), interrupt)
}

/// Cria uma branch a partir do commit atual e troca para ela.
pub fn create_branch(dir: &Path, branch: &str, interrupt: &Interrupt) -> Result<(), GitError> {
    check_branch_name(dir, branch)?;
    run_interruptible(git(dir).args(["switch", "-c", branch]), interrupt)
}

/// Cria um worktree em `path` na branch indicada. Se a branch ainda não
/// existe, ela é criada a partir do commit atual de `dir`.
pub fn add_worktree(
    dir: &Path,
    path: &Path,
    branch: &str,
    interrupt: &Interrupt,
) -> Result<(), GitError> {
    check_branch_name(dir, branch)?;
    let mut command = git(dir);
    command.args(["worktree", "add"]);
    if branch_exists(dir, branch)? {
        command.arg(path).arg(branch);
    } else {
        command.args(["-b", branch]).arg(path);
    }
    run_interruptible(&mut command, interrupt)
}

/// Permite interromper, de outra thread, a operação do Git em andamento.
///
/// Uma troca de branch ou a criação de um worktree pode demorar (repositório
/// grande, hook, download de arquivos) ou nunca terminar; quem espera por ela
/// precisa de uma saída.
#[derive(Clone, Debug, Default)]
pub struct Interrupt {
    /// Grupo de processos do `git` em execução. Só é limpo depois de o
    /// processo ser colhido, sob a mesma trava: o sinal nunca alcança um
    /// número de processo já reaproveitado pelo sistema.
    group: Arc<Mutex<Option<Pid>>>,
}

impl Interrupt {
    /// Pede ao Git que pare (`SIGTERM`) ou, com `force`, encerra-o
    /// (`SIGKILL`). O sinal vai para o grupo inteiro, o que inclui hooks e
    /// programas auxiliares. Devolve `false` se não há operação em andamento.
    pub fn signal(&self, force: bool) -> bool {
        let group = self.lock();
        let Some(pid) = *group else {
            return false;
        };
        if force {
            let _ = kill_process_group(pid, Signal::KILL);
        } else {
            let _ = kill_process_group(pid, Signal::TERM);
            // Um processo parado (por tentar ler o terminal, por exemplo)
            // só recebe o SIGTERM quando volta a executar.
            let _ = kill_process_group(pid, Signal::CONT);
        }
        true
    }

    fn lock(&self) -> MutexGuard<'_, Option<Pid>> {
        self.group.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Um comando `git` no diretório `dir`, sem entrada e sem perguntas.
fn git(dir: &Path) -> Command {
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(dir)
        .stdin(Stdio::null())
        .env("GIT_TERMINAL_PROMPT", "0");
    for var in LOCATION_VARS {
        command.env_remove(var);
    }
    command
}

/// Executa um comando que altera o repositório, podendo ser interrompido.
///
/// O `git` roda em um grupo de processos próprio. Espera-se pelo **processo**,
/// não pelo fim da saída dele: um programa deixado em segundo plano por um
/// hook pode manter a saída aberta muito depois de o Git terminar.
fn run_interruptible(command: &mut Command, interrupt: &Interrupt) -> Result<(), GitError> {
    let mut child = command
        .process_group(0)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    *interrupt.lock() = Pid::from_raw(child.id() as i32);

    // A saída de erro é lida em paralelo, para o Git nunca ficar bloqueado
    // escrevendo em um pipe cheio.
    let collected = Arc::new(Mutex::new(Vec::new()));
    let reader = child.stderr.take().and_then(|mut pipe| {
        let sink = Arc::clone(&collected);
        let (finished, done) = mpsc::channel();
        std::thread::Builder::new()
            .name("clt-git-stderr".to_string())
            .spawn(move || {
                let mut chunk = [0u8; 4096];
                while let Ok(read @ 1..) = pipe.read(&mut chunk) {
                    sink.lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .extend_from_slice(&chunk[..read]);
                }
                let _ = finished.send(());
            })
            .ok()
            .map(|_| done)
    });

    let status = wait(&mut child, interrupt);
    if let Some(done) = reader {
        let _ = done.recv_timeout(STDERR_GRACE);
    }
    let status = status?;
    if status.success() {
        return Ok(());
    }
    let stderr = collected.lock().unwrap_or_else(PoisonError::into_inner);
    Err(GitError::Failed(failure_reason(
        &String::from_utf8_lossy(&stderr),
        status.code(),
    )))
}

/// Espera o processo terminar, deixando [`Interrupt::signal`] agir entre
/// uma verificação e outra.
fn wait(child: &mut std::process::Child, interrupt: &Interrupt) -> std::io::Result<ExitStatus> {
    let mut pause = Duration::from_millis(1);
    loop {
        {
            let mut group = interrupt.lock();
            match child.try_wait() {
                Ok(None) => {}
                finished => {
                    *group = None;
                    return finished.map(|status| status.unwrap_or_default());
                }
            }
        }
        std::thread::sleep(pause);
        pause = (pause * 2).min(WAIT_POLL);
    }
}

/// Executa o comando e devolve a saída padrão; em caso de falha, a
/// explicação que o Git escreveu.
fn run(command: &mut Command) -> Result<String, GitError> {
    let output = command.output()?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    Err(GitError::Failed(failure_reason(
        &stderr,
        output.status.code(),
    )))
}

/// Resume a saída de erro do Git em uma linha: a que explica a falha.
fn failure_reason(stderr: &str, code: Option<i32>) -> String {
    let lines: Vec<&str> = stderr
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let reason = lines
        .iter()
        .find(|line| line.starts_with("fatal:") || line.starts_with("error:"))
        .or(lines.last());
    match reason {
        Some(line) => line
            .trim_start_matches("fatal:")
            .trim_start_matches("error:")
            .trim()
            .to_string(),
        None => match code {
            Some(code) => crate::trf!(
                "git exited with code {code}",
                "o git terminou com o código {code}"
            ),
            None => crate::tr!(
                "git was stopped by a signal",
                "o git foi interrompido por um sinal"
            )
            .to_string(),
        },
    }
}

/// Branch atual do repositório que contém `start`, se houver.
///
/// Com o `HEAD` destacado, devolve o hash abreviado do commit.
pub fn current_branch(start: &Path) -> Option<String> {
    let head = fs::read_to_string(find_git_dir(start)?.join("HEAD")).ok()?;
    let head = head.trim();
    match head.strip_prefix("ref: ") {
        Some(reference) => Some(
            reference
                .strip_prefix("refs/heads/")
                .unwrap_or(reference)
                .to_string(),
        ),
        None if head.is_empty() => None,
        None => Some(head.chars().take(7).collect()),
    }
}

/// Diretório mais próximo de `start`, subindo, que tem um `.git`: a raiz do
/// repositório ou de um worktree. Lido dos arquivos, sem executar o `git`.
pub fn enclosing_root(start: &Path) -> Option<PathBuf> {
    start
        .ancestors()
        .find(|dir| dir.join(".git").exists())
        .map(Path::to_path_buf)
}

/// Localiza o diretório de metadados do Git, subindo a partir de `start`.
///
/// Em worktrees e submódulos, `.git` é um arquivo com `gitdir: <caminho>`.
fn find_git_dir(start: &Path) -> Option<PathBuf> {
    for dir in start.ancestors() {
        let candidate = dir.join(".git");
        if candidate.is_dir() {
            return Some(candidate);
        }
        if candidate.is_file() {
            let content = fs::read_to_string(&candidate).ok()?;
            let target = Path::new(content.trim().strip_prefix("gitdir: ")?);
            return Some(if target.is_absolute() {
                target.to_path_buf()
            } else {
                dir.join(target)
            });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("clt-git-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn reads_branch_from_nested_directory() {
        let root = temp_dir("branch");
        fs::create_dir_all(root.join(".git")).unwrap();
        fs::write(root.join(".git/HEAD"), "ref: refs/heads/feature/x\n").unwrap();
        let nested = root.join("a/b");
        fs::create_dir_all(&nested).unwrap();
        assert_eq!(current_branch(&nested).as_deref(), Some("feature/x"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn detached_head_shows_short_hash() {
        let root = temp_dir("detached");
        fs::create_dir_all(root.join(".git")).unwrap();
        fs::write(root.join(".git/HEAD"), "0123456789abcdef\n").unwrap();
        assert_eq!(current_branch(&root).as_deref(), Some("0123456"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn follows_worktree_gitdir_file() {
        let root = temp_dir("worktree");
        let real = root.join("real-git");
        fs::create_dir_all(&real).unwrap();
        fs::write(real.join("HEAD"), "ref: refs/heads/wt\n").unwrap();
        let tree = root.join("tree");
        fs::create_dir_all(&tree).unwrap();
        fs::write(tree.join(".git"), format!("gitdir: {}\n", real.display())).unwrap();
        assert_eq!(current_branch(&tree).as_deref(), Some("wt"));
        fs::remove_dir_all(root).unwrap();
    }

    /// Repositório temporário com um commit na branch `main`.
    fn temp_repo(name: &str) -> PathBuf {
        let root = temp_dir(name);
        let ok = |args: &[&str]| {
            let status = git(&root)
                .args(args)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .expect("executar o git");
            assert!(status.success(), "git {args:?}");
        };
        ok(&["init", "-q", "-b", "main"]);
        ok(&[
            "-c",
            "user.name=Teste",
            "-c",
            "user.email=teste@exemplo.invalid",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "início",
        ]);
        root
    }

    #[test]
    fn changed_files_are_listed_with_their_line_counts() {
        let root = temp_repo("changes");
        assert_eq!(changes(&root).unwrap(), Some(Vec::new()));
        fs::write(root.join("novo arquivo.txt"), "um\ndois\n").unwrap();
        fs::write(root.join("b.bin"), [0u8, 1, 2]).unwrap();
        let found = changes(&root).unwrap().unwrap();
        let new = found.iter().find(|c| c.path == "novo arquivo.txt").unwrap();
        assert_eq!((new.status, new.lines), ('?', Some((2, 0))));
        assert_eq!(file_diff(&root, new).unwrap(), "+um\n+dois\n");
        let binary = found.iter().find(|c| c.path == "b.bin").unwrap();
        assert_eq!(binary.lines, None);

        let added = git(&root).args(["add", "."]).status().unwrap();
        assert!(added.success());
        fs::write(root.join("novo arquivo.txt"), "um\ntrês\n").unwrap();
        let found = changes(&root).unwrap().unwrap();
        let new = found.iter().find(|c| c.path == "novo arquivo.txt").unwrap();
        assert_eq!((new.status, new.lines), ('A', Some((2, 0))));
        assert!(file_diff(&root, new).unwrap().contains("+três"));
    }

    #[test]
    fn repository_is_detected_from_inside_and_absent_outside() {
        let root = temp_repo("detect");
        let nested = root.join("a/b");
        fs::create_dir_all(&nested).unwrap();
        let found = repository_root(&nested).unwrap().expect("é um repositório");
        assert_eq!(
            fs::canonicalize(found).unwrap(),
            fs::canonicalize(&root).unwrap()
        );
        assert_eq!(repository_root(Path::new("/proc/self")).unwrap(), None);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn branches_are_listed_created_and_switched() {
        let root = temp_repo("branches");
        assert_eq!(branches(&root).unwrap(), ["main"]);
        assert!(branch_exists(&root, "main").unwrap());
        assert!(!branch_exists(&root, "feature/x").unwrap());

        create_branch(&root, "feature/x", &Interrupt::default()).unwrap();
        assert_eq!(current_branch(&root).as_deref(), Some("feature/x"));
        assert_eq!(branches(&root).unwrap(), ["feature/x", "main"]);

        switch_branch(&root, "main", &Interrupt::default()).unwrap();
        assert_eq!(current_branch(&root).as_deref(), Some("main"));

        // Criar de novo a mesma branch é recusado, e a explicação é do Git.
        let error = create_branch(&root, "feature/x", &Interrupt::default()).unwrap_err();
        assert!(matches!(&error, GitError::Failed(text) if text.contains("feature/x")));
        assert!(matches!(
            switch_branch(&root, "não-existe", &Interrupt::default()),
            Err(GitError::Failed(_))
        ));
        assert_eq!(current_branch(&root).as_deref(), Some("main"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn branch_names_are_checked_by_git() {
        let root = temp_repo("names");
        for good in ["feature/login", "correção-ação", "v1.2"] {
            assert!(check_branch_name(&root, good).is_ok(), "{good}");
        }
        for bad in [
            "",
            "com espaço",
            "-opção",
            "a..b",
            "fim.lock",
            "@{-1}",
            "a~1",
        ] {
            assert!(
                matches!(
                    check_branch_name(&root, bad),
                    Err(GitError::InvalidBranch(_))
                ),
                "{bad:?} deveria ser recusado"
            );
        }
        // Um nome recusado não chega a virar comando.
        assert!(matches!(
            create_branch(&root, "-D", &Interrupt::default()),
            Err(GitError::InvalidBranch(_))
        ));
        assert_eq!(branches(&root).unwrap(), ["main"]);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn worktrees_isolate_the_files_of_each_branch() {
        let root = temp_repo("isolate");
        let trees = temp_dir("isolate-trees");
        let one = trees.join("um");
        let two = trees.join("dois");

        // Branch nova e branch existente: os dois caminhos da criação.
        add_worktree(&root, &one, "feature/um", &Interrupt::default()).unwrap();
        git(&root)
            .args(["branch", "feature/dois"])
            .status()
            .unwrap();
        add_worktree(&root, &two, "feature/dois", &Interrupt::default()).unwrap();
        assert_eq!(current_branch(&one).as_deref(), Some("feature/um"));
        assert_eq!(current_branch(&two).as_deref(), Some("feature/dois"));
        assert_eq!(current_branch(&root).as_deref(), Some("main"));

        // O que é escrito em um não aparece nos outros.
        fs::write(one.join("rascunho.txt"), "só aqui").unwrap();
        assert!(!two.join("rascunho.txt").exists());
        assert!(!root.join("rascunho.txt").exists());

        // Uma branch em uso por um worktree não pode ser aberta em outro.
        let error = add_worktree(
            &root,
            &trees.join("três"),
            "feature/um",
            &Interrupt::default(),
        )
        .unwrap_err();
        assert!(matches!(error, GitError::Failed(_)), "{error}");
        assert!(!trees.join("três").exists());

        fs::remove_dir_all(trees).unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    /// Instala um hook `post-checkout` no repositório.
    fn install_hook(root: &Path, script: &str) {
        use std::os::unix::fs::PermissionsExt;
        let hook = root.join(".git/hooks/post-checkout");
        fs::create_dir_all(hook.parent().unwrap()).unwrap();
        fs::write(&hook, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn an_operation_that_hangs_can_be_interrupted() {
        let root = temp_repo("interrupt");
        // Um hook que não termina: é o que trava uma troca de branch.
        install_hook(&root, "sleep 30");
        let interrupt = Interrupt::default();
        assert!(!interrupt.signal(false), "nada em andamento");

        let started = std::time::Instant::now();
        let worker = {
            let (root, interrupt) = (root.clone(), interrupt.clone());
            std::thread::spawn(move || create_branch(&root, "lenta", &interrupt))
        };
        // Espera o hook entrar em cena antes de interromper.
        std::thread::sleep(Duration::from_millis(400));
        assert!(interrupt.signal(false), "há uma operação em andamento");
        let result = worker.join().unwrap();
        assert!(matches!(result, Err(GitError::Failed(_))), "{result:?}");
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "a interrupção não esperou o hook: {:?}",
            started.elapsed()
        );
        assert!(!interrupt.signal(true), "a operação já terminou");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_program_left_behind_by_a_hook_does_not_hold_the_operation() {
        let root = temp_repo("lingering");
        // O hook termina logo, mas deixa um processo com a saída de erro
        // aberta. Esperar o fim da saída travaria por todo esse tempo.
        install_hook(&root, "sleep 5 &");
        let started = std::time::Instant::now();
        create_branch(&root, "rapida", &Interrupt::default()).unwrap();
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "esperou pelo processo deixado pelo hook: {:?}",
            started.elapsed()
        );
        assert_eq!(current_branch(&root).as_deref(), Some("rapida"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_tag_with_the_name_of_a_branch_does_not_change_the_listing() {
        let root = temp_repo("tag");
        git(&root).args(["branch", "dev"]).status().unwrap();
        git(&root).args(["tag", "main"]).status().unwrap();
        assert_eq!(branches(&root).unwrap(), ["dev", "main"]);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_refusal_from_git_is_not_reported_as_absence_of_a_repository() {
        // Há um `.git`, mas o Git não aceita o repositório (aqui, vazio; na
        // prática, dono do diretório não confiável ou repositório danificado).
        let root = temp_dir("broken");
        fs::create_dir_all(root.join(".git")).unwrap();
        let result = repository_root(&root);
        assert!(matches!(result, Err(GitError::Failed(_))), "{result:?}");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn commands_ignore_repository_variables_of_the_calling_shell() {
        let command = git(Path::new("/projeto"));
        for var in LOCATION_VARS {
            let cleared = command
                .get_envs()
                .any(|(name, value)| name == *var && value.is_none());
            assert!(cleared, "{var} continuaria valendo");
        }
    }

    #[test]
    fn failure_reason_keeps_the_line_that_explains() {
        let stderr = "Preparing worktree (new branch 'x')\nfatal: invalid reference: HEAD\n";
        assert_eq!(failure_reason(stderr, Some(128)), "invalid reference: HEAD");
        assert_eq!(
            failure_reason("algo deu errado\n", Some(1)),
            "algo deu errado"
        );
        assert_eq!(failure_reason("", Some(3)), "o git terminou com o código 3");
    }

    #[test]
    fn no_repository_means_no_branch() {
        let root = temp_dir("none");
        // O diretório temporário pode estar dentro de um repositório; por
        // isso a busca é limitada a um caminho que não tem `.git` acima.
        assert!(find_git_dir(Path::new("/proc/self")).is_none());
        fs::remove_dir_all(root).unwrap();
    }
}
