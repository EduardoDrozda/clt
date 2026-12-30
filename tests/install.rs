//! O instalador (`install.sh`).
//!
//! É executado de verdade, com `/bin/sh`, mas com um `cargo` falso: nenhum
//! teste compila o CLT, e tudo o que o instalador escreve fica em uma pasta
//! temporária — o `HOME`, o prefixo e a pasta de compilação são do teste. O
//! `PATH` só tem os utilitários de que o script precisa, de modo que um
//! `cargo` de verdade instalado na máquina nunca é chamado.

mod common;

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;

use common::temp_dir;

/// Os utilitários que o instalador (e o `cargo` falso) chamam.
const TOOLS: [&str; 10] = [
    "cat", "chmod", "cp", "dirname", "grep", "mkdir", "mv", "rm", "sed", "uname",
];

/// O que só a instalação pela internet usa.
const NET_TOOLS: [&str; 6] = ["curl", "git", "gzip", "mktemp", "sha256sum", "tar"];

const FAKE_CARGO: &str = r#"#!/bin/sh
# cargo falso: grava o que recebeu e "compila" um clt de mentira.
printf '%s\n' "$PWD" > "$FAKE_LOG.cwd"
for arg in "$@"; do printf '%s\n' "$arg"; done >> "$FAKE_LOG"
printf '==\n' >> "$FAKE_LOG"
[ -z "${FAKE_FAIL:-}" ] || exit 101
target=
while [ $# -gt 0 ]; do
    if [ "$1" = --target-dir ]; then target=$2; fi
    shift
done
mkdir -p "$target/release"
printf '#!/bin/sh\necho "clt %s"\n' "${FAKE_VERSION:-1.0.0}" > "$target/release/clt"
chmod 755 "$target/release/clt"
"#;

/// O que um teste precisa para rodar o instalador sem tocar em nada de fora.
struct Rig {
    root: PathBuf,
    home: PathBuf,
    prefix: PathBuf,
    tools: PathBuf,
    cargo: PathBuf,
    log: PathBuf,
    target: PathBuf,
}

struct Out {
    code: i32,
    text: String,
}

fn executable(path: &Path, content: &str) {
    fs::write(path, content).expect("gravar");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("permissões");
}

impl Rig {
    fn new(name: &str) -> Self {
        let root = temp_dir(name);
        let tools = root.join("utilitarios");
        fs::create_dir_all(&tools).expect("pasta");
        for tool in TOOLS {
            let real = ["/usr/bin", "/bin"]
                .iter()
                .map(|dir| Path::new(dir).join(tool))
                .find(|path| path.exists())
                .unwrap_or_else(|| panic!("{tool} não encontrado"));
            symlink(real, tools.join(tool)).expect("link");
        }
        let home = root.join("home");
        fs::create_dir_all(&home).expect("pasta");
        let cargo = root.join("cargo-falso");
        executable(&cargo, FAKE_CARGO);
        Self {
            home,
            prefix: root.join("prefixo"),
            tools,
            cargo,
            log: root.join("cargo.log"),
            target: root.join("alvo"),
            root,
        }
    }

    fn bin(&self) -> PathBuf {
        self.prefix.join("bin")
    }

    fn dest(&self) -> PathBuf {
        self.bin().join("clt")
    }

    fn prefix_str(&self) -> &str {
        self.prefix.to_str().expect("utf-8")
    }

    /// Roda o instalador. `env` acrescenta ou troca variáveis; uma variável
    /// com valor vazio é retirada.
    fn run_env(&self, args: &[&str], env: &[(&str, &str)]) -> Out {
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("install.sh");
        let mut command = Command::new("/bin/sh");
        command
            .arg(script)
            .args(args)
            .current_dir(&self.root)
            .env_clear()
            .env("PATH", &self.tools)
            .env("HOME", &self.home)
            .env("CARGO", &self.cargo)
            .env("CARGO_TARGET_DIR", &self.target)
            .env("FAKE_LOG", &self.log);
        for (key, value) in env {
            if value.is_empty() {
                command.env_remove(key);
            } else {
                command.env(key, value);
            }
        }
        let output = command.output().expect("executar o instalador");
        let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&output.stderr));
        Out {
            code: output.status.code().expect("código de saída"),
            text,
        }
    }

    fn run(&self, args: &[&str]) -> Out {
        self.run_env(args, &[])
    }

    /// Roda o instalador como `curl … | sh -s -- <args>`: o script chega
    /// pela entrada, sem arquivo nem repositório por perto. O `PATH` ganha
    /// o que só esse caminho usa, e o endereço de onde baixar é uma pasta
    /// do teste.
    fn run_piped(&self, args: &[&str], site: &Path, env: &[(&str, &str)]) -> Out {
        let extra = self.root.join("utilitarios-de-rede");
        if !extra.exists() {
            fs::create_dir_all(&extra).expect("pasta");
            for tool in NET_TOOLS {
                let real = ["/usr/bin", "/bin"]
                    .iter()
                    .map(|dir| Path::new(dir).join(tool))
                    .find(|path| path.exists())
                    .unwrap_or_else(|| panic!("{tool} não encontrado"));
                symlink(real, extra.join(tool)).expect("link");
            }
        }
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("install.sh");
        let mut command = Command::new("/bin/sh");
        command
            .arg("-s")
            .arg("--")
            .args(args)
            .stdin(fs::File::open(script).expect("abrir o instalador"))
            .current_dir(&self.root)
            .env_clear()
            .env(
                "PATH",
                format!("{}:{}", self.tools.display(), extra.display()),
            )
            .env("HOME", &self.home)
            .env("TMPDIR", &self.root)
            .env("CARGO", &self.cargo)
            .env("CARGO_TARGET_DIR", &self.target)
            .env("FAKE_LOG", &self.log)
            .env("CLT_INSTALL_SITE", format!("file://{}", site.display()));
        for (key, value) in env {
            command.env(key, value);
        }
        let output = command.output().expect("executar o instalador");
        let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&output.stderr));
        Out {
            code: output.status.code().expect("código de saída"),
            text,
        }
    }

    /// Publica, na pasta `site`, um pacote com um `clt` de mentira para
    /// esta máquina, na versão `tag` (ou como a última). Devolve o caminho
    /// do arquivo da soma.
    fn publish(&self, site: &Path, tag: Option<&str>, says: &str) -> PathBuf {
        let dir = match tag {
            Some(tag) => site.join("releases").join("download").join(tag),
            None => site.join("releases").join("latest").join("download"),
        };
        fs::create_dir_all(&dir).expect("pasta");
        let stage = self.root.join("pacote");
        fs::create_dir_all(&stage).expect("pasta");
        executable(
            &stage.join("clt"),
            &format!("#!/bin/sh\necho \"clt {says}\"\n"),
        );
        let asset = format!("clt-{}-unknown-linux-gnu.tar.gz", std::env::consts::ARCH);
        let packed = Command::new("tar")
            .args(["-czf"])
            .arg(dir.join(&asset))
            .arg("-C")
            .arg(&stage)
            .arg("clt")
            .status()
            .expect("tar");
        assert!(packed.success());
        let sum = Command::new("sha256sum")
            .arg(dir.join(&asset))
            .output()
            .expect("sha256sum");
        let sum_file = dir.join(format!("{asset}.sha256"));
        let hex = String::from_utf8_lossy(&sum.stdout);
        let hex = hex.split_whitespace().next().expect("soma");
        fs::write(&sum_file, format!("{hex}  {asset}\n")).expect("gravar");
        sum_file
    }

    /// Os argumentos de cada chamada do `cargo` falso.
    fn cargo_calls(&self) -> Vec<Vec<String>> {
        let Ok(log) = fs::read_to_string(&self.log) else {
            return Vec::new();
        };
        let mut calls = vec![Vec::new()];
        for line in log.lines() {
            if line == "==" {
                calls.push(Vec::new());
            } else if let Some(call) = calls.last_mut() {
                call.push(line.to_string());
            }
        }
        calls.pop();
        calls
    }

    /// Os nomes do que há em uma pasta, em ordem.
    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .expect("ler a pasta")
            .map(|entry| {
                entry
                    .expect("item")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        names.sort();
        names
    }
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).expect("ler")
}

