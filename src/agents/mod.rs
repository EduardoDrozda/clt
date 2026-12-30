//! Adaptadores dos CLIs de agentes e perfis.
//!
//! Cada provedor tem o seu arquivo e implementa [`AgentAdapter`]. Tudo o que
//! é específico de um CLI — nome do executável, opções de modelo, esforço,
//! permissões, instruções e continuação de conversa — fica restrito ao
//! adaptador correspondente; o restante do sistema só conhece este contrato
//! e os perfis ([`profile`]), que são dados.
//!
//! Regra do projeto: nenhum comando, parâmetro ou modelo é inventado. O que
//! cada adaptador usa está registrado, com a fonte, em
//! `docs/AGENT_CAPABILITIES.md`.

mod antigravity;
pub mod catalog;
mod claude;
mod codex;
pub mod instance;
pub mod profile;
pub mod query;
pub mod state;
pub mod usage;

use std::env;
use std::ffi::OsStr;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

pub use catalog::ModelEntry;
pub use instance::{Ending, InstanceId, InstanceRecord, NewInstance, Owner, Seen};
pub use profile::{AgentInstance, Interface, Profile, ProfileError, ProfileId, ProfileSettings};
pub use state::AgentState;
pub use usage::{Channel, Cursor, LimitGroup, Plan, Reported, SessionUsage, Source, Tracking};

/// Provedores suportados.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Provider {
    Codex,
    Claude,
    Antigravity,
}

impl Provider {
    pub const ALL: [Provider; 3] = [Provider::Codex, Provider::Claude, Provider::Antigravity];

    /// Adaptador do provedor.
    pub fn adapter(self) -> &'static dyn AgentAdapter {
        match self {
            Provider::Codex => &codex::Codex,
            Provider::Claude => &claude::Claude,
            Provider::Antigravity => &antigravity::Antigravity,
        }
    }

    /// Nome estável do provedor, usado no banco e na linha de comando.
    pub fn key(self) -> &'static str {
        match self {
            Provider::Codex => "codex",
            Provider::Claude => "claude",
            Provider::Antigravity => "antigravity",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Provider::ALL
            .into_iter()
            .find(|provider| provider.key() == key)
    }
}

/// Como abrir o CLI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaunchMode {
    /// Conversa nova.
    New,
    /// A conversa mais recente que o próprio CLI guardou.
    ContinueLast,
    /// Uma conversa guardada pelo CLI, pelo identificador dela (em
    /// [`Launch::resume`]).
    Resume,
}

/// O que um perfil pede ao CLI, já conferido.
#[derive(Clone, Copy, Debug)]
pub struct Launch<'a> {
    pub mode: LaunchMode,
    /// Identificador da conversa a retomar, com [`LaunchMode::Resume`].
    pub resume: Option<&'a str>,
    pub model: Option<&'a str>,
    pub effort: Option<&'a str>,
    /// Papel e instruções, em um só texto.
    pub instructions: Option<&'a str>,
    /// Ajustes de permissão escolhidos: (chave, valor).
    pub permissions: &'a [(String, String)],
    /// O que o CLT acrescenta para acompanhar o consumo (ver
    /// [`AgentAdapter::track`]). Vem antes dos argumentos do usuário.
    pub tracking: &'a [String],
    /// Argumentos adicionais do usuário, repassados como estão.
    pub extra_args: &'a [String],
}

impl Launch<'_> {
    /// Valor escolhido para o ajuste de permissão `key`.
    pub fn permission(&self, key: &str) -> Option<&str> {
        self.permissions
            .iter()
            .find(|(known, _)| known == key)
            .map(|(_, value)| value.as_str())
    }
}

/// Um ajuste de permissão que o CLI aceita na linha de comando.
#[derive(Debug)]
pub struct PermissionSetting {
    /// Nome estável, guardado no perfil.
    pub key: &'static str,
    /// Nome exibido no formulário.
    pub label: crate::i18n::Text,
    /// A opção do CLI, para o usuário reconhecer.
    pub flag: &'static str,
    pub choices: &'static [PermissionChoice],
}

/// Um valor de um ajuste de permissão.
#[derive(Debug)]
pub struct PermissionChoice {
    pub value: &'static str,
    /// O que a ajuda do CLI ou a documentação oficial dizem deste valor.
    pub note: crate::i18n::Text,
    /// O valor dispensa confirmações do usuário ou o isolamento do CLI.
    pub unattended: bool,
}

/// Como as instruções de um perfil chegam ao agente.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstructionsVia {
    /// Acrescentadas ao prompt de sistema padrão do CLI.
    SystemPrompt,
    /// Acrescentadas como uma mensagem de desenvolvedor.
    DeveloperMessage,
    /// Enviadas como a primeira mensagem da conversa: o agente responde a
    /// elas assim que abre.
    FirstMessage,
}

impl InstructionsVia {
    pub fn describe(self) -> &'static str {
        match self {
            InstructionsVia::SystemPrompt => crate::tr!(
                "appended to the CLI's system prompt",
                "acrescentadas ao prompt de sistema do CLI"
            ),
            InstructionsVia::DeveloperMessage => crate::tr!(
                "appended as a developer message",
                "acrescentadas como mensagem de desenvolvedor"
            ),
            InstructionsVia::FirstMessage => crate::tr!(
                "sent as the 1st message (the agent replies)",
                "enviadas como 1ª mensagem (o agente responde)"
            ),
        }
    }
}

/// Opção com valor que, com certos valores, dispensa confirmações.
#[derive(Debug)]
pub struct ValuedFlag {
    pub names: &'static [&'static str],
    pub values: &'static [&'static str],
}

