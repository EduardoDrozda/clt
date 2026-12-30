//! Configurações do CLT.
//!
//! Cada configuração tem um valor padrão e pode ser definida em três
//! lugares. Vale o primeiro que a definir, nesta ordem:
//!
//! 1. a linha de comando, só para aquela execução (`--scrollback`,
//!    `--no-mouse`, `--log-level`);
//! 2. o arquivo `config.toml` da pasta de dados (`~/.clt/config.toml`),
//!    escrito à mão pelo usuário. O CLT só o lê — nunca o cria nem o altera;
//! 3. o banco de dados, onde fica o que foi mudado de dentro do CLT com
//!    `/settings <chave> <valor>`.
//!
//! O arquivo vem antes do banco de propósito: o que está escrito nele não é
//! mudado por baixo. `/settings` recusa uma chave que o arquivo define e diz
//! onde ela está; assim nenhum dos dois lugares esconde o outro.
//!
//! Um arquivo com erro não impede o CLT de abrir: o que não pôde ser lido
//! fica de fora, vale o resto, e cada problema é guardado para ser mostrado
//! (`/settings` e um aviso ao iniciar).
//!
//! Domínio puro: nada aqui conhece a interface, o banco ou os terminais.

use std::collections::HashMap;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::time::Duration;

/// Tamanho máximo do `config.toml`. Um arquivo maior não é de configuração.
pub const MAX_FILE_BYTES: u64 = 256 * 1024;

/// Uma configuração.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Scrollback,
    Mouse,
    Sidebar,
    SidebarWidth,
    SidebarSide,
    Theme,
    Language,
    Blink,
    SubmitPause,
    ReactionTimeout,
    PromptHistory,
    MemoryNotice,
    TeamParallel,
    TeamTaskMinutes,
    TeamUnattended,
    LogLevel,
}

/// O valor de uma configuração.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Value {
    Bool(bool),
    Int(i64),
    /// Uma das opções de [`Kind::Choice`].
    Choice(&'static str),
}

/// Que valores uma configuração aceita.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Bool,
    Int {
        min: i64,
        max: i64,
        /// Unidade, para exibir (`linhas`, `ms`, `colunas`).
        unit: crate::i18n::Text,
        /// O que o zero quer dizer, quando ele não é uma quantidade.
        zero: Option<crate::i18n::Text>,
    },
    Choice(&'static [&'static str]),
}

/// Quando uma mudança passa a valer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Applies {
    /// Na hora.
    Now,
    /// Nos terminais abertos depois da mudança.
    NewTerminals,
    /// Na próxima vez que o CLT for aberto.
    Restart,
    /// Na próxima execução de um plano de equipe.
    NextRun,
}

impl Applies {
    pub fn describe(self) -> &'static str {
        match self {
            Applies::Now => crate::tr!("applies now", "vale na hora"),
            Applies::NewTerminals => crate::tr!(
                "applies to new terminals",
                "vale nos próximos terminais abertos"
            ),
            Applies::Restart => crate::tr!("applies when CLT restarts", "vale ao reabrir o CLT"),
            Applies::NextRun => {
                crate::tr!("applies on the next /team run", "vale no próximo /team run")
            }
        }
    }
}

/// De onde vem o valor em uso de uma configuração.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Default,
    /// `config.toml`.
    File,
    /// O banco de dados: mudada de dentro do CLT.
    Stored,
    /// A linha de comando, só nesta execução.
    CommandLine,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Source::Default => crate::tr!("default", "padrão"),
            Source::File => "config.toml",
            Source::Stored => crate::tr!("set in CLT", "definido no CLT"),
            Source::CommandLine => crate::tr!("command line", "linha de comando"),
        }
    }
}

/// A descrição de uma configuração.
#[derive(Clone, Copy, Debug)]
pub struct Spec {
    pub key: Key,
    /// Nome completo: a tabela e a chave do `config.toml`, com um ponto.
    pub name: &'static str,
    pub kind: Kind,
    pub default: Value,
    pub summary: crate::i18n::Text,
    pub applies: Applies,
}

/// Níveis de log, do mais calado ao mais falante.
pub const LOG_LEVELS: &[&str] = &["error", "warn", "info", "debug", "trace"];

/// Os temas de cores da interface. O primeiro é o de fábrica.
pub const THEMES: &[&str] = &["clt", "roxo", "verde", "azul", "dracula"];

/// De que lado a barra lateral fica.
pub const SIDES: &[&str] = &["esquerda", "direita"];

/// Nome, no banco, do perfil aberto quando nenhum é escolhido. Não é uma
/// [`Key`]: o valor é o número de um perfil, e não uma opção fixa.
pub const DEFAULT_AGENT: &str = "agents.default";

/// O valor que apaga uma configuração guardada: volta a valer o padrão.
pub const DEFAULT_WORD: &str = "padrão";

/// A mesma palavra no idioma em uso, para mostrar (`default` também é aceita).
pub fn default_word() -> &'static str {
    crate::tr!("default", DEFAULT_WORD)
}

/// Os valores guardados em português e como aparecem em inglês.
const ENGLISH_CHOICES: &[(&str, &str)] = &[
    ("esquerda", "left"),
    ("direita", "right"),
    ("roxo", "purple"),
    ("verde", "green"),
    ("azul", "blue"),
];

