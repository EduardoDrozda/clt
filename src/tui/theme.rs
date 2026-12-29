//! Identidade visual do CLT.
//!
//! Estética escura, sem branco. As cores abaixo valem para a interface do
//! CLT; as cores dos programas emulados são resolvidas pela paleta do motor
//! de terminais (ver `terminal::Palette`).

use std::env;

use ratatui::style::{Color, Modifier, Style};

use crate::app::Mode;
use crate::terminal::Rgb;

pub const BG: Rgb = Rgb::from_hex(0x0D1117);
pub const BG_ALT: Rgb = Rgb::from_hex(0x161B22);
pub const SELECTED: Rgb = Rgb::from_hex(0x21262D);
pub const BORDER: Rgb = Rgb::from_hex(0x30363D);
pub const TEXT: Rgb = Rgb::from_hex(0xB8C2CC);
pub const TEXT_DIM: Rgb = Rgb::from_hex(0x7D8590);
pub const GREEN: Rgb = Rgb::from_hex(0x3FB950);
pub const ORANGE: Rgb = Rgb::from_hex(0xF59E0B);
pub const RED: Rgb = Rgb::from_hex(0xF85149);
pub const BLUE: Rgb = Rgb::from_hex(0x58A6FF);
pub const PURPLE: Rgb = Rgb::from_hex(0xA371F7);

/// Cor que identifica cada modo de interação (régua das abas, rodapé,
/// barra lateral e área de entrada).
pub fn mode_accent(mode: Mode) -> Rgb {
    match mode {
        Mode::Navigation => BLUE,
        Mode::Terminal => GREEN,
        Mode::Input => PURPLE,
    }
}

/// Todas as cores da interface, para verificações automáticas.
pub const UI_COLORS: [Rgb; 11] = [
    BG, BG_ALT, SELECTED, BORDER, TEXT, TEXT_DIM, GREEN, ORANGE, RED, BLUE, PURPLE,
];

/// Quantas cores o terminal hospedeiro aceita.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorDepth {
    /// 24 bits: as cores são enviadas exatamente como definidas.
    TrueColor,
    /// 256 cores: cada cor é aproximada pela mais próxima da tabela do xterm.
    Ansi256,
}

impl ColorDepth {
    /// Detecta a profundidade pelo ambiente. `CLT_COLOR=truecolor|256` força.
    pub fn detect() -> Self {
        Self::from_env(
            env::var("CLT_COLOR").ok().as_deref(),
            env::var("COLORTERM").ok().as_deref(),
            env::var("TERM").ok().as_deref(),
            env::var_os("WT_SESSION").is_some(),
        )
    }

    fn from_env(
        forced: Option<&str>,
        colorterm: Option<&str>,
        term: Option<&str>,
        windows_terminal: bool,
    ) -> Self {
        match forced {
            Some("truecolor" | "24bit") => return Self::TrueColor,
            Some("256") => return Self::Ansi256,
            _ => {}
        }
        let advertised = colorterm.is_some_and(|v| v.contains("truecolor") || v.contains("24bit"));
        let direct = term.is_some_and(|v| v.contains("direct"));
        // O Windows Terminal aceita 24 bits, mas não define COLORTERM no WSL.
        if advertised || direct || windows_terminal {
            Self::TrueColor
        } else {
            Self::Ansi256
        }
    }
}

/// Conversor de cores e fábrica de estilos.
#[derive(Clone, Copy, Debug)]
pub struct Theme {
    pub depth: ColorDepth,
}

impl Theme {
    pub fn new(depth: ColorDepth) -> Self {
        Self { depth }
    }

    pub fn color(&self, rgb: Rgb) -> Color {
        match self.depth {
            ColorDepth::TrueColor => Color::Rgb(rgb.r, rgb.g, rgb.b),
            ColorDepth::Ansi256 => Color::Indexed(nearest_256(rgb)),
        }
    }

    pub fn style(&self, fg: Rgb, bg: Rgb) -> Style {
        Style::new().fg(self.color(fg)).bg(self.color(bg))
    }

    /// Texto principal sobre o fundo principal.
    pub fn base(&self) -> Style {
        self.style(TEXT, BG)
    }

    /// Texto secundário sobre o fundo principal.
    pub fn dim(&self) -> Style {
        self.style(TEXT_DIM, BG)
    }

