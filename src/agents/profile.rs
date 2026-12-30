//! Perfis de agentes: configurações reutilizáveis de um CLI.
//!
//! Domínio puro — não conhece interface nem banco de dados. Um perfil guarda
//! o que o usuário escolheu (modelo, esforço, papel, instruções, permissões,
//! argumentos e variáveis); quem sabe transformar essas escolhas em opções de
//! linha de comando é o adaptador do provedor ([`super::AgentAdapter`]).
//!
//! Duas regras do projeto vivem aqui:
//!
//! - credenciais não são guardadas: uma variável de ambiente cujo nome indica
//!   um segredo é recusada (o banco do CLT é texto puro, e os CLIs oficiais
//!   já têm a própria autenticação);
//! - o CLT não dispensa confirmações por conta própria: um perfil só leva
//!   opções desse tipo se o usuário as escolheu, e [`ProfileSettings::unattended`]
//!   as aponta para que a interface avise.

use std::ffi::OsStr;
use std::fmt;
use std::path::{Path, PathBuf};

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use super::instance::{InstanceId, InstanceRecord, Seen};
use super::usage::{Plan, Source, Tracking};
use super::{
    InstructionsVia, Launch, LaunchMode, Provider, find_executable, free_args_unattended,
    is_executable,
};
use crate::sessions::{NameError, Timestamp, validate_name};
use crate::terminal::SpawnSpec;

/// Tamanho máximo das instruções de um perfil. Elas viajam como um único
/// argumento de linha de comando, que o Linux limita a 128 KiB.
pub const MAX_INSTRUCTIONS_BYTES: usize = 32 * 1024;
/// Tamanho máximo do papel, em caracteres visíveis.
pub const MAX_ROLE_CHARS: usize = 120;
/// Tamanho máximo, em bytes, dos demais campos de texto.
pub const MAX_FIELD_BYTES: usize = 4096;

/// Identificador de um perfil. Nunca é reutilizado.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ProfileId(pub u32);

impl fmt::Display for ProfileId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

/// O que um perfil configura. Campos de texto vazios significam "o padrão do
/// CLI": nada é passado na linha de comando.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileSettings {
    pub name: String,
    pub provider: Provider,
    /// Como o agente aparece na aba: o terminal do CLI ou o chat do CLT.
    pub interface: Interface,
    /// Um caractere; vazio usa o ícone do provedor.
    pub icon: String,
    /// Nome de comando ou caminho absoluto; vazio usa o comando do provedor.
    pub executable: String,
    pub model: String,
    pub effort: String,
    /// Papel desempenhado ("Backend Developer", "Code Reviewer"…).
    pub role: String,
    /// Prompt de instruções, com quebras de linha.
    pub instructions: String,
    /// Ajustes de permissão escolhidos: (chave, valor) do adaptador.
    pub permissions: Vec<(String, String)>,
    /// Argumentos adicionais, como foram digitados.
    pub args: String,
    /// Variáveis de ambiente (`NOME=valor`), como foram digitadas.
    pub env: String,
}

/// Como um agente é mostrado e conduzido.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Interface {
    /// O terminal do próprio CLI, dentro da aba (a V1).
    #[default]
    Terminal,
    /// O chat desenhado pelo CLT, que conversa com o agente pelo protocolo
    /// dele ([`crate::acp::chat`]).
    Chat,
}

impl Interface {
    pub const ALL: [Interface; 2] = [Interface::Chat, Interface::Terminal];

    /// Como fica gravado e como se escreve na linha de comando.
    pub fn key(self) -> &'static str {
        match self {
            Interface::Terminal => "terminal",
            Interface::Chat => "chat",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|interface| interface.key() == key)
    }
}

/// Um perfil guardado.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    pub id: ProfileId,
    pub settings: ProfileSettings,
}

/// Por que um perfil foi recusado.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ProfileError {
    #[error("{0}")]
    Name(#[from] NameError),
    #[error("{}", crate::tr!("the icon must be a single visible character", "o ícone deve ser um único caractere visível"))]
    Icon,
    #[error("{}", crate::tr!(
        "the executable must be a command name or an absolute path (~ means the home directory)",
        "o executável deve ser um nome de comando ou um caminho absoluto (~ vale como o diretório pessoal)"
    ))]
    Executable,
    #[error("{}", crate::tr!("the model cannot contain spaces or start with '-'", "o modelo não pode ter espaços nem começar com '-'"))]
    Model,
    #[error("{}", crate::trf!(
        "unknown effort for this CLI; accepted values: {}",
        "esforço desconhecido para este CLI; valores aceitos: {}",
        .0
    ))]
    Effort(String),
    #[error("{}", crate::tr!("effort may only have lowercase letters, digits, '-' or '_'", "o esforço deve ter só letras minúsculas, dígitos, '-' ou '_'"))]
    EffortFormat,
    #[error("{}", crate::trf!(
        "the role must fit in one line of up to {} characters",
        "o papel deve caber em uma linha de até {} caracteres",
        MAX_ROLE_CHARS
    ))]
    Role,
    #[error("{}", crate::trf!(
        "instructions can be at most {} KiB",
        "as instruções podem ter no máximo {} KiB",
        MAX_INSTRUCTIONS_BYTES / 1024
    ))]
    InstructionsTooLong,
    #[error("{}", crate::trf!(
        "{}: control characters are not accepted",
        "{}: caracteres de controle não são aceitos",
        .0
    ))]
    Control(&'static str),
    #[error("{}", crate::trf!("{}: text too long", "{}: texto longo demais", .0))]
    TooLong(&'static str),
    #[error("{}", crate::trf!("arguments: {}", "argumentos: {}", .0))]
    Args(String),
    #[error("{}", crate::trf!("environment variables: {}", "variáveis de ambiente: {}", .0))]
    Env(String),
    #[error("{}", crate::trf!(
        "variable {} looks like it holds a credential, and CLT does not store credentials: set it in the environment clt starts in",
        "a variável {} parece guardar uma credencial, e o CLT não guarda credenciais: defina-a no ambiente em que o clt é iniciado",
        .0
    ))]
    Credential(String),
    #[error("{}", crate::trf!(
        "{}: the text seems to contain {}, and CLT does not store credentials: the CLIs use their own sign-in",
        "{}: o texto parece conter {}, e o CLT não guarda credenciais: os CLIs usam a autenticação que já têm",
        .field,
        .what
    ))]
    Secret {
        field: &'static str,
        what: &'static str,
    },
    #[error("{}", crate::trf!(
        "unknown permission for this CLI: {}",
        "permissão desconhecida para este CLI: {}",
        .0
    ))]
    Permission(String),
}

impl ProfileSettings {
    /// Perfil padrão de um provedor: o CLI como ele vem, sem opção alguma.
    pub fn default_for(provider: Provider) -> Self {
        Self {
            name: provider.adapter().short_name().to_string(),
            provider,
            interface: Interface::Chat,
            icon: String::new(),
            executable: String::new(),
            model: String::new(),
            effort: String::new(),
            role: String::new(),
            instructions: String::new(),
            permissions: Vec::new(),
            args: String::new(),
            env: String::new(),
        }
    }

