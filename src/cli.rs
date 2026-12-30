//! Argumentos de linha de comando.

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};

use crate::agents::{Interface, Provider};
use crate::profile_cli::{parse_interface, parse_provider};
use crate::sim::SimArgs;

/// CLT — Command Line Team. Hire agents, not employees.
#[derive(Debug, Parser)]
#[command(name = "clt", version, about, long_about = None)]
pub struct Cli {
    /// Directory CLT opens in (default: the current one): sets the session and
    /// where the --open and --exec terminals start.
    #[arg(short = 'C', long, value_name = "DIR")]
    pub cwd: Option<PathBuf>,

    /// Open an agent or shell on startup (repeatable): a profile name,
    /// `codex`, `claude` or `antigravity` (the provider's first profile),
    /// or `shell`.
    #[arg(short, long, value_name = "PROFILE")]
    pub open: Vec<String>,

    /// Open a terminal running the command via `sh -c` (repeatable).
    #[arg(short, long, value_name = "COMMAND")]
    pub exec: Vec<String>,

    /// Scrollback lines kept per terminal, for this run only (without it:
    /// the `terminal.scrollback` setting, default 2000).
    #[arg(long, value_name = "LINES")]
    pub scrollback: Option<usize>,

    /// Do not capture the mouse (the terminal's native selection works again).
    #[arg(long)]
    pub no_mouse: bool,

    /// Level of the log in ~/.clt/logs/clt.log, for this run only (without
    /// it: the `log.level` setting, default info).
    #[arg(long, value_enum, value_name = "LEVEL")]
    pub log_level: Option<LogLevel>,

    /// Color theme, for this run only (without it: the `interface.theme`
    /// setting).
    #[arg(long, value_enum, value_name = "THEME")]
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
    /// List the supported agent CLIs and whether they are installed.
    Agents,
    /// List the saved agent profiles.
    ListAgents,
    /// Create an agent profile (same as `/create-agent`, without the interface).
    CreateAgent(CreateAgentArgs),
    /// Edit an agent profile: only the given fields change.
    EditAgent(EditAgentArgs),
    /// Remove an agent profile (requires --yes).
    RemoveAgent(RemoveAgentArgs),
    /// Show the agents' subscription usage, without sending any prompt,
    /// and save the reading to ~/.clt/usage.json.
    Usage(UsageArgs),
    /// Deterministic agent simulator (used by tests).
    #[command(hide = true)]
    Sim(SimArgs),
}

#[derive(Debug, Args)]
pub struct UsageArgs {
    /// Print the reading as JSON, as written to the file.
    #[arg(long)]
    pub json: bool,

    /// Repeat the reading every this many seconds (at least 60), until Ctrl+C.
    #[arg(long, value_name = "SECONDS")]
    pub watch: Option<u64>,

    /// Do not write the file.
    #[arg(long)]
    pub no_file: bool,
}

/// Os campos de um perfil que podem vir pela linha de comando. Um campo que
/// não vem fica como está (ao editar) ou vazio (ao criar).
#[derive(Debug, Default, Args)]
pub struct ProfileFields {
    /// How the agent appears: chat (CLT's chat) or terminal (the CLI's).
    /// A new profile starts as chat.
    #[arg(long, value_name = "MODE", value_parser = parse_interface)]
    pub interface: Option<Interface>,

    /// Model requested from the CLI (empty: the CLI's default).
    #[arg(short, long, value_name = "MODEL")]
    pub model: Option<String>,

    /// Reasoning effort requested from the CLI.
    #[arg(long, value_name = "LEVEL")]
    pub effort: Option<String>,

    /// Agent role, in one line (e.g. "Tech lead").
    #[arg(long, value_name = "TEXT")]
    pub role: Option<String>,

    /// Agent instructions.
    #[arg(long, value_name = "TEXT", conflicts_with = "prompt_file")]
    pub prompt: Option<String>,

    /// Agent instructions, read from a file.
    #[arg(long, value_name = "FILE")]
    pub prompt_file: Option<PathBuf>,

    /// CLI permission as key=value (repeatable; e.g. sandbox=read-only).
    /// The ones given replace the profile's.
    #[arg(long = "permission", value_name = "KEY=VALUE")]
    pub permissions: Vec<String>,

    /// Arguments passed to the CLI as written (use --args="...").
    #[arg(long, value_name = "ARGS", allow_hyphen_values = true)]
    pub args: Option<String>,

    /// Extra environment variable for the agent (repeatable).
    #[arg(long = "env", value_name = "NAME=VALUE")]
    pub env: Vec<String>,

    /// CLI executable: a command name or an absolute path.
    #[arg(long, value_name = "COMMAND")]
    pub executable: Option<String>,

    /// Profile icon: one character.
    #[arg(long, value_name = "CHAR")]
    pub icon: Option<String>,

    /// Agree to save options that skip the agent's confirmations.
    #[arg(long)]
    pub allow_unattended: bool,
}

#[derive(Debug, Args)]
pub struct CreateAgentArgs {
    /// Profile name (e.g. "Tech Lead").
    #[arg(short, long, value_name = "NAME")]
    pub name: String,

    /// The agent's CLI: codex, claude or antigravity.
    #[arg(short, long, value_name = "CLI", value_parser = parse_provider)]
    pub provider: Provider,

    #[command(flatten)]
    pub fields: ProfileFields,
}

#[derive(Debug, Args)]
pub struct EditAgentArgs {
    /// Profile to edit, by name (case-insensitive).
    #[arg(value_name = "PROFILE")]
    pub profile: String,

    /// New profile name.
    #[arg(short, long, value_name = "NAME")]
    pub name: Option<String>,

    /// Change the profile's CLI: codex, claude or antigravity.
    #[arg(short, long, value_name = "CLI", value_parser = parse_provider)]
    pub provider: Option<Provider>,

    #[command(flatten)]
    pub fields: ProfileFields,
}

#[derive(Debug, Args)]
pub struct RemoveAgentArgs {
    /// Profile to remove, by name (case-insensitive).
    #[arg(value_name = "PROFILE")]
    pub profile: String,

    /// Confirm the removal.
    #[arg(long)]
    pub yes: bool,
}