    /// Faixas (cabeçalho, barra de contexto, rodapé).
    pub fn bar(&self) -> Style {
        self.style(TEXT_DIM, BG_ALT)
    }

    /// Rótulo de destaque em uma faixa: texto escuro sobre a cor de acento.
    pub fn badge(&self, accent: Rgb) -> Style {
        self.style(BG, accent).add_modifier(Modifier::BOLD)
    }
}

/// Índice da tabela de 256 cores do xterm mais próximo de `rgb`.
///
/// Considera apenas o cubo 6×6×6 (16–231) e a rampa de cinzas (232–255): as
/// 16 primeiras entradas variam conforme a configuração de cada terminal.
pub fn nearest_256(rgb: Rgb) -> u8 {
    const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
    let nearest_level = |v: u8| {
        (0..6u8)
            .min_by_key(|&i| (i32::from(LEVELS[usize::from(i)]) - i32::from(v)).abs())
            .unwrap_or(0)
    };
    let distance = |a: Rgb, b: Rgb| {
        let d = |x: u8, y: u8| (i32::from(x) - i32::from(y)).pow(2);
        d(a.r, b.r) + d(a.g, b.g) + d(a.b, b.b)
    };

    let (r, g, b) = (
        nearest_level(rgb.r),
        nearest_level(rgb.g),
        nearest_level(rgb.b),
    );
    let cube_index = 16 + 36 * r + 6 * g + b;
    let cube = Rgb::new(
        LEVELS[usize::from(r)],
        LEVELS[usize::from(g)],
        LEVELS[usize::from(b)],
    );

    let average = (u16::from(rgb.r) + u16::from(rgb.g) + u16::from(rgb.b)) / 3;
    let gray_step = (average.saturating_sub(8) / 10).min(23) as u8;
    let gray_value = 8 + 10 * gray_step;
    let gray = Rgb::new(gray_value, gray_value, gray_value);

    if distance(rgb, gray) < distance(rgb, cube) {
        232 + gray_step
    } else {
        cube_index
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::Palette;

    #[test]
    fn interface_palette_has_no_white() {
        let white = Rgb::new(255, 255, 255);
        assert!(UI_COLORS.iter().all(|c| *c != white));
        // Nenhuma cor da interface é sequer próxima do branco puro.
        assert!(
            UI_COLORS
                .iter()
                .all(|c| c.r < 240 || c.g < 240 || c.b < 240)
        );
    }

    #[test]
    fn terminal_panel_matches_interface_background() {
        let palette = Palette::default();
        assert_eq!(palette.background, BG);
        assert_eq!(palette.foreground, TEXT);
    }

    #[test]
    fn nearest_256_hits_exact_entries() {
        assert_eq!(nearest_256(Rgb::new(0, 0, 0)), 16);
        assert_eq!(nearest_256(Rgb::new(255, 0, 0)), 196);
        assert_eq!(nearest_256(Rgb::new(95, 135, 175)), 67);
        assert_eq!(nearest_256(Rgb::new(128, 128, 128)), 244);
    }

    #[test]
    fn depth_detection() {
        use ColorDepth::*;
        assert_eq!(
            ColorDepth::from_env(None, Some("truecolor"), None, false),
            TrueColor
        );
        assert_eq!(
            ColorDepth::from_env(None, None, Some("xterm-direct"), false),
            TrueColor
        );
        assert_eq!(
            ColorDepth::from_env(None, None, Some("xterm-256color"), true),
            TrueColor
        );
        assert_eq!(
            ColorDepth::from_env(None, None, Some("xterm-256color"), false),
            Ansi256
        );
        assert_eq!(
            ColorDepth::from_env(Some("256"), Some("truecolor"), None, true),
            Ansi256
        );
        assert_eq!(
            ColorDepth::from_env(Some("truecolor"), None, None, false),
            TrueColor
        );
    }

    #[test]
    fn color_conversion_follows_depth() {
        let rgb = Rgb::new(255, 0, 0);
        assert_eq!(
            Theme::new(ColorDepth::TrueColor).color(rgb),
            Color::Rgb(255, 0, 0)
        );
        assert_eq!(
            Theme::new(ColorDepth::Ansi256).color(rgb),
            Color::Indexed(196)
        );
    }
}