/// Um valor de escolha, no idioma em uso.
fn choice_name(stored: &'static str) -> &'static str {
    let english = ENGLISH_CHOICES
        .iter()
        .find(|(known, _)| *known == stored)
        .map_or(stored, |(_, english)| *english);
    crate::tr!(english, stored)
}

const SPECS: &[Spec] = &[
    Spec {
        key: Key::Scrollback,
        name: "terminal.scrollback",
        kind: Kind::Int {
            min: 0,
            max: 100_000,
            unit: crate::tx!("lines", "linhas"),
            zero: None,
        },
        default: Value::Int(2_000),
        summary: crate::tx!(
            "Lines of screen history kept per terminal",
            "Linhas de histórico de tela guardadas por terminal"
        ),
        applies: Applies::NewTerminals,
    },
    Spec {
        key: Key::Mouse,
        name: "interface.mouse",
        kind: Kind::Bool,
        default: Value::Bool(true),
        summary: crate::tx!(
            "Capture the mouse (off: your terminal's selection works)",
            "Capturar o mouse (sem isso, vale a seleção do seu terminal)"
        ),
        applies: Applies::Restart,
    },
    Spec {
        key: Key::Sidebar,
        name: "interface.sidebar",
        kind: Kind::Bool,
        default: Value::Bool(true),
        summary: crate::tx!("Show the sidebar", "Mostrar a barra lateral"),
        applies: Applies::Now,
    },
    Spec {
        key: Key::SidebarWidth,
        name: "interface.sidebar_width",
        kind: Kind::Int {
            min: 0,
            max: 60,
            unit: crate::tx!("columns", "colunas"),
            zero: Some(crate::tx!("automatic", "automática")),
        },
        default: Value::Int(0),
        summary: crate::tx!(
            "Sidebar width (0: automatic; from 12 to half the window)",
            "Largura da barra lateral (0: automática; de 12 a metade da janela)"
        ),
        applies: Applies::Now,
    },
    Spec {
        key: Key::SidebarSide,
        name: "interface.sidebar_side",
        kind: Kind::Choice(SIDES),
        default: Value::Choice("esquerda"),
        summary: crate::tx!(
            "Side of the window where the sidebar sits",
            "Lado da janela em que a barra lateral fica"
        ),
        applies: Applies::Now,
    },
    Spec {
        key: Key::Theme,
        name: "interface.theme",
        kind: Kind::Choice(THEMES),
        default: Value::Choice("clt"),
        summary: crate::tx!("Interface color theme", "Tema de cores da interface"),
        applies: Applies::Now,
    },
    Spec {
        key: Key::Language,
        name: "interface.language",
        kind: Kind::Choice(crate::i18n::CODES),
        default: Value::Choice("en"),
        summary: crate::tx!(
            "Language of CLT's text (commands do not change)",
            "Idioma do que o CLT escreve (os comandos não mudam)"
        ),
        applies: Applies::Now,
    },
    Spec {
        key: Key::Blink,
        name: "interface.blink",
        kind: Kind::Bool,
        default: Value::Bool(true),
        summary: crate::tx!(
            "Blink the indicators of who is waiting for you",
            "Piscar os indicadores de quem espera você"
        ),
        applies: Applies::Now,
    },
    Spec {
        key: Key::SubmitPause,
        name: "prompt.submit_pause_ms",
        kind: Kind::Int {
            min: 0,
            max: 5_000,
            unit: crate::tx!("ms", "ms"),
            zero: None,
        },
        default: Value::Int(150),
        summary: crate::tx!(
            "Pause between a prompt's text and the Enter that sends it",
            "Pausa entre o texto de um prompt e o Enter que o envia"
        ),
        applies: Applies::NewTerminals,
    },
    Spec {
        key: Key::ReactionTimeout,
        name: "prompt.reaction_timeout_ms",
        // O mínimo não é zero: zero desligaria a conferência que impede o
        // Enter de um prompt de confirmar um diálogo do agente.
        kind: Kind::Int {
            min: 200,
            max: 10_000,
            unit: crate::tx!("ms", "ms"),
            zero: None,
        },
        default: Value::Int(1_000),
        summary: crate::tx!(
            "Time for the agent to react before Enter (no reaction, no send)",
            "Prazo para o agente reagir ao texto antes do Enter (sem reação, não envia)"
        ),
        applies: Applies::NewTerminals,
    },
    Spec {
        key: Key::PromptHistory,
        name: "history.prompts",
        kind: Kind::Bool,
        default: Value::Bool(true),
        summary: crate::tx!(
            "Save each chat's prompt history and draft to disk",
            "Guardar em disco o histórico de prompts e o rascunho de cada chat"
        ),
        applies: Applies::Now,
    },
    Spec {
        key: Key::MemoryNotice,
        name: "memory.notice",
        kind: Kind::Bool,
        default: Value::Bool(true),
        summary: crate::tx!(
            "Tell each agent, on opening, where the project memory is",
            "Avisar cada agente, ao abri-lo, de onde está a memória do projeto"
        ),
        applies: Applies::NewTerminals,
    },
    Spec {
        key: Key::TeamParallel,
        name: "team.parallel",
        kind: Kind::Int {
            min: 1,
            max: 8,
            unit: crate::tx!("agents", "agentes"),
            zero: None,
        },
        default: Value::Int(2),
        summary: crate::tx!(
            "How many agents a team plan keeps open at once",
            "Quantos agentes um plano de equipe mantém abertos ao mesmo tempo"
        ),
        applies: Applies::NextRun,
    },
    Spec {
        key: Key::TeamTaskMinutes,
        name: "team.task_minutes",
        kind: Kind::Int {
            min: 0,
            max: 1_440,
            unit: crate::tx!("min", "min"),
            zero: Some(crate::tx!("no limit", "sem limite")),
        },
        default: Value::Int(60),
        summary: crate::tx!(
            "Working time per task before its agent is closed",
            "Tempo de trabalho de cada tarefa antes de o agente dela ser encerrado"
        ),
        applies: Applies::NextRun,
    },
    Spec {
        key: Key::TeamUnattended,
        name: "team.unattended",
        kind: Kind::Bool,
        default: Value::Bool(false),
        summary: crate::tx!(
            "Allow, in a plan, profiles that skip the agent's confirmations",
            "Aceitar, em um plano, perfis que dispensam as confirmações do agente"
        ),
        applies: Applies::NextRun,
    },
    Spec {
        key: Key::LogLevel,
        name: "log.level",
        kind: Kind::Choice(LOG_LEVELS),
        default: Value::Choice("info"),
        summary: crate::tx!(
            "Level of the log written to logs/clt.log",
            "Nível do log gravado em logs/clt.log"
        ),
        applies: Applies::Restart,
    },
];

impl Key {
    /// Todas as configurações, na ordem em que são listadas.
    pub fn all() -> impl Iterator<Item = Key> {
        SPECS.iter().map(|spec| spec.key)
    }

    pub fn spec(self) -> &'static Spec {
        // A tabela tem uma linha para cada chave (conferido nos testes).
        SPECS
            .iter()
            .find(|spec| spec.key == self)
            .unwrap_or(&SPECS[0])
    }

    /// A chave de nome `name` (`terminal.scrollback`).
    pub fn named(name: &str) -> Option<Key> {
        let mut wanted = name.trim().to_lowercase();
        // O tema tem um nome curto: é a configuração que mais se troca.
        if wanted == "theme" {
            wanted = "interface.theme".to_string();
        }
        SPECS
            .iter()
            .find(|spec| spec.name == wanted)
            .map(|spec| spec.key)
    }

    pub fn name(self) -> &'static str {
        self.spec().name
    }
}

