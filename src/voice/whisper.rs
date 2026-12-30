//! A transcrição, no processador, com o Whisper em Rust (candle). O modelo
//! fica carregado em uma linha de execução própria e é solto depois de um
//! tempo sem uso: são alguns gigabytes de memória.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use candle_core::{D, Device, IndexOp, Tensor};
use candle_nn::VarBuilder;
use candle_transformers::models::whisper::{self as w, Config, audio, model::Whisper};
use tokenizers::Tokenizer;

use super::segment::{RATE, Segmenter};
use super::{Engine, Sink, VoiceEvent, mic, model};

/// Sem uso por este tempo, o modelo sai da memória.
const IDLE: Duration = Duration::from_secs(300);
/// Quadros de folga depois da fala que o codificador vê (10 s). Sem folga o
/// modelo repete frases; com os 30 s inteiros, demora o triplo.
const SLACK: usize = 1000;
/// Núcleos usados: acima disto a transcrição fica mais lenta.
const THREADS: usize = 8;

enum Job {
    Speech(Vec<i16>, Sink),
    /// Os trechos anteriores já saíram: o ditado acabou.
    End(Option<String>, Sink),
}

pub struct LocalEngine {
    dir: PathBuf,
    worker: Mutex<Option<Sender<Job>>>,
}

impl LocalEngine {
    /// `home` é a pasta de dados do CLT, onde o modelo fica.
    pub fn new(home: &Path) -> Self {
        Self {
            dir: model::dir(home),
            worker: Mutex::new(None),
        }
    }