    /// Confere o perfil e devolve a forma que será guardada (sem espaços nas
    /// pontas dos campos de uma linha).
    pub fn validated(&self) -> Result<ProfileSettings, ProfileError> {
        let adapter = self.provider.adapter();
        let name = validate_name(&self.name)?;

        let icon = self.icon.trim();
        let visible = icon.graphemes(true).count() == 1 && matches!(icon.width(), 1 | 2);
        if !icon.is_empty() && (!visible || icon.chars().any(char::is_control)) {
            return Err(ProfileError::Icon);
        }

        let executable = single_line(crate::tr!("executable", "executável"), &self.executable)?;
        let path_like = executable.contains('/');
        if path_like && !(executable.starts_with('/') || executable.starts_with("~/")) {
            return Err(ProfileError::Executable);
        }
        if executable == "~" || executable.starts_with('-') {
            return Err(ProfileError::Executable);
        }

        let model = single_line(crate::tr!("model", "modelo"), &self.model)?;
        if model.starts_with('-') || model.chars().any(char::is_whitespace) {
            return Err(ProfileError::Model);
        }

        let effort = single_line(crate::tr!("effort", "esforço"), &self.effort)?;
        if !effort.is_empty() {
            let known = adapter.efforts();
            if known.is_empty() {
                // Os valores dependem do modelo; só a forma é conferida.
                let plain = |c: char| {
                    c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_')
                };
                if !effort.chars().all(plain) {
                    return Err(ProfileError::EffortFormat);
                }
            } else if !known.contains(&effort.as_str()) {
                return Err(ProfileError::Effort(known.join(", ")));
            }
        }

        let role =
            single_line(crate::tr!("role", "papel"), &self.role).map_err(|_| ProfileError::Role)?;
        if role.graphemes(true).count() > MAX_ROLE_CHARS {
            return Err(ProfileError::Role);
        }

        let instructions = self.instructions.trim_end().to_string();
        if instructions.len() > MAX_INSTRUCTIONS_BYTES {
            return Err(ProfileError::InstructionsTooLong);
        }
        if instructions
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
        {
            return Err(ProfileError::Control(crate::tr!(
                "instructions",
                "instruções"
            )));
        }

        let mut permissions = Vec::new();
        for (key, value) in &self.permissions {
            let known = adapter
                .permission_settings()
                .iter()
                .find(|setting| setting.key == key)
                .is_some_and(|setting| setting.choices.iter().any(|c| c.value == value));
            if !known {
                return Err(ProfileError::Permission(format!("{key}={value}")));
            }
            if !permissions.iter().any(|(k, _): &(String, String)| k == key) {
                permissions.push((key.clone(), value.clone()));
            }
        }

        let checked = ProfileSettings {
            name,
            provider: self.provider,
            interface: self.interface,
            icon: icon.to_string(),
            executable,
            model,
            effort,
            role,
            instructions,
            permissions,
            args: bounded(crate::tr!("arguments", "argumentos"), &self.args)?,
            env: bounded(
                crate::tr!("environment variables", "variáveis de ambiente"),
                &self.env,
            )?,
        };
        for arg in checked.extra_args()? {
            if let Some(what) = secret_shape(&arg) {
                return Err(ProfileError::Secret {
                    field: crate::tr!("arguments", "argumentos"),
                    what,
                });
            }
        }
        checked.env_vars()?;
        Ok(checked)
    }

    /// Os argumentos adicionais, separados como um shell os separaria (sem
    /// expansões).
    pub fn extra_args(&self) -> Result<Vec<String>, ProfileError> {
        split_args(&self.args).map_err(ProfileError::Args)
    }

    /// As variáveis de ambiente do perfil.
    pub fn env_vars(&self) -> Result<Vec<(String, String)>, ProfileError> {
        parse_env(&self.env)
    }

    /// Ícone exibido: o do perfil ou, na falta, o do provedor.
    pub fn icon(&self) -> &str {
        if self.icon.is_empty() {
            self.provider.adapter().icon()
        } else {
            &self.icon
        }
    }

    /// O perfil com as instruções da role dele (`role`, vazio se ela não tem)
    /// antes das próprias: é assim que ele vai para a abertura.
    pub fn with_role(&self, role: &str) -> ProfileSettings {
        let parts: Vec<&str> = [role.trim(), self.instructions.trim()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect();
        ProfileSettings {
            instructions: parts.join("\n\n"),
            ..self.clone()
        }
    }

    /// Texto entregue ao agente: o papel, em uma linha própria, seguido das
    /// instruções. `None` quando o perfil não define nenhum dos dois.
    pub fn instructions_text(&self) -> Option<String> {
        let role = self.role.trim();
        let instructions = self.instructions.trim();
        match (role.is_empty(), instructions.is_empty()) {
            (true, true) => None,
            (true, false) => Some(instructions.to_string()),
            (false, _) => Some(role_text(role, instructions)),
        }
    }

    /// Por que um aviso do CLT não tem como ir junto com as instruções deste
    /// perfil em uma abertura do modo `mode`. `None`: tem.
    ///
    /// Onde as instruções são uma mensagem da conversa, o aviso só vai com
    /// uma mensagem que o perfil já envia: sozinho, ele custaria uma
    /// resposta do modelo a cada agente aberto.
    pub fn notice_obstacle(&self, mode: LaunchMode) -> Option<&'static str> {
        match self.provider.adapter().instructions_via() {
            InstructionsVia::SystemPrompt | InstructionsVia::DeveloperMessage => None,
            // Ao continuar uma conversa, o adaptador não envia a mensagem.
            InstructionsVia::FirstMessage if mode == LaunchMode::ContinueLast => Some(crate::tr!(
                "this CLI only takes text as the 1st message, and the conversation has started",
                "este CLI só recebe texto como 1ª mensagem, e a conversa já começou"
            )),
            InstructionsVia::FirstMessage if self.instructions_text().is_none() => {
                Some(crate::tr!(
                    "this CLI only takes text as the 1st message, which costs a model reply, \
                 and the profile sends none",
                    "este CLI só recebe texto como 1ª mensagem, que custa uma resposta do modelo, \
                 e o perfil não envia nenhuma"
                ))
            }
            InstructionsVia::FirstMessage => None,
        }
    }

    /// Quantos bytes de papel e instruções chegam ao agente em uma abertura
    /// do modo `mode`. Zero: o perfil não tem, ou o CLI só as recebe como
    /// 1ª mensagem e a conversa já começou.
    pub fn instructions_delivered(&self, mode: LaunchMode) -> usize {
        let first_message =
            self.provider.adapter().instructions_via() == InstructionsVia::FirstMessage;
        if first_message && mode == LaunchMode::ContinueLast {
            return 0;
        }
        self.instructions_text().map_or(0, |text| text.len())
    }

    /// Opções de linha de comando que este perfil produz. `tracking` é o
    /// que o CLT acrescenta para acompanhar o consumo (ver [`Self::track`]).
    pub fn arguments(
        &self,
        mode: LaunchMode,
        resume: Option<&str>,
        tracking: &[String],
    ) -> Result<Vec<String>, ProfileError> {
        self.arguments_with(mode, resume, tracking, None)
    }

    /// Como [`Self::arguments`], com um aviso do CLT (`notice`) entregue
    /// depois das instruções do perfil, pelo mesmo canal.
    pub fn arguments_with(
        &self,
        mode: LaunchMode,
        resume: Option<&str>,
        tracking: &[String],
        notice: Option<&str>,
    ) -> Result<Vec<String>, ProfileError> {
        let extra_args = self.extra_args()?;
        let instructions = match (self.instructions_text(), notice) {
            (Some(own), Some(notice)) => Some(format!("{own}\n\n{notice}")),
            (own, notice) => own.or_else(|| notice.map(str::to_string)),
        };
        Ok(self.provider.adapter().arguments(&Launch {
            mode,
            resume,
            model: Some(self.model.as_str()).filter(|model| !model.is_empty()),
            effort: Some(self.effort.as_str()).filter(|effort| !effort.is_empty()),
            instructions: instructions.as_deref(),
            permissions: &self.permissions,
            tracking,
            extra_args: &extra_args,
        }))
    }