impl Spec {
    /// Lê um valor escrito pelo usuário (ou guardado no banco).
    pub fn parse(&self, text: &str) -> Result<Value, String> {
        let text = text.trim();
        match self.kind {
            Kind::Bool => match text.to_lowercase().as_str() {
                "sim" | "yes" | "true" | "on" | "ligado" | "1" => Ok(Value::Bool(true)),
                "não" | "nao" | "no" | "false" | "off" | "desligado" | "0" => {
                    Ok(Value::Bool(false))
                }
                _ => Err(crate::trf!(
                    "{}: type yes or no",
                    "{}: escreva sim ou não",
                    self.name
                )),
            },
            Kind::Int { .. } => {
                let number = text.parse::<i64>().map_err(|_| {
                    crate::trf!(
                        "{}: type a whole number",
                        "{}: escreva um número inteiro",
                        self.name
                    )
                })?;
                self.checked(Value::Int(number))
            }
            Kind::Choice(options) => {
                let wanted = text.to_lowercase();
                // O nome em inglês de um valor vale pelo guardado.
                let wanted = ENGLISH_CHOICES
                    .iter()
                    .find(|(_, english)| *english == wanted)
                    .map_or(wanted, |(stored, _)| (*stored).to_string());
                options
                    .iter()
                    .find(|option| **option == wanted)
                    .map(|option| Value::Choice(option))
                    .ok_or_else(|| {
                        crate::trf!(
                            "{}: choose one of {}",
                            "{}: escolha entre {}",
                            self.name,
                            options.join(", ")
                        )
                    })
            }
        }
    }

    /// Confere se `value` é do tipo da configuração e está no intervalo.
    pub fn checked(&self, value: Value) -> Result<Value, String> {
        match (self.kind, value) {
            (Kind::Bool, Value::Bool(_)) => Ok(value),
            (Kind::Int { min, max, unit, .. }, Value::Int(number)) => {
                if (min..=max).contains(&number) {
                    Ok(value)
                } else {
                    Err(crate::trf!(
                        "{}: from {min} to {max} {unit}",
                        "{}: de {min} a {max} {unit}",
                        self.name
                    ))
                }
            }
            (Kind::Choice(options), Value::Choice(chosen)) if options.contains(&chosen) => {
                Ok(value)
            }
            _ => Err(crate::trf!(
                "{}: value of another type",
                "{}: valor de outro tipo",
                self.name
            )),
        }
    }

    /// O valor como é mostrado ao usuário.
    pub fn shown(&self, value: Value) -> String {
        match (self.kind, value) {
            (_, Value::Bool(true)) => crate::tr!("yes", "sim").to_string(),
            (_, Value::Bool(false)) => crate::tr!("no", "não").to_string(),
            (
                Kind::Int {
                    zero: Some(zero), ..
                },
                Value::Int(0),
            ) => zero.to_string(),
            (Kind::Int { unit, .. }, Value::Int(number)) => format!("{number} {unit}"),
            (_, Value::Int(number)) => number.to_string(),
            (_, Value::Choice(chosen)) => choice_name(chosen).to_string(),
        }
    }