    fn worker(&self) -> Sender<Job> {
        let mut slot = self.worker.lock().unwrap_or_else(PoisonError::into_inner);
        slot.get_or_insert_with(|| {
            let (sender, jobs) = mpsc::channel::<Job>();
            let dir = self.dir.clone();
            thread::spawn(move || {
                let mut loaded: Option<Loaded> = None;
                loop {
                    match jobs.recv_timeout(IDLE) {
                        Ok(Job::Speech(samples, sink)) => {
                            match transcribe(&dir, &mut loaded, &samples) {
                                Ok(text) if !text.is_empty() => sink(VoiceEvent::Text(text)),
                                Ok(_) => {}
                                Err(why) => tracing::warn!(%why, "trecho não transcrito"),
                            }
                        }
                        Ok(Job::End(why, sink)) => sink(VoiceEvent::Ended(why)),
                        Err(RecvTimeoutError::Timeout) => loaded = None,
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
            });
            sender
        })
        .clone()
    }
}

impl Engine for LocalEngine {
    fn ready(&self) -> bool {
        model::present(&self.dir)
    }

    fn download(&self, sink: Sink) {
        let dir = self.dir.clone();
        thread::spawn(move || {
            let mut last = None;
            let done = model::download(&dir, |percent| {
                if last != Some(percent) {
                    last = Some(percent);
                    sink(VoiceEvent::Downloading(percent));
                }
            });
            sink(VoiceEvent::Downloaded(done));
        });
    }

    fn listen(&self, stop: Arc<AtomicBool>, sink: Sink) {
        let worker = self.worker();
        thread::spawn(move || {
            let mut segmenter = Segmenter::default();
            let send = |samples: Vec<i16>| {
                let _ = worker.send(Job::Speech(samples, sink.clone()));
            };
            let result = mic::record(&stop, |samples| {
                segmenter.push(samples).into_iter().for_each(&send);
            });
            stop.store(true, Ordering::Relaxed);
            segmenter.finish().into_iter().for_each(&send);
            let _ = worker.send(Job::End(result.err(), sink.clone()));
        });
    }
}

struct Loaded {
    model: Whisper,
    config: Config,
    tokenizer: Tokenizer,
    filters: Vec<f32>,
    pool: rayon::ThreadPool,
}

fn load(dir: &Path) -> Result<Loaded, String> {
    let fail = |error: &dyn std::fmt::Display| {
        crate::trf!("voice model: {error}", "modelo de voz: {error}")
    };
    let config = std::fs::read_to_string(dir.join("config.json")).map_err(|e| fail(&e))?;
    let config: Config = serde_json::from_str(&config).map_err(|e| fail(&e))?;
    let tokenizer = Tokenizer::from_file(dir.join("tokenizer.json")).map_err(|e| fail(&e))?;
    let weights = std::fs::read(dir.join("model.safetensors")).map_err(|e| fail(&e))?;
    let weights = VarBuilder::from_buffered_safetensors(weights, w::DTYPE, &Device::Cpu)
        .map_err(|e| fail(&e))?;
    let model = Whisper::load(&weights, config.clone()).map_err(|e| fail(&e))?;
    let threads = thread::available_parallelism().map_or(1, |n| n.get());
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads.min(THREADS))
        .build()
        .map_err(|e| fail(&e))?;
    Ok(Loaded {
        filters: mel_filters(config.num_mel_bins),
        model,
        config,
        tokenizer,
        pool,
    })
}

fn transcribe(dir: &Path, slot: &mut Option<Loaded>, samples: &[i16]) -> Result<String, String> {
    if slot.is_none() {
        *slot = Some(load(dir)?);
    }
    let Some(loaded) = slot.as_mut() else {
        return Ok(String::new());
    };
    let Loaded {
        model,
        config,
        tokenizer,
        filters,
        pool,
    } = loaded;
    pool.install(|| decode(model, config, tokenizer, filters, samples))
        .map_err(|error| crate::trf!("transcription: {error}", "transcrição: {error}"))
}

fn decode(
    model: &mut Whisper,
    config: &Config,
    tokenizer: &Tokenizer,
    filters: &[f32],
    samples: &[i16],
) -> candle_core::Result<String> {
    let device = Device::Cpu;
    let pcm: Vec<f32> = samples.iter().map(|&s| f32::from(s) / 32768.0).collect();
    let mel = audio::pcm_to_mel(config, &pcm, filters);
    let frames = mel.len() / config.num_mel_bins;
    let keep = ((pcm.len() / w::HOP_LENGTH + SLACK) / 2 * 2)
        .min(w::N_FRAMES)
        .min(frames);
    let mel =
        Tensor::from_vec(mel, (1, config.num_mel_bins, frames), &device)?.narrow(2, 0, keep)?;
    let features = model.encoder.forward(&mel, true)?;

    let id = |token: &str| {
        tokenizer.token_to_id(token).ok_or_else(|| {
            candle_core::Error::Msg(crate::trf!("missing token {token}", "sem o token {token}"))
        })
    };
    let end = id(w::EOT_TOKEN)?;
    let mut tokens = vec![
        id(w::SOT_TOKEN)?,
        id("<|pt|>")?,
        id(w::TRANSCRIBE_TOKEN)?,
        id(w::NO_TIMESTAMPS_TOKEN)?,
    ];
    let prompt = tokens.len();
    let suppress: Vec<f32> = (0..config.vocab_size as u32)
        .map(|i| {
            if config.suppress_tokens.contains(&i) {
                f32::NEG_INFINITY
            } else {
                0.0
            }
        })
        .collect();
    let suppress = Tensor::from_vec(suppress, config.vocab_size, &device)?;
    // Ninguém fala mais de uns 8 tokens por segundo: o limite corta um
    // modelo que se perdeu.
    let limit = (samples.len() / RATE * 8 + 24).min(200);
    for step in 0..limit {
        // O candle guarda só a atenção sobre o áudio: o texto vai inteiro.
        let input = Tensor::new(tokens.as_slice(), &device)?.unsqueeze(0)?;
        let output = model.decoder.forward(&input, &features, step == 0)?;
        let last = output.dim(1)? - 1;
        let logits = model.decoder.final_linear(&output.i((..1, last..))?)?;
        let next = (logits.i(0)?.i(0)? + &suppress)?
            .argmax(D::Minus1)?
            .to_scalar::<u32>()?;
        if next == end {
            break;
        }
        tokens.push(next);
        if let Some(keep) = without_loop(&tokens[prompt..]) {
            tokens.truncate(prompt + keep);
            break;
        }
    }
    let text = tokenizer
        .decode(&tokens[prompt..], true)
        .map_err(|e| candle_core::Error::Msg(e.to_string()))?;
    Ok(text.trim().to_string())
}

/// O texto termina em um trecho repetido sem parar? Devolve quanto dele vale:
/// até a primeira vez do trecho.
fn without_loop(tokens: &[u32]) -> Option<usize> {
    (1..=40).find_map(|size| {
        // Trechos curtos se repetem na fala ("não, não, não"); longos, não.
        let times = if size < 4 { 5 } else { 3 };
        let tail = tokens.get(tokens.len().checked_sub(size * times)?..)?;
        tail.chunks(size)
            .all(|chunk| chunk == &tail[..size])
            .then_some(tokens.len() - size * (times - 1))
    })
}

/// Os filtros mel na escala de Slaney, como os do Whisper original.
fn mel_filters(bins: usize) -> Vec<f32> {
    let step = 6.4f64.ln() / 27.0;
    let to_mel = |hz: f64| {
        if hz < 1000.0 {
            hz * 3.0 / 200.0
        } else {
            15.0 + (hz / 1000.0).ln() / step
        }
    };
    let to_hz = |mel: f64| {
        if mel < 15.0 {
            mel * 200.0 / 3.0
        } else {
            1000.0 * ((mel - 15.0) * step).exp()
        }
    };
    let columns = w::N_FFT / 2 + 1;
    let top = to_mel(RATE as f64 / 2.0);
    let points: Vec<f64> = (0..bins + 2)
        .map(|i| to_hz(top * i as f64 / (bins + 1) as f64))
        .collect();
    let mut out = vec![0f32; bins * columns];
    for (row, edges) in out.chunks_mut(columns).zip(points.windows(3)) {
        let (low, mid, high) = (edges[0], edges[1], edges[2]);
        for (column, weight) in row.iter_mut().enumerate() {
            let hz = column as f64 * RATE as f64 / w::N_FFT as f64;
            let up = (hz - low) / (mid - low);
            let down = (high - hz) / (high - mid);
            *weight = (up.min(down).max(0.0) * 2.0 / (high - low)) as f32;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_that_repeats_itself_is_cut_after_the_first_time() {
        assert_eq!(without_loop(&[1, 2, 3]), None);
        assert_eq!(without_loop(&[7, 7, 7]), None);
        assert_eq!(without_loop(&[9, 7, 7, 7, 7, 7]), Some(2));
        let mut said = vec![100];
        for _ in 0..3 {
            said.extend([1, 2, 3, 4, 5]);
        }
        assert_eq!(without_loop(&said), Some(6));
    }

    /// Com o modelo de verdade, que não faz parte do repositório:
    /// `CLT_VOICE_HOME=<pasta> CLT_VOICE_WAV=<16 kHz mono> cargo test --release
    /// the_real_model -- --ignored --nocapture`
    #[test]
    #[ignore = "precisa do modelo de 1,6 GB e de um áudio"]
    fn the_real_model_transcribes_a_file() {
        let home = PathBuf::from(std::env::var_os("CLT_VOICE_HOME").expect("CLT_VOICE_HOME"));
        // O download do próprio CLT; não faz nada se o modelo já está lá.
        let mut last = 0;
        model::download(&model::dir(&home), |percent| {
            if percent >= last + 20 {
                last = percent;
                println!("baixando: {percent}%");
            }
        })
        .expect("download");
        assert!(model::present(&model::dir(&home)));
        let wav = std::fs::read(std::env::var_os("CLT_VOICE_WAV").expect("CLT_VOICE_WAV"))
            .expect("áudio");
        let at = wav.windows(4).position(|x| x == b"data").expect("wav") + 8;
        let samples: Vec<i16> = wav[at..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| i16::from_le_bytes(*b))
            .collect();
        let mut segmenter = Segmenter::default();
        let mut segments = segmenter.push(&samples);
        segments.extend(segmenter.finish());
        let mut loaded = None;
        for segment in segments {
            let start = std::time::Instant::now();
            let text = transcribe(&model::dir(&home), &mut loaded, &segment).expect("texto");
            println!(
                "{:.1}s de áudio em {:.1}s: {text}",
                segment.len() as f32 / RATE as f32,
                start.elapsed().as_secs_f32()
            );
        }
        let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
        for line in status.lines().filter(|l| l.starts_with("Vm")) {
            if line.starts_with("VmHWM") || line.starts_with("VmRSS") {
                println!("{line}");
            }
        }
    }
}
