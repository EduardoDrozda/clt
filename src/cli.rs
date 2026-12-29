//! Argumentos de linha de comando.

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};

use crate::agents::{Interface, Provider};
use crate::profile_cli::{parse_interface, parse_provider};
use crate::sim::SimArgs;

/// CLT — Command Line Team. Contrate agentes, não funcionários.
#[derive(Debug, Parser)]
#[command(name = "clt", version, about, long_about = None)]
pub struct Cli {
    /// Diretório em que o CLT é aberto (padrão: o atual): define a sessão e
    /// onde nascem os terminais de --open e --exec.
    #[arg(short = 'C', long, value_name = "DIR")]
    pub cwd: Option<PathBuf>,

    /// Abre um agente ou shell ao iniciar (pode ser repetido): o nome de um
    /// perfil, `codex`, `claude` ou `antigravity` (o primeiro perfil do
    /// provedor), ou `shell`.
    #[arg(short, long, value_name = "PERFIL")]
    pub open: Vec<String>,

    /// Abre um terminal executando o comando via `sh -c` (pode ser repetido).
    #[arg(short, long, value_name = "COMANDO")]
    pub exec: Vec<String>,

    /// Linhas de scrollback mantidas por terminal, só nesta execução
    /// (sem a opção: a configuração `terminal.scrollback`, padrão 2000).
    #[arg(long, value_name = "LINHAS")]
    pub scrollback: Option<usize>,

    /// Não captura o mouse (a seleção nativa do terminal volta a funcionar).
    #[arg(long)]
    pub no_mouse: bool,

    /// Nível de log gravado em ~/.clt/logs/clt.log, só nesta execução (sem
    /// a opção: a configuração `log.level`, padrão info).
    #[arg(long, value_enum, value_name = "NÍVEL")]
    pub log_level: Option<LogLevel>,

    /// Tema de cores, só nesta execução (sem a opção: a configuração
    /// `interface.theme`).
    #[arg(long, value_enum, value_name = "TEMA")]
    pub theme: Option<ThemeName>,

    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum ThemeName {
    Clt,
    Roxo,
    Verde,
    Azul,
    Dracula,
}

impl ThemeName {
    /// O nome do tema, como nas configurações (`interface.theme`).
    pub fn key(self) -> &'static str {
        match self {
            ThemeName::Clt => "clt",
            ThemeName::Roxo => "roxo",
            ThemeName::Verde => "verde",
            ThemeName::Azul => "azul",
            ThemeName::Dracula => "dracula",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum LogLevel {
    Error,
    Warn,
    Info,
    Debug,
    Trace,
}

impl LogLevel {
    /// O nome do nível, como nas configurações (`log.level`).
    pub fn key(self) -> &'static str {
        match self {
            LogLevel::Error => "error",
            LogLevel::Warn => "warn",
            LogLevel::Info => "info",
            LogLevel::Debug => "debug",
            LogLevel::Trace => "trace",
        }
    }
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Lista os CLIs de agentes suportados e se estão instalados.
    Agents,
    /// Lista os perfis de agentes guardados.
    ListAgents,
    /// Cria um perfil de agente (o mesmo que `/create-agent`, sem a interface).
    CreateAgent(CreateAgentArgs),
    /// Altera um perfil de agente: só os campos informados mudam.
    EditAgent(EditAgentArgs),
    /// Remove um perfil de agente (pede --yes).
    RemoveAgent(RemoveAgentArgs),
    /// Mostra o uso das assinaturas dos agentes, sem enviar prompt algum,
    /// e guarda a leitura em ~/.clt/usage.json.
    Usage(UsageArgs),
    /// Simulador determinístico de agente (usado pelos testes).
    #[command(hide = true)]
    Sim(SimArgs),
}

#[derive(Debug, Args)]
pub struct UsageArgs {
    /// Imprime a leitura em JSON, como ela vai para o arquivo.
    #[arg(long)]
    pub json: bool,