/// Contrato de integração com um CLI de agente.
pub trait AgentAdapter: Sync {
    fn provider(&self) -> Provider;

    /// Nome do produto, como o fornecedor o chama.
    fn display_name(&self) -> &'static str;

    /// Rótulo curto para abas.
    fn short_name(&self) -> &'static str;

    /// Ícone Unicode (sem depender de Nerd Fonts).
    fn icon(&self) -> &'static str;

    /// Nomes de executável aceitos, em ordem de preferência.
    fn executables(&self) -> &'static [&'static str];

    /// Valores de esforço que a ajuda do CLI lista. Vazio: dependem do
    /// modelo, e o CLT não os confere.
    fn efforts(&self) -> &'static [&'static str];

    /// Apelidos de modelo que o CLI aceita, para os que não listam o
    /// catálogo. Vazio: não há.
    fn model_aliases(&self) -> &'static [&'static str] {
        &[]
    }

    /// Ajustes de permissão que o CLI aceita na linha de comando.
    fn permission_settings(&self) -> &'static [PermissionSetting];

    /// Como as instruções de um perfil chegam ao agente.
    fn instructions_via(&self) -> InstructionsVia;

    /// O que "continuar a última conversa" retoma, segundo a ajuda do CLI.
    fn continue_scope(&self) -> &'static str;

    /// O CLI retoma uma conversa pelo identificador dela
    /// ([`LaunchMode::Resume`]) e o CLT tem como saber esse identificador.
    fn resumes_by_id(&self) -> bool {
        false
    }

    /// Os argumentos escritos pelo usuário no perfil já escolhem qual
    /// conversa o CLI abre (`--continue`, `--resume`, um identificador)?
    /// Então é essa escolha que vale: o CLT não acrescenta a dele, e uma
    /// retomada por esse perfil não é a retomada da conversa de uma aba.
    fn picks_conversation(&self, _user_args: &[String]) -> bool {
        false
    }

    /// O comando do próprio CLI que resume a conversa para liberar
    /// contexto, como a documentação dele o descreve. O CLT não o envia:
    /// só o cita, para o usuário enviar com `//`. `None`: não documentado.
    fn compact_command(&self) -> Option<&'static str> {
        None
    }

    /// Opções de linha de comando para `launch`. Um perfil sem escolhas e
    /// uma conversa nova não produzem opção alguma: o CLI abre como vem.
    fn arguments(&self, launch: &Launch<'_>) -> Vec<String>;

    /// Opções presentes em `args` que dispensam confirmações do usuário ou
    /// o isolamento do CLI.
    fn unattended(&self, args: &[String]) -> Vec<String>;

    // -- modelos e consumo ---------------------------------------------------
    //
    // O que segue tem resposta padrão "o CLI não oferece isto": um adaptador
    // só implementa o que foi conferido no CLI dele.

    /// Argumentos com que o CLI lista os modelos que oferece. `None`: o CLI
    /// não tem como listá-los.
    fn models_query(&self) -> Option<&'static [&'static str]> {
        None
    }

    /// Lê a resposta de [`Self::models_query`].
    fn parse_models(&self, _output: &str) -> Result<Vec<ModelEntry>, String> {
        Err(crate::tr!(
            "this CLI does not list models",
            "este CLI não lista modelos"
        )
        .to_string())
    }

    /// Argumentos com que o CLI informa os limites da assinatura. `None`: o
    /// CLI não tem um comando para isso.
    fn limits_query(&self) -> Option<&'static [&'static str]> {
        None
    }

    /// Lê a resposta de [`Self::limits_query`].
    fn parse_limits(&self, _output: &str) -> Result<Vec<LimitGroup>, String> {
        Err(crate::tr!(
            "this CLI has no command to report limits",
            "este CLI não informa limites por comando"
        )
        .to_string())
    }

    /// O que acrescentar à abertura para acompanhar o consumo da conversa.
    /// `user_args` são os argumentos escritos pelo usuário no perfil: o que
    /// eles já decidem não é sobreposto. `session` é o identificador da
    /// conversa: com [`LaunchMode::Resume`], o da conversa retomada; em uma
    /// conversa nova, um identificador novo (UUID), para os CLIs que aceitam
    /// um escolhido por quem os abre.
    fn track(&self, _mode: LaunchMode, _user_args: &[String], _session: Option<String>) -> Plan {
        Plan::none(crate::tr!(
            "this CLI does not report conversation usage",
            "este CLI não informa o consumo de uma conversa"
        ))
    }

    /// Lê o título do terminal de uma instância aberta com
    /// [`Channel::Title`]. `None`: o título não está no formato pedido.
    fn read_title(&self, _title: &str) -> Option<Reported> {
        None
    }

    /// Onde o CLI guarda os dados dele: a variável de ambiente que muda o
    /// lugar e a pasta padrão, relativa ao diretório pessoal.
    fn data_dir(&self) -> Option<(&'static str, &'static str)> {
        None
    }

    /// O arquivo de sessão de `session` existe em `dir`? `None`: este CLI
    /// não tem um arquivo que o CLT saiba localizar. Uma conversa sem
    /// arquivo não pode ser retomada: o CLI nunca a gravou.
    fn session_exists(&self, _dir: &Path, _session: &str) -> Option<bool> {
        None
    }

    /// O identificador inteiro da sessão de que `prefix` é o começo, quando
    /// o arquivo de sessão o traz no nome.
    fn whole_session(&self, _dir: &Path, _prefix: &str) -> Option<String> {
        None
    }

    /// Lê, do arquivo de sessão que o CLI grava em `dir`, o consumo da
    /// sessão `session`. `Ok(None)`: o arquivo (ainda) não existe.
    fn read_session(
        &self,
        _dir: &Path,
        _session: &str,
        _cursor: &mut Cursor,
    ) -> Result<Option<SessionUsage>, String> {
        Ok(None)
    }
}

