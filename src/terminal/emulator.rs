//! Emulador de terminal: interpreta a saída do PTY e mantém a tela.
//!
//! É um adaptador fino sobre `alacritty_terminal` (grade, scrollback, tela
//! alternativa, modos) e `vte` (parser ANSI). O restante do CLT só enxerga os
//! tipos definidos aqui — [`Snapshot`], [`InputModes`] — de modo que trocar a
//! biblioteca de emulação fica restrito a este arquivo.

use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::time::Instant;

use alacritty_terminal::event::{Event as AlacEvent, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::{
    Color as AnsiColor, CursorShape as AnsiCursorShape, NamedColor, Processor, Rgb as AnsiRgb,
};

use super::TermSize;
use super::input::{InputModes, MouseTracking};
use super::palette::{Palette, Rgb};

/// Efeitos colaterais que o emulador precisa devolver a quem o hospeda.
pub trait EmulatorHost: Send {
    /// Bytes a escrever no PTY: respostas a consultas do programa (posição do
    /// cursor, atributos do dispositivo, cores…).
    fn pty_write(&self, bytes: Vec<u8>);
    /// O programa definiu (`Some`) ou restaurou (`None`) o título.
    fn title_changed(&self, title: Option<String>);
    /// O programa tocou a campainha.
    fn bell(&self);
}

/// Ponte entre os eventos do `alacritty_terminal` e o [`EmulatorHost`].
struct Listener {
    host: Box<dyn EmulatorHost>,
    palette: Arc<Palette>,
}

impl EventListener for Listener {
    fn send_event(&self, event: AlacEvent) {
        match event {
            AlacEvent::PtyWrite(text) => self.host.pty_write(text.into_bytes()),
            AlacEvent::ColorRequest(index, format) => {
                let rgb = color_by_index(&self.palette, index);
                let reply = format(AnsiRgb {
                    r: rgb.r,
                    g: rgb.g,
                    b: rgb.b,
                });
                self.host.pty_write(reply.into_bytes());
            }
            AlacEvent::Title(title) => self.host.title_changed(Some(title)),
            AlacEvent::ResetTitle => self.host.title_changed(None),
            AlacEvent::Bell => self.host.bell(),
            // Não suportados nesta fase: área de transferência (OSC 52) e
            // tamanho da área de texto em pixels. Ficam sem resposta, como em
            // qualquer terminal que não implementa esses recursos.
            _ => {}
        }
    }
}

/// Cor da paleta para os índices usados nas consultas OSC 4/10/11/12.
fn color_by_index(palette: &Palette, index: usize) -> Rgb {
    match index {
        0..=255 => palette.indexed(index as u8),
        256 => palette.foreground,
        257 => palette.background,
        258 => palette.cursor,
        _ => palette.foreground,
    }
}

/// Dimensões no formato esperado pelo `alacritty_terminal`.
struct Dims {
    cols: usize,
    rows: usize,
}

impl Dimensions for Dims {
    fn total_lines(&self) -> usize {
        self.rows
    }

    fn screen_lines(&self) -> usize {
        self.rows
    }

    fn columns(&self) -> usize {
        self.cols
    }
}

impl From<TermSize> for Dims {
    fn from(size: TermSize) -> Self {
        Self {
            cols: usize::from(size.cols),
            rows: usize::from(size.rows),
        }
    }
}

/// Atributos visuais de uma célula.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CellAttrs(u8);

impl CellAttrs {
    pub const BOLD: CellAttrs = CellAttrs(1);
    pub const DIM: CellAttrs = CellAttrs(1 << 1);
    pub const ITALIC: CellAttrs = CellAttrs(1 << 2);
    pub const UNDERLINE: CellAttrs = CellAttrs(1 << 3);
    pub const INVERSE: CellAttrs = CellAttrs(1 << 4);
    pub const HIDDEN: CellAttrs = CellAttrs(1 << 5);
    pub const STRIKEOUT: CellAttrs = CellAttrs(1 << 6);
    /// Segunda metade de um caractere de largura dupla: não deve ser pintada.
    pub const WIDE_SPACER: CellAttrs = CellAttrs(1 << 7);

    pub fn contains(self, other: CellAttrs) -> bool {
        self.0 & other.0 == other.0
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    fn insert(&mut self, other: CellAttrs) {
        self.0 |= other.0;
    }
}

/// Uma célula da tela, já com as cores resolvidas em RGB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SnapCell {
    pub ch: char,
    pub fg: Rgb,
    pub bg: Rgb,
    pub attrs: CellAttrs,
}

/// Forma do cursor pedida pelo programa.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorShape {
    Block,
    Underline,
    Beam,
}