    /// O que o CLT acrescenta à abertura para acompanhar o consumo, e por
    /// qual canal ele chega. `session` é o identificador da conversa: o de
    /// uma retomada ([`LaunchMode::Resume`]) ou um novo, para os CLIs que
    /// aceitam um escolhido por quem os abre.
    pub fn track(&self, mode: LaunchMode, session: Option<String>) -> Plan {
        let extra_args = self.extra_args().unwrap_or_default();
        self.provider.adapter().track(mode, &extra_args, session)
    }

    /// Opções deste perfil que dispensam confirmações do usuário ou o
    /// isolamento do CLI. Vazio: o perfil não mexe nisso.
    ///
    /// A detecção olha a linha de comando final — escolhas de permissão e
    /// argumentos adicionais — e cobre as opções conhecidas de cada CLI; não
    /// alcança o que um arquivo de configuração do próprio CLI define.
    pub fn unattended(&self) -> Vec<String> {
        let adapter = self.provider.adapter();
        // 1. As escolhas dos campos de permissão, como o adaptador as passa.
        //    Modelo, esforço e instruções ficam de fora: são dados, e um
        //    texto de instruções que cite uma opção não a torna ativa.
        let chosen = adapter.arguments(&Launch {
            mode: LaunchMode::New,
            resume: None,
            model: None,
            effort: None,
            instructions: None,
            permissions: &self.permissions,
            tracking: &[],
            extra_args: &[],
        });
        let mut found = adapter.unattended(&chosen);
        // 2. O que o usuário escreveu em "Argumentos".
        let extra = self.extra_args().unwrap_or_default();
        for option in free_args_unattended(self.provider, &extra) {
            if !found.contains(&option) {
                found.push(option);
            }
        }
        found
    }

    /// Resumo curto do que o perfil pede: modelo, esforço e permissões.
    pub fn summary(&self) -> Vec<String> {
        let mut parts = Vec::new();
        for text in [&self.model, &self.effort] {
            if !text.is_empty() {
                parts.push(text.clone());
            }
        }
        parts.extend(self.permissions.iter().map(|(_, value)| value.clone()));
        parts
    }

    /// Localiza o executável do perfil. `path` tem o formato do `PATH`;
    /// `home` é o diretório pessoal, para caminhos com `~`. O erro diz por
    /// que o perfil está indisponível.
    pub fn resolve_executable(
        &self,
        path: Option<&OsStr>,
        home: Option<&OsStr>,
    ) -> Result<PathBuf, String> {
        let adapter = self.provider.adapter();
        let wanted = self.executable.trim();
        if wanted.is_empty() {
            return find_executable(adapter.executables(), path).ok_or_else(|| {
                crate::trf!(
                    "`{}` not found in PATH",
                    "`{}` não encontrado no PATH",
                    adapter.executables().join("` / `")
                )
            });
        }
        if !wanted.contains('/') {
            return find_executable(&[wanted], path).ok_or_else(|| {
                crate::trf!(
                    "`{wanted}` not found in PATH",
                    "`{wanted}` não encontrado no PATH"
                )
            });
        }
        let file = match (wanted.strip_prefix("~/"), home) {
            (Some(rest), Some(home)) => Path::new(home).join(rest),
            (Some(_), None) => {
                return Err(crate::tr!(
                    "the home directory is unknown",
                    "o diretório pessoal não é conhecido"
                )
                .to_string());
            }
            (None, _) => PathBuf::from(wanted),
        };
        if is_executable(&file) {
            Ok(file)
        } else {
            Err(crate::trf!(
                "`{wanted}` does not exist or is not executable",
                "`{wanted}` não existe ou não é executável"
            ))
        }
    }

    /// Comando completo para abrir o CLI deste perfil em `cwd`. `notice` é
    /// um aviso do CLT a entregar com as instruções (ver
    /// [`Self::arguments_with`]).
    pub fn spawn_spec(
        &self,
        executable: &Path,
        cwd: &Path,
        mode: LaunchMode,
        resume: Option<&str>,
        tracking: &[String],
        notice: Option<&str>,
    ) -> Result<SpawnSpec, ProfileError> {
        let mut spec = SpawnSpec::new(executable.to_string_lossy())
            .args(self.arguments_with(mode, resume, tracking, notice)?)
            .cwd(cwd);
        for (name, value) in self.env_vars()? {
            spec = spec.env(name, value);
        }
        Ok(spec)
    }

    /// As permissões no formato guardado: uma `chave=valor` por linha.
    pub fn permissions_text(&self) -> String {
        self.permissions
            .iter()
            .map(|(key, value)| format!("{key}={value}"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Lê o formato de [`Self::permissions_text`]. Linhas sem `=` são
    /// ignoradas; valores desconhecidos só são recusados ao validar.
    pub fn parse_permissions(text: &str) -> Vec<(String, String)> {
        text.lines()
            .filter_map(|line| line.split_once('='))
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect()
    }
}

/// Uma role como o agente a recebe: o nome em uma linha própria e, se há,
/// as instruções.
pub fn role_text(role: &str, instructions: &str) -> String {
    let name = crate::trf!("Role: {role}", "Papel: {role}");
    if instructions.is_empty() {
        name
    } else {
        format!("{name}\n\n{instructions}")
    }
}

/// O aviso da memória do projeto em uma abertura: o CLT diz ao agente onde
/// ela está, sem copiar o conteúdo (ver `memory::notice`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MemoryNotice {
    /// Foi junto com as instruções: o tamanho do texto e quantos arquivos
    /// com conteúdo a memória tinha.
    Sent { bytes: usize, files: usize },
    /// Não foi, e por quê.
    NotSent(String),
}

/// Uma execução de um perfil dentro de um chat: o que foi pedido ao CLI no
/// momento da abertura. Editar ou remover o perfil depois não muda a
/// instância. Processo, PTY e status ficam no terminal da aba.
///
/// O identificador da sessão nativa, o modelo efetivamente em uso e as
/// métricas ficam em `tracking`, e só existem quando o CLI os informa.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentInstance {
    pub profile: ProfileId,
    pub profile_name: String,
    pub provider: Provider,
    pub icon: String,
    /// Modelo pedido pelo perfil. O que o CLI de fato usa pode ser outro.
    pub model: Option<String>,
    /// Esforço pedido pelo perfil.
    pub effort: Option<String>,
    pub role: Option<String>,
    /// Opções que dispensam confirmações, se o perfil tem alguma.
    pub unattended: Vec<String>,
    pub mode: LaunchMode,
    pub started_at: Timestamp,
    /// O que o CLI informa do consumo desta instância.
    pub tracking: Tracking,
    /// O registro desta execução no banco. `None`: não pôde ser gravado.
    pub record: Option<InstanceId>,
    /// Bytes de papel e instruções do perfil entregues nesta abertura.
    pub instructions_bytes: usize,
    /// O aviso da memória do projeto nesta abertura. Quem abre o agente é
    /// que sabe (ver `app::memory`).
    pub memory: MemoryNotice,
}

impl AgentInstance {
    pub fn new(profile: &Profile, mode: LaunchMode, now: Timestamp, tracking: Tracking) -> Self {
        let settings = &profile.settings;
        let filled = |text: &String| Some(text.clone()).filter(|text| !text.is_empty());
        Self {
            profile: profile.id,
            profile_name: settings.name.clone(),
            provider: settings.provider,
            icon: settings.icon().to_string(),
            model: filled(&settings.model),
            effort: filled(&settings.effort),
            role: filled(&settings.role),
            unattended: settings.unattended(),
            mode,
            started_at: now,
            tracking,
            record: None,
            instructions_bytes: settings.instructions_delivered(mode),
            memory: MemoryNotice::NotSent(
                crate::tr!(
                    "not requested for this launch",
                    "não foi pedido nesta abertura"
                )
                .to_string(),
            ),
        }
    }

