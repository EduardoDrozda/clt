//! `F2`: o ditado. O que o microfone ouve entra na área de entrada do chat em
//! que a gravação começou, trecho por trecho, para ser revisado e enviado
//! como qualquer texto ([`crate::voice`]).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use super::prompt::EditOp;
use super::usage::Answer;
use super::{App, Confirm, Mode, NoticeLevel, Overlay, QueryDone};
use crate::chats::ChatId;
use crate::voice::{Engine, Sink, VoiceEvent, model};

pub(super) struct Dictation {
    id: u64,
    chat: ChatId,
    since: Instant,
    stop: Arc<AtomicBool>,
    heard: bool,
}

impl Drop for Dictation {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// O que a tela mostra do ditado.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoiceStatus {
    /// Gravando desde então.
    Recording(Instant),
    /// A gravação parou; faltam os últimos trechos.
    Transcribing,
    /// Baixando o modelo, em porcentagem.
    Downloading(u8),
}

impl App {
    /// Troca quem ouve e transcreve (os testes usam um fictício).
    pub fn set_voice_engine(&mut self, engine: Arc<dyn Engine>) {
        self.voice_engine = engine;
    }

    pub fn voice_status(&self) -> Option<VoiceStatus> {
        match &self.dictation {
            Some(on) if on.stop.load(Ordering::Relaxed) => Some(VoiceStatus::Transcribing),
            Some(on) => Some(VoiceStatus::Recording(on.since)),
            None => self.voice_download.map(VoiceStatus::Downloading),
        }
    }

    /// Para onde vai o que um ditado disser.
    fn voice_sink(&self, id: u64) -> Sink {
        let sender = self.queries.clone();
        Arc::new(move |event| {
            let _ = sender.send(QueryDone {
                key: None,
                answer: Answer::Voice(id, event),
            });
        })
    }

    /// `F2`: começa a gravar, ou para.
    pub(super) fn toggle_dictation(&mut self) -> bool {
        if let Some(on) = &self.dictation {
            if on.stop.swap(true, Ordering::Relaxed) {
                self.notify(
                    crate::tr!(
                        "still transcribing what you said",
                        "ainda transcrevendo o que você disse"
                    ),
                    NoticeLevel::Info,
                );
            }
            return true;
        }
        if let Some(percent) = self.voice_download {
            self.notify(
                crate::trf!(
                    "the voice model is still downloading ({percent}%)",
                    "o modelo de voz ainda está baixando ({percent}%)"
                ),
                NoticeLevel::Info,
            );
            return true;
        }
        let Some(chat) = self.selected_chat().map(super::Chat::id) else {
            self.notify(
                crate::tr!("select a chat to dictate", "selecione um chat para ditar"),
                NoticeLevel::Info,
            );
            return true;
        };
        if !self.voice_engine.ready() {
            return self.set_overlay(Overlay::Confirm(Confirm::VoiceModel));
        }
        self.set_mode(Mode::Input);
        self.voice_count += 1;
        let stop = Arc::new(AtomicBool::new(false));
        self.dictation = Some(Dictation {
            id: self.voice_count,
            chat,
            since: Instant::now(),
            stop: stop.clone(),
            heard: false,
        });
        self.voice_engine
            .listen(stop, self.voice_sink(self.voice_count));
        true
    }

    /// Confirmado: baixar o modelo.
    pub(super) fn download_voice_model(&mut self) {
        self.voice_download = Some(0);
        self.voice_engine.download(self.voice_sink(0));
    }

    /// O que a confirmação do download diz.
    pub fn voice_download_question(&self) -> Vec<String> {
        vec![
            crate::trf!(
                "Dictation transcribes on this machine, without sending audio to anyone. It downloads the Whisper model ({}) once.",
                "O ditado transcreve nesta máquina, sem enviar o áudio a ninguém. Para isso, \
                 baixa uma vez o modelo Whisper ({}).",
                model::SIZE
            ),
            crate::tr!(
                "While in use, it takes about 3 GB of memory.",
                "Em uso, ocupa cerca de 3 GB de memória."
            )
            .to_string(),
        ]
    }

    pub(super) fn on_voice(&mut self, id: u64, event: VoiceEvent) -> bool {
        match event {
            VoiceEvent::Downloading(percent) => self.voice_download = Some(percent),
            VoiceEvent::Downloaded(done) => {
                self.voice_download = None;
                match done {
                    Ok(()) => self.notify(
                        crate::tr!(
                            "voice model ready: F2 to dictate",
                            "modelo de voz pronto: F2 para ditar"
                        ),
                        NoticeLevel::Attention,
                    ),
                    Err(why) => self.notify(why, NoticeLevel::Error),
                }
            }
            VoiceEvent::Text(text) => {
                let Some(on) = self.dictation.as_mut().filter(|on| on.id == id) else {
                    return false;
                };
                on.heard = true;
                let chat = on.chat;
                let width = self.prompt_width();
                let Some(chat) = self.chats.iter_mut().find(|c| c.id() == chat) else {
                    return false;
                };
                let before = chat.draft.text().get(..chat.draft.cursor()).unwrap_or("");
                let glue = if before.is_empty() || before.ends_with(char::is_whitespace) {
                    ""
                } else {
                    " "
                };
                chat.draft
                    .apply(&EditOp::Insert(format!("{glue}{text}")), width);
                chat.history.reset();
            }
            VoiceEvent::Ended(why) => {
                if self.dictation.as_ref().is_none_or(|on| on.id != id) {
                    return false;
                }
                let heard = self.dictation.take().is_some_and(|on| on.heard);
                match why {
                    Some(why) => self.notify(why, NoticeLevel::Error),
                    None if !heard => self.notify(
                        crate::tr!(
                            "no speech heard: check the microphone",
                            "não ouvi nenhuma fala: confira o microfone"
                        ),
                        NoticeLevel::Info,
                    ),
                    None => {}
                }
            }
        }
        true
    }
}
