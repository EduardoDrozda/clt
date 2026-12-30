//! Sessões: um projeto de desenvolvimento e os chats abertos nele.
//!
//! Este módulo é domínio puro — não conhece interface, terminais nem banco de
//! dados. Guarda também os tipos pequenos que sessões e chats compartilham:
//! o carimbo de tempo e a regra de nomes.

use std::fmt;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use unicode_segmentation::UnicodeSegmentation;

/// Tamanho máximo de um nome de sessão ou de chat, em caracteres visíveis.
pub const MAX_NAME_CHARS: usize = 60;

/// Tamanho máximo de um nome em bytes. Um caractere visível pode ser
/// composto de quantas marcas se queira (uma letra e um milhão de acentos
/// contam como um só), de modo que o limite em caracteres não limita o
/// tamanho. O valor sobra para 60 caracteres de qualquer escrita.
pub const MAX_NAME_BYTES: usize = 1024;

/// Identificador de uma sessão. Nunca é reutilizado.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SessionId(pub u32);

impl fmt::Display for SessionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

/// Instante em milissegundos desde 1970-01-01 UTC. A resolução fina serve
/// para ordenar: "o chat usado por último" precisa distinguir ações feitas
/// no mesmo segundo.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Timestamp(pub i64);

impl Timestamp {
    pub fn now() -> Self {
        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_millis());
        Self(i64::try_from(millis).unwrap_or(i64::MAX))
    }

    /// Quanto tempo se passou de `self` até `now`, em palavras.
    pub fn ago(self, now: Timestamp) -> String {
        let seconds = now.0.saturating_sub(self.0).max(0) / 1000;
        let (minutes, hours, days) = (seconds / 60, seconds / 3_600, seconds / 86_400);
        match () {
            () if minutes < 1 => crate::tr!("just now", "agora há pouco").to_string(),
            () if hours < 1 => crate::trf!("{minutes} min ago", "há {minutes} min"),
            () if days < 1 => crate::trf!("{hours} h ago", "há {hours} h"),
            () if days == 1 => crate::tr!("1 day ago", "há 1 dia").to_string(),
            () => crate::trf!("{days} days ago", "há {days} dias"),
        }
    }
}

/// Um projeto de desenvolvimento: um diretório e os chats abertos nele.
///
/// A memória compartilhada da sessão não é um campo: são os arquivos em
/// `.clt/memory` dentro de `project_dir`, lidos por [`crate::memory`]. Duas
/// sessões no mesmo diretório compartilham a mesma memória.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    pub id: SessionId,
    pub name: String,
    /// Diretório do projeto, em forma canônica.
    pub project_dir: PathBuf,
    pub created_at: Timestamp,
    pub last_activity_at: Timestamp,
}

/// Por que um nome foi recusado.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NameError {
    Empty,
    TooLong,
    Control,
}

impl fmt::Display for NameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str(crate::tr!(
                "the name cannot be empty",
                "o nome não pode ficar vazio"
            )),
            Self::TooLong => f.write_str(&crate::trf!(
                "the name can have at most {MAX_NAME_CHARS} characters",
                "o nome pode ter no máximo {MAX_NAME_CHARS} caracteres"
            )),
            Self::Control => f.write_str(crate::tr!(
                "the name cannot contain line breaks or control characters",
                "o nome não pode conter quebras de linha nem caracteres de controle"
            )),
        }
    }
}

/// Valida um nome de sessão ou de chat e devolve a forma que será guardada
/// (sem espaços nas pontas).
pub fn validate_name(raw: &str) -> Result<String, NameError> {
    let name = raw.trim();
    if name.is_empty() {
        return Err(NameError::Empty);
    }
    // O tamanho em bytes vem primeiro: é barato, e o resto do exame passa a
    // ter um custo limitado.
    if name.len() > MAX_NAME_BYTES {
        return Err(NameError::TooLong);
    }
    if name.chars().any(char::is_control) {
        return Err(NameError::Control);
    }
    if name.graphemes(true).count() > MAX_NAME_CHARS {
        return Err(NameError::TooLong);
    }
    Ok(name.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_trimmed_and_checked() {
        assert_eq!(validate_name("  Pagamentos  ").as_deref(), Ok("Pagamentos"));
        assert_eq!(validate_name("   "), Err(NameError::Empty));
        assert_eq!(validate_name("a\nb"), Err(NameError::Control));
        assert_eq!(validate_name("a\u{1b}[31m"), Err(NameError::Control));
        // O limite conta caracteres visíveis, não bytes.
        assert!(validate_name(&"ç".repeat(MAX_NAME_CHARS)).is_ok());
        assert_eq!(
            validate_name(&"ç".repeat(MAX_NAME_CHARS + 1)),
            Err(NameError::TooLong)
        );
        // Mas os bytes também têm limite: uma letra com acentos sem fim é um
        // caractere visível só.
        let stacked = format!("a{}", "\u{301}".repeat(MAX_NAME_BYTES));
        assert_eq!(stacked.graphemes(true).count(), 1);
        assert_eq!(validate_name(&stacked), Err(NameError::TooLong));
        // Emojis compostos, os maiores caracteres de uso comum, cabem.
        let family = "👨‍👩‍👧‍👦".repeat(30);
        assert!(family.len() <= MAX_NAME_BYTES);
        assert!(validate_name(&family).is_ok());
    }

    #[test]
    fn elapsed_time_is_described_in_words() {
        let then = Timestamp(1_000_000_000);
        let after = |seconds: i64| then.ago(Timestamp(then.0 + seconds * 1000));
        assert_eq!(after(0), "agora há pouco");
        assert_eq!(after(59), "agora há pouco");
        assert_eq!(after(60), "há 1 min");
        assert_eq!(after(3_599), "há 59 min");
        assert_eq!(after(3_600), "há 1 h");
        assert_eq!(after(86_399), "há 23 h");
        assert_eq!(after(86_400), "há 1 dia");
        assert_eq!(after(3 * 86_400), "há 3 dias");
        // Relógio que andou para trás não vira tempo negativo.
        assert_eq!(after(-500), "agora há pouco");
        // Frações de segundo não arredondam para cima.
        assert_eq!(then.ago(Timestamp(then.0 + 59_999)), "agora há pouco");
    }
}
