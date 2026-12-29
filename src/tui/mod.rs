//! Interface de terminal: preparação do hospedeiro, desenho e entrada.

mod chat;
mod context_bar;
pub mod indicator;
mod input;
pub mod layout;
mod sidebar;
mod tabs;
mod terminal;
pub mod theme;
pub mod view;

use std::io::{self, BufWriter, Stdout, Write};
use std::sync::atomic::{AtomicBool, Ordering};

use crossterm::cursor::SetCursorStyle;
use crossterm::event::{
    DisableBracketedPaste, DisableFocusChange, DisableMouseCapture, EnableBracketedPaste,
    EnableFocusChange, EnableMouseCapture, Event, KeyboardEnhancementFlags,
    PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
};
use crossterm::terminal::{
    BeginSynchronizedUpdate, EndSynchronizedUpdate, EnterAlternateScreen, LeaveAlternateScreen,
    disable_raw_mode, enable_raw_mode, supports_keyboard_enhancement,
};
use crossterm::{execute, queue};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::Rect;

use crate::app::{Action, App};
use crate::terminal::{CursorShape, TermSize};
use theme::{ColorDepth, Theme};
use view::ViewState;

pub use input::{map_event, to_key_input};

/// O que foi ativado no terminal hospedeiro e precisa ser desfeito na saída.
static MOUSE_CAPTURED: AtomicBool = AtomicBool::new(false);
static KEYBOARD_ENHANCED: AtomicBool = AtomicBool::new(false);
static ACTIVE: AtomicBool = AtomicBool::new(false);

/// Opções da interface.
#[derive(Clone, Copy, Debug)]
pub struct UiOptions {
    /// Capturar o mouse (cliques em abas, roda, repasse ao programa).
    pub mouse: bool,
}

/// Capacidade do buffer de saída: um quadro inteiro sai em uma só escrita.
const OUTPUT_BUFFER: usize = 64 * 1024;

/// A interface em execução no terminal hospedeiro.
pub struct Ui {
    terminal: Terminal<CrosstermBackend<BufWriter<Stdout>>>,
    theme: Theme,
    state: ViewState,
    cursor: Option<CursorShape>,
    /// O próximo quadro repinta a tela inteira.
    repaint: bool,
}

impl Ui {
    /// Prepara o terminal hospedeiro: modo bruto, tela alternativa, colagem
    /// delimitada, relatório de foco e, quando disponíveis, mouse e protocolo
    /// de teclado kitty (para distinguir, por exemplo, Shift+Enter).
    pub fn init(options: UiOptions) -> io::Result<Self> {
        install_panic_hook();
        enable_raw_mode()?;
        ACTIVE.store(true, Ordering::SeqCst);
        let mut stdout = io::stdout();
        execute!(
            stdout,
            EnterAlternateScreen,
            EnableBracketedPaste,
            EnableFocusChange
        )?;
        if options.mouse {
            execute!(stdout, EnableMouseCapture)?;
            MOUSE_CAPTURED.store(true, Ordering::SeqCst);
        }
        if supports_keyboard_enhancement().unwrap_or(false) {
            execute!(
                stdout,
                PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
            )?;
            KEYBOARD_ENHANCED.store(true, Ordering::SeqCst);
        }
        let output = BufWriter::with_capacity(OUTPUT_BUFFER, stdout);
        let mut terminal = Terminal::new(CrosstermBackend::new(output))?;
        terminal.clear()?;
        Ok(Self {
            terminal,
            theme: Theme::new(ColorDepth::detect()),
            state: ViewState::default(),
            cursor: None,
            repaint: false,
        })
    }

