//! Ditado: o microfone vira texto no próprio CLT, sem serviço externo.
//!
//! A fala é cortada nas pausas ([`segment`]) e cada trecho é transcrito por
//! um Whisper local ([`whisper`]) assim que termina: o texto chega frase por
//! frase, enquanto a gravação continua. O áudio não é gravado em disco.
//!
//! A aplicação fala com um [`Engine`]; nos testes, um fictício.

mod mic;
pub mod model;
pub mod segment;
mod whisper;

pub use whisper::LocalEngine;

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

/// O que acontece em um ditado.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VoiceEvent {
    /// O texto de um trecho.
    Text(String),
    /// Nada mais virá deste ditado. Com o motivo, se ele acabou por erro.
    Ended(Option<String>),
    /// Quanto do modelo já foi baixado, em porcentagem.
    Downloading(u8),
    /// O download acabou.
    Downloaded(Result<(), String>),
}

pub type Sink = Arc<dyn Fn(VoiceEvent) + Send + Sync>;

pub trait Engine: Send + Sync {
    /// O modelo já está na máquina.
    fn ready(&self) -> bool;
    /// Baixa o modelo, em outra linha de execução: [`VoiceEvent::Downloading`]
    /// e, no fim, [`VoiceEvent::Downloaded`].
    fn download(&self, sink: Sink);
    /// Começa a ouvir, em outra linha de execução, até `stop`. Termina sempre
    /// com um [`VoiceEvent::Ended`].
    fn listen(&self, stop: Arc<AtomicBool>, sink: Sink);
}
