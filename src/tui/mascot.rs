//! O mascote do CLT: um engenheiro de capacete amarelo e bigode, desenhado
//! pelo autor do projeto.
//!
//! É pixel art em texto: cada caractere do desenho é um pixel, e cada
//! célula do terminal mostra dois, um sobre o outro, com `▀` ou `▄`. Só
//! precisa de cor — nenhum protocolo de imagem nem fonte especial.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use ratatui::style::Style;
use ratatui::text::{Line, Span};

use super::theme::{self, Theme};
use crate::terminal::Rgb;

/// Um desenho: linhas de pixels, todas da mesma largura e em número par.
#[derive(Debug, PartialEq, Eq)]
pub struct Sprite(&'static [&'static str]);

/// Busto completo: 18 colunas × 9 linhas.
pub const LARGE: Sprite = Sprite(&[
    ".......LLYY.......",
    ".....YYLLYYYY.....",
    "....LYYLLYYYYy....",
    "...LYYYLLYYYYYy...",
    "...YYYYLLYYYYYy...",
    ".YYYYYYYYYYYYYYYy.",
    ".yyyyyyyyyyyyyyyy.",
    "...MSSSSSSSSSSM...",
    "...MSKKSSSSKKSM...",
    "..SSSKKSSSSKKSSS..",
    "...SSSSSssSSSSS...",
    "...SSMMMMMMMMSS...",
    "....SMMSSSSMMS....",
    ".....SSSSSSSS.....",
    "...OOROBBBBOROO...",
    "..OOOROOBBOOROOO..",
    "..OOORPPOOOOROOO..",
    "..SSORRRRRRRROSS..",
]);

/// Só a cabeça: 10 colunas × 3 linhas, a altura do letreiro.
pub const SMALL: Sprite = Sprite(&[
    "...YLLY...",
    "..YYLLYy..",
    ".YYYYYYYy.",
    "..SKSSKS..",
    "..SMMMMS..",
    "..OROORO..",
]);

/// A cabeça de olhos fechados, para a piscada.
pub const SMALL_WINK: Sprite = Sprite(&[
    "...YLLY...",
    "..YYLLYy..",
    ".YYYYYYYy.",
    "..SsSSsS..",
    "..SMMMMS..",
    "..OROORO..",
]);

/// O martelo no alto, com o prego à espera: 4 colunas × 1 linha.
pub const HAMMER_UP: Sprite = Sprite(&["..HH", "yy.N"]);
/// O martelo batido, com o prego cravado.
pub const HAMMER_DOWN: Sprite = Sprite(&["....", "yyHH"]);

/// A ordem das posições em uma batida: fica no alto, bate e fica um instante.
const STRIKE: [bool; 6] = [false, false, false, true, true, true];
/// Quantos quadros tem uma batida.
pub const HAMMER_FRAMES: usize = STRIKE.len();

/// O martelo no quadro `frame` da batida.
pub fn hammer(frame: usize) -> &'static Sprite {
    if STRIKE[frame % STRIKE.len()] {
        &HAMMER_DOWN
    } else {
        &HAMMER_UP
    }
}

/// De quanto em quanto tempo o mascote pisca.
const WINK_EVERY: Duration = Duration::from_millis(4000);
/// Quanto tempo os olhos ficam fechados.
const WINK: Duration = Duration::from_millis(180);

/// Os olhos estão fechados em `now`? E quando isso muda.
pub fn wink(now: Instant) -> (bool, Instant) {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    let epoch = *EPOCH.get_or_init(|| now);
    let cycle = WINK_EVERY.as_millis() as u64;
    let open = (WINK_EVERY - WINK).as_millis() as u64;
    let phase = now.saturating_duration_since(epoch).as_millis() as u64 % cycle;
    let (closed, left) = if phase < open {
        (false, open - phase)
    } else {
        (true, cycle - phase)
    };
    (closed, now + Duration::from_millis(left))
}