/// Um identificador de sessão novo (UUID aleatório), pedido ao sistema.
/// `None` onde o sistema não oferece um.
pub fn fresh_session_id() -> Option<String> {
    let text = std::fs::read_to_string("/proc/sys/kernel/random/uuid").ok()?;
    let id = text.trim().to_lowercase();
    is_session_id(&id, true).then_some(id)
}

/// `text` tem a forma de um identificador de sessão (UUID), inteiro ou só o
/// começo? Só letras hexadecimais e hifens: ele entra em nomes de arquivo.
pub fn is_session_id(text: &str, whole: bool) -> bool {
    let shape = text.chars().all(|c| c.is_ascii_hexdigit() || c == '-');
    let length = if whole {
        text.len() == 36
    } else {
        (8..=36).contains(&text.len())
    };
    shape && length && text.chars().filter(|c| *c == '-').count() <= 4
}

/// Procura em `args` opções que dispensam confirmações: as de `bare` (e
/// qualquer `--dangerously…`), e as de `valued` com um dos valores listados,
/// nas formas `--opção valor`, `--opção=valor`, `-o valor` e `-ovalor`.
pub fn scan_unattended(args: &[String], bare: &[&str], valued: &[ValuedFlag]) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let mut add = |text: String| {
        if !found.contains(&text) {
            found.push(text);
        }
    };
    for (index, arg) in args.iter().enumerate() {
        let name = arg.split('=').next().unwrap_or(arg);
        if name.starts_with("--dangerously") || bare.contains(&name) {
            add(name.to_string());
            continue;
        }
        for flag in valued {
            for option in flag.names {
                let value = option_value(args, index, option);
                if let Some(value) = value.filter(|value| flag.values.contains(value)) {
                    add(format!("{} {value}", flag.names.last().unwrap_or(option)));
                }
            }
        }
    }
    found
}

/// Opções que reduzem confirmações nos argumentos **escritos pelo usuário**
/// em um perfil do provedor `own`.
///
/// Aqui a busca é mais larga do que a do adaptador, porque o campo é livre e
/// o executável do perfil pode ser outro CLI ou um invólucro:
///
/// - valem as regras de todos os provedores, não só as do perfil;
/// - um argumento com espaços (`sh -c 'codex --yolo'`) é examinado também
///   palavra por palavra.
///
/// Prefere-se avisar a mais do que a menos; ainda assim é uma busca por
/// texto, e não vê o que um arquivo de configuração ou um script faz.
pub fn free_args_unattended(own: Provider, args: &[String]) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let mut scan = |args: &[String]| {
        let others = Provider::ALL
            .into_iter()
            .filter(|provider| *provider != own);
        for provider in std::iter::once(own).chain(others) {
            for option in provider.adapter().unattended(args) {
                if !found.contains(&option) {
                    found.push(option);
                }
            }
        }
    };
    scan(args);
    for arg in args {
        let words: Vec<String> = arg
            .split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ';' | '|' | '&'))
            .filter(|word| !word.is_empty())
            .map(String::from)
            .collect();
        if words.len() > 1 {
            scan(&words);
        }
    }
    found
}

/// Valor da opção `option` se ela estiver em `args[index]`, nas grafias que
/// os CLIs aceitam: `--opção valor`, `--opção=valor`, `-o valor`, `-ovalor`
/// e `-o=valor`.
pub fn option_value<'a>(args: &'a [String], index: usize, option: &str) -> Option<&'a str> {
    let arg = args.get(index)?;
    if arg == option {
        return args.get(index + 1).map(String::as_str);
    }
    let rest = arg.strip_prefix(option)?;
    match rest.strip_prefix('=') {
        Some(value) => Some(value),
        // `-ovalor` só existe para opções de uma letra.
        None if !option.starts_with("--") => Some(rest),
        None => None,
    }
}

/// Escreve `text` como uma string básica de TOML (entre aspas duplas).
pub fn toml_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Resultado da detecção de um CLI nesta máquina.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Detected {
    pub provider: Provider,
    /// Caminho do executável, quando encontrado no `PATH`.
    pub executable: Option<PathBuf>,
}

impl Detected {
    pub fn is_available(&self) -> bool {
        self.executable.is_some()
    }
}

/// Detecta todos os provedores usando o `PATH` do processo.
pub fn detect_all() -> Vec<Detected> {
    let path = env::var_os("PATH");
    detect_all_in(path.as_deref())
}

/// Detecta todos os provedores em uma lista de diretórios no formato do `PATH`.
pub fn detect_all_in(path: Option<&OsStr>) -> Vec<Detected> {
    Provider::ALL
        .into_iter()
        .map(|provider| Detected {
            provider,
            executable: find_executable(provider.adapter().executables(), path),
        })
        .collect()
}

/// Procura o primeiro dos `names` que exista e seja executável em `path`.
///
/// Entradas vazias ou relativas do `PATH` são ignoradas: elas dependem do
/// diretório corrente, e o agente nasce em outro (o do chat) — o arquivo
/// encontrado aqui poderia não ser o executado lá.
pub fn find_executable(names: &[&str], path: Option<&OsStr>) -> Option<PathBuf> {
    let path = path?;
    names.iter().find_map(|name| {
        env::split_paths(path)
            .filter(|dir| dir.is_absolute())
            .map(|dir| dir.join(name))
            .find(|candidate| is_executable(candidate))
    })
}

