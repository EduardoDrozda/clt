//! Paleta usada para resolver cores ANSI em RGB.
//!
//! Os programas pedem cores por *nome* (as 16 ANSI), por *índice* (256) ou por
//! *valor* (truecolor). Os dois primeiros casos passam por esta paleta, que é
//! configurável; o terceiro é repassado sem alteração. Assim a semântica ANSI
//! é preservada e o resultado continua coerente com o tema escuro do CLT.

/// Cor RGB de 24 bits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    /// Constrói a partir de `0xRRGGBB`.
    pub const fn from_hex(hex: u32) -> Self {
        Self {
            r: ((hex >> 16) & 0xff) as u8,
            g: ((hex >> 8) & 0xff) as u8,
            b: (hex & 0xff) as u8,
        }
    }

    /// Variante atenuada (2/3 da intensidade), usada pelas cores "dim".
    pub fn dim(self) -> Self {
        let scale = |v: u8| ((u16::from(v) * 2) / 3) as u8;
        Self::new(scale(self.r), scale(self.g), scale(self.b))
    }
}

/// Paleta de um terminal emulado.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Palette {
    /// As 16 cores ANSI: 0–7 normais, 8–15 brilhantes.
    pub ansi: [Rgb; 16],
    /// Cor de texto padrão (SGR 39).
    pub foreground: Rgb,
    /// Cor de fundo padrão (SGR 49).
    pub background: Rgb,
    /// Cor do cursor.
    pub cursor: Rgb,
}

impl Default for Palette {
    /// Paleta escura do CLT. Não contém branco puro: o "branco" ANSI usa o
    /// texto principal do tema e o "branco brilhante" é um cinza-azulado claro.
    fn default() -> Self {
        Self {
            ansi: [
                Rgb::from_hex(0x484F58), // preto
                Rgb::from_hex(0xFF7B72), // vermelho
                Rgb::from_hex(0x3FB950), // verde
                Rgb::from_hex(0xD29922), // amarelo
                Rgb::from_hex(0x58A6FF), // azul
                Rgb::from_hex(0xBC8CFF), // magenta
                Rgb::from_hex(0x39C5CF), // ciano
                Rgb::from_hex(0xB1BAC4), // branco
                Rgb::from_hex(0x6E7681), // preto brilhante
                Rgb::from_hex(0xFFA198), // vermelho brilhante
                Rgb::from_hex(0x56D364), // verde brilhante
                Rgb::from_hex(0xE3B341), // amarelo brilhante
                Rgb::from_hex(0x79C0FF), // azul brilhante
                Rgb::from_hex(0xD2A8FF), // magenta brilhante
                Rgb::from_hex(0x56D4DD), // ciano brilhante
                Rgb::from_hex(0xCDD9E5), // branco brilhante
            ],
            foreground: Rgb::from_hex(0xB8C2CC),
            background: Rgb::from_hex(0x0D1117),
            cursor: Rgb::from_hex(0xB8C2CC),
        }
    }
}

impl Palette {
    /// Resolve um índice da tabela de 256 cores do xterm.
    ///
    /// 0–15 vêm da paleta; 16–231 formam o cubo 6×6×6; 232–255 são a rampa de
    /// cinzas. As duas últimas faixas seguem os valores padrão do xterm.
    pub fn indexed(&self, index: u8) -> Rgb {
        match index {
            0..=15 => self.ansi[usize::from(index)],
            16..=231 => {
                let i = index - 16;
                let level = |n: u8| if n == 0 { 0 } else { 55 + 40 * n };
                Rgb::new(level(i / 36), level((i / 6) % 6), level(i % 6))
            }
            232..=255 => {
                let v = 8 + 10 * (index - 232);
                Rgb::new(v, v, v)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_round_trip() {
        assert_eq!(Rgb::from_hex(0x0D1117), Rgb::new(0x0d, 0x11, 0x17));
    }

    #[test]
    fn xterm_cube_and_grayscale() {
        let p = Palette::default();
        assert_eq!(p.indexed(16), Rgb::new(0, 0, 0));
        assert_eq!(p.indexed(196), Rgb::new(255, 0, 0));
        assert_eq!(p.indexed(21), Rgb::new(0, 0, 255));
        assert_eq!(p.indexed(232), Rgb::new(8, 8, 8));
        assert_eq!(p.indexed(255), Rgb::new(238, 238, 238));
        assert_eq!(p.indexed(4), p.ansi[4]);
    }

    #[test]
    fn default_palette_has_no_pure_white() {
        let p = Palette::default();
        let white = Rgb::new(255, 255, 255);
        assert!(p.ansi.iter().all(|c| *c != white));
        assert_ne!(p.foreground, white);
        assert_ne!(p.cursor, white);
    }
}