/// Cursor visível na área exibida.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CursorSnap {
    pub col: u16,
    pub row: u16,
    pub shape: CursorShape,
    pub blinking: bool,
}

/// Cópia da área visível de um terminal, independente da biblioteca de
/// emulação e segura para usar fora da trava do emulador.
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub cols: u16,
    pub rows: u16,
    /// `rows * cols` células, linha a linha.
    pub cells: Vec<SnapCell>,
    /// Caracteres de largura zero (acentos combinantes etc.) por índice de célula.
    pub combining: Vec<(usize, String)>,
    /// `None` quando o programa ocultou o cursor ou ele está fora da área exibida.
    pub cursor: Option<CursorSnap>,
    /// Linhas roladas para trás no scrollback (0 = acompanhando a saída).
    pub display_offset: usize,
    /// Linhas atualmente guardadas no scrollback.
    pub history: usize,
    pub alt_screen: bool,
}

impl Snapshot {
    pub fn cell(&self, col: u16, row: u16) -> Option<&SnapCell> {
        if col >= self.cols || row >= self.rows {
            return None;
        }
        self.cells
            .get(usize::from(row) * usize::from(self.cols) + usize::from(col))
    }

    /// Texto de uma linha, sem os espaços à direita.
    pub fn row_text(&self, row: u16) -> String {
        let cols = usize::from(self.cols);
        let start = usize::from(row) * cols;
        let mut text = String::with_capacity(cols);
        for (offset, cell) in self.cells.iter().skip(start).take(cols).enumerate() {
            if cell.attrs.contains(CellAttrs::WIDE_SPACER) {
                continue;
            }
            text.push(cell.ch);
            if let Some((_, extra)) = self.combining.iter().find(|(i, _)| *i == start + offset) {
                text.push_str(extra);
            }
        }
        text.truncate(text.trim_end().len());
        text
    }

    /// Texto da área visível, uma linha por linha de tela.
    pub fn text(&self) -> String {
        (0..self.rows)
            .map(|row| self.row_text(row))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// Destino de uma rolagem do scrollback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollTarget {
    /// Positivo rola para trás (conteúdo mais antigo).
    Lines(i32),
    PageUp,
    PageDown,
    Top,
    Bottom,
}

/// Estado de emulação de um terminal.
pub struct Emulator {
    term: Term<Listener>,
    parser: Processor,
    palette: Arc<Palette>,
    size: TermSize,
}

impl Emulator {
    pub fn new(
        size: TermSize,
        scrollback_lines: usize,
        palette: Arc<Palette>,
        host: Box<dyn EmulatorHost>,
    ) -> Self {
        let config = Config {
            scrolling_history: scrollback_lines,
            // Os agentes usam o protocolo kitty para distinguir Shift+Enter,
            // Esc e Ctrl+letra; `input` sabe codificar esse formato.
            kitty_keyboard: true,
            ..Config::default()
        };
        let listener = Listener {
            host,
            palette: Arc::clone(&palette),
        };
        Self {
            term: Term::new(config, &Dims::from(size), listener),
            parser: Processor::new(),
            palette,
            size,
        }
    }