    /// Os valores que se escolhem em uma lista; vazio para um número.
    pub fn options(&self) -> Vec<Value> {
        match self.kind {
            Kind::Bool => vec![Value::Bool(true), Value::Bool(false)],
            Kind::Choice(options) => options.iter().map(|option| Value::Choice(option)).collect(),
            Kind::Int { .. } => Vec::new(),
        }
    }

    /// Os valores que a configuração aceita, em palavras.
    pub fn accepts(&self) -> String {
        match self.kind {
            Kind::Bool => crate::tr!("yes or no", "sim ou não").to_string(),
            Kind::Int { min, max, unit, .. } => {
                crate::trf!("from {min} to {max} {unit}", "de {min} a {max} {unit}")
            }
            Kind::Choice(options) => options
                .iter()
                .map(|option| choice_name(option))
                .collect::<Vec<_>>()
                .join(", "),
        }
    }
}

impl Value {
    /// A forma guardada no banco, que [`Spec::parse`] lê de volta.
    pub fn stored(self) -> String {
        match self {
            Value::Bool(value) => value.to_string(),
            Value::Int(value) => value.to_string(),
            Value::Choice(value) => value.to_string(),
        }
    }
}

/// O que a linha de comando define para esta execução.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Overrides {
    /// `--theme`: o tema desta execução.
    pub theme: Option<&'static str>,
    pub scrollback: Option<usize>,
    /// `Some(false)` com `--no-mouse`.
    pub mouse: Option<bool>,
    pub log_level: Option<&'static str>,
}

/// As configurações em uso e de onde veio cada uma.
#[derive(Clone, Debug, Default)]
pub struct Settings {
    flags: HashMap<Key, Value>,
    file: HashMap<Key, Value>,
    stored: HashMap<Key, Value>,
    /// O `config.toml` existe (mesmo que com erros).
    file_found: bool,
    problems: Vec<String>,
    /// Número do perfil aberto quando nenhum é escolhido.
    default_agent: Option<u32>,
}

impl Settings {
    /// Junta as três fontes. `file` é o texto do `config.toml` (`None`: o
    /// arquivo não existe); `stored`, o que está no banco.
    pub fn load(file: Option<&str>, stored: &[(String, String)], flags: &Overrides) -> Self {
        let mut settings = Self {
            file_found: file.is_some(),
            ..Self::default()
        };
        if let Some(text) = file {
            let (values, problems) = read_file(text);
            settings.file = values;
            settings.problems = problems;
        }
        for (name, text) in stored {
            if name == DEFAULT_AGENT {
                settings.default_agent = text.trim().parse().ok();
                continue;
            }
            // Uma chave ou um valor que esta versão não entende pode ter
            // sido gravado por outra: fica no banco, sem uso.
            let Some(key) = Key::named(name) else {
                settings.problems.push(crate::trf!(
                    "unknown stored setting: {name}",
                    "configuração guardada desconhecida: {name}"
                ));
                continue;
            };
            match key.spec().parse(text) {
                Ok(value) => {
                    settings.stored.insert(key, value);
                }
                Err(_) => settings.problems.push(crate::trf!(
                    "invalid stored value for {name}: ignored",
                    "valor guardado inválido para {name}: ignorado"
                )),
            }
        }
        let mut flag = |key: Key, value: Option<Value>| {
            if let Some(value) = value.and_then(|value| key.spec().checked(value).ok()) {
                settings.flags.insert(key, value);
            }
        };
        let lines = flags
            .scrollback
            .map(|lines| Value::Int(i64::try_from(lines).unwrap_or(i64::MAX).min(100_000)));
        flag(Key::Scrollback, lines);
        flag(Key::Mouse, flags.mouse.map(Value::Bool));
        flag(Key::Theme, flags.theme.map(Value::Choice));
        flag(Key::LogLevel, flags.log_level.map(Value::Choice));
        settings
    }

    /// Como [`Settings::load`], lendo o arquivo `path` (`None`: não há onde
    /// procurá-lo). Um arquivo que não pôde ser lido conta como um problema,
    /// e não como ausente.
    pub fn read(path: Option<&Path>, stored: &[(String, String)], flags: &Overrides) -> Self {
        let (text, problem) = path.map_or((None, None), read_text);
        let mut settings = Self::load(text.as_deref(), stored, flags);
        if let Some(problem) = problem {
            settings.file_found = true;
            settings.problems.insert(0, problem);
        }
        settings
    }

    /// Acrescenta um problema encontrado por quem leu as origens (o banco
    /// que não respondeu, por exemplo): aparece com os do arquivo.
    pub fn report(&mut self, problem: String) {
        self.problems.push(problem);
    }

    /// O valor em uso e de onde ele vem.
    pub fn value(&self, key: Key) -> (Value, Source) {
        let layers = [
            (&self.flags, Source::CommandLine),
            (&self.file, Source::File),
            (&self.stored, Source::Stored),
        ];
        layers
            .into_iter()
            .find_map(|(layer, source)| layer.get(&key).map(|value| (*value, source)))
            .unwrap_or((key.spec().default, Source::Default))
    }

