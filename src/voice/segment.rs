//! Onde cortar a fala: em cada pausa, ou no ponto mais baixo quando ela não
//! para. Silêncio e ruído curto não viram trecho — sobre eles o Whisper
//! inventa texto.

/// Amostras por segundo do áudio do ditado.
pub const RATE: usize = 16_000;

/// Um bloco de 20 ms: a unidade em que o volume é medido.
const BLOCK: usize = RATE / 50;
/// Blocos de silêncio que encerram um trecho (0,7 s).
const PAUSE: usize = 35;
/// O maior trecho (12 s), para o texto não demorar em uma fala sem pausas.
const LONGEST: usize = 600;
/// Menos fala que isto (0,3 s) não é um trecho.
const SHORTEST: usize = 15;
/// Blocos guardados antes da primeira fala, para não cortar o começo dela.
const LEAD: usize = 10;
/// O volume abaixo do qual nada é fala, por mais silenciosa que seja a sala.
const FLOOR: f64 = 150.0;
/// O volume acima do qual é fala, por mais barulhento que pareça o fundo:
/// sem isto, quem fala sem parar vira "ruído".
const CEILING: f64 = 600.0;

#[derive(Debug, Default)]
pub struct Segmenter {
    pending: Vec<i16>,
    /// O volume de cada bloco guardado.
    blocks: Vec<f64>,
    rest: Vec<i16>,
    /// O ruído de fundo, estimado pelos blocos mais baixos.
    noise: f64,
    heard: usize,
    quiet: usize,
}

impl Segmenter {
    fn threshold(&self) -> f64 {
        (self.noise * 3.0).clamp(FLOOR, CEILING)
    }

    /// Recebe o que o microfone mandou; devolve os trechos que terminaram.
    pub fn push(&mut self, samples: &[i16]) -> Vec<Vec<i16>> {
        self.rest.extend_from_slice(samples);
        let mut done = Vec::new();
        let mut at = 0;
        while at + BLOCK <= self.rest.len() {
            let block = self.rest[at..at + BLOCK].to_vec();
            at += BLOCK;
            self.block(&block, &mut done);
        }
        self.rest.drain(..at);
        done
    }

    fn block(&mut self, block: &[i16], done: &mut Vec<Vec<i16>>) {
        let energy: f64 = block.iter().map(|&x| f64::from(x).powi(2)).sum();
        let level = (energy / block.len() as f64).sqrt();
        // O ruído de fundo desce na hora e sobe devagar.
        self.noise = if level < self.noise || self.noise == 0.0 {
            level
        } else {
            self.noise + (level - self.noise) * 0.002
        };
        let speech = level > self.threshold();
        self.pending.extend_from_slice(block);
        self.blocks.push(level);
        if speech {
            self.heard += 1;
            self.quiet = 0;
        } else {
            self.quiet += 1;
        }
        if self.heard == 0 {
            if self.blocks.len() > LEAD {
                self.blocks.remove(0);
                self.pending.drain(..BLOCK);
            }
        } else if self.quiet >= PAUSE {
            done.extend(self.finish());
        } else if self.blocks.len() >= LONGEST {
            // Corta no bloco mais baixo do último terço (entre iguais, o
            // mais adiante); o resto fica.
            let from = LONGEST * 2 / 3;
            let cut = (from..self.blocks.len())
                .rev()
                .min_by(|&a, &b| self.blocks[a].total_cmp(&self.blocks[b]))
                .unwrap_or(self.blocks.len() - 1)
                + 1;
            let tail = self.pending.split_off(cut * BLOCK);
            let levels = self.blocks.split_off(cut);
            done.push(std::mem::replace(&mut self.pending, tail));
            self.blocks = levels;
            let threshold = self.threshold();
            self.heard = self.blocks.iter().filter(|&&l| l > threshold).count();
        }
    }

    /// O que sobrou quando a gravação para (ou em uma pausa).
    pub fn finish(&mut self) -> Option<Vec<i16>> {
        let spoken = self.heard >= SHORTEST;
        let segment = std::mem::take(&mut self.pending);
        self.blocks.clear();
        self.heard = 0;
        self.quiet = 0;
        spoken.then_some(segment)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(seconds: f32, level: i16) -> Vec<i16> {
        (0..(seconds * RATE as f32) as usize)
            .map(|n| if n % 2 == 0 { level } else { -level })
            .collect()
    }

    #[test]
    fn each_pause_ends_a_segment_and_silence_is_not_one() {
        let mut segmenter = Segmenter::default();
        assert!(segmenter.push(&tone(3.0, 10)).is_empty());
        assert!(segmenter.push(&tone(1.0, 3000)).is_empty());
        let first = segmenter.push(&tone(1.0, 10));
        assert_eq!(first.len(), 1);
        // A fala, o começo guardado antes dela e a pausa.
        let seconds = first[0].len() as f32 / RATE as f32;
        assert!((1.6..2.2).contains(&seconds), "{seconds}");
        // Um estalo não é fala.
        assert!(segmenter.push(&tone(0.1, 5000)).is_empty());
        assert!(segmenter.push(&tone(1.0, 10)).is_empty());
        // O que sobra ao parar.
        segmenter.push(&tone(0.5, 3000));
        assert!(segmenter.finish().is_some());
        assert!(segmenter.finish().is_none());
    }

    #[test]
    fn speech_without_pauses_is_cut_before_it_grows_too_long() {
        let mut segmenter = Segmenter::default();
        segmenter.push(&tone(0.5, 10));
        let done = segmenter.push(&tone(30.0, 3000));
        assert_eq!(done.len(), 2);
        assert!(done.iter().all(|s| s.len() <= 12 * RATE));
        assert!(segmenter.finish().is_some());
    }
}