/// A cor de cada pixel; `None` é transparente. O crachá, a cabeça do
/// martelo e o prego usam cores da interface e, por isso, acompanham o tema.
fn pixel(code: u8) -> Option<Rgb> {
    Some(match code {
        b'L' => Rgb::from_hex(0xFFE27A), // capacete, brilho
        b'Y' => Rgb::from_hex(0xFFC72C), // capacete
        b'y' => Rgb::from_hex(0xD9960F), // capacete, sombra; cabo do martelo
        b'S' => Rgb::from_hex(0xE8AC82), // pele
        b's' => Rgb::from_hex(0xC98A60), // nariz; olhos fechados
        b'K' => Rgb::from_hex(0x1B1F27), // olhos
        b'M' => Rgb::from_hex(0x6B4229), // cabelo e bigode
        b'O' => Rgb::from_hex(0xF97316), // colete
        b'R' => Rgb::from_hex(0xE3D98A), // faixa refletiva
        b'B' => Rgb::from_hex(0x3B6FB5), // camisa
        b'P' => theme::PURPLE,           // crachá
        b'H' => theme::TEXT_DIM,         // cabeça do martelo
        b'N' => theme::TEXT,             // prego
        _ => return None,
    })
}

impl Sprite {
    /// Colunas que o desenho ocupa.
    pub fn width(&self) -> u16 {
        self.0[0].len() as u16
    }

    /// Linhas do terminal que o desenho ocupa.
    pub fn height(&self) -> u16 {
        (self.0.len() / 2) as u16
    }

    /// O desenho, uma `Line` por linha do terminal, sobre o fundo do tema.
    pub fn lines(&self, theme: &Theme) -> Vec<Line<'static>> {
        self.0
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| {
                let cells = pair[0].bytes().zip(pair[1].bytes());
                Line::from_iter(cells.map(|(top, bottom)| cell(theme, pixel(top), pixel(bottom))))
            })
            .collect()
    }
}

/// Uma célula com dois pixels.
fn cell(theme: &Theme, top: Option<Rgb>, bottom: Option<Rgb>) -> Span<'static> {
    let style = |fg, bg| -> Style { theme.style(fg, bg) };
    match (top, bottom) {
        (None, None) => Span::styled(" ", theme.base()),
        (Some(top), None) => Span::styled("▀", style(top, theme::BG)),
        (None, Some(bottom)) => Span::styled("▄", style(bottom, theme::BG)),
        (Some(top), Some(bottom)) => Span::styled("▀", style(top, bottom)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::theme::ColorDepth;

    const ALL: [&Sprite; 5] = [&LARGE, &SMALL, &SMALL_WINK, &HAMMER_UP, &HAMMER_DOWN];

    #[test]
    fn sprites_are_rectangular_and_every_pixel_has_a_color() {
        for sprite in ALL {
            assert_eq!(sprite.0.len() % 2, 0);
            for row in sprite.0 {
                assert_eq!(row.len(), usize::from(sprite.width()), "{row}");
                assert!(
                    row.bytes().all(|c| c == b'.' || pixel(c).is_some()),
                    "{row}"
                );
                // Nada em branco.
                assert!(
                    row.bytes()
                        .all(|c| pixel(c) != Some(Rgb::from_hex(0xFFFFFF)))
                );
            }
        }
    }

    #[test]
    fn lines_have_the_announced_size() {
        let theme = Theme::new(ColorDepth::TrueColor);
        for sprite in ALL {
            let lines = sprite.lines(&theme);
            assert_eq!(lines.len(), usize::from(sprite.height()));
            assert!(
                lines
                    .iter()
                    .all(|l| l.width() == usize::from(sprite.width()))
            );
        }
    }

    #[test]
    fn the_mascot_winks_now_and_then() {
        let start = Instant::now();
        let (closed, next) = wink(start);
        assert!(next > start);
        let (after, _) = wink(next);
        assert_ne!(closed, after);
        // Piscando, só os olhos mudam.
        assert_eq!((SMALL.width(), SMALL.height()), (10, 3));
        let changed = SMALL.0.iter().zip(SMALL_WINK.0).filter(|(a, b)| a != b);
        assert_eq!(changed.count(), 1);
    }

    #[test]
    fn the_hammer_goes_down_and_drives_the_nail() {
        assert_eq!(hammer(0), &HAMMER_UP);
        assert_eq!(hammer(HAMMER_FRAMES - 1), &HAMMER_DOWN);
        assert_eq!(hammer(HAMMER_FRAMES), &HAMMER_UP);
        assert!(HAMMER_UP.0.iter().any(|row| row.contains('N')));
        assert!(!HAMMER_DOWN.0.iter().any(|row| row.contains('N')));
    }
}