    /// Interpreta bytes vindos do PTY.
    pub fn advance(&mut self, bytes: &[u8]) {
        self.parser.advance(&mut self.term, bytes);
    }

    pub fn size(&self) -> TermSize {
        self.size
    }

    pub fn resize(&mut self, size: TermSize) {
        if size != self.size {
            self.term.resize(Dims::from(size));
            self.size = size;
        }
    }

    /// Rola a área exibida dentro do scrollback.
    pub fn scroll(&mut self, target: ScrollTarget) {
        self.term.scroll_display(match target {
            ScrollTarget::Lines(n) => Scroll::Delta(n),
            ScrollTarget::PageUp => Scroll::PageUp,
            ScrollTarget::PageDown => Scroll::PageDown,
            ScrollTarget::Top => Scroll::Top,
            ScrollTarget::Bottom => Scroll::Bottom,
        });
    }

    pub fn display_offset(&self) -> usize {
        self.term.grid().display_offset()
    }

    /// Linhas guardadas no scrollback.
    pub fn history(&self) -> usize {
        self.term.grid().history_size()
    }

    /// Modos que afetam a codificação das entradas.
    pub fn input_modes(&self) -> InputModes {
        let mode = *self.term.mode();
        let mouse = if mode.contains(TermMode::MOUSE_MOTION) {
            MouseTracking::Motion
        } else if mode.contains(TermMode::MOUSE_DRAG) {
            MouseTracking::Drag
        } else if mode.contains(TermMode::MOUSE_REPORT_CLICK) {
            MouseTracking::Click
        } else {
            MouseTracking::Off
        };
        let kitty_bit = |flag: TermMode, bit: u8| if mode.contains(flag) { bit } else { 0 };
        InputModes {
            app_cursor: mode.contains(TermMode::APP_CURSOR),
            bracketed_paste: mode.contains(TermMode::BRACKETED_PASTE),
            focus_events: mode.contains(TermMode::FOCUS_IN_OUT),
            alt_screen: mode.contains(TermMode::ALT_SCREEN),
            alternate_scroll: mode.contains(TermMode::ALTERNATE_SCROLL),
            mouse,
            sgr_mouse: mode.contains(TermMode::SGR_MOUSE),
            kitty: kitty_bit(TermMode::DISAMBIGUATE_ESC_CODES, 1)
                | kitty_bit(TermMode::REPORT_EVENT_TYPES, 2)
                | kitty_bit(TermMode::REPORT_ALTERNATE_KEYS, 4)
                | kitty_bit(TermMode::REPORT_ALL_KEYS_AS_ESC, 8)
                | kitty_bit(TermMode::REPORT_ASSOCIATED_TEXT, 16),
        }
    }

    /// Prazo de uma atualização sincronizada (`?2026`) ainda aberta.
    ///
    /// Enquanto ela está aberta, o parser acumula os bytes sem alterar a
    /// tela. Se o programa nunca a fechar, o hospedeiro deve chamar
    /// [`Emulator::end_expired_sync`] depois deste instante.
    pub fn sync_deadline(&self) -> Option<Instant> {
        self.parser.sync_timeout().sync_timeout()
    }

    /// Encerra uma atualização sincronizada cujo prazo já passou.
    pub fn end_expired_sync(&mut self) {
        if self.sync_deadline().is_some_and(|t| Instant::now() >= t) {
            self.parser.stop_sync(&mut self.term);
        }
    }