    /// Repete a leitura a cada tantos segundos (no mínimo 60), até Ctrl+C.
    #[arg(long, value_name = "SEGUNDOS")]
    pub watch: Option<u64>,

    /// Não grava o arquivo.
    #[arg(long)]
    pub no_file: bool,
}

/// Os campos de um perfil que podem vir pela linha de comando. Um campo que
/// não vem fica como está (ao editar) ou vazio (ao criar).
#[derive(Debug, Default, Args)]
pub struct ProfileFields {
    /// Como o agente aparece: chat (o chat do CLT) ou terminal (o do CLI).
    /// Um perfil novo nasce em chat.
    #[arg(long, value_name = "MODO", value_parser = parse_interface)]
    pub interface: Option<Interface>,

    /// Modelo pedido ao CLI (vazio: o padrão do CLI).
    #[arg(short, long, value_name = "MODELO")]
    pub model: Option<String>,

    /// Esforço de raciocínio pedido ao CLI.
    #[arg(long, value_name = "NÍVEL")]
    pub effort: Option<String>,

    /// Papel do agente, em uma linha (ex.: "Líder técnico").
    #[arg(long, value_name = "TEXTO")]
    pub role: Option<String>,

    /// Instruções do agente.
    #[arg(long, value_name = "TEXTO", conflicts_with = "prompt_file")]
    pub prompt: Option<String>,

    /// Instruções do agente, lidas de um arquivo.
    #[arg(long, value_name = "ARQUIVO")]
    pub prompt_file: Option<PathBuf>,

    /// Permissão do CLI, no formato chave=valor (pode ser repetido; ex.:
    /// sandbox=read-only). As informadas substituem as do perfil.
    #[arg(long = "permission", value_name = "CHAVE=VALOR")]
    pub permissions: Vec<String>,

    /// Argumentos repassados ao CLI como escritos (use --args="...").
    #[arg(long, value_name = "ARGUMENTOS", allow_hyphen_values = true)]
    pub args: Option<String>,

    /// Variável de ambiente a mais para o agente (pode ser repetido).
    #[arg(long = "env", value_name = "NOME=VALOR")]
    pub env: Vec<String>,

    /// Executável do CLI: um nome de comando ou um caminho absoluto.
    #[arg(long, value_name = "COMANDO")]
    pub executable: Option<String>,

    /// Ícone do perfil: um caractere.
    #[arg(long, value_name = "CARACTERE")]
    pub icon: Option<String>,

    /// Aceita guardar opções que dispensam as confirmações do agente.
    #[arg(long)]
    pub allow_unattended: bool,
}

#[derive(Debug, Args)]
pub struct CreateAgentArgs {
    /// Nome do perfil (ex.: "Tech Lead").
    #[arg(short, long, value_name = "NOME")]
    pub name: String,

    /// O CLI do agente: codex, claude ou antigravity.
    #[arg(short, long, value_name = "CLI", value_parser = parse_provider)]
    pub provider: Provider,

    #[command(flatten)]
    pub fields: ProfileFields,
}

#[derive(Debug, Args)]
pub struct EditAgentArgs {
    /// O perfil a alterar, pelo nome (sem distinguir maiúsculas).
    #[arg(value_name = "PERFIL")]
    pub profile: String,

    /// Novo nome do perfil.
    #[arg(short, long, value_name = "NOME")]
    pub name: Option<String>,

    /// Troca o CLI do perfil: codex, claude ou antigravity.
    #[arg(short, long, value_name = "CLI", value_parser = parse_provider)]
    pub provider: Option<Provider>,

    #[command(flatten)]
    pub fields: ProfileFields,
}

#[derive(Debug, Args)]
pub struct RemoveAgentArgs {
    /// O perfil a remover, pelo nome (sem distinguir maiúsculas).
    #[arg(value_name = "PERFIL")]
    pub profile: String,

    /// Confirma a remoção.
    #[arg(long)]
    pub yes: bool,
}