    /// O `config.toml` define esta chave: ela não é mudada de dentro do CLT.
    pub fn in_file(&self, key: Key) -> bool {
        self.file.contains_key(&key)
    }

    /// O que está guardado no banco para a chave, mesmo que outra fonte
    /// esteja valendo.
    pub fn stored(&self, key: Key) -> Option<Value> {
        self.stored.get(&key).copied()
    }

    /// O que o `config.toml` diz da chave.
    pub fn from_file(&self, key: Key) -> Option<Value> {
        self.file.get(&key).copied()
    }

    /// Passa a valer o que foi gravado no banco (`None`: foi apagado).
    pub fn set_stored(&mut self, key: Key, value: Option<Value>) {
        match value {
            Some(value) => {
                self.stored.insert(key, value);
            }
            None => {
                self.stored.remove(&key);
            }
        }
    }

    /// O `config.toml` existe.
    pub fn file_found(&self) -> bool {
        self.file_found
    }

    /// O que não pôde ser lido do arquivo ou do banco.
    pub fn problems(&self) -> &[String] {
        &self.problems
    }

    fn bool(&self, key: Key) -> bool {
        matches!(self.value(key).0, Value::Bool(true))
    }

    fn int(&self, key: Key) -> i64 {
        match self.value(key).0 {
            Value::Int(number) => number,
            _ => 0,
        }
    }

    fn millis(&self, key: Key) -> Duration {
        Duration::from_millis(u64::try_from(self.int(key)).unwrap_or(0))
    }

    pub fn scrollback(&self) -> usize {
        usize::try_from(self.int(Key::Scrollback)).unwrap_or(0)
    }

    pub fn mouse(&self) -> bool {
        self.bool(Key::Mouse)
    }

    pub fn sidebar(&self) -> bool {
        self.bool(Key::Sidebar)
    }

    /// Largura pedida para a barra lateral. `None`: automática.
    pub fn sidebar_width(&self) -> Option<u16> {
        u16::try_from(self.int(Key::SidebarWidth))
            .ok()
            .filter(|width| *width > 0)
    }

    /// A barra lateral fica à direita.
    pub fn sidebar_right(&self) -> bool {
        self.value(Key::SidebarSide).0 == Value::Choice("direita")
    }

    /// Nome do tema de cores em uso.
    pub fn theme(&self) -> &'static str {
        match self.value(Key::Theme).0 {
            Value::Choice(name) => name,
            _ => THEMES[0],
        }
    }

    /// O tema já foi escolhido por alguém (no CLT, no arquivo ou na linha
    /// de comando)? Sem isso, a primeira abertura oferece a escolha.
    pub fn theme_chosen(&self) -> bool {
        self.value(Key::Theme).1 != Source::Default
    }

    /// Número do perfil aberto quando nenhum é escolhido.
    pub fn default_agent(&self) -> Option<u32> {
        self.default_agent
    }

    pub fn set_default_agent(&mut self, profile: Option<u32>) {
        self.default_agent = profile;
    }

    pub fn blink(&self) -> bool {
        self.bool(Key::Blink)
    }

    pub fn submit_pause(&self) -> Duration {
        self.millis(Key::SubmitPause)
    }

    pub fn reaction_timeout(&self) -> Duration {
        self.millis(Key::ReactionTimeout)
    }

    pub fn prompt_history(&self) -> bool {
        self.bool(Key::PromptHistory)
    }

    pub fn memory_notice(&self) -> bool {
        self.bool(Key::MemoryNotice)
    }

    /// Quantos agentes um plano de equipe mantém abertos de uma vez.
    pub fn team_parallel(&self) -> usize {
        usize::try_from(self.int(Key::TeamParallel)).map_or(1, |count| count.max(1))
    }

    /// Limite de tempo de trabalho de uma tarefa. `None`: sem limite.
    pub fn team_task_limit(&self) -> Option<Duration> {
        u64::try_from(self.int(Key::TeamTaskMinutes))
            .ok()
            .filter(|minutes| *minutes > 0)
            .map(|minutes| Duration::from_secs(minutes * 60))
    }

    /// Um plano pode usar perfis que dispensam confirmações.
    pub fn team_unattended(&self) -> bool {
        self.bool(Key::TeamUnattended)
    }

    pub fn log_level(&self) -> &'static str {
        match self.value(Key::LogLevel).0 {
            Value::Choice(level) => level,
            _ => "info",
        }
    }
}

/// O texto do arquivo, ou por que ele não foi lido. Não existir não é um
/// problema: o arquivo é opcional.
fn read_text(path: &Path) -> (Option<String>, Option<String>) {
    let unread = |why: String| {
        (
            None,
            Some(crate::trf!(
                "config.toml: {why} — the file was ignored",
                "config.toml: {why} — o arquivo foi ignorado"
            )),
        )
    };
    match fs::metadata(path) {
        Err(error) if error.kind() == ErrorKind::NotFound => (None, None),
        Err(error) => unread(crate::trf!(
            "could not be read ({error})",
            "não pôde ser lido ({error})"
        )),
        Ok(found) if !found.is_file() => {
            unread(crate::tr!("is not a file", "não é um arquivo").to_string())
        }
        Ok(found) if found.len() > MAX_FILE_BYTES => unread(crate::trf!(
            "is larger than {} KiB",
            "tem mais de {} KiB",
            MAX_FILE_BYTES / 1024
        )),
        Ok(_) => match fs::read_to_string(path) {
            Ok(text) => (Some(text), None),
            Err(error) => unread(crate::trf!(
                "could not be read ({error})",
                "não pôde ser lido ({error})"
            )),
        },
    }
}