    /// Resumo do que o programa mostra agora: o texto da tela ativa, a
    /// posição do cursor e se ele está visível. Dois resumos iguais indicam
    /// que nada mudou à vista do usuário.
    ///
    /// Cores e atributos ficam de fora de propósito: efeitos de brilho, que só
    /// trocam cores, não contam como reação do programa. A posição de rolagem
    /// do histórico também não entra, pois pertence ao CLT e não ao programa.
    pub fn screen_signature(&self) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        let grid = self.term.grid();
        for line in 0..i32::from(self.size.rows) {
            let row = &grid[Line(line)];
            for column in 0..usize::from(self.size.cols) {
                let cell = &row[Column(column)];
                cell.c.hash(&mut hasher);
                if let Some(extra) = cell.zerowidth() {
                    extra.hash(&mut hasher);
                }
            }
        }
        let cursor = grid.cursor.point;
        (cursor.line.0, cursor.column.0).hash(&mut hasher);
        self.term
            .mode()
            .contains(TermMode::SHOW_CURSOR)
            .hash(&mut hasher);
        hasher.finish()
    }

    /// Copia a área visível para `out`, reaproveitando suas alocações.
    pub fn snapshot(&self, out: &mut Snapshot) {
        let content = self.term.renderable_content();
        let cols = usize::from(self.size.cols);
        let rows = usize::from(self.size.rows);
        let offset = content.display_offset;
        let blank = SnapCell {
            ch: ' ',
            fg: self.palette.foreground,
            bg: self.palette.background,
            attrs: CellAttrs::default(),
        };

        out.cols = self.size.cols;
        out.rows = self.size.rows;
        out.display_offset = offset;
        out.history = self.term.grid().history_size();
        out.alt_screen = content.mode.contains(TermMode::ALT_SCREEN);
        out.combining.clear();
        out.cells.clear();
        out.cells.resize(cols * rows, blank);

        for indexed in content.display_iter {
            // As linhas do scrollback têm índice negativo; somar o
            // deslocamento converte para a linha da área exibida.
            let row = indexed.point.line.0 + offset as i32;
            let col = indexed.point.column.0;
            if row < 0 || row as usize >= rows || col >= cols {
                continue;
            }
            let index = row as usize * cols + col;
            let cell = indexed.cell;
            let flags = cell.flags;

            let mut attrs = CellAttrs::default();
            for (flag, attr) in [
                (Flags::BOLD, CellAttrs::BOLD),
                (Flags::DIM, CellAttrs::DIM),
                (Flags::ITALIC, CellAttrs::ITALIC),
                (Flags::INVERSE, CellAttrs::INVERSE),
                (Flags::HIDDEN, CellAttrs::HIDDEN),
                (Flags::STRIKEOUT, CellAttrs::STRIKEOUT),
                (Flags::WIDE_CHAR_SPACER, CellAttrs::WIDE_SPACER),
            ] {
                if flags.contains(flag) {
                    attrs.insert(attr);
                }
            }
            if flags.intersects(Flags::ALL_UNDERLINES) {
                attrs.insert(CellAttrs::UNDERLINE);
            }

            out.cells[index] = SnapCell {
                ch: cell.c,
                fg: self.resolve(cell.fg, content.colors),
                bg: self.resolve(cell.bg, content.colors),
                attrs,
            };
            if let Some(extra) = cell.zerowidth() {
                out.combining.push((index, extra.iter().collect()));
            }
        }

        let cursor = content.cursor;
        let shape = match cursor.shape {
            AnsiCursorShape::Block | AnsiCursorShape::HollowBlock => Some(CursorShape::Block),
            AnsiCursorShape::Underline => Some(CursorShape::Underline),
            AnsiCursorShape::Beam => Some(CursorShape::Beam),
            AnsiCursorShape::Hidden => None,
        };
        let row = cursor.point.line.0 + offset as i32;
        out.cursor = match shape {
            Some(shape) if row >= 0 && (row as usize) < rows => Some(CursorSnap {
                col: cursor.point.column.0.min(cols.saturating_sub(1)) as u16,
                row: row as u16,
                shape,
                blinking: self.term.cursor_style().blinking,
            }),
            _ => None,
        };
    }