    /// A instância de uma aba guardada: o que ficou registrado de uma
    /// execução que já terminou. Não há processo, e nada é acompanhado; o
    /// identificador da conversa fica, para ela poder ser retomada.
    pub fn saved(record: &InstanceRecord) -> Self {
        let adapter = record.provider.adapter();
        let mut tracking = Tracking::none(crate::tr!(
            "saved tab: the process is not running",
            "aba guardada: o processo não está em execução"
        ));
        tracking.session = record.seen.session.clone();
        tracking.session_whole = record.seen.session_whole;
        Self {
            profile: record.profile,
            profile_name: record.profile_name.clone(),
            provider: record.provider,
            icon: if record.icon.is_empty() {
                adapter.icon().to_string()
            } else {
                record.icon.clone()
            },
            model: record.model.clone(),
            effort: record.effort.clone(),
            role: None,
            unattended: Vec::new(),
            mode: record.mode,
            started_at: record.started_at,
            tracking,
            record: Some(record.id),
            instructions_bytes: 0,
            memory: MemoryNotice::NotSent(
                crate::tr!(
                    "saved tab: the process is not running",
                    "aba guardada: o processo não está em execução"
                )
                .to_string(),
            ),
        }
    }

    /// O que o CLI informou desta execução, na forma em que é guardado: o
    /// que o perfil pediu não entra (o CLI pode estar usando outra coisa).
    pub fn seen(&self) -> Seen {
        let informed = |shown: Option<(String, Source)>| {
            shown
                .filter(|(_, source)| *source != Source::Profile)
                .map(|(value, _)| value)
        };
        Seen {
            session: self.tracking.session.clone(),
            session_whole: self.tracking.session_whole,
            model: informed(self.model_shown()),
            effort: informed(self.effort_shown()),
            tokens: self
                .tracking
                .usage
                .as_ref()
                .filter(|usage| usage.counted)
                .map(|usage| usage.tokens.clone()),
        }
    }

    /// O modelo em uso, com a fonte: o que o CLI informa vale antes do que
    /// o perfil pediu — que o CLI pode não estar usando.
    pub fn model_shown(&self) -> Option<(String, Source)> {
        let tracking = &self.tracking;
        let reported = tracking
            .reported
            .as_ref()
            .map(|reported| (reported.model.clone(), Source::Title));
        let read = || {
            let model = tracking.usage.as_ref()?.model.clone()?;
            Some((model, Source::SessionFile))
        };
        let asked = || Some((self.model.clone()?, Source::Profile));
        reported.or_else(read).or_else(asked)
    }

    /// O esforço em uso, com a fonte, na mesma ordem de [`Self::model_shown`].
    pub fn effort_shown(&self) -> Option<(String, Source)> {
        let tracking = &self.tracking;
        let reported = tracking
            .reported
            .as_ref()
            .map(|reported| (reported.effort.clone(), Source::Title));
        let read = || {
            let effort = tracking.usage.as_ref()?.effort.clone()?;
            Some((effort, Source::SessionFile))
        };
        let asked = || Some((self.effort.clone()?, Source::Profile));
        reported.or_else(read).or_else(asked)
    }
}

/// Campo de uma linha: sem controles, sem espaços nas pontas, tamanho contido.
fn single_line(field: &'static str, text: &str) -> Result<String, ProfileError> {
    let text = text.trim();
    if text.chars().any(char::is_control) {
        return Err(ProfileError::Control(field));
    }
    if text.len() > MAX_FIELD_BYTES {
        return Err(ProfileError::TooLong(field));
    }
    Ok(text.to_string())
}

/// Campo livre (argumentos, variáveis): quebras de linha valem como espaço.
fn bounded(field: &'static str, text: &str) -> Result<String, ProfileError> {
    let text = text.trim();
    if text
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
    {
        return Err(ProfileError::Control(field));
    }
    if text.len() > MAX_FIELD_BYTES {
        return Err(ProfileError::TooLong(field));
    }
    Ok(text.to_string())
}

/// Separa um texto em argumentos, como um shell: espaços separam, aspas
/// simples preservam tudo, aspas duplas aceitam `\"` e `\\`, e uma barra
/// invertida fora de aspas preserva o caractere seguinte. Nada é expandido
/// (`$VAR`, `~`, `*` chegam ao programa como foram escritos).
pub fn split_args(text: &str) -> Result<Vec<String>, String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut started = false;
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() => {
                if started {
                    args.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            '\'' => {
                started = true;
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(inner) => current.push(inner),
                        None => {
                            return Err(crate::tr!(
                                "unclosed single quote",
                                "aspas simples sem fechamento"
                            )
                            .to_string());
                        }
                    }
                }
            }
            '"' => {
                started = true;
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') => match chars.next() {
                            Some(escaped @ ('"' | '\\')) => current.push(escaped),
                            Some(other) => {
                                current.push('\\');
                                current.push(other);
                            }
                            None => {
                                return Err(crate::tr!(
                                    "unclosed double quote",
                                    "aspas duplas sem fechamento"
                                )
                                .to_string());
                            }
                        },
                        Some(inner) => current.push(inner),
                        None => {
                            return Err(crate::tr!(
                                "unclosed double quote",
                                "aspas duplas sem fechamento"
                            )
                            .to_string());
                        }
                    }
                }
            }
            '\\' => match chars.next() {
                Some(escaped) => {
                    started = true;
                    current.push(escaped);
                }
                None => {
                    return Err(crate::tr!(
                        "backslash with nothing after it",
                        "barra invertida sem nada depois"
                    )
                    .to_string());
                }
            },
            other => {
                started = true;
                current.push(other);
            }
        }
    }
    if started {
        args.push(current);
    }
    if args.iter().any(|arg| arg.contains('\0')) {
        return Err(crate::tr!(
            "an argument cannot contain the null character",
            "um argumento não pode conter o caractere nulo"
        )
        .to_string());
    }
    Ok(args)
}

/// Lê variáveis de ambiente no formato `NOME=valor`, separadas por espaços
/// ou quebras de linha (aspas como em [`split_args`]).
pub fn parse_env(text: &str) -> Result<Vec<(String, String)>, ProfileError> {
    let mut vars: Vec<(String, String)> = Vec::new();
    for entry in split_args(text).map_err(ProfileError::Env)? {
        let Some((name, value)) = entry.split_once('=') else {
            return Err(ProfileError::Env(crate::trf!(
                "`{entry}` is not in NAME=value format",
                "`{entry}` não está no formato NOME=valor"
            )));
        };
        let mut letters = name.chars();
        let valid = letters
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && letters.all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !valid {
            return Err(ProfileError::Env(crate::trf!(
                "`{name}` is not a valid variable name",
                "`{name}` não é um nome de variável válido"
            )));
        }
        if looks_like_credential(name) {
            return Err(ProfileError::Credential(name.to_string()));
        }
        if let Some(what) = secret_shape(value) {
            return Err(ProfileError::Secret {
                field: crate::tr!("environment variables", "variáveis de ambiente"),
                what,
            });
        }
        if vars.iter().any(|(known, _)| known == name) {
            return Err(ProfileError::Env(crate::trf!(
                "`{name}` appears twice",
                "`{name}` aparece duas vezes"
            )));
        }
        vars.push((name.to_string(), value.to_string()));
    }
    Ok(vars)
}