#[test]
fn it_builds_in_the_repository_and_installs_under_the_prefix() {
    let rig = Rig::new("inst-basico");
    let out = rig.run(&["--prefix", rig.prefix_str()]);
    assert_eq!(out.code, 0, "{}", out.text);

    // A compilação: em modo release, com o Cargo.lock como está, na pasta
    // do repositório.
    let target = rig.target.to_str().expect("utf-8").to_string();
    assert_eq!(
        rig.cargo_calls(),
        [vec![
            "build".to_string(),
            "--release".to_string(),
            "--locked".to_string(),
            "--target-dir".to_string(),
            target,
        ]]
    );
    assert_eq!(
        read(&rig.root.join("cargo.log.cwd")).trim(),
        env!("CARGO_MANIFEST_DIR")
    );

    // O binário: o que foi compilado, executável, e mais nada na pasta.
    assert_eq!(
        read(&rig.dest()),
        read(&rig.target.join("release").join("clt"))
    );
    let mode = fs::metadata(rig.dest()).expect("metadados").permissions();
    assert_eq!(mode.mode() & 0o777, 0o755);
    assert_eq!(Rig::names(&rig.bin()), ["clt"]);
    assert!(
        out.text
            .contains(&format!("Instalado: {} (clt 1.0.0)", rig.dest().display())),
        "{}",
        out.text
    );

    // A pasta não está no PATH: o instalador diz, e não mexe em arquivo
    // nenhum do shell — o HOME continua vazio.
    assert!(out.text.contains("não está no PATH"), "{}", out.text);
    assert!(
        out.text
            .contains(&format!("export PATH=\"{}:$PATH\"", rig.bin().display())),
        "{}",
        out.text
    );
    assert!(Rig::names(&rig.home).is_empty());
}

