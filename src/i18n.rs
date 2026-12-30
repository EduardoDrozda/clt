//! O idioma do que o CLT escreve. O padrão é o inglês; a configuração
//! `interface.language` (ou a variável `CLT_LANG`) escolhe o português.
//!
//! Os dois textos ficam lado a lado, no lugar em que são usados: [`tr!`] para
//! um texto fixo, [`trf!`] para um com valores e [`tx!`] para uma tabela
//! constante, lida com [`Text::get`]. Os nomes de comandos não mudam.
//!
//! [`tr!`]: crate::tr
//! [`trf!`]: crate::trf
//! [`tx!`]: crate::tx

use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    English,
    Portuguese,
}

/// Os valores de `interface.language`; o primeiro é o de fábrica.
pub const CODES: &[&str] = &["en", "pt"];

const UNSET: u8 = 0;
const ENGLISH: u8 = 1;
const PORTUGUESE: u8 = 2;

/// O idioma escolhido nas configurações; sem escolha, vale o ambiente.
static CHOSEN: AtomicU8 = AtomicU8::new(UNSET);

/// Define o idioma, ou volta ao do ambiente com `None`.
pub fn choose(code: Option<&str>) {
    let value = match code {
        Some("pt") => PORTUGUESE,
        Some(_) => ENGLISH,
        None => UNSET,
    };
    CHOSEN.store(value, Ordering::Relaxed);
}

/// O idioma em uso.
pub fn language() -> Language {
    match CHOSEN.load(Ordering::Relaxed) {
        PORTUGUESE => Language::Portuguese,
        ENGLISH => Language::English,
        _ => from_env(),
    }
}

static FROM_ENV: std::sync::OnceLock<Language> = std::sync::OnceLock::new();

fn of(code: Option<String>) -> Language {
    match code {
        Some(code) if code.starts_with("pt") => Language::Portuguese,
        _ => Language::English,
    }
}

fn from_env() -> Language {
    // Quem usa a biblioteca sem passar pelo programa são os testes.
    *FROM_ENV.get_or_init(|| {
        of(std::env::var("CLT_LANG")
            .or_else(|_| std::env::var("CLT_TEST_LANG"))
            .ok())
    })
}

/// Chamado pelo programa ao começar: para ele só valem `CLT_LANG` e a
/// configuração, e nunca a variável dos testes.
pub fn start_program() {
    let _ = FROM_ENV.set(of(std::env::var("CLT_LANG").ok()));
}

/// Um texto nos dois idiomas, para tabelas constantes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Text {
    pub en: &'static str,
    pub pt: &'static str,
}

impl Text {
    pub fn get(self) -> &'static str {
        match language() {
            Language::English => self.en,
            Language::Portuguese => self.pt,
        }
    }
}

impl std::fmt::Display for Text {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.pad(self.get())
    }
}

/// `tr!("Close", "Fechar")`: o texto no idioma em uso.
#[macro_export]
macro_rules! tr {
    ($en:expr, $pt:expr $(,)?) => {
        match $crate::i18n::language() {
            $crate::i18n::Language::English => $en,
            $crate::i18n::Language::Portuguese => $pt,
        }
    };
}

/// `trf!("{n} tabs", "{n} abas")`: como `format!`, no idioma em uso.
#[macro_export]
macro_rules! trf {
    ($en:literal, $pt:literal $(, $($arg:tt)*)?) => {
        match $crate::i18n::language() {
            $crate::i18n::Language::English => format!($en $(, $($arg)*)?),
            $crate::i18n::Language::Portuguese => format!($pt $(, $($arg)*)?),
        }
    };
}

/// `tx!("Close", "Fechar")`: um [`Text`] constante.
#[macro_export]
macro_rules! tx {
    ($en:expr, $pt:expr $(,)?) => {
        $crate::i18n::Text { en: $en, pt: $pt }
    };
}