    /// Devolve o terminal hospedeiro ao estado original. Pode ser chamada
    /// mais de uma vez (inclusive a partir do tratador de pânico).
    pub fn restore() {
        if !ACTIVE.swap(false, Ordering::SeqCst) {
            return;
        }
        let mut stdout = io::stdout();
        if KEYBOARD_ENHANCED.swap(false, Ordering::SeqCst) {
            let _ = execute!(stdout, PopKeyboardEnhancementFlags);
        }
        if MOUSE_CAPTURED.swap(false, Ordering::SeqCst) {
            let _ = execute!(stdout, DisableMouseCapture);
        }
        let _ = execute!(
            stdout,
            DisableFocusChange,
            DisableBracketedPaste,
            SetCursorStyle::DefaultUserShape,
            LeaveAlternateScreen,
            crossterm::cursor::Show
        );
        let _ = disable_raw_mode();
    }

    /// Tamanho do terminal (PTY) para a janela atual, com ou sem a barra
    /// lateral.
    pub fn panel_size(&self, sidebar: impl Into<layout::Side>) -> io::Result<TermSize> {
        let size = self.terminal.size()?;
        Ok(layout::panel_size(size.width, size.height, sidebar))
    }

    /// Desenha um quadro. Devolve o instante em que um novo quadro é
    /// necessário mesmo sem eventos (expiração de aviso, por exemplo).
    ///
    /// O quadro é enviado dentro de uma atualização sincronizada (modo 2026):
    /// terminais que a suportam só exibem o quadro completo, sem cintilação;
    /// os demais ignoram a sequência.
    pub fn draw(&mut self, app: &App) -> io::Result<Option<std::time::Instant>> {
        queue!(self.terminal.backend_mut(), BeginSynchronizedUpdate)?;
        // "Redimensionar" para o tamanho atual limpa a tela e faz o quadro
        // sair inteiro. `Terminal::clear` não serve: ele pergunta a posição
        // do cursor ao terminal, e a resposta disputaria a entrada com o
        // leitor de eventos.
        let cleared = if std::mem::take(&mut self.repaint) {
            self.terminal.size().and_then(|size| {
                self.terminal
                    .resize(Rect::new(0, 0, size.width, size.height))
            })
        } else {
            Ok(())
        };
        let (theme, state) = (&self.theme, &mut self.state);
        let drawn = cleared.and_then(|()| {
            self.terminal
                .draw(|frame| view::render(frame, app, theme, state))
                .map(drop)
        });

        let output = self.terminal.backend_mut();
        if drawn.is_ok() && self.state.cursor != self.cursor {
            if let Some(shape) = self.state.cursor {
                let style = match shape {
                    CursorShape::Block => SetCursorStyle::SteadyBlock,
                    CursorShape::Underline => SetCursorStyle::SteadyUnderScore,
                    CursorShape::Beam => SetCursorStyle::SteadyBar,
                };
                queue!(output, style)?;
            }
            self.cursor = self.state.cursor;
        }
        // Encerra a atualização mesmo se o desenho falhou, para não deixar o
        // terminal do usuário congelado.
        queue!(output, EndSynchronizedUpdate)?;
        Write::flush(output)?;
        drawn?;
        Ok(self.state.wake_at)
    }

    /// Faz o próximo quadro repintar a tela inteira. Usado depois de um
    /// programa externo ter rodado com acesso ao terminal (o `git` e os
    /// hooks dele), que pode ter escrito por cima da interface.
    pub fn repaint(&mut self) {
        self.repaint = true;
    }

    /// Traduz um evento do hospedeiro em ação.
    pub fn map_event(&self, event: Event, app: &App) -> Option<Action> {
        map_event(event, app, &self.state)
    }
}

impl Drop for Ui {
    fn drop(&mut self) {
        let _ = Write::flush(self.terminal.backend_mut());
        Self::restore();
    }
}

/// Em caso de pânico, restaura o terminal antes de imprimir a mensagem — do
/// contrário ela sairia ilegível na tela alternativa em modo bruto.
fn install_panic_hook() {
    static INSTALLED: AtomicBool = AtomicBool::new(false);
    if INSTALLED.swap(true, Ordering::SeqCst) {
        return;
    }
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        Ui::restore();
        previous(info);
    }));
}