/// Se o nome de uma variável de ambiente indica um segredo.
///
/// O nome é dividido nos sublinhados e cada parte é comparada sem distinguir
/// maiúsculas: as palavras `KEY`, `KEYS`, `PAT`, `AUTH`, `PWD`, `PASS` e
/// `TOKEN`; o que termina em `KEY`, `KEYS` ou `TOKEN` (`APIKEY`,
/// `AUTHTOKEN`); e o que contém `SECRET`, `PASSW`, `PASSPHRASE` ou
/// `CREDENTIAL`. `TOKENS`, no plural, é aceito: costuma ser uma contagem
/// (`MAX_OUTPUT_TOKENS`), não um segredo.
///
/// É uma heurística: prefere recusar um nome inofensivo (`MONKEY`) a guardar
/// um segredo, e não pega um segredo em uma variável de nome neutro — para
/// isso há [`secret_shape`], que olha o valor.
pub fn looks_like_credential(name: &str) -> bool {
    const WORDS: [&str; 7] = ["KEY", "KEYS", "PAT", "AUTH", "PWD", "PASS", "TOKEN"];
    const ENDINGS: [&str; 3] = ["KEY", "KEYS", "TOKEN"];
    const PARTS: [&str; 4] = ["SECRET", "PASSW", "PASSPHRASE", "CREDENTIAL"];
    let upper = name.to_ascii_uppercase();
    // Nomes conhecidos que só parecem: o diretório corrente do shell e o
    // endereço do agente de SSH (um caminho, não uma chave).
    if matches!(upper.as_str(), "PWD" | "OLDPWD" | "SSH_AUTH_SOCK") {
        return false;
    }
    upper.split('_').any(|word| {
        WORDS.contains(&word)
            || ENDINGS.iter().any(|ending| word.ends_with(ending))
            || PARTS.iter().any(|part| word.contains(part))
    })
}