    /// Resolve uma cor do programa em RGB, respeitando redefinições feitas
    /// pelo próprio programa (OSC 4/10/11) antes de recorrer à paleta.
    fn resolve(&self, color: AnsiColor, overrides: &Colors) -> Rgb {
        let from_ansi = |c: AnsiRgb| Rgb::new(c.r, c.g, c.b);
        match color {
            AnsiColor::Spec(rgb) => from_ansi(rgb),
            AnsiColor::Indexed(index) => overrides[usize::from(index)]
                .map(from_ansi)
                .unwrap_or_else(|| self.palette.indexed(index)),
            AnsiColor::Named(name) => overrides[name]
                .map(from_ansi)
                .unwrap_or_else(|| self.named(name)),
        }
    }

    fn named(&self, name: NamedColor) -> Rgb {
        let p = &self.palette;
        match name {
            NamedColor::Foreground | NamedColor::BrightForeground => p.foreground,
            NamedColor::Background => p.background,
            NamedColor::Cursor => p.cursor,
            NamedColor::DimForeground => p.foreground.dim(),
            NamedColor::DimBlack => p.ansi[0].dim(),
            NamedColor::DimRed => p.ansi[1].dim(),
            NamedColor::DimGreen => p.ansi[2].dim(),
            NamedColor::DimYellow => p.ansi[3].dim(),
            NamedColor::DimBlue => p.ansi[4].dim(),
            NamedColor::DimMagenta => p.ansi[5].dim(),
            NamedColor::DimCyan => p.ansi[6].dim(),
            NamedColor::DimWhite => p.ansi[7].dim(),
            // Os 16 nomes ANSI têm discriminantes 0–15.
            other => p.ansi[(other as usize).min(15)],
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    /// Hospedeiro de teste: registra o que o emulador pediu.
    #[derive(Default)]
    struct Recorder {
        written: Mutex<Vec<u8>>,
        titles: Mutex<Vec<Option<String>>>,
        bells: Mutex<u32>,
    }

    impl EmulatorHost for Arc<Recorder> {
        fn pty_write(&self, bytes: Vec<u8>) {
            self.written.lock().unwrap().extend(bytes);
        }

        fn title_changed(&self, title: Option<String>) {
            self.titles.lock().unwrap().push(title);
        }

        fn bell(&self) {
            *self.bells.lock().unwrap() += 1;
        }
    }

    fn emulator(cols: u16, rows: u16, scrollback: usize) -> (Emulator, Arc<Recorder>) {
        let recorder = Arc::new(Recorder::default());
        let emu = Emulator::new(
            TermSize::new(cols, rows),
            scrollback,
            Arc::new(Palette::default()),
            Box::new(Arc::clone(&recorder)),
        );
        (emu, recorder)
    }

    fn snap(emu: &Emulator) -> Snapshot {
        let mut s = Snapshot::default();
        emu.snapshot(&mut s);
        s
    }

    #[test]
    fn plain_text_and_cursor() {
        let (mut emu, _) = emulator(20, 4, 100);
        emu.advance(b"hello\r\nworld");
        let s = snap(&emu);
        assert_eq!(s.row_text(0), "hello");
        assert_eq!(s.row_text(1), "world");
        let cursor = s.cursor.expect("cursor visível");
        assert_eq!((cursor.col, cursor.row), (5, 1));
    }

    /// As consultas que Codex, Claude Code e Antigravity fazem ao iniciar
    /// (observadas em gravações reais) e o que o emulador devolve.
    #[test]
    fn startup_probes_of_the_agents() {
        let reply = |probe: &[u8]| {
            let (mut emu, rec) = emulator(80, 24, 0);
            emu.advance(probe);
            String::from_utf8(rec.written.lock().unwrap().clone()).unwrap()
        };
        // Protocolo de teclado kitty: consulta, e consulta após ativação.
        assert_eq!(reply(b"\x1b[?u"), "\x1b[?0u");
        assert_eq!(reply(b"\x1b[>7u\x1b[?u"), "\x1b[?7u");
        // Atributos do terminal e posição do cursor.
        assert_eq!(reply(b"\x1b[c"), "\x1b[?6c");
        assert_eq!(reply(b"\x1b[6n"), "\x1b[1;1R");
        // Consulta de modo (DECRQM): atualização sincronizada é reconhecida.
        assert_eq!(reply(b"\x1b[?2026$p"), "\x1b[?2026;2$y");
        assert_eq!(reply(b"\x1b[?1007$p"), "\x1b[?1007;1$y");

        // Ainda sem resposta. A consulta OSC 7501 é a porta de entrada para a
        // detecção de estado dos agentes: ao implementá-la, este teste muda.
        assert_eq!(reply(b"\x1b]7501;?\x1b\\"), "");
        assert_eq!(reply(b"\x1b[>0q"), "", "XTVERSION");
    }

    #[test]
    fn cursor_shape_and_visibility_follow_the_program() {
        let (mut emu, _) = emulator(20, 4, 100);
        assert_eq!(snap(&emu).cursor.unwrap().shape, CursorShape::Block);
        // DECSCUSR: 6 = barra, 4 = sublinhado, 2 = bloco.
        emu.advance(b"\x1b[6 q");
        assert_eq!(snap(&emu).cursor.unwrap().shape, CursorShape::Beam);
        emu.advance(b"\x1b[4 q");
        assert_eq!(snap(&emu).cursor.unwrap().shape, CursorShape::Underline);
        emu.advance(b"\x1b[2 q");
        assert_eq!(snap(&emu).cursor.unwrap().shape, CursorShape::Block);
        // DECTCEM: o programa pode esconder o cursor.
        emu.advance(b"\x1b[?25l");
        assert!(snap(&emu).cursor.is_none());
        emu.advance(b"\x1b[?25h");
        assert!(snap(&emu).cursor.is_some());
        // Com o histórico rolado, o cursor não está na área visível.
        emu.advance(&b"linha\r\n".repeat(10));
        emu.scroll(ScrollTarget::Top);
        assert!(snap(&emu).cursor.is_none());
    }

    #[test]
    fn ansi_colors_resolve_through_the_palette() {
        let (mut emu, _) = emulator(20, 2, 0);
        let palette = Palette::default();
        emu.advance(b"\x1b[31mR\x1b[0m\x1b[38;5;196mI\x1b[38;2;1;2;3mT\x1b[0m\x1b[1;4mB");
        let s = snap(&emu);
        assert_eq!(s.cell(0, 0).unwrap().fg, palette.ansi[1]);
        assert_eq!(s.cell(1, 0).unwrap().fg, Rgb::new(255, 0, 0));
        assert_eq!(s.cell(2, 0).unwrap().fg, Rgb::new(1, 2, 3));
        let bold = s.cell(3, 0).unwrap();
        assert!(bold.attrs.contains(CellAttrs::BOLD));
        assert!(bold.attrs.contains(CellAttrs::UNDERLINE));
        assert_eq!(bold.fg, palette.foreground);
        assert_eq!(bold.bg, palette.background);
    }

    #[test]
    fn alternate_screen_preserves_the_primary_one() {
        let (mut emu, _) = emulator(20, 3, 100);
        emu.advance(b"primary");
        emu.advance(b"\x1b[?1049h\x1b[2J\x1b[Halt");
        let s = snap(&emu);
        assert!(s.alt_screen);
        assert_eq!(s.row_text(0), "alt");
        emu.advance(b"\x1b[?1049l");
        let s = snap(&emu);
        assert!(!s.alt_screen);
        assert_eq!(s.row_text(0), "primary");
    }

    #[test]
    fn scrollback_is_kept_and_bounded() {
        let (mut emu, _) = emulator(10, 3, 5);
        for i in 0..20 {
            emu.advance(format!("line{i}\r\n").as_bytes());
        }
        assert_eq!(emu.history(), 5, "scrollback limitado ao configurado");
        emu.scroll(ScrollTarget::Top);
        let s = snap(&emu);
        assert_eq!(s.display_offset, 5);
        assert_eq!(s.row_text(0), "line13");
        assert!(s.cursor.is_none(), "cursor fora da área exibida");
        emu.scroll(ScrollTarget::Bottom);
        assert_eq!(snap(&emu).display_offset, 0);
    }

    #[test]
    fn resize_reflows_the_grid() {
        let (mut emu, _) = emulator(10, 3, 10);
        emu.advance(b"abcdefghij");
        emu.resize(TermSize::new(5, 4));
        // Ao estreitar, a linha é requebrada; o trecho que sobe vai para o
        // scrollback em vez de se perder.
        emu.scroll(ScrollTarget::Top);
        let s = snap(&emu);
        assert_eq!((s.cols, s.rows), (5, 4));
        assert_eq!(s.row_text(0), "abcde");
        assert_eq!(s.row_text(1), "fghij");
    }

    #[test]
    fn answers_cursor_position_and_device_attributes() {
        let (mut emu, recorder) = emulator(20, 5, 0);
        emu.advance(b"ab\r\ncd\x1b[6n\x1b[c");
        let written = recorder.written.lock().unwrap().clone();
        assert_eq!(String::from_utf8(written).unwrap(), "\x1b[2;3R\x1b[?6c");
    }

    #[test]
    fn answers_default_color_queries_from_the_palette() {
        let (mut emu, recorder) = emulator(20, 5, 0);
        emu.advance(b"\x1b]11;?\x07");
        let written = String::from_utf8(recorder.written.lock().unwrap().clone()).unwrap();
        assert_eq!(written, "\x1b]11;rgb:0d0d/1111/1717\x07");
    }

    #[test]
    fn tracks_title_bell_and_input_modes() {
        let (mut emu, recorder) = emulator(20, 5, 0);
        emu.advance(b"\x1b]0;my title\x07\x07");
        assert_eq!(
            recorder.titles.lock().unwrap().as_slice(),
            &[Some("my title".to_string())]
        );
        assert_eq!(*recorder.bells.lock().unwrap(), 1);

        // Estado inicial: só a rolagem alternativa vem ligada, como no xterm.
        let initial = InputModes {
            alternate_scroll: true,
            ..InputModes::default()
        };
        assert_eq!(emu.input_modes(), initial);
        emu.advance(b"\x1b[?1h\x1b[?2004h\x1b[?1004h\x1b[?1002h\x1b[?1006h\x1b[>1u");
        let modes = emu.input_modes();
        assert!(modes.app_cursor && modes.bracketed_paste && modes.focus_events);
        assert_eq!(modes.mouse, MouseTracking::Drag);
        assert!(modes.sgr_mouse);
        assert_eq!(modes.kitty, 1);
    }

    #[test]
    fn wide_and_combining_characters() {
        let (mut emu, _) = emulator(10, 2, 0);
        emu.advance("日e\u{301}".as_bytes());
        let s = snap(&emu);
        assert_eq!(s.cell(0, 0).unwrap().ch, '日');
        assert!(s.cell(1, 0).unwrap().attrs.contains(CellAttrs::WIDE_SPACER));
        assert_eq!(s.row_text(0), "日e\u{301}");
    }

    #[test]
    fn synchronized_update_is_applied_atomically() {
        let (mut emu, _) = emulator(20, 2, 0);
        emu.advance(b"\x1b[?2026hpending");
        assert_eq!(
            snap(&emu).row_text(0),
            "",
            "nada visível durante a atualização"
        );
        assert!(emu.sync_deadline().is_some());
        emu.advance(b"\x1b[?2026l");
        assert_eq!(snap(&emu).row_text(0), "pending");
        assert!(emu.sync_deadline().is_none());
    }
}