pub(crate) fn is_executable(path: &Path) -> bool {
    path.metadata()
        .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!("clt-agents-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn touch(path: &Path, mode: u32) {
        fs::write(path, "#!/bin/sh\n").unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn detects_only_executable_files() {
        let dir = temp_dir("detect");
        touch(&dir.join("codex"), 0o755);
        touch(&dir.join("claude"), 0o644); // presente, mas não executável
        let detected = detect_all_in(Some(dir.as_os_str()));

        let by = |p: Provider| detected.iter().find(|d| d.provider == p).unwrap();
        assert_eq!(by(Provider::Codex).executable, Some(dir.join("codex")));
        assert!(!by(Provider::Claude).is_available());
        assert!(!by(Provider::Antigravity).is_available());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn earlier_path_entries_win() {
        let first = temp_dir("first");
        let second = temp_dir("second");
        touch(&first.join("agy"), 0o755);
        touch(&second.join("agy"), 0o755);
        let path = env::join_paths([&first, &second]).unwrap();
        assert_eq!(
            find_executable(&["agy"], Some(&path)),
            Some(first.join("agy"))
        );
        fs::remove_dir_all(first).unwrap();
        fs::remove_dir_all(second).unwrap();
    }

    #[test]
    fn missing_path_means_nothing_found() {
        assert_eq!(find_executable(&["codex"], None), None);
    }

    fn launch<'a>(
        mode: LaunchMode,
        permissions: &'a [(String, String)],
        extra_args: &'a [String],
    ) -> Launch<'a> {
        Launch {
            mode,
            resume: None,
            model: Some("modelo-x"),
            effort: Some("high"),
            instructions: Some("Papel: Revisor\n\nDiga \"oi\"."),
            permissions,
            tracking: &[],
            extra_args,
        }
    }

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect()
    }

    #[test]
    fn codex_command_line_uses_only_documented_options() {
        let permissions = pairs(&[("approval", "on-request"), ("sandbox", "read-only")]);
        let extra = ["--search".to_string()];
        let adapter = Provider::Codex.adapter();
        assert_eq!(
            adapter.arguments(&launch(LaunchMode::New, &permissions, &extra)),
            [
                "--model",
                "modelo-x",
                "--config",
                "model_reasoning_effort=\"high\"",
                "--sandbox",
                "read-only",
                "--ask-for-approval",
                "on-request",
                "--config",
                "developer_instructions=\"Papel: Revisor\\n\\nDiga \\\"oi\\\".\"",
                "--search",
            ]
        );
        // Continuar: o subcomando vem antes das opções.
        let args = adapter.arguments(&launch(LaunchMode::ContinueLast, &[], &[]));
        assert_eq!(args[..2], ["resume", "--last"]);
        assert!(args.contains(&"--model".to_string()));
    }

    #[test]
    fn claude_command_line_uses_only_documented_options() {
        let permissions = pairs(&[("mode", "plan")]);
        let extra = ["--name".to_string(), "Revisão".to_string()];
        let adapter = Provider::Claude.adapter();
        assert_eq!(
            adapter.arguments(&launch(LaunchMode::New, &permissions, &extra)),
            [
                "--model=modelo-x",
                "--effort=high",
                "--permission-mode=plan",
                "--append-system-prompt=Papel: Revisor\n\nDiga \"oi\".",
                "--name",
                "Revisão",
            ]
        );
        let args = adapter.arguments(&launch(LaunchMode::ContinueLast, &[], &[]));
        assert_eq!(args[0], "--continue");
    }

    #[test]
    fn antigravity_sends_instructions_as_the_first_message_only_once() {
        let permissions = pairs(&[("sandbox", "ligado"), ("mode", "plan")]);
        let adapter = Provider::Antigravity.adapter();
        assert_eq!(
            adapter.arguments(&launch(LaunchMode::New, &permissions, &[])),
            [
                "--model=modelo-x",
                "--effort=high",
                "--mode=plan",
                "--sandbox",
                "--prompt-interactive=Papel: Revisor\n\nDiga \"oi\".",
            ]
        );
        assert_eq!(adapter.instructions_via(), InstructionsVia::FirstMessage);
        // Ao continuar, as instruções já estão na conversa.
        assert_eq!(
            adapter.arguments(&launch(LaunchMode::ContinueLast, &[], &[])),
            ["--continue", "--model=modelo-x", "--effort=high"]
        );
    }

    #[test]
    fn permission_choices_agree_with_the_detection_of_unattended_options() {
        for provider in Provider::ALL {
            let adapter = provider.adapter();
            for setting in adapter.permission_settings() {
                assert!(!setting.choices.is_empty(), "{}", setting.key);
                for choice in setting.choices {
                    let permissions = pairs(&[(setting.key, choice.value)]);
                    let args = adapter.arguments(&Launch {
                        mode: LaunchMode::New,
                        resume: None,
                        model: None,
                        effort: None,
                        instructions: None,
                        permissions: &permissions,
                        tracking: &[],
                        extra_args: &[],
                    });
                    assert!(!args.is_empty(), "{provider:?} {}", choice.value);
                    assert_eq!(
                        !adapter.unattended(&args).is_empty(),
                        choice.unattended,
                        "{provider:?} {}={}",
                        setting.key,
                        choice.value
                    );
                }
            }
        }
    }

    #[test]
    fn free_arguments_are_checked_against_every_cli() {
        let free = |own: Provider, args: &[&str]| {
            let args: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
            free_args_unattended(own, &args)
        };
        // O executável de um perfil pode ser outro CLI: valem as regras de
        // todos, com as do provedor do perfil primeiro.
        assert_eq!(
            free(
                Provider::Claude,
                &["-a", "never", "-s", "danger-full-access"]
            ),
            ["--ask-for-approval never", "--sandbox danger-full-access"]
        );
        assert_eq!(
            free(
                Provider::Codex,
                &["--permission-mode", "bypassPermissions", "--yolo"]
            ),
            ["--yolo", "--permission-mode bypassPermissions"]
        );
        // Um invólucro: o comando vai inteiro em um argumento só.
        assert_eq!(
            free(
                Provider::Claude,
                &["-c", "exec claude --dangerously-skip-permissions"]
            ),
            ["--dangerously-skip-permissions"]
        );
        assert_eq!(
            free(Provider::Codex, &["-c", "codex -a never; echo fim"]),
            ["--ask-for-approval never"]
        );
        // Sem nada disso, nada é apontado.
        assert!(free(Provider::Codex, &["--add-dir", "../lib comum", "-m", "x"]).is_empty());
        assert!(free(Provider::Claude, &[]).is_empty());
    }

    #[test]
    fn relative_path_entries_are_not_searched() {
        let dir = temp_dir("relative");
        let file = dir.join("agente-de-teste");
        touch(&file, 0o755);
        assert_eq!(
            find_executable(&["agente-de-teste"], Some(dir.as_os_str())),
            Some(file)
        );
        // Entradas vazias e relativas dependem do diretório corrente, que
        // não é o do agente: são ignoradas.
        for path in ["", ".", ":", "bin:.", "./bin::relativo"] {
            assert_eq!(
                find_executable(&["agente-de-teste", "sh"], Some(OsStr::new(path))),
                None,
                "{path:?}"
            );
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn unattended_options_are_found_in_every_spelling() {
        let scan = |provider: Provider, args: &[&str]| {
            let args: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
            provider.adapter().unattended(&args)
        };
        assert_eq!(
            scan(Provider::Codex, &["-a", "never"]),
            ["--ask-for-approval never"]
        );
        assert_eq!(
            scan(Provider::Codex, &["-anever"]),
            ["--ask-for-approval never"]
        );
        assert_eq!(
            scan(
                Provider::Codex,
                &["--ask-for-approval=never", "-a", "never"]
            ),
            ["--ask-for-approval never"]
        );
        assert_eq!(
            scan(
                Provider::Codex,
                &["-s", "danger-full-access", "--approve-for-me"]
            ),
            ["--sandbox danger-full-access", "--approve-for-me"]
        );
        // As mesmas escolhas escritas como chaves de configuração, com as
        // aspas e os espaços que o TOML admite.
        for value in [
            "approval_policy=never",
            "approval_policy=\"never\"",
            "approval_policy='never'",
            "approval_policy = \"never\"",
            " approval_policy= never ",
        ] {
            for args in [
                vec!["-c", value],
                vec!["--config", value],
                vec!["resume", "--last", "-c", value],
            ] {
                assert_eq!(
                    scan(Provider::Codex, &args),
                    ["--config approval_policy=never"],
                    "{args:?}"
                );
            }
            let joined = [format!("--config={value}"), format!("-c{value}")];
            for arg in &joined {
                assert_eq!(
                    scan(Provider::Codex, &[arg.as_str()]),
                    ["--config approval_policy=never"],
                    "{arg:?}"
                );
            }
        }
        assert_eq!(
            scan(
                Provider::Codex,
                &["-c", "sandbox_mode=\"danger-full-access\""]
            ),
            ["--config sandbox_mode=danger-full-access"]
        );
        // Dentro de um perfil do próprio Codex a chave também conta: é
        // melhor avisar a mais do que a menos.
        assert_eq!(
            scan(
                Provider::Codex,
                &["-c", "profiles.solto.approval_policy=never"]
            ),
            ["--config profiles.solto.approval_policy=never"]
        );
        // Outras chaves, e os valores que mantêm as confirmações, não.
        assert!(
            scan(
                Provider::Codex,
                &[
                    "-c",
                    "approval_policy=on-request",
                    "-c",
                    "sandbox_mode=read-only",
                    "-c",
                    "model_reasoning_effort=\"high\"",
                    "-c",
                    "developer_instructions=\"approval_policy=never\"",
                ]
            )
            .is_empty()
        );
        assert_eq!(
            scan(
                Provider::Codex,
                &["--dangerously-bypass-approvals-and-sandbox"]
            ),
            ["--dangerously-bypass-approvals-and-sandbox"]
        );
        assert_eq!(
            scan(
                Provider::Claude,
                &["--permission-mode", "bypassPermissions"]
            ),
            ["--permission-mode bypassPermissions"]
        );
        assert_eq!(
            scan(Provider::Antigravity, &["--dangerously-skip-permissions"]),
            ["--dangerously-skip-permissions"]
        );
        // Qualquer opção "--dangerously…" conta, mesmo uma que o CLT não conhece.
        assert_eq!(
            scan(Provider::Claude, &["--dangerously-algo-novo=1"]),
            ["--dangerously-algo-novo"]
        );
        // Apelidos que a ajuda do Codex não lista (estão no código-fonte).
        assert_eq!(
            scan(Provider::Codex, &["--yolo", "--not-so-yolo"]),
            ["--yolo", "--not-so-yolo"]
        );
        assert_eq!(
            scan(
                Provider::Codex,
                &["-c", "approvals_reviewer=\"auto_review\""]
            ),
            ["--config approvals_reviewer=auto_review"]
        );
        // Claude Code: ferramentas pré-aprovadas e configurações em JSON.
        assert_eq!(
            scan(Provider::Claude, &["--allowedTools", "Bash(*) Edit"]),
            ["--allowedTools"]
        );
        assert_eq!(
            scan(Provider::Claude, &["--allowed-tools=Edit"]),
            ["--allowed-tools"]
        );
        assert_eq!(
            scan(
                Provider::Claude,
                &[
                    "--settings",
                    "{ \"permissions\": { \"defaultMode\": \"bypassPermissions\", \"allow\": [\"Bash\"] } }"
                ]
            ),
            [
                "--settings defaultMode bypassPermissions",
                "--settings permissions.allow"
            ]
        );
        assert!(
            scan(
                Provider::Claude,
                &[
                    "--settings={\"permissions\":{\"defaultMode\":\"plan\",\"allow\":[]}}",
                    "--settings",
                    "/caminho/de/um/arquivo.json",
                    "--disallowedTools",
                    "Bash"
                ]
            )
            .is_empty()
        );
        // O Antigravity aceita as opções longas com um traço só.
        assert_eq!(
            scan(
                Provider::Antigravity,
                &[
                    "-dangerously-skip-permissions",
                    "-mode=auto",
                    "-mode",
                    "accept-edits"
                ]
            ),
            [
                "--dangerously-skip-permissions",
                "--mode auto",
                "--mode accept-edits"
            ]
        );
        assert!(scan(Provider::Antigravity, &["-mode=plan", "-c", "-r", "abc"]).is_empty());
        // O que mantém as confirmações não é apontado.
        assert!(scan(Provider::Codex, &["-a", "on-request", "-s", "read-only"]).is_empty());
        assert!(
            scan(
                Provider::Claude,
                &["--permission-mode=plan", "--add-dir", "x"]
            )
            .is_empty()
        );
    }

    #[test]
    fn toml_strings_escape_what_would_end_or_break_them() {
        assert_eq!(toml_string("high"), "\"high\"");
        assert_eq!(
            toml_string("a \"b\" \\ c\nd\te\r\u{1b}\u{7f}é"),
            "\"a \\\"b\\\" \\\\ c\\nd\\te\\r\\u001B\\u007Fé\""
        );
    }

    fn words(list: &[&str]) -> Vec<String> {
        list.iter().map(|word| word.to_string()).collect()
    }

    const SESSION: &str = "b3a3eca0-b8ac-44be-a1b0-d7e4e88a1c20";

    #[test]
    fn codex_is_asked_for_the_title_unless_the_profile_sets_its_own() {
        let codex = Provider::Codex.adapter();
        for mode in [LaunchMode::New, LaunchMode::ContinueLast] {
            let plan = codex.track(mode, &[], None);
            assert_eq!(plan.args.len(), 2, "{plan:?}");
            assert_eq!(plan.args[0], "--config");
            assert!(plan.args[1].starts_with("tui.terminal_title=["), "{plan:?}");
            assert_eq!(plan.tracking.channel, usage::Channel::Title);
            // O identificador só é conhecido quando o Codex o escreve.
            assert_eq!(plan.tracking.session, None);
        }

        // O perfil que define o próprio título fica com ele, em qualquer
        // das formas de escrever a opção.
        for own in [
            &["-c", "tui.terminal_title=[\"model\"]"][..],
            &["--config", "tui.terminal_title=[]"],
            &["--config=tui.terminal_title=[\"thread-title\"]"],
        ] {
            let plan = codex.track(LaunchMode::New, &words(own), None);
            assert!(plan.args.is_empty(), "{own:?}: {plan:?}");
            let why = plan.tracking.why_not().expect("sem acompanhamento");
            assert!(why.contains("tui.terminal_title"), "{why}");
        }
    }

    #[test]
    fn claude_code_gets_a_session_id_only_in_a_new_conversation() {
        let claude = Provider::Claude.adapter();
        let fresh = || Some(SESSION.to_string());

        let plan = claude.track(LaunchMode::New, &[], fresh());
        assert_eq!(plan.args, vec![format!("--session-id={SESSION}")]);
        assert_eq!(plan.tracking.channel, usage::Channel::SessionFile);
        assert_eq!(plan.tracking.session.as_deref(), Some(SESSION));
        assert!(plan.tracking.session_whole);

        // Quem escolhe a conversa é o CLI: nada é acrescentado, e o motivo
        // do N/D é dito.
        let chosen_by_the_cli: [(LaunchMode, &[&str]); 6] = [
            (LaunchMode::ContinueLast, &[]),
            (LaunchMode::New, &["--continue"]),
            (LaunchMode::New, &["-c"]),
            (LaunchMode::New, &["--resume", SESSION]),
            (LaunchMode::New, &["-r"]),
            (LaunchMode::New, &["--fork-session"]),
        ];
        for (mode, args) in chosen_by_the_cli {
            let plan = claude.track(mode, &words(args), fresh());
            assert!(plan.args.is_empty(), "{args:?}: {plan:?}");
            assert_eq!(plan.tracking.session, None, "{args:?}");
            let why = plan.tracking.why_not().expect("sem acompanhamento");
            assert!(why.contains("conversa retomada"), "{why}");
        }
        let plan = claude.track(
            LaunchMode::New,
            &words(&[&format!("--resume={SESSION}")]),
            fresh(),
        );
        assert!(
            plan.args.is_empty() && plan.tracking.why_not().is_some(),
            "{plan:?}"
        );
    }

    #[test]
    fn a_session_id_from_the_profile_is_the_one_used_and_must_be_one() {
        let claude = Provider::Claude.adapter();
        let other = "0f0e0d0c-0b0a-4908-8706-050403020100";
        for own in [
            words(&["--session-id", other]),
            words(&[&format!("--session-id={other}")]),
        ] {
            let plan = claude.track(LaunchMode::New, &own, Some(SESSION.to_string()));
            // Nada é acrescentado: a opção do perfil já está na linha.
            assert!(plan.args.is_empty(), "{plan:?}");
            assert_eq!(plan.tracking.session.as_deref(), Some(other));
        }

        // O que não tem a forma de um identificador nunca vira nome de
        // arquivo — nem o do perfil, nem o que o sistema entregou.
        for bad in [
            "../../etc/passwd",
            "abc",
            "",
            "b3a3eca0-b8ac-44be-a1b0-d7e4e88a1c2/",
        ] {
            let plan = claude.track(LaunchMode::New, &words(&["--session-id", bad]), None);
            assert!(plan.args.is_empty(), "{bad:?}: {plan:?}");
            assert_eq!(plan.tracking.session, None, "{bad:?}");
            assert!(plan.tracking.why_not().is_some(), "{bad:?}");
            let plan = claude.track(LaunchMode::New, &[], Some(bad.to_string()));
            assert!(plan.args.is_empty(), "{bad:?}: {plan:?}");
            assert_eq!(plan.tracking.session, None, "{bad:?}");
        }

        // Sem identificador novo e sem o do perfil, não há o que acompanhar.
        let plan = claude.track(LaunchMode::New, &[], None);
        assert!(
            plan.args.is_empty() && plan.tracking.why_not().is_some(),
            "{plan:?}"
        );
    }

    #[test]
    fn antigravity_is_opened_as_the_profile_asks_and_says_why_nothing_is_known() {
        let agy = Provider::Antigravity.adapter();
        for mode in [LaunchMode::New, LaunchMode::ContinueLast] {
            let plan = agy.track(mode, &[], Some(SESSION.to_string()));
            assert!(plan.args.is_empty(), "{plan:?}");
            assert!(
                plan.tracking
                    .why_not()
                    .is_some_and(|why| why.contains("não informa"))
            );
        }
        assert!(agy.read_title("Gemini | high | 10% | 1K in").is_none());
    }

    #[test]
    fn a_fresh_session_id_has_the_shape_the_clis_accept() {
        let Some(id) = fresh_session_id() else {
            // Sem a fonte do sistema não há identificador, e a aba fica N/D.
            return;
        };
        assert!(is_session_id(&id, true), "{id}");
        assert_eq!(id.len(), 36);
        assert_eq!(id.matches('-').count(), 4);
        assert_ne!(fresh_session_id().as_deref(), Some(id.as_str()));

        assert!(is_session_id("01a2be76-daf6-7cd3-8b04-b1322", false));
        assert!(!is_session_id("01a2be76-daf6-7cd3-8b04-b1322", true));
        assert!(!is_session_id("01a2be7", false));
        assert!(!is_session_id("01a2be76/../../x", false));
        assert!(!is_session_id(
            "01a2be76-daf6-7cd3-8b04-b1322a445aac.",
            false
        ));
    }

    /// `launch`, retomando a conversa `id`.
    fn resuming<'a>(id: &'a str, extra_args: &'a [String]) -> Launch<'a> {
        Launch {
            resume: Some(id),
            ..launch(LaunchMode::Resume, &[], extra_args)
        }
    }

    #[test]
    fn a_saved_conversation_is_resumed_by_its_id_where_the_cli_takes_one() {
        // Codex: o identificador é o argumento do subcomando, antes das
        // opções.
        let codex = Provider::Codex.adapter();
        assert!(codex.resumes_by_id());
        let args = codex.arguments(&resuming(SESSION, &[]));
        assert_eq!(args[..3], ["resume", SESSION, "--model"]);
        assert!(!args.contains(&"--last".to_string()));

        // Claude Code: `--resume=<id>`, em um argumento só.
        let claude = Provider::Claude.adapter();
        assert!(claude.resumes_by_id());
        let args = claude.arguments(&resuming(SESSION, &[]));
        assert_eq!(
            args[..2],
            [
                format!("--resume={SESSION}"),
                "--model=modelo-x".to_string()
            ]
        );
        assert!(!args.contains(&"--continue".to_string()));

        // Antigravity: o CLT não sabe o identificador de cada conversa, e
        // não inventa um pedido: a linha é a de uma conversa nova.
        let agy = Provider::Antigravity.adapter();
        assert!(!agy.resumes_by_id());
        assert_eq!(
            agy.arguments(&resuming(SESSION, &[])),
            agy.arguments(&launch(LaunchMode::New, &[], &[]))
        );
    }

    #[test]
    fn what_is_not_a_session_id_never_reaches_the_command_line() {
        for bad in [
            "",
            "abc",
            "--last",
            "../../etc/passwd",
            "b3a3eca0-b8ac-44be-a1b0-d7e4e88a1c2;",
            // O começo de um identificador não serve para retomar.
            &SESSION[..29],
        ] {
            for provider in [Provider::Codex, Provider::Claude] {
                let adapter = provider.adapter();
                assert_eq!(
                    adapter.arguments(&resuming(bad, &[])),
                    adapter.arguments(&launch(LaunchMode::New, &[], &[])),
                    "{provider:?} {bad:?}"
                );
            }
        }
        // Retomar sem identificador também é só uma conversa nova.
        for provider in Provider::ALL {
            let adapter = provider.adapter();
            assert_eq!(
                adapter.arguments(&launch(LaunchMode::Resume, &[], &[])),
                adapter.arguments(&launch(LaunchMode::New, &[], &[])),
                "{provider:?}"
            );
        }
    }

    #[test]
    fn a_profile_that_already_picks_the_conversation_keeps_its_choice() {
        let claude = Provider::Claude.adapter();
        let other = "0f0e0d0c-0b0a-4908-8706-050403020100";
        for own in [
            words(&["--continue"]),
            words(&["-r"]),
            words(&["--resume", other]),
            words(&[&format!("--resume={other}")]),
            words(&["--fork-session"]),
            words(&["--session-id", other]),
            words(&[&format!("--session-id={other}")]),
        ] {
            let args = claude.arguments(&resuming(SESSION, &own));
            assert!(
                !args.iter().any(|arg| arg.contains(SESSION)),
                "{own:?}: {args:?}"
            );
            // O que o perfil escreveu segue como está.
            assert!(args.ends_with(&own), "{own:?}: {args:?}");
            // E quem pergunta fica sabendo: a retomada por esse perfil não
            // é a da conversa de uma aba.
            assert!(claude.picks_conversation(&own), "{own:?}");
        }
        // Outras opções não escolhem conversa nenhuma.
        for plain in [
            words(&[]),
            words(&["--verbose"]),
            words(&["--model", "sonnet"]),
            words(&["--add-dir", "/tmp/continue"]),
        ] {
            assert!(!claude.picks_conversation(&plain), "{plain:?}");
        }
        // Nos outros CLIs o CLT não conhece opção que escolha a conversa:
        // a resposta é sempre não.
        for provider in [Provider::Codex, Provider::Antigravity] {
            assert!(
                !provider
                    .adapter()
                    .picks_conversation(&words(&["--continue"]))
            );
        }
    }

    #[test]
    fn a_resumed_conversation_is_tracked_by_the_id_it_was_resumed_with() {
        let resumed = || Some(SESSION.to_string());

        // Codex: o título continua sendo pedido, e o identificador já é
        // conhecido antes de ele chegar.
        let codex = Provider::Codex.adapter();
        let plan = codex.track(LaunchMode::Resume, &[], resumed());
        assert_eq!(plan.args.len(), 2);
        assert_eq!(plan.tracking.channel, usage::Channel::Title);
        assert_eq!(plan.tracking.session.as_deref(), Some(SESSION));
        assert!(plan.tracking.session_whole);
        // Com o título definido pelo perfil não há consumo a ler, mas a
        // conversa continua conhecida — para ser retomada de novo.
        let own = words(&["-c", "tui.terminal_title=[\"model\"]"]);
        let plan = codex.track(LaunchMode::Resume, &own, resumed());
        assert!(plan.args.is_empty());
        assert!(plan.tracking.why_not().is_some());
        assert_eq!(plan.tracking.session.as_deref(), Some(SESSION));
        assert!(plan.tracking.session_whole);
        // Fora de uma retomada, um identificador entregue não é usado.
        for mode in [LaunchMode::New, LaunchMode::ContinueLast] {
            assert_eq!(codex.track(mode, &[], resumed()).tracking.session, None);
        }
        assert_eq!(
            codex
                .track(LaunchMode::Resume, &[], Some("abc".to_string()))
                .tracking
                .session,
            None
        );

        // Claude Code: nada é acrescentado (o `--resume` vem dos argumentos
        // da abertura), e o transcrito lido é o da conversa retomada.
        let claude = Provider::Claude.adapter();
        let plan = claude.track(LaunchMode::Resume, &[], resumed());
        assert!(plan.args.is_empty(), "{plan:?}");
        assert_eq!(plan.tracking.channel, usage::Channel::SessionFile);
        assert_eq!(plan.tracking.session.as_deref(), Some(SESSION));
        assert!(plan.tracking.session_whole);
        for bad in [
            None,
            Some("abc".to_string()),
            Some(SESSION[..29].to_string()),
        ] {
            let plan = claude.track(LaunchMode::Resume, &[], bad.clone());
            assert!(plan.args.is_empty(), "{bad:?}");
            assert_eq!(plan.tracking.session, None, "{bad:?}");
            assert!(plan.tracking.why_not().is_some(), "{bad:?}");
        }
        // O perfil escolhe a conversa: o CLT não sabe qual foi aberta.
        let plan = claude.track(LaunchMode::Resume, &words(&["--continue"]), resumed());
        assert_eq!(plan.tracking.session, None);
        // O perfil escolhe o identificador: é o dele que é acompanhado, e o
        // da retomada não entra na linha de comando.
        let other = "0f0e0d0c-0b0a-4908-8706-050403020100";
        let own = words(&["--session-id", other]);
        let plan = claude.track(LaunchMode::Resume, &own, resumed());
        assert!(plan.args.is_empty(), "{plan:?}");
        assert_eq!(plan.tracking.session.as_deref(), Some(other));

        // Antigravity: não há o que acompanhar, retomando ou não.
        let agy = Provider::Antigravity.adapter();
        let plan = agy.track(LaunchMode::Resume, &[], resumed());
        assert!(plan.args.is_empty());
        assert_eq!(plan.tracking.session, None);
    }

    #[test]
    fn launch_modes_have_stable_names() {
        for mode in [
            LaunchMode::New,
            LaunchMode::ContinueLast,
            LaunchMode::Resume,
        ] {
            assert_eq!(LaunchMode::from_key(mode.key()), Some(mode));
        }
        assert_eq!(LaunchMode::from_key("outro"), None);
    }

    #[test]
    fn providers_have_stable_keys() {
        for provider in Provider::ALL {
            assert_eq!(Provider::from_key(provider.key()), Some(provider));
        }
        assert_eq!(Provider::from_key("outro"), None);
    }

    #[test]
    fn every_provider_has_distinct_identity() {
        let icons: Vec<_> = Provider::ALL.iter().map(|p| p.adapter().icon()).collect();
        let names: Vec<_> = Provider::ALL
            .iter()
            .map(|p| p.adapter().short_name())
            .collect();
        for list in [icons, names] {
            let mut unique = list.clone();
            unique.sort_unstable();
            unique.dedup();
            assert_eq!(unique.len(), list.len());
        }
        for provider in Provider::ALL {
            assert_eq!(provider.adapter().provider(), provider);
        }
    }
}