/// Formatos conhecidos de segredo dentro de um texto: o que é, se houver.
///
/// Confere o **valor** de uma variável de ambiente e cada argumento livre de
/// um perfil, que o banco guardaria em texto puro: chaves privadas,
/// cabeçalhos de autorização, URLs com senha e chaves de API com prefixos
/// conhecidos. Também é uma heurística — um segredo sem formato reconhecível
/// passa.
pub fn secret_shape(text: &str) -> Option<&'static str> {
    if text.contains("-----BEGIN") && text.contains("PRIVATE KEY") {
        return Some(crate::tr!("a private key", "uma chave privada"));
    }
    let lower = text.to_ascii_lowercase();
    let bearer = lower.match_indices("bearer ").any(|(at, word)| {
        let token = lower[at + word.len()..].trim_start();
        token.chars().take_while(|c| !c.is_whitespace()).count() >= 8
    });
    if bearer || lower.contains("authorization:") {
        return Some(crate::tr!(
            "an authorization header",
            "um cabeçalho de autorização"
        ));
    }
    let with_password = text.match_indices("://").any(|(at, mark)| {
        let authority: &str = text[at + mark.len()..]
            .split(|c: char| c.is_whitespace() || matches!(c, '/' | '?' | '#' | '"' | '\''))
            .next()
            .unwrap_or("");
        authority
            .rsplit_once('@')
            .and_then(|(user, _)| user.split_once(':'))
            .is_some_and(|(_, password)| !password.is_empty())
    });
    if with_password {
        return Some(crate::tr!("a URL with a password", "uma URL com senha"));
    }
    const PREFIXES: [&str; 19] = [
        "sk-",
        "sk_live_",
        "sk_test_",
        "rk_live_",
        "xapp-",
        "xoxe-",
        // O começo de um JWT (`{"` em base64).
        "eyJ",
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "ghr_",
        "github_pat_",
        "glpat-",
        "xoxb-",
        "xoxp-",
        "xoxa-",
        "AKIA",
        "AIza",
    ];
    let key = PREFIXES.iter().any(|prefix| {
        text.match_indices(prefix).any(|(at, _)| {
            let starts_a_word = text[..at]
                .chars()
                .next_back()
                .is_none_or(|c| !c.is_ascii_alphanumeric());
            let tail = text[at + prefix.len()..]
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
                .count();
            starts_a_word && tail >= 16
        })
    });
    key.then_some(crate::tr!("an API key", "uma chave de API"))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    fn settings(provider: Provider) -> ProfileSettings {
        ProfileSettings::default_for(provider)
    }

    fn args_of(settings: &ProfileSettings, mode: LaunchMode) -> Vec<String> {
        settings.arguments(mode, None, &[]).expect("argumentos")
    }

    #[test]
    fn default_profiles_add_nothing_to_the_command_line() {
        for provider in Provider::ALL {
            let profile = settings(provider);
            assert_eq!(profile.validated().as_ref(), Ok(&profile));
            assert!(
                args_of(&profile, LaunchMode::New).is_empty(),
                "{provider:?}"
            );
            assert!(profile.unattended().is_empty());
            assert_eq!(profile.instructions_text(), None);
            assert_eq!(profile.icon(), provider.adapter().icon());
        }
    }

    #[test]
    fn fields_are_trimmed_and_checked() {
        let mut profile = settings(Provider::Claude);
        profile.name = "  Claude Architect ".to_string();
        profile.model = " opus ".to_string();
        profile.effort = "high".to_string();
        profile.role = " Arquiteto ".to_string();
        profile.icon = " ◆ ".to_string();
        let checked = profile.validated().expect("válido");
        assert_eq!(checked.name, "Claude Architect");
        assert_eq!(checked.model, "opus");
        assert_eq!(checked.role, "Arquiteto");
        assert_eq!(checked.icon(), "◆");

        let refused = |change: fn(&mut ProfileSettings)| {
            let mut profile = settings(Provider::Claude);
            change(&mut profile);
            profile.validated().expect_err("deveria recusar")
        };
        assert_eq!(
            refused(|p| p.name = "  ".to_string()),
            ProfileError::Name(NameError::Empty)
        );
        assert_eq!(refused(|p| p.icon = "ab".to_string()), ProfileError::Icon);
        assert_eq!(
            refused(|p| p.model = "--dangerously".to_string()),
            ProfileError::Model
        );
        assert_eq!(
            refused(|p| p.model = "gpt 5".to_string()),
            ProfileError::Model
        );
        assert_eq!(
            refused(|p| p.executable = "bin/claude".to_string()),
            ProfileError::Executable
        );
        assert_eq!(
            refused(|p| p.role = "x".repeat(MAX_ROLE_CHARS + 1)),
            ProfileError::Role
        );
        assert_eq!(
            refused(|p| p.instructions = "x".repeat(MAX_INSTRUCTIONS_BYTES + 1)),
            ProfileError::InstructionsTooLong
        );
        assert_eq!(
            refused(|p| p.instructions = "a\u{1b}[31mb".to_string()),
            ProfileError::Control("instruções")
        );
        assert_eq!(
            refused(|p| p.permissions = vec![("mode".to_string(), "tudo".to_string())]),
            ProfileError::Permission("mode=tudo".to_string())
        );
        assert!(matches!(
            refused(|p| p.args = "--name 'sem fim".to_string()),
            ProfileError::Args(_)
        ));
    }

    #[test]
    fn effort_follows_what_each_cli_documents() {
        // Claude Code e Antigravity listam os valores na ajuda.
        let mut claude = settings(Provider::Claude);
        claude.effort = "xhigh".to_string();
        assert!(claude.validated().is_ok());
        claude.effort = "none".to_string();
        assert!(matches!(claude.validated(), Err(ProfileError::Effort(_))));
        let mut agy = settings(Provider::Antigravity);
        agy.effort = "none".to_string();
        assert!(agy.validated().is_ok());

        // No Codex os valores dependem do modelo: só a forma é conferida.
        let mut codex = settings(Provider::Codex);
        codex.effort = "ultra".to_string();
        assert!(codex.validated().is_ok());
        codex.effort = "muito alto".to_string();
        assert_eq!(codex.validated(), Err(ProfileError::EffortFormat));
    }

    #[test]
    fn role_and_instructions_become_one_text() {
        let mut profile = settings(Provider::Codex);
        profile.role = "Backend Developer".to_string();
        assert_eq!(
            profile.instructions_text().as_deref(),
            Some("Papel: Backend Developer")
        );
        profile.instructions = "Escreva testes.\nNão mexa no front.\n".to_string();
        assert_eq!(
            profile.instructions_text().as_deref(),
            Some("Papel: Backend Developer\n\nEscreva testes.\nNão mexa no front.")
        );
        profile.role.clear();
        assert_eq!(
            profile.instructions_text().as_deref(),
            Some("Escreva testes.\nNão mexa no front.")
        );
    }

    #[test]
    fn arguments_are_split_like_a_shell_would() {
        let split = |text: &str| split_args(text).expect("válido");
        assert_eq!(split(""), Vec::<String>::new());
        assert_eq!(
            split("  --search   --add-dir ../lib "),
            ["--search", "--add-dir", "../lib"]
        );
        assert_eq!(
            split(r#"-n "Revisão de código" 'a "b" c'"#),
            ["-n", "Revisão de código", "a \"b\" c"]
        );
        assert_eq!(
            split(r#""a \"b\" \\ \n" c\ d ''"#),
            ["a \"b\" \\ \\n", "c d", ""]
        );
        // Nada é expandido.
        assert_eq!(split("$HOME ~ *.rs"), ["$HOME", "~", "*.rs"]);
        assert!(split_args("'aberto").is_err());
        assert!(split_args("\"aberto").is_err());
        assert!(split_args("fim\\").is_err());
    }

    #[test]
    fn environment_variables_are_parsed_and_checked() {
        assert_eq!(
            parse_env("RUST_LOG=debug\nNOME=\"com espaço\" VAZIA="),
            Ok(vec![
                ("RUST_LOG".to_string(), "debug".to_string()),
                ("NOME".to_string(), "com espaço".to_string()),
                ("VAZIA".to_string(), String::new()),
            ])
        );
        assert!(matches!(parse_env("SEM_VALOR"), Err(ProfileError::Env(_))));
        assert!(matches!(parse_env("1X=1"), Err(ProfileError::Env(_))));
        assert!(matches!(parse_env("A-B=1"), Err(ProfileError::Env(_))));
        assert!(matches!(parse_env("A=1 A=2"), Err(ProfileError::Env(_))));
    }

    #[test]
    fn credentials_are_not_stored() {
        for name in [
            "OPENAI_API_KEY",
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_AUTH_TOKEN",
            "GEMINI_API_KEY",
            "GITHUB_TOKEN",
            "AWS_SECRET_ACCESS_KEY",
            "db_password",
        ] {
            assert_eq!(
                parse_env(&format!("{name}=abc")),
                Err(ProfileError::Credential(name.to_string())),
                "{name}"
            );
        }
        // Nomes compostos e abreviações comuns também.
        for name in [
            "PGPASSWORD",
            "MYSQL_PWD",
            "SMTP_PASS",
            "GH_PAT",
            "OPENAIKEY",
            "SECRETKEY",
            "NPM_AUTH",
            "NGROK_AUTHTOKEN",
            "CLIENTSECRET",
            "SSH_PASSPHRASE",
        ] {
            assert!(looks_like_credential(name), "{name}");
        }
        // Palavras parecidas que não são segredos continuam aceitas.
        for name in [
            "GIT_AUTHOR_NAME",
            "KEYBOARD",
            "KEYBOARD_LAYOUT",
            "TOKENIZERS_PARALLELISM",
            "PASSIVE_MODE",
            "COMPASS",
            "PWD",
            "OLDPWD",
            "SSH_AUTH_SOCK",
            "MAX_OUTPUT_TOKENS",
        ] {
            assert!(parse_env(&format!("{name}=abc")).is_ok(), "{name}");
        }
        let mut profile = settings(Provider::Codex);
        profile.env = "OPENAI_API_KEY=sk-123".to_string();
        assert_eq!(
            profile.validated(),
            Err(ProfileError::Credential("OPENAI_API_KEY".to_string()))
        );
    }

    #[test]
    fn instructions_that_mention_an_option_do_not_activate_it() {
        // O texto das instruções é dado: citar uma opção não a liga, nem no
        // Claude (um argumento só) nem no Codex (uma chave de configuração).
        for provider in Provider::ALL {
            let mut profile = settings(provider);
            profile.instructions =
                "Nunca use --dangerously-skip-permissions nem -a never --yolo.".to_string();
            profile.role = "--yolo".to_string();
            let profile = profile.validated().expect("perfil válido");
            assert!(profile.unattended().is_empty(), "{provider:?}");
        }
        // Já o mesmo texto no campo de argumentos é apontado.
        let mut profile = settings(Provider::Codex);
        profile.args = "--yolo".to_string();
        assert_eq!(profile.unattended(), ["--yolo"]);
        // Um perfil do Claude cujo executável é o Codex.
        let mut profile = settings(Provider::Claude);
        profile.executable = "codex".to_string();
        profile.args = "-a never".to_string();
        assert_eq!(profile.unattended(), ["--ask-for-approval never"]);
    }

    #[test]
    fn secrets_are_recognized_by_their_shape() {
        for (text, what) in [
            ("sk-abcdefghijklmnop1234", "uma chave de API"),
            (
                "{\"env\":{\"X\":\"sk-ant-api03-abcdefghijklmnop\"}}",
                "uma chave de API",
            ),
            ("ghp_abcdefghijklmnopqrstuvwx", "uma chave de API"),
            ("github_pat_11ABCDEFG0abcdefghij", "uma chave de API"),
            ("AKIAIOSFODNN7EXAMPLE12", "uma chave de API"),
            ("sk_live_abcdefghijklmnop1234", "uma chave de API"),
            ("xapp-1-A0123456789-abcdefghijkl", "uma chave de API"),
            (
                "token: eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.e30.abc",
                "uma chave de API",
            ),
            ("Authorization: Basic abc", "um cabeçalho de autorização"),
            ("X-Api: Bearer abcdefgh1234", "um cabeçalho de autorização"),
            ("postgres://app:s3nha@db.local/app", "uma URL com senha"),
            ("-----BEGIN OPENSSH PRIVATE KEY-----", "uma chave privada"),
        ] {
            assert_eq!(secret_shape(text), Some(what), "{text}");
        }
        // O que só se parece de longe não é recusado.
        for text in [
            "",
            "sk-curto",
            "task-abcdefghijklmnop1234",
            "https://example.com/a:b@c",
            "https://usuario@example.com/",
            "ssh://git@github.com/org/repo.git",
            "--add-dir",
            "bearer",
            "risk-assessment-of-the-whole-thing",
            "eyJ",
            "o prefixo sk_live_ é do provedor de pagamentos",
        ] {
            assert_eq!(secret_shape(text), None, "{text}");
        }

        // No perfil: o valor de uma variável de nome neutro e um argumento.
        let mut profile = settings(Provider::Claude);
        profile.env = "DATABASE_URL=postgres://app:s3nha@db.local/app".to_string();
        assert_eq!(
            profile.validated(),
            Err(ProfileError::Secret {
                field: "variáveis de ambiente",
                what: "uma URL com senha"
            })
        );
        let mut profile = settings(Provider::Claude);
        profile.args =
            "--settings '{\"env\":{\"ANTHROPIC_API_KEY\":\"sk-ant-api03-abcdefghijklmnop\"}}'"
                .to_string();
        assert_eq!(
            profile.validated(),
            Err(ProfileError::Secret {
                field: "argumentos",
                what: "uma chave de API"
            })
        );
    }

    #[test]
    fn unattended_options_are_pointed_out_wherever_they_come_from() {
        // Escolhida no campo de permissões…
        let mut codex = settings(Provider::Codex);
        codex.permissions = vec![("approval".to_string(), "never".to_string())];
        assert_eq!(codex.unattended(), ["--ask-for-approval never"]);
        // …ou escrita nos argumentos adicionais.
        let mut claude = settings(Provider::Claude);
        claude.args = "--dangerously-skip-permissions".to_string();
        assert_eq!(claude.unattended(), ["--dangerously-skip-permissions"]);
        // Escolhas que mantêm as confirmações não são apontadas.
        let mut careful = settings(Provider::Codex);
        careful.permissions = vec![
            ("sandbox".to_string(), "read-only".to_string()),
            ("approval".to_string(), "on-request".to_string()),
        ];
        assert!(careful.unattended().is_empty());
        assert_eq!(careful.summary(), ["read-only", "on-request"]);
    }

    #[test]
    fn executable_is_found_by_name_or_by_path() {
        let dir = std::env::temp_dir().join(format!("clt-profile-exe-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("bin")).unwrap();
        for name in ["codex", "bin/meu-codex", "sem-permissao"] {
            fs::write(dir.join(name), "#!/bin/sh\n").unwrap();
        }
        for name in ["codex", "bin/meu-codex"] {
            fs::set_permissions(dir.join(name), fs::Permissions::from_mode(0o755)).unwrap();
        }
        let path = Some(dir.as_os_str());
        let home = Some(dir.as_os_str());

        let mut profile = settings(Provider::Codex);
        assert_eq!(
            profile.resolve_executable(path, home),
            Ok(dir.join("codex"))
        );
        assert_eq!(
            profile.resolve_executable(None, home),
            Err("`codex` não encontrado no PATH".to_string())
        );
        profile.executable = "sem-permissao".to_string();
        assert_eq!(
            profile.resolve_executable(path, home),
            Err("`sem-permissao` não encontrado no PATH".to_string())
        );
        profile.executable = "~/bin/meu-codex".to_string();
        assert_eq!(
            profile.resolve_executable(None, home),
            Ok(dir.join("bin/meu-codex"))
        );
        profile.executable = dir.join("nada").display().to_string();
        assert!(profile.resolve_executable(path, home).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn spawn_spec_carries_arguments_directory_and_environment() {
        let mut profile = settings(Provider::Claude);
        profile.model = "sonnet".to_string();
        profile.env = "RUST_LOG=debug".to_string();
        let spec = profile
            .spawn_spec(
                Path::new("/usr/bin/claude"),
                Path::new("/tmp/projeto"),
                LaunchMode::New,
                None,
                &["--session-id=x".to_string()],
                None,
            )
            .expect("comando");
        assert_eq!(spec.program, "/usr/bin/claude");
        // O que o CLT acrescenta vem depois das escolhas do perfil.
        assert_eq!(spec.args, ["--model=sonnet", "--session-id=x"]);
        assert_eq!(spec.cwd.as_deref(), Some(Path::new("/tmp/projeto")));
        assert_eq!(spec.env, [("RUST_LOG".to_string(), "debug".to_string())]);
        // Com um aviso do CLT, ele vai pelo canal das instruções.
        let spec = profile
            .spawn_spec(
                Path::new("/usr/bin/claude"),
                Path::new("/tmp/projeto"),
                LaunchMode::New,
                None,
                &[],
                Some("Aviso."),
            )
            .expect("comando");
        assert_eq!(
            spec.args,
            ["--model=sonnet", "--append-system-prompt=Aviso."]
        );
    }

    #[test]
    fn a_clt_notice_goes_after_the_instructions_by_the_same_channel() {
        let with = |provider, mode| {
            let mut profile = settings(provider);
            profile.role = "Revisor".to_string();
            profile.instructions = "Revise.".to_string();
            profile
                .arguments_with(mode, None, &[], Some("Memória em /p.\nLeia."))
                .expect("argumentos")
        };
        assert_eq!(
            with(Provider::Claude, LaunchMode::New),
            ["--append-system-prompt=Papel: Revisor\n\nRevise.\n\nMemória em /p.\nLeia."]
        );
        assert_eq!(
            with(Provider::Codex, LaunchMode::New),
            [
                "--config",
                "developer_instructions=\"Papel: Revisor\\n\\nRevise.\\n\\nMemória em \
                 /p.\\nLeia.\""
            ]
        );
        assert_eq!(
            with(Provider::Antigravity, LaunchMode::New),
            ["--prompt-interactive=Papel: Revisor\n\nRevise.\n\nMemória em /p.\nLeia."]
        );
        // Sem instruções no perfil, o aviso vai sozinho — onde há um canal
        // que não custa uma resposta do modelo.
        for (provider, expected) in [
            (Provider::Claude, "--append-system-prompt=Aviso."),
            (Provider::Codex, "developer_instructions=\"Aviso.\""),
        ] {
            let profile = settings(provider);
            assert_eq!(profile.notice_obstacle(LaunchMode::New), None);
            assert_eq!(profile.notice_obstacle(LaunchMode::Resume), None);
            let args = profile
                .arguments_with(LaunchMode::New, None, &[], Some("Aviso."))
                .expect("argumentos");
            assert_eq!(args.last().map(String::as_str), Some(expected));
            // Sem aviso, nada muda.
            assert_eq!(args_of(&profile, LaunchMode::New), Vec::<String>::new());
        }
    }

    #[test]
    fn where_instructions_are_a_message_the_notice_only_rides_with_one() {
        let mut profile = settings(Provider::Antigravity);
        // O perfil não envia mensagem: o aviso, sozinho, custaria uma
        // resposta do modelo a cada abertura.
        let why = profile.notice_obstacle(LaunchMode::New).expect("motivo");
        assert!(why.contains("custa uma resposta do modelo"), "{why}");
        assert_eq!(profile.instructions_delivered(LaunchMode::New), 0);
        profile.instructions = "Revise.".to_string();
        assert_eq!(profile.notice_obstacle(LaunchMode::New), None);
        assert_eq!(profile.instructions_delivered(LaunchMode::New), 7);
        // Ao continuar uma conversa, nenhuma mensagem é enviada.
        let why = profile
            .notice_obstacle(LaunchMode::ContinueLast)
            .expect("motivo");
        assert!(why.contains("a conversa já começou"), "{why}");
        assert_eq!(profile.instructions_delivered(LaunchMode::ContinueLast), 0);
        // Nos outros CLIs as instruções valem em qualquer abertura.
        let mut claude = settings(Provider::Claude);
        claude.role = "Revisor".to_string();
        assert_eq!(claude.instructions_delivered(LaunchMode::Resume), 14);
    }

    #[test]
    fn what_is_said_about_the_notice_is_what_the_command_line_carries() {
        // O que o CLT registra como entregue tem de ser o que os argumentos
        // levam, em todo CLI e em todo modo de abertura.
        for provider in Provider::ALL {
            for mode in [
                LaunchMode::New,
                LaunchMode::ContinueLast,
                LaunchMode::Resume,
            ] {
                let mut profile = settings(provider);
                profile.instructions = "Revise com cuidado.".to_string();
                let args = profile
                    .arguments_with(mode, Some("id"), &[], Some("AVISO-DO-CLT"))
                    .expect("argumentos");
                let carried = |text: &str| args.iter().any(|arg| arg.contains(text));
                assert_eq!(
                    carried("AVISO-DO-CLT"),
                    profile.notice_obstacle(mode).is_none(),
                    "{provider:?} {mode:?}: {args:?}"
                );
                assert_eq!(
                    carried("Revise com cuidado."),
                    profile.instructions_delivered(mode) > 0,
                    "{provider:?} {mode:?}: {args:?}"
                );
            }
        }
    }

    #[test]
    fn the_extra_arguments_of_a_profile_come_after_what_clt_adds() {
        // Um perfil pode passar as próprias instruções nos argumentos
        // extras. O CLT não as tira nem as funde: elas vão depois do que ele
        // acrescenta, e é o CLI quem decide o que vale — por isso `/context`
        // diz o que foi pedido, e não o que o agente recebeu.
        let mut claude = settings(Provider::Claude);
        claude.args = "--append-system-prompt=DO-PERFIL".to_string();
        let args = claude
            .arguments_with(LaunchMode::New, None, &[], Some("AVISO-DO-CLT"))
            .expect("argumentos");
        let at = |needle: &str| args.iter().position(|arg| arg.contains(needle));
        assert!(at("AVISO-DO-CLT") < at("DO-PERFIL"), "{args:?}");
        assert!(at("AVISO-DO-CLT").is_some() && at("DO-PERFIL").is_some());

        let mut codex = settings(Provider::Codex);
        codex.args = "--config developer_instructions=\"DO-PERFIL\"".to_string();
        let args = codex
            .arguments_with(LaunchMode::New, None, &[], Some("AVISO-DO-CLT"))
            .expect("argumentos");
        let at = |needle: &str| args.iter().position(|arg| arg.contains(needle));
        assert!(at("AVISO-DO-CLT") < at("DO-PERFIL"), "{args:?}");
        assert!(at("AVISO-DO-CLT").is_some() && at("DO-PERFIL").is_some());
    }

    #[test]
    fn permissions_survive_the_stored_format() {
        let mut profile = settings(Provider::Codex);
        profile.permissions = vec![
            ("sandbox".to_string(), "workspace-write".to_string()),
            ("approval".to_string(), "on-request".to_string()),
        ];
        let text = profile.permissions_text();
        assert_eq!(text, "sandbox=workspace-write\napproval=on-request");
        assert_eq!(
            ProfileSettings::parse_permissions(&text),
            profile.permissions
        );
        assert!(ProfileSettings::parse_permissions("").is_empty());
    }

    #[test]
    fn an_instance_keeps_what_was_asked_at_launch() {
        let mut settings = settings(Provider::Codex);
        settings.name = "Codex Backend".to_string();
        settings.model = "gpt-5.5".to_string();
        settings.role = "Backend".to_string();
        let profile = Profile {
            id: ProfileId(4),
            settings,
        };
        let instance = AgentInstance::new(
            &profile,
            LaunchMode::ContinueLast,
            Timestamp(9),
            Tracking::none("teste"),
        );
        assert_eq!(instance.profile, ProfileId(4));
        assert_eq!(instance.profile_name, "Codex Backend");
        assert_eq!(instance.model.as_deref(), Some("gpt-5.5"));
        assert_eq!(instance.effort, None);
        assert_eq!(instance.role.as_deref(), Some("Backend"));
        assert_eq!(instance.icon, "⌘");
        assert_eq!(instance.mode, LaunchMode::ContinueLast);
        assert!(instance.unattended.is_empty());
    }

    #[test]
    fn what_is_saved_of_an_instance_is_only_what_the_cli_informed() {
        use crate::agents::usage::{Channel, Reported, SessionUsage, Tokens};

        let mut settings = settings(Provider::Codex);
        settings.model = "gpt-pedido".to_string();
        settings.effort = "high".to_string();
        let profile = Profile {
            id: ProfileId(4),
            settings,
        };
        let mut instance = AgentInstance::new(
            &profile,
            LaunchMode::New,
            Timestamp(9),
            Tracking::by(Channel::Title, None),
        );
        // Antes de o CLI dizer algo, o que o perfil pediu não é "visto".
        assert_eq!(instance.seen(), Seen::default());
        assert_eq!(instance.record, None);

        let id = "01a2be76-daf6-7cd3-8b04-b1322a445aac";
        instance.tracking.report(Some(Reported {
            model: "GPT A".to_string(),
            effort: "low".to_string(),
            session: Some(id.to_string()),
            session_whole: true,
            ..Reported::default()
        }));
        let seen = instance.seen();
        assert_eq!(seen.session.as_deref(), Some(id));
        assert!(seen.session_whole);
        assert_eq!(seen.model.as_deref(), Some("GPT A"));
        assert_eq!(seen.effort.as_deref(), Some("low"));
        // O título traz números arredondados: não são uma contagem.
        assert_eq!(seen.tokens, None);

        // Um arquivo de sessão ainda sem contagem não vira zero.
        instance.tracking.usage = Some(SessionUsage::default());
        assert_eq!(instance.seen().tokens, None);
        let tokens = Tokens {
            input: 100,
            output: 20,
            ..Tokens::default()
        };
        instance.tracking.usage = Some(SessionUsage {
            counted: true,
            tokens: tokens.clone(),
            ..SessionUsage::default()
        });
        assert_eq!(instance.seen().tokens, Some(tokens));
    }

    #[test]
    fn a_saved_tab_knows_its_conversation_and_follows_nothing() {
        use crate::agents::instance::{Ending, InstanceRecord};
        use crate::agents::usage::Channel;
        use crate::chats::ChatId;

        let record = InstanceRecord {
            id: InstanceId(7),
            chat: ChatId(1),
            profile: ProfileId(4),
            profile_name: "Codex Backend".to_string(),
            provider: Provider::Codex,
            icon: String::new(),
            label: "Codex Backend 2".to_string(),
            mode: LaunchMode::Resume,
            model: Some("gpt-pedido".to_string()),
            effort: None,
            seen: Seen {
                session: Some("01a2be76".to_string()),
                session_whole: false,
                model: Some("GPT A".to_string()),
                effort: None,
                tokens: None,
            },
            started_at: Timestamp(100),
            ended_at: Some(Timestamp(5_100)),
            ending: Some(Ending::Closed),
            open: true,
            owner: None,
        };
        let instance = AgentInstance::saved(&record);
        assert_eq!(instance.record, Some(InstanceId(7)));
        assert_eq!(instance.profile, ProfileId(4));
        assert_eq!(instance.profile_name, "Codex Backend");
        // Sem ícone guardado, o do provedor.
        assert_eq!(instance.icon, "⌘");
        assert_eq!(instance.mode, LaunchMode::Resume);
        assert_eq!(instance.started_at, Timestamp(100));
        assert_eq!(instance.tracking.session.as_deref(), Some("01a2be76"));
        assert!(!instance.tracking.session_whole);
        assert!(matches!(instance.tracking.channel, Channel::None(_)));
        // O que o CLI informou naquela execução não é dado como atual: só o
        // que o perfil pedia aparece, e marcado como do perfil.
        assert_eq!(
            instance.model_shown(),
            Some(("gpt-pedido".to_string(), Source::Profile))
        );
        // E o que é guardado de uma aba guardada não inventa nada.
        let seen = instance.seen();
        assert_eq!(seen.model, None);
        assert_eq!(seen.tokens, None);
        assert_eq!(record.session_short().as_deref(), Some("01a2be76"));
        assert_eq!(record.seconds(), Some(5));
        assert_eq!(record.resumable_session(), None);
    }
}