#[test]
fn installing_again_replaces_the_binary_without_writing_through_what_is_there() {
    let rig = Rig::new("inst-de-novo");
    // No lugar do binário há um link para um arquivo de fora.
    let outside = rig.root.join("fora");
    fs::write(&outside, "fora").expect("gravar");
    fs::create_dir_all(rig.bin()).expect("pasta");
    symlink(&outside, rig.dest()).expect("link");

    let path = format!("{}:{}", rig.tools.display(), rig.bin().display());
    let out = rig.run_env(
        &["--prefix", rig.prefix_str()],
        &[("FAKE_VERSION", "2.0.0"), ("PATH", &path)],
    );
    assert_eq!(out.code, 0, "{}", out.text);
    assert_eq!(read(&outside), "fora", "o arquivo de fora não foi escrito");
    let kind = fs::symlink_metadata(rig.dest()).expect("metadados");
    assert!(kind.file_type().is_file(), "o link deu lugar a um arquivo");
    assert!(out.text.contains("(clt 2.0.0)"), "{}", out.text);
    // Com a pasta no PATH, não há o que avisar.
    assert!(out.text.contains("Para abrir: clt"), "{}", out.text);
    assert!(!out.text.contains("Atenção"), "{}", out.text);
    assert_eq!(Rig::names(&rig.bin()), ["clt"], "sem arquivo de rascunho");

    // Uma versão por cima da outra.
    let out = rig.run_env(
        &["--prefix", rig.prefix_str()],
        &[("FAKE_VERSION", "3.0.0"), ("PATH", &path)],
    );
    assert_eq!(out.code, 0, "{}", out.text);
    assert!(read(&rig.dest()).contains("clt 3.0.0"));

    // Outro `clt` antes no PATH: o instalador diz qual é.
    let other = rig.root.join("outro");
    fs::create_dir_all(&other).expect("pasta");
    executable(&other.join("clt"), "#!/bin/sh\necho outro\n");
    let path = format!(
        "{}:{}:{}",
        rig.tools.display(),
        other.display(),
        rig.bin().display()
    );
    let out = rig.run_env(&["--prefix", rig.prefix_str()], &[("PATH", &path)]);
    assert_eq!(out.code, 0, "{}", out.text);
    assert!(
        out.text.contains(&format!(
            "o comando clt do seu PATH é outro arquivo: {}",
            other.join("clt").display()
        )),
        "{}",
        out.text
    );
    assert_eq!(read(&other.join("clt")), "#!/bin/sh\necho outro\n");
}

#[test]
fn the_default_prefix_is_the_local_folder_of_the_home() {
    let rig = Rig::new("inst-padrao");
    let out = rig.run(&[]);
    assert_eq!(out.code, 0, "{}", out.text);
    let dest = rig.home.join(".local").join("bin").join("clt");
    assert!(read(&dest).contains("clt 1.0.0"));
    // Só a pasta do binário foi criada: nem os dados do CLT, nem arquivos
    // do shell.
    assert_eq!(Rig::names(&rig.home), [".local"]);
    assert_eq!(Rig::names(&rig.home.join(".local")), ["bin"]);

    // Sem HOME e sem prefixo, não há onde instalar.
    let out = rig.run_env(&[], &[("HOME", "")]);
    assert_eq!(out.code, 2, "{}", out.text);
    assert!(out.text.contains("HOME"), "{}", out.text);
    assert_eq!(rig.cargo_calls().len(), 1);
}

