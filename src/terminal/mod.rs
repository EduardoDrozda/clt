//! Motor de terminais do CLT.
//!
//! Executa processos em pseudoterminais reais e mantém, para cada um, um
//! emulador VT com tela, scrollback e modos. Este módulo **não depende da
//! TUI**: a camada de apresentação consome [`Snapshot`]s e envia entradas em
//! tipos neutros ([`KeyInput`], [`MouseInput`]). É essa fronteira que permite,
//! no futuro, extrair o motor para um daemon local sem reescrever a interface.
//!
//! Organização:
//!
//! - [`manager`]: ciclo de vida do conjunto de terminais.
//! - [`session`]: um terminal = processo + PTY + emulador + threads de E/S.
//! - [`emulator`]: adaptação do `alacritty_terminal` a tipos próprios.
//! - [`input`]: codificação de teclado/mouse conforme os modos do terminal.
//! - [`palette`]: cores usadas para resolver a semântica ANSI.
//! - [`program_status`]: o que o programa informa sobre o próprio estado
//!   (OSC 7501 e afins).

mod emulator;
mod input;
mod manager;
mod palette;
pub mod program_status;
mod session;

pub use emulator::{
    CellAttrs, CursorShape, CursorSnap, Emulator, EmulatorHost, ScrollTarget, SnapCell, Snapshot,
};
pub use input::{
    InputModes, Key, KeyInput, KeyKind, Mods, MouseButton, MouseInput, MouseKind, MouseTracking,
    encode_focus, encode_key, encode_mouse, encode_paste, kitty_flags,
};
pub use manager::{EngineConfig, TerminalManager};
pub use palette::{Palette, Rgb};
pub use program_status::{BlockKind, ReportedState, StatusSummary};
pub use session::{ExitInfo, MAX_TITLE_BYTES, ProcessStatus, SpawnSpec, Terminal};

/// Identificador de um terminal dentro do processo do CLT.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TerminalId(pub u64);

impl std::fmt::Display for TerminalId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Dimensões de um terminal, em células.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TermSize {
    pub cols: u16,
    pub rows: u16,
}

impl TermSize {
    /// Menor grade aceita pelo emulador.
    pub const MIN_COLS: u16 = 2;
    pub const MIN_ROWS: u16 = 1;

    /// Cria um tamanho, elevando-o ao mínimo suportado quando necessário.
    pub fn new(cols: u16, rows: u16) -> Self {
        Self {
            cols: cols.max(Self::MIN_COLS),
            rows: rows.max(Self::MIN_ROWS),
        }
    }
}

/// Eventos emitidos pelo motor para quem o hospeda.
///
/// `Output` é coalescido: enquanto o hospedeiro não chamar
/// [`Terminal::take_dirty`], nenhum novo `Output` é emitido para aquele
/// terminal. Assim a taxa de eventos acompanha a taxa de quadros, e não a de
/// leituras do PTY.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalEvent {
    /// Há conteúdo novo na tela do terminal.
    Output(TerminalId),
    /// O programa alterou o título (OSC 0/2). Coalescido como `Output`:
    /// nenhum outro é emitido para o terminal enquanto o hospedeiro não
    /// chamar [`Terminal::take_title_changed`].
    TitleChanged(TerminalId),
    /// O programa tocou a campainha (BEL). Coalescido como `Output`: nenhum
    /// outro é emitido para o terminal enquanto o hospedeiro não chamar
    /// [`Terminal::take_bell`].
    Bell(TerminalId),
    /// O que o programa informa sobre o próprio estado mudou (ver
    /// [`Terminal::program_status`]). Coalescido como `Output`: nenhum outro
    /// é emitido para o terminal enquanto o hospedeiro não chamar
    /// [`Terminal::take_status_changed`].
    StatusChanged(TerminalId),
    /// O programa pediu uma notificação (OSC 9); o texto sai de
    /// [`Terminal::take_notification`], que também rearma este aviso.
    Notified(TerminalId),
    /// O Enter de um prompt enviado por [`Terminal::submit`] foi retido. O
    /// número é o que `submit` devolveu para esse prompt.
    PromptHeld(TerminalId, HeldPrompt, u64),
    /// O processo principal terminou.
    Exited(TerminalId, ExitInfo),
}

/// Por que o Enter de um prompt não foi enviado (ver [`Terminal::submit`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeldPrompt {
    /// O programa não reagiu ao texto dentro do prazo.
    NoReaction,
    /// O programa passou a esperar o usuário depois de o texto ter sido
    /// escrito: o texto ficou na entrada dele, sem o Enter.
    AwaitingUser,
    /// O programa já esperava o usuário: nem o texto foi escrito.
    NotSent,
}

/// Erros do motor de terminais.
#[derive(Debug, thiserror::Error)]
pub enum TerminalError {
    OpenPty(String),
    Spawn { program: String, reason: String },
    Io(#[from] std::io::Error),
    Setup(String),
    InputQueueFull,
    Closed,
}

impl std::fmt::Display for TerminalError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let text = match self {
            Self::OpenPty(why) => crate::trf!(
                "failed to open the pseudoterminal: {why}",
                "falha ao abrir o pseudoterminal: {why}"
            ),
            Self::Spawn { program, reason } => crate::trf!(
                "failed to start `{program}`: {reason}",
                "falha ao iniciar `{program}`: {reason}"
            ),
            Self::Io(error) => crate::trf!(
                "terminal I/O failure: {error}",
                "falha de E/S no terminal: {error}"
            ),
            Self::Setup(why) => crate::trf!(
                "failed to set up the terminal: {why}",
                "falha ao preparar o terminal: {why}"
            ),
            Self::InputQueueFull => crate::tr!(
                "the terminal input queue is full (the process is not reading)",
                "a fila de entrada do terminal está cheia (o processo não está lendo)"
            )
            .to_string(),
            Self::Closed => crate::tr!(
                "the terminal has already been closed",
                "o terminal já foi encerrado"
            )
            .to_string(),
        };
        f.write_str(&text)
    }
}
