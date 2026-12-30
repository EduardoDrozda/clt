//! O mascote do CLT: um operário de capacete, desenhado pelo autor do
//! projeto (a versão da tela é uma redução, de 8×6
//! pixels). Cada célula mostra dois pixels (o de cima na cor da frente de
//! `▀`, o de baixo na do fundo): 8 colunas por 3 linhas, a altura da marca.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use super::theme::{self, Theme};
use crate::terminal::Rgb;

/// Colunas do desenho na tela.
pub const COLS: u16 = 8;

/// O desenho, uma letra por pixel (veja [`color`]); o ponto é o fundo.
const PIXELS: [&str; 6] = [
    "..bccd..", ".cbcccd.", "dddddddd", ".fgffgf.", ".feeeef.", ".ijkkji.",
];

/// De quanto em quanto tempo o mascote pisca.
const WINK_EVERY: Duration = Duration::from_millis(4000);
/// Quanto tempo os olhos ficam fechados.
const WINK: Duration = Duration::from_millis(180);
/// A linha dos olhos: fechados, viram um risco no tom do nariz.
const EYES_ROW: usize = 3;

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

/// Colunas do martelo na tela.
pub const HAMMER_COLS: u16 = 4;

/// O martelo batendo o prego, em duas posições: no alto, com o prego à
/// espera, e batido, com o prego cravado. `m` é a cabeça, `w` o cabo e `n` o prego.
const HAMMER: [[&str; 2]; 2] = [["..mm", "ww.n"], ["....", "wwmm"]];
/// A ordem das posições em uma batida: fica no alto, bate e fica um instante.
const STRIKE: [usize; 6] = [0, 0, 0, 1, 1, 1];
/// Quantos quadros tem uma batida.
pub const HAMMER_FRAMES: usize = STRIKE.len();

/// A cor de cada letra dos desenhos.
fn color(pixel: u8) -> Rgb {
    match pixel {
        b'm' => theme::TEXT_DIM,
        b'w' => Rgb::from_hex(0xD9960F),
        b'n' => theme::TEXT,
        b'b' => Rgb::from_hex(0xFFE27A),
        b'c' => Rgb::from_hex(0xFFC72C),
        b'd' => Rgb::from_hex(0xD9960F),
        b'e' => Rgb::from_hex(0x6B4229),
        b'f' => Rgb::from_hex(0xE8AC82),
        b'g' => Rgb::from_hex(0x1B1F27),
        b'h' => Rgb::from_hex(0xC98A60),
        b'i' => Rgb::from_hex(0xF97316),
        b'j' => Rgb::from_hex(0xE3D98A),
        b'k' => Rgb::from_hex(0x3B6FB5),
        b'l' => theme::PURPLE,
        _ => theme::BG,
    }
}

/// Desenha o mascote com o canto em (`x`, `y`), de olhos abertos ou
/// fechados. O que sair de `area` não é desenhado.
pub fn draw(buf: &mut Buffer, theme: &Theme, area: Rect, x: u16, y: u16, closed: bool) {
    let mut rows = PIXELS;
    let shut = PIXELS[EYES_ROW].replace('g', "h");
    if closed {
        rows[EYES_ROW] = &shut;
    }
    pixels(buf, theme, area, x, y, &rows);
}

/// Desenha o quadro `frame` do martelo batendo o prego.
pub fn hammer(buf: &mut Buffer, theme: &Theme, area: Rect, x: u16, y: u16, frame: usize) {
    pixels(
        buf,
        theme,
        area,
        x,
        y,
        &HAMMER[STRIKE[frame % STRIKE.len()]],
    );
}

fn pixels(buf: &mut Buffer, theme: &Theme, area: Rect, x: u16, y: u16, rows: &[&str]) {
    for (row, pair) in rows.chunks(2).enumerate() {
        let (top, bottom) = (pair[0].as_bytes(), pair[1].as_bytes());
        for (col, (above, below)) in top.iter().zip(bottom).enumerate() {
            let (cx, cy) = (x + col as u16, y + row as u16);
            if cx >= area.x + area.width || cy >= area.y + area.height {
                continue;
            }
            let symbol = if above == below { " " } else { "▀" };
            buf[(cx, cy)]
                .set_symbol(symbol)
                .set_style(theme.style(color(*above), color(*below)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_drawing_is_a_square_of_known_letters_and_has_no_white() {
        // Três linhas de tela, a altura da marca.
        assert_eq!(PIXELS.len(), 6);
        for row in PIXELS {
            assert_eq!(row.len(), usize::from(COLS), "{row}");
            for pixel in row.bytes() {
                assert!(pixel == b'.' || (b'b'..=b'l').contains(&pixel), "{row}");
                assert_ne!(color(pixel), Rgb::from_hex(0xFFFFFF));
            }
        }
    }

    #[test]
    fn the_mascot_winks_now_and_then() {
        let start = Instant::now();
        let (closed, next) = wink(start);
        // Os olhos ficam abertos quase o tempo todo, e a mudança é agendada.
        assert!(next > start);
        let (after, _) = wink(next);
        assert_ne!(closed, after);
        assert!(PIXELS[EYES_ROW].contains('g'));
    }

    #[test]
    fn the_hammer_goes_down_and_drives_the_nail() {
        let nail = |frame: &[&str; 2]| frame.iter().filter(|row| row.contains('n')).count();
        for frame in &HAMMER {
            assert_eq!(frame.len(), 2);
            assert!(
                frame
                    .iter()
                    .all(|row| row.len() == usize::from(HAMMER_COLS))
            );
        }
        // No alto o prego aparece; batido, está cravado.
        assert_eq!(nail(&HAMMER[0]), 1);
        assert_eq!(nail(&HAMMER[1]), 0);
        assert_eq!(STRIKE.first(), Some(&0));
        assert!(STRIKE.contains(&1));
    }
}