#[test]
fn a_failed_build_installs_nothing_and_keeps_what_was_installed() {
    let rig = Rig::new("inst-falha");
    // Em um prefixo novo, nada é criado.
    let out = rig.run_env(&["--prefix", rig.prefix_str()], &[("FAKE_FAIL", "1")]);
    assert_eq!(out.code, 1, "{}", out.text);
    assert!(out.text.contains("a compilação falhou"), "{}", out.text);
    assert!(out.text.contains("nada foi instalado"), "{}", out.text);
    // A mensagem diz o que a compilação exige — a versão vem do Cargo.toml.
    assert!(out.text.contains("Rust 1.89"), "{}", out.text);
    assert!(out.text.contains("compilador C"), "{}", out.text);
    assert!(!rig.prefix.exists());

    // Com uma versão instalada, ela fica como estava.
    assert_eq!(rig.run(&["--prefix", rig.prefix_str()]).code, 0);
    let out = rig.run_env(
        &["--prefix", rig.prefix_str()],
        &[("FAKE_FAIL", "1"), ("FAKE_VERSION", "2.0.0")],
    );
    assert_eq!(out.code, 1, "{}", out.text);
    assert!(read(&rig.dest()).contains("clt 1.0.0"));
    assert_eq!(Rig::names(&rig.bin()), ["clt"]);

    // Um cargo que "termina bem" sem deixar o binário também não instala.
    let empty = rig.root.join("cargo-vazio");
    executable(&empty, "#!/bin/sh\nexit 0\n");
    let other = rig.root.join("alvo-vazio");
    let out = rig.run_env(
        &["--prefix", rig.prefix_str()],
        &[
            ("CARGO", empty.to_str().expect("utf-8")),
            ("CARGO_TARGET_DIR", other.to_str().expect("utf-8")),
        ],
    );
    assert_eq!(out.code, 1, "{}", out.text);
    assert!(out.text.contains("o binário não está em"), "{}", out.text);
    assert!(read(&rig.dest()).contains("clt 1.0.0"));
}

#[test]
fn without_cargo_it_says_what_is_missing() {
    let rig = Rig::new("inst-sem-cargo");
    let out = rig.run_env(&["--prefix", rig.prefix_str()], &[("CARGO", "")]);
    assert_eq!(out.code, 1, "{}", out.text);
    assert!(
        out.text.contains("o cargo não foi encontrado"),
        "{}",
        out.text
    );
    assert!(out.text.contains("https://rustup.rs"), "{}", out.text);
    assert!(!rig.prefix.exists());

    // O cargo do rustup, que por padrão não entra no PATH, é achado.
    let rustup = rig.home.join(".cargo").join("bin");
    fs::create_dir_all(&rustup).expect("pasta");
    executable(&rustup.join("cargo"), FAKE_CARGO);
    let out = rig.run_env(&["--prefix", rig.prefix_str()], &[("CARGO", "")]);
    assert_eq!(out.code, 0, "{}", out.text);
    assert!(read(&rig.dest()).contains("clt 1.0.0"));

    // E o do PATH vem antes dele.
    let path_dir = rig.root.join("no-path");
    fs::create_dir_all(&path_dir).expect("pasta");
    executable(
        &path_dir.join("cargo"),
        &FAKE_CARGO.replace("1.0.0", "7.7.7"),
    );
    let path = format!("{}:{}", rig.tools.display(), path_dir.display());
    let out = rig.run_env(
        &["--prefix", rig.prefix_str()],
        &[("CARGO", ""), ("PATH", &path)],
    );
    assert_eq!(out.code, 0, "{}", out.text);
    assert!(read(&rig.dest()).contains("clt 7.7.7"));
}