/// Lê o texto de um `config.toml`: os valores entendidos e, à parte, cada
/// coisa que não pôde ser lida. Um erro de sintaxe invalida o arquivo
/// inteiro; uma chave desconhecida ou um valor recusado, só aquela linha.
pub fn read_file(text: &str) -> (HashMap<Key, Value>, Vec<String>) {
    let mut values = HashMap::new();
    let mut problems = Vec::new();
    let table = match text.parse::<toml::Table>() {
        Ok(table) => table,
        Err(error) => {
            let line = error.span().map(|span| {
                text.get(..span.start)
                    .map_or(1, |before| before.lines().count().max(1))
            });
            let place = line.map_or_else(String::new, |line| {
                crate::trf!("line {line}: ", "linha {line}: ")
            });
            // A primeira linha da mensagem diz o que há de errado; o resto
            // repete o trecho do arquivo.
            let what = error
                .message()
                .lines()
                .next()
                .unwrap_or(crate::tr!("syntax error", "erro de sintaxe"));
            problems.push(crate::trf!(
                "config.toml: {place}{what} — the file was ignored",
                "config.toml: {place}{what} — o arquivo foi ignorado"
            ));
            return (values, problems);
        }
    };
    for (section, entry) in &table {
        let toml::Value::Table(entries) = entry else {
            problems.push(crate::trf!(
                "config.toml: unknown key: {section}",
                "config.toml: chave desconhecida: {section}"
            ));
            continue;
        };
        for (name, raw) in entries {
            let full = format!("{section}.{name}");
            let Some(key) = Key::named(&full) else {
                problems.push(crate::trf!(
                    "config.toml: unknown key: {full}",
                    "config.toml: chave desconhecida: {full}"
                ));
                continue;
            };
            let spec = key.spec();
            let value = match (spec.kind, raw) {
                (Kind::Bool, toml::Value::Boolean(value)) => Ok(Value::Bool(*value)),
                (Kind::Int { .. }, toml::Value::Integer(number)) => {
                    spec.checked(Value::Int(*number))
                }
                (Kind::Choice(_), toml::Value::String(chosen)) => spec.parse(chosen),
                (Kind::Bool, _) => Err(crate::trf!(
                    "{full}: write true or false",
                    "{full}: escreva true ou false"
                )),
                (Kind::Int { .. }, _) => Err(crate::trf!(
                    "{full}: write a whole number",
                    "{full}: escreva um número inteiro"
                )),
                (Kind::Choice(options), _) => Err(crate::trf!(
                    "{full}: write, in quotes, {}",
                    "{full}: escreva, entre aspas, {}",
                    options.join(", ")
                )),
            };
            match value {
                Ok(value) => {
                    values.insert(key, value);
                }
                Err(problem) => problems.push(format!("config.toml: {problem}")),
            }
        }
    }
    (values, problems)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stored(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect()
    }

    #[test]
    fn every_key_has_one_description_and_a_valid_default() {
        let keys: Vec<Key> = Key::all().collect();
        for key in &keys {
            let spec = key.spec();
            assert_eq!(spec.key, *key);
            assert_eq!(Key::named(spec.name), Some(*key));
            assert_eq!(keys.iter().filter(|other| *other == key).count(), 1);
            assert_eq!(
                spec.checked(spec.default),
                Ok(spec.default),
                "{}",
                spec.name
            );
            // O nome é sempre `tabela.chave`.
            assert_eq!(spec.name.split('.').count(), 2, "{}", spec.name);
            assert!(!spec.summary.en.is_empty() && !spec.summary.pt.is_empty());
        }
        // Todas as variantes estão na tabela.
        for key in [
            Key::Scrollback,
            Key::Mouse,
            Key::Sidebar,
            Key::SidebarWidth,
            Key::Blink,
            Key::SubmitPause,
            Key::ReactionTimeout,
            Key::PromptHistory,
            Key::LogLevel,
        ] {
            assert!(keys.contains(&key), "{key:?}");
        }
    }

    #[test]
    fn defaults_are_the_values_the_clt_always_had() {
        let settings = Settings::default();
        assert_eq!(settings.scrollback(), 2_000);
        assert!(settings.mouse());
        assert!(settings.sidebar());
        assert_eq!(settings.sidebar_width(), None);
        assert!(settings.blink());
        assert_eq!(settings.submit_pause(), Duration::from_millis(150));
        assert_eq!(settings.reaction_timeout(), Duration::from_millis(1_000));
        assert!(settings.prompt_history());
        // Da Fase 9: o aviso da memória nasce ligado.
        assert!(settings.memory_notice());
        assert_eq!(settings.log_level(), "info");
        assert_eq!(
            settings.value(Key::Scrollback),
            (Value::Int(2_000), Source::Default)
        );
        assert!(!settings.file_found());
        assert!(settings.problems().is_empty());
    }

    #[test]
    fn the_file_is_read_by_table_and_key() {
        let text = "
            # comentário
            [terminal]
            scrollback = 5000

            [interface]
            mouse = false
            sidebar_width = 32
            blink = false

            [prompt]
            submit_pause_ms = 300

            [history]
            prompts = false

            [memory]
            notice = false

            [log]
            level = \"debug\"
        ";
        let settings = Settings::load(Some(text), &[], &Overrides::default());
        assert!(settings.problems().is_empty(), "{:?}", settings.problems());
        assert!(settings.file_found());
        assert_eq!(settings.scrollback(), 5_000);
        assert!(!settings.mouse());
        assert_eq!(settings.sidebar_width(), Some(32));
        assert!(!settings.blink());
        assert_eq!(settings.submit_pause(), Duration::from_millis(300));
        assert!(!settings.prompt_history());
        assert!(!settings.memory_notice());
        assert_eq!(settings.log_level(), "debug");
        assert_eq!(
            settings.value(Key::Mouse),
            (Value::Bool(false), Source::File)
        );
        assert!(settings.in_file(Key::Mouse));
        // O que o arquivo não define continua no padrão.
        assert!(settings.sidebar());
        assert!(!settings.in_file(Key::Sidebar));
    }

    #[test]
    fn the_file_wins_over_what_was_stored_and_the_command_line_over_both() {
        let file = "[terminal]\nscrollback = 5000\n";
        let db = stored(&[("terminal.scrollback", "300"), ("interface.blink", "false")]);
        let settings = Settings::load(Some(file), &db, &Overrides::default());
        assert_eq!(
            settings.value(Key::Scrollback),
            (Value::Int(5_000), Source::File)
        );
        // O que está no banco continua lá, sem efeito.
        assert_eq!(settings.stored(Key::Scrollback), Some(Value::Int(300)));
        assert_eq!(
            settings.value(Key::Blink),
            (Value::Bool(false), Source::Stored)
        );

        let flags = Overrides {
            scrollback: Some(70),
            mouse: Some(false),
            log_level: Some("trace"),
            theme: None,
        };
        let settings = Settings::load(Some(file), &db, &flags);
        assert_eq!(
            settings.value(Key::Scrollback),
            (Value::Int(70), Source::CommandLine)
        );
        assert!(!settings.mouse());
        assert_eq!(settings.log_level(), "trace");
        assert_eq!(settings.from_file(Key::Scrollback), Some(Value::Int(5_000)));
    }

    #[test]
    fn a_broken_file_is_ignored_whole_and_says_where() {
        let text = "[terminal]\nscrollback = 5000\n[interface\nmouse = false\n";
        let settings = Settings::load(Some(text), &[], &Overrides::default());
        // Nada do arquivo vale, nem o que vinha antes do erro.
        assert_eq!(settings.scrollback(), 2_000);
        assert!(settings.mouse());
        assert_eq!(settings.problems().len(), 1);
        let problem = &settings.problems()[0];
        assert!(problem.starts_with("config.toml: linha 3:"), "{problem}");
        assert!(problem.ends_with("o arquivo foi ignorado"), "{problem}");
        assert!(!problem.contains('\n'));
    }

    #[test]
    fn unknown_keys_and_wrong_values_are_left_out_one_by_one() {
        let text = "
            solto = 1
            [terminal]
            scrollback = \"muitas\"
            cor = \"azul\"
            [interface]
            mouse = \"false\"
            sidebar_width = 900
            blink = false
            [log]
            level = \"tudo\"
            [outra]
            coisa = true
        ";
        let (values, problems) = read_file(text);
        // Só o que está certo vale.
        assert_eq!(values.len(), 1);
        assert_eq!(values.get(&Key::Blink), Some(&Value::Bool(false)));
        let has = |part: &str| problems.iter().any(|problem| problem.contains(part));
        assert!(has("chave desconhecida: solto"), "{problems:?}");
        assert!(has("terminal.scrollback: escreva um número inteiro"));
        assert!(has("chave desconhecida: terminal.cor"));
        assert!(has("interface.mouse: escreva true ou false"));
        assert!(has("interface.sidebar_width: de 0 a 60 colunas"));
        assert!(has(
            "log.level: escolha entre error, warn, info, debug, trace"
        ));
        assert!(has("chave desconhecida: outra.coisa"));
        assert_eq!(problems.len(), 7, "{problems:?}");
    }

    #[test]
    fn values_typed_by_the_user_are_read_and_checked() {
        let spec = Key::Mouse.spec();
        for yes in ["sim", "SIM", " true ", "on", "ligado", "1"] {
            assert_eq!(spec.parse(yes), Ok(Value::Bool(true)), "{yes}");
        }
        for no in ["não", "nao", "false", "off", "desligado", "0"] {
            assert_eq!(spec.parse(no), Ok(Value::Bool(false)), "{no}");
        }
        assert!(spec.parse("talvez").is_err());

        let spec = Key::Scrollback.spec();
        assert_eq!(spec.parse("0"), Ok(Value::Int(0)));
        assert_eq!(spec.parse("100000"), Ok(Value::Int(100_000)));
        assert!(spec.parse("100001").is_err());
        assert!(spec.parse("-1").is_err());
        assert!(spec.parse("dez").is_err());
        assert!(spec.parse("").is_err());

        // O prazo de reação não pode ser desligado.
        let spec = Key::ReactionTimeout.spec();
        assert!(spec.parse("0").is_err());
        assert!(spec.parse("199").is_err());
        assert_eq!(spec.parse("200"), Ok(Value::Int(200)));

        let spec = Key::LogLevel.spec();
        assert_eq!(spec.parse("DEBUG"), Ok(Value::Choice("debug")));
        assert!(spec.parse("verbose").is_err());
    }

    #[test]
    fn values_are_shown_in_words_and_stored_in_a_form_that_reads_back() {
        for key in Key::all() {
            let spec = key.spec();
            let text = spec.default.stored();
            assert_eq!(spec.parse(&text), Ok(spec.default), "{}", spec.name);
            assert!(!spec.accepts().is_empty());
        }
        assert_eq!(Key::Mouse.spec().shown(Value::Bool(true)), "sim");
        assert_eq!(Key::Mouse.spec().shown(Value::Bool(false)), "não");
        assert_eq!(Key::Scrollback.spec().shown(Value::Int(0)), "0 linhas");
        assert_eq!(Key::SidebarWidth.spec().shown(Value::Int(0)), "automática");
        assert_eq!(Key::SidebarWidth.spec().shown(Value::Int(30)), "30 colunas");
        assert_eq!(Key::SubmitPause.spec().shown(Value::Int(150)), "150 ms");
        assert_eq!(Key::LogLevel.spec().shown(Value::Choice("warn")), "warn");
    }

    #[test]
    fn stored_values_this_version_does_not_understand_are_left_alone() {
        let db = stored(&[
            ("terminal.scrollback", "muitas"),
            ("coisa.nova", "1"),
            ("interface.sidebar", "não"),
        ]);
        let settings = Settings::load(None, &db, &Overrides::default());
        assert_eq!(settings.scrollback(), 2_000);
        assert!(!settings.sidebar());
        assert_eq!(settings.problems().len(), 2, "{:?}", settings.problems());
    }

    #[test]
    fn a_change_made_inside_the_clt_takes_effect_unless_the_file_says_otherwise() {
        let mut settings = Settings::load(
            Some("[interface]\nblink = true\n"),
            &[],
            &Overrides::default(),
        );
        settings.set_stored(Key::Scrollback, Some(Value::Int(900)));
        assert_eq!(settings.scrollback(), 900);
        settings.set_stored(Key::Scrollback, None);
        assert_eq!(settings.scrollback(), 2_000);
        // O arquivo define o pisca-pisca: o que for guardado não muda o uso.
        settings.set_stored(Key::Blink, Some(Value::Bool(false)));
        assert!(settings.blink());
    }

    #[test]
    fn the_file_is_optional_and_a_file_that_cannot_be_read_is_reported() {
        let dir = std::env::temp_dir().join(format!("clt-config-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let flags = Overrides::default();

        // Sem arquivo, e sem onde procurá-lo: nenhum problema.
        for path in [None, Some(dir.join("config.toml"))] {
            let settings = Settings::read(path.as_deref(), &[], &flags);
            assert!(!settings.file_found());
            assert!(settings.problems().is_empty());
            assert_eq!(settings.scrollback(), 2_000);
        }

        let file = dir.join("config.toml");
        fs::write(&file, "[terminal]\nscrollback = 4321\n").unwrap();
        let settings = Settings::read(Some(&file), &[], &flags);
        assert!(settings.file_found());
        assert_eq!(settings.scrollback(), 4_321);
        assert!(settings.problems().is_empty());

        // Uma pasta no lugar do arquivo, um arquivo grande demais e um que
        // não é texto: o CLT segue com os padrões e diz o que houve.
        let folder = dir.join("pasta");
        fs::create_dir_all(&folder).unwrap();
        let big = dir.join("grande.toml");
        fs::write(&big, vec![b'#'; MAX_FILE_BYTES as usize + 1]).unwrap();
        let binary = dir.join("binario.toml");
        fs::write(&binary, [0xff, 0xfe, 0x00, 0x80]).unwrap();
        for (path, expected) in [
            (
                &folder,
                "config.toml: não é um arquivo — o arquivo foi ignorado",
            ),
            (
                &big,
                "config.toml: tem mais de 256 KiB — o arquivo foi ignorado",
            ),
            (&binary, "config.toml: não pôde ser lido ("),
        ] {
            let settings = Settings::read(Some(path), &[], &flags);
            assert!(settings.file_found(), "{expected}");
            assert_eq!(settings.scrollback(), 2_000);
            assert_eq!(settings.problems().len(), 1);
            assert!(
                settings.problems()[0].starts_with(expected),
                "{:?}",
                settings.problems()
            );
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_command_line_only_overrides_what_it_was_given() {
        let settings = Settings::load(None, &[], &Overrides::default());
        assert_eq!(settings.value(Key::Mouse).1, Source::Default);
        // Um scrollback maior que o limite fica no limite, não é recusado.
        let flags = Overrides {
            scrollback: Some(usize::MAX),
            ..Overrides::default()
        };
        let settings = Settings::load(None, &[], &flags);
        assert_eq!(settings.scrollback(), 100_000);
        assert_eq!(settings.value(Key::Scrollback).1, Source::CommandLine);
        assert_eq!(settings.value(Key::LogLevel).1, Source::Default);
        // Um nível que não existe não vale como opção.
        let flags = Overrides {
            log_level: Some("tudo"),
            ..Overrides::default()
        };
        assert_eq!(Settings::load(None, &[], &flags).log_level(), "info");
    }
}
