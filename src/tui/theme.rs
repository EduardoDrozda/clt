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

/// Um tema: as cores que tomam o lugar das de fábrica, na ordem de
/// [`UI_COLORS`]. Nenhum tem branco.
#[derive(Debug, PartialEq, Eq)]
pub struct Scheme {
    /// O nome, como na configuração `interface.theme`.
    pub name: &'static str,
    /// Como o tema é apresentado a quem escolhe.
    pub title: crate::i18n::Text,
    pub colors: [Rgb; 11],
}

const fn scheme(name: &'static str, title: crate::i18n::Text, hex: [u32; 11]) -> Scheme {
    let mut colors = [Rgb::from_hex(0); 11];
    let mut index = 0;
    while index < hex.len() {
        colors[index] = Rgb::from_hex(hex[index]);
        index += 1;
    }
    Scheme {
        name,
        title,
        colors,
    }
}

/// Os temas, na ordem de `config::settings::THEMES`. Em cada um: fundo,
/// fundo das faixas, seleção, bordas, texto, texto secundário, verde,
/// laranja, vermelho, a cor da navegação e a cor da entrada.
pub const SCHEMES: [Scheme; 5] = [
    Scheme {
        name: "clt",
        title: crate::tx!("CLT (default)", "CLT (padrão)"),
        colors: UI_COLORS,
    },
    scheme(
        "roxo",
        crate::tx!("Purple", "Roxo"),
        [
            0x13101C, 0x1B1728, 0x2A2340, 0x3E3560, 0xC4BEDB, 0x8A80A8, 0x4FC38A, 0xF0A64A,
            0xF2607A, 0x8FA4FF, 0xB98CFF,
        ],
    ),
    scheme(
        "verde",
        crate::tx!("Green", "Verde"),
        [
            0x0C1410, 0x121D17, 0x1C2C23, 0x2C4436, 0xB7C9BD, 0x76907F, 0x4ADE80, 0xE9B44C,
            0xF26D5B, 0x5FC9B4, 0xB5D96A,
        ],
    ),
    scheme(
        "azul",
        crate::tx!("Blue", "Azul"),
        [
            0x0B1220, 0x111B2E, 0x1B2A45, 0x2B3F63, 0xB6C4DA, 0x7386A6, 0x45C4A0, 0xF2A65A,
            0xF2616D, 0x5AB0FF, 0x8C9EFF,
        ],
    ),
    // As cores do Dracula, com o texto um tom abaixo do original (que é
    // quase branco).
    scheme(
        "dracula",
        crate::tx!("Dracula", "Drácula"),
        [
            0x282A36, 0x21222C, 0x44475A, 0x565A76, 0xD8D8D0, 0x8088B0, 0x50FA7B, 0xFFB86C,
            0xFF5555, 0x8BE9FD, 0xBD93F9,
        ],
    ),
];

/// O tema de nome `name`; o de fábrica, se não houver um com esse nome.
pub fn scheme_named(name: &str) -> &'static Scheme {
    SCHEMES
        .iter()
        .find(|scheme| scheme.name == name)
        .unwrap_or(&SCHEMES[0])
}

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
    scheme: &'static Scheme,
}

impl Theme {
    /// Com as cores de fábrica.
    pub fn new(depth: ColorDepth) -> Self {
        Self {
            depth,
            scheme: &SCHEMES[0],
        }
    }

    /// Com as cores do tema `name`.
    pub fn named(depth: ColorDepth, name: &str) -> Self {
        Self {
            depth,
            scheme: scheme_named(name),
        }
    }

    pub fn set_scheme(&mut self, name: &str) {
        self.scheme = scheme_named(name);
    }

    pub fn scheme(&self) -> &'static Scheme {
        self.scheme
    }

    /// A cor que vai para a tela. As cores da interface são escritas no
    /// código pelas de fábrica (`theme::BG`, `theme::BLUE`…): aqui cada
    /// uma dá lugar à do tema em uso. O que não é da interface — a cor
    /// que um programa pediu — passa como veio.
    pub fn color(&self, rgb: Rgb) -> Color {
        let rgb = UI_COLORS
            .iter()
            .position(|known| *known == rgb)
            .map_or(rgb, |index| self.scheme.colors[index]);
        match self.depth {
            ColorDepth::TrueColor => Color::Rgb(rgb.r, rgb.g, rgb.b),
            ColorDepth::Ansi256 => Color::Indexed(nearest_256(rgb)),
        }
    }

    /// A cor como é, sem passar pelo tema (para mostrar a amostra de outro
    /// tema).
    pub fn raw(&self, rgb: Rgb) -> Color {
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
    fn every_theme_swaps_the_interface_colors_and_has_no_white() {
        use crate::config::settings::THEMES;
        let names: Vec<&str> = SCHEMES.iter().map(|scheme| scheme.name).collect();
        assert_eq!(names, THEMES);
        for scheme in &SCHEMES {
            let theme = Theme::named(ColorDepth::TrueColor, scheme.name);
            for (index, color) in UI_COLORS.iter().enumerate() {
                let Rgb { r, g, b } = scheme.colors[index];
                assert_eq!(theme.color(*color), Color::Rgb(r, g, b), "{}", scheme.name);
                // Nem branco, nem perto disso.
                assert!(
                    r.min(g).min(b) < 0xE0,
                    "{}: {r:02X}{g:02X}{b:02X}",
                    scheme.name
                );
            }
            // Onze cores diferentes: um papel não se confunde com outro.
            for (index, color) in scheme.colors.iter().enumerate() {
                assert!(!scheme.colors[..index].contains(color), "{}", scheme.name);
            }
            // O que não é da interface passa como veio.
            let other = Rgb::new(1, 2, 3);
            assert_eq!(theme.color(other), Color::Rgb(1, 2, 3));
        }
        assert_eq!(scheme_named("não existe").name, "clt");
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