#[test]
fn it_refuses_what_it_does_not_understand_before_doing_anything() {
    let rig = Rig::new("inst-recusas");
    let refused: [&[&str]; 6] = [
        &["--bogus"],
        &["--prefix"],
        &["--prefix", ""],
        &["--prefix="],
        &["--prefix", "pasta/relativa"],
        &["--uninstall", "sobra"],
    ];
    for args in refused {
        let out = rig.run(args);
        assert_eq!(out.code, 2, "{args:?}: {}", out.text);
        assert!(out.text.contains("./install.sh --help"), "{}", out.text);
    }
    assert!(rig.run(&["--bogus"]).text.contains("opção desconhecida"));

    // A ajuda não instala nada.
    let out = rig.run(&["--help"]);
    assert_eq!(out.code, 0, "{}", out.text);
    assert!(out.text.contains("--uninstall"), "{}", out.text);

    // Uma pasta com o nome do binário não é substituída.
    fs::create_dir_all(rig.dest().join("dentro")).expect("pasta");
    let out = rig.run(&["--prefix", rig.prefix_str()]);
    assert_eq!(out.code, 1, "{}", out.text);
    assert!(out.text.contains("é uma pasta"), "{}", out.text);
    assert!(rig.dest().join("dentro").is_dir());

    // Sem permissão de escrita no destino, a recusa vem antes da compilação.
    // (Para o root toda pasta é gravável: o caso não se aplica.)
    if !rustix::process::getuid().is_root() {
        let locked = rig.root.join("trancado");
        fs::create_dir_all(&locked).expect("pasta");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).expect("permissões");
        let inside = locked.join("a").join("b");
        let out = rig.run(&["--prefix", inside.to_str().expect("utf-8")]);
        assert_eq!(out.code, 1, "{}", out.text);
        assert!(out.text.contains("sem permissão"), "{}", out.text);
        assert!(!locked.join("a").exists());
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).expect("permissões");
    }

    // Em nenhum desses casos o cargo foi chamado, e nada foi criado no HOME.
    assert!(rig.cargo_calls().is_empty());
    assert!(Rig::names(&rig.home).is_empty());
}

#[test]
fn uninstalling_removes_the_binary_and_nothing_else() {
    let rig = Rig::new("inst-remover");
    assert_eq!(rig.run(&["--prefix", rig.prefix_str()]).code, 0);
    // Vizinhos do binário e os dados do CLT.
    fs::write(rig.bin().join("outro"), "outro").expect("gravar");
    let data = rig.home.join(".clt");
    fs::create_dir_all(&data).expect("pasta");
    fs::write(data.join("clt.db"), "dados").expect("gravar");

    let out = rig.run(&["--uninstall", "--prefix", rig.prefix_str()]);
    assert_eq!(out.code, 0, "{}", out.text);
    assert!(
        out.text
            .contains(&format!("Removido: {}", rig.dest().display())),
        "{}",
        out.text
    );
    assert_eq!(Rig::names(&rig.bin()), ["outro"]);
    assert_eq!(read(&data.join("clt.db")), "dados");
    assert!(out.text.contains("não foram tocados"), "{}", out.text);

    // De novo: nada a remover, e não é um erro.
    let out = rig.run(&["--prefix", rig.prefix_str(), "--uninstall"]);
    assert_eq!(out.code, 0, "{}", out.text);
    assert!(out.text.contains("Nada a remover"), "{}", out.text);

    // Uma pasta com o nome do binário fica onde está.
    fs::create_dir_all(rig.dest().join("dentro")).expect("pasta");
    let out = rig.run(&["--uninstall", "--prefix", rig.prefix_str()]);
    assert_eq!(out.code, 1, "{}", out.text);
    assert!(rig.dest().join("dentro").is_dir());

    // Um link com o nome do binário é removido; o arquivo apontado, não.
    let default = rig.home.join(".local").join("bin");
    fs::create_dir_all(&default).expect("pasta");
    let outside = rig.root.join("fora");
    fs::write(&outside, "fora").expect("gravar");
    symlink(&outside, default.join("clt")).expect("link");
    let out = rig.run(&["--uninstall"]);
    assert_eq!(out.code, 0, "{}", out.text);
    assert!(fs::symlink_metadata(default.join("clt")).is_err());
    assert_eq!(read(&outside), "fora");

    // Desinstalar não compila nada: o cargo só foi chamado na instalação.
    assert_eq!(rig.cargo_calls().len(), 1);
}

// -- pela internet, sem clonar ----------------------------------------------------

#[test]
fn piped_from_the_internet_it_downloads_the_published_binary() {
    let rig = Rig::new("inst-baixar");
    let site = rig.root.join("site");
    rig.publish(&site, None, "2.0.0");
    let out = rig.run_piped(&["--prefix", rig.prefix_str()], &site, &[]);
    assert_eq!(out.code, 0, "{}", out.text);
    assert!(
        out.text.contains("Baixando o CLT (última versão"),
        "{}",
        out.text
    );
    assert!(out.text.contains("(clt 2.0.0)"), "{}", out.text);
    assert!(read(&rig.dest()).contains("clt 2.0.0"));
    // Nada foi compilado, e a pasta de trabalho não ficou para trás.
    assert!(rig.cargo_calls().is_empty());
    let left: Vec<_> = fs::read_dir(&rig.root)
        .expect("listar")
        .flatten()
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("clt-install.")
        })
        .collect();
    assert!(left.is_empty(), "{left:?}");

    // Uma versão específica vem da pasta dela.
    rig.publish(&site, Some("v1.5.0"), "1.5.0");
    let out = rig.run_piped(
        &["--prefix", rig.prefix_str(), "--version", "v1.5.0"],
        &site,
        &[],
    );
    assert_eq!(out.code, 0, "{}", out.text);
    assert!(read(&rig.dest()).contains("clt 1.5.0"));

    // O que não tem cara de versão é recusado antes de qualquer coisa.
    for bad in ["1.5.0", "v1/../x", "v1;rm"] {
        let out = rig.run_piped(&["--version", bad], &site, &[]);
        assert_eq!(out.code, 2, "{bad}: {}", out.text);
        assert!(out.text.contains("versão inválida"), "{}", out.text);
    }
}

#[test]
fn a_binary_that_does_not_match_its_sum_is_not_installed() {
    let rig = Rig::new("inst-soma");
    let site = rig.root.join("site");
    let sum = rig.publish(&site, None, "2.0.0");
    fs::write(&sum, format!("{}  x\n", "0".repeat(64))).expect("gravar");
    let out = rig.run_piped(&["--prefix", rig.prefix_str()], &site, &[]);
    assert_eq!(out.code, 1, "{}", out.text);
    assert!(
        out.text.contains("SHA-256 do binário baixado não confere"),
        "{}",
        out.text
    );
    assert!(!rig.prefix.exists());

    // Sem a soma publicada, também não.
    fs::remove_file(&sum).expect("apagar");
    let out = rig.run_piped(&["--prefix", rig.prefix_str()], &site, &[]);
    assert_eq!(out.code, 1, "{}", out.text);
    assert!(out.text.contains("mas não a soma SHA-256"), "{}", out.text);
    assert!(!rig.prefix.exists());
    assert!(rig.cargo_calls().is_empty());
}

#[test]
fn without_a_binary_for_the_machine_it_downloads_the_code_and_builds() {
    let rig = Rig::new("inst-codigo");
    // O "site" é um repositório git com o Cargo.toml do CLT.
    let site = rig.root.join("site");
    fs::create_dir_all(&site).expect("pasta");
    fs::write(
        site.join("Cargo.toml"),
        "[package]\nname = \"clt\"\nrust-version = \"1.89\"\n",
    )
    .expect("gravar");
    let git = |args: &[&str]| {
        let done = Command::new("git")
            .args([
                "-c",
                "user.name=teste",
                "-c",
                "user.email=teste@example.com",
            ])
            .args([
                "-c",
                "init.defaultBranch=main",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .current_dir(&site)
            .output()
            .expect("git");
        assert!(
            done.status.success(),
            "{}",
            String::from_utf8_lossy(&done.stderr)
        );
    };
    git(&["init", "--quiet"]);
    git(&["add", "Cargo.toml"]);
    git(&["commit", "--quiet", "-m", "inicial"]);

    // Nenhuma versão publicada: avisa, baixa o código e compila.
    let out = rig.run_piped(&["--prefix", rig.prefix_str()], &site, &[]);
    assert_eq!(out.code, 0, "{}", out.text);
    assert!(
        out.text.contains("Aviso: não foi possível baixar"),
        "{}",
        out.text
    );
    assert!(
        out.text.contains("Baixando o código do CLT"),
        "{}",
        out.text
    );
    assert!(read(&rig.dest()).contains("clt 1.0.0"));
    assert_eq!(rig.cargo_calls().len(), 1);

    // A pedido, compila mesmo havendo binário pronto.
    rig.publish(&site, None, "2.0.0");
    let out = rig.run_piped(
        &["--prefix", rig.prefix_str(), "--from-source"],
        &site,
        &[("FAKE_VERSION", "3.0.0")],
    );
    assert_eq!(out.code, 0, "{}", out.text);
    assert!(!out.text.contains("Baixando o CLT ("), "{}", out.text);
    assert!(read(&rig.dest()).contains("clt 3.0.0"));
}
