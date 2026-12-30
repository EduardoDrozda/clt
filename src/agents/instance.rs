//! Execuções de agentes que o CLT guarda.
//!
//! Uma execução é um perfil aberto em uma aba de um chat: nasce quando o CLI
//! é iniciado e termina com o processo. O registro dela sobrevive ao processo
//! e ao CLT. É ele que permite, ao reabrir o CLT, mostrar as abas que um chat
//! tinha e retomar a conversa que o próprio CLI guardou — a conversa, nunca
//! o processo, que terminou junto com o CLT.
//!
//! Domínio puro: nada aqui conhece o banco, a interface ou os terminais. Os
//! números guardados são os que o CLI informou; o que ele não informou fica
//! vazio, e a interface mostra N/D.

use std::fmt;

use super::usage::Tokens;
use super::{LaunchMode, ProfileId, Provider};
use crate::chats::ChatId;
use crate::sessions::Timestamp;

/// Quantos caracteres do identificador de uma conversa são mostrados.
pub const SHORT_ID_CHARS: usize = 8;

/// Identificador de uma execução guardada. Nunca é reutilizado.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct InstanceId(pub u32);

impl fmt::Display for InstanceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

/// Uma execução a registrar: o que foi pedido ao CLI ao abrir.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewInstance {
    pub chat: ChatId,
    pub profile: ProfileId,
    pub profile_name: String,
    pub provider: Provider,
    pub icon: String,
    /// Rótulo da aba.
    pub label: String,
    pub mode: LaunchMode,
    /// Modelo e esforço pedidos pelo perfil.
    pub model: Option<String>,
    pub effort: Option<String>,
    pub started_at: Timestamp,
    /// O que já se sabe da conversa ao abrir (o identificador, quando é o
    /// CLT que o escolhe ou quando a conversa está sendo retomada).
    pub seen: Seen,
}

/// O que o CLI informou de uma execução.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Seen {
    /// Identificador da sessão nativa do provedor, quando conhecido.
    pub session: Option<String>,
    /// O identificador está inteiro (um começo dele não serve para retomar).
    pub session_whole: bool,
    /// Modelo e esforço em uso, como o CLI os informou.
    pub model: Option<String>,
    pub effort: Option<String>,
    /// Totais da conversa, lidos do arquivo de sessão do CLI. `None`: o CLI
    /// não gravou contagem nenhuma (o que é diferente de zero).
    pub tokens: Option<Tokens>,
}

/// Como uma execução terminou.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ending {
    /// O processo saiu com este código.
    Exited(u32),
    /// O processo foi encerrado por um sinal.
    Signaled(String),
    /// O CLT foi fechado, ou a aba foi fechada, com o processo em execução.
    Closed,
    /// O CLT que abriu a execução foi interrompido sem registrar o fim
    /// dela: quando e como o processo terminou não é sabido.
    Lost,
}

impl Ending {
    /// Como o fim é dito ao usuário.
    pub fn describe(&self) -> String {
        match self {
            Ending::Exited(0) => crate::tr!("process exited", "o processo saiu").to_string(),
            Ending::Exited(code) => crate::trf!(
                "process exited with code {code}",
                "o processo saiu com código {code}"
            ),
            Ending::Signaled(signal) => {
                crate::trf!("ended by signal {signal}", "encerrado pelo sinal {signal}")
            }
            Ending::Closed => crate::tr!(
                "ended by closing the tab or CLT",
                "encerrado ao fechar a aba ou o CLT"
            )
            .to_string(),
            Ending::Lost => crate::tr!(
                "end not recorded: CLT was interrupted",
                "fim não registrado: o CLT foi interrompido"
            )
            .to_string(),
        }
    }

    /// O nome com que [`Ending::Lost`] é guardado, na coluna do sinal: não
    /// é o nome de sinal nenhum.
    pub const LOST_KEY: &'static str = "clt-interrompido";
}

/// Uma execução guardada.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstanceRecord {
    pub id: InstanceId,
    pub chat: ChatId,
    /// O perfil usado. Pode não existir mais: o nome fica em `profile_name`.
    pub profile: ProfileId,
    pub profile_name: String,
    pub provider: Provider,
    pub icon: String,
    pub label: String,
    pub mode: LaunchMode,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub seen: Seen,
    pub started_at: Timestamp,
    /// `None`: o fim não foi registrado (o CLT não terminou normalmente, ou
    /// a execução ainda está aberta em outra janela do CLT).
    pub ended_at: Option<Timestamp>,
    pub ending: Option<Ending>,
    /// A aba continuava aberta quando o CLT foi fechado: volta ao reabrir.
    pub open: bool,
    /// O processo do CLT que mantém a execução aberta (ver [`Owner`]).
    pub owner: Option<Owner>,
}

impl InstanceRecord {
    /// O modelo a mostrar: o que o CLI informou ou, sem isso, o que o perfil
    /// pediu. O segundo valor diz se foi o CLI quem informou.
    pub fn model_shown(&self) -> Option<(&str, bool)> {
        match (&self.seen.model, &self.model) {
            (Some(seen), _) => Some((seen, true)),
            (None, Some(asked)) => Some((asked, false)),
            (None, None) => None,
        }
    }

    /// O identificador da conversa em poucos caracteres, para ser lido —
    /// não para retomar.
    pub fn session_short(&self) -> Option<String> {
        let session = self.seen.session.as_deref()?;
        let head: String = session.chars().take(SHORT_ID_CHARS).collect();
        Some(if head.len() < session.len() {
            format!("{head}…")
        } else {
            head
        })
    }

    /// Quando a execução terminou. `None`: ainda não terminou, ou o fim
    /// não foi registrado — a data guardada com [`Ending::Lost`] é a de
    /// quando a falta foi notada, e não é mostrada como a do fim.
    pub fn ended(&self) -> Option<Timestamp> {
        self.ended_at.filter(|_| self.ending != Some(Ending::Lost))
    }

    /// Quanto a execução durou, em segundos. `None`: o fim não foi
    /// registrado.
    pub fn seconds(&self) -> Option<i64> {
        let ended = self.ended()?;
        Some(ended.0.saturating_sub(self.started_at.0).max(0) / 1000)
    }

    /// O identificador da conversa, se serve para retomá-la.
    pub fn resumable_session(&self) -> Option<&str> {
        self.seen
            .session
            .as_deref()
            .filter(|_| self.seen.session_whole)
    }
}

/// O processo do CLT que tem uma execução aberta: o número do processo e o
/// instante em que ele começou, em tiques desde a partida do sistema. Os dois
/// juntos identificam o processo mesmo que o número seja reaproveitado.
///
/// Com duas janelas do CLT abertas, é por aqui que uma sabe que as abas da
/// outra não são abas a recuperar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Owner {
    pub pid: u32,
    pub started: u64,
}

impl Owner {
    /// Forma guardada: `pid:início`.
    pub fn to_text(self) -> String {
        format!("{}:{}", self.pid, self.started)
    }

    pub fn from_text(text: &str) -> Option<Self> {
        let (pid, started) = text.split_once(':')?;
        Some(Self {
            pid: pid.parse().ok()?,
            started: started.parse().ok()?,
        })
    }
}

impl LaunchMode {
    /// Nome estável do modo, usado no banco.
    pub fn key(self) -> &'static str {
        match self {
            LaunchMode::New => "new",
            LaunchMode::ContinueLast => "continue",
            LaunchMode::Resume => "resume",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        [
            LaunchMode::New,
            LaunchMode::ContinueLast,
            LaunchMode::Resume,
        ]
        .into_iter()
        .find(|mode| mode.key() == key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_owner_survives_the_stored_form() {
        let owner = Owner {
            pid: 4242,
            started: 987_654_321,
        };
        assert_eq!(owner.to_text(), "4242:987654321");
        assert_eq!(Owner::from_text(&owner.to_text()), Some(owner));
        for broken in ["", "4242", "4242:", ":10", "a:b", "1:2:3", "-1:5"] {
            assert_eq!(Owner::from_text(broken), None, "{broken:?}");
        }
    }

    #[test]
    fn launch_modes_have_stable_names() {
        for mode in [
            LaunchMode::New,
            LaunchMode::ContinueLast,
            LaunchMode::Resume,
        ] {
            assert_eq!(LaunchMode::from_key(mode.key()), Some(mode));
        }
        assert_eq!(LaunchMode::from_key("outro"), None);
    }

    #[test]
    fn only_a_whole_identifier_resumes_a_conversation() {
        let mut record = InstanceRecord {
            id: InstanceId(1),
            chat: ChatId(1),
            profile: ProfileId(1),
            profile_name: "Codex".to_string(),
            provider: Provider::Codex,
            icon: String::new(),
            label: "Codex".to_string(),
            mode: LaunchMode::New,
            model: Some("pedido".to_string()),
            effort: None,
            seen: Seen {
                session: Some("01a2be76-daf6".to_string()),
                ..Seen::default()
            },
            started_at: Timestamp(1),
            ended_at: None,
            ending: None,
            open: true,
            owner: None,
        };
        assert_eq!(record.resumable_session(), None);
        assert_eq!(record.model_shown(), Some(("pedido", false)));
        record.seen.session_whole = true;
        record.seen.model = Some("informado".to_string());
        assert_eq!(record.resumable_session(), Some("01a2be76-daf6"));
        assert_eq!(record.model_shown(), Some(("informado", true)));
    }

    #[test]
    fn endings_are_said_in_plain_words() {
        assert_eq!(Ending::Exited(0).describe(), "o processo saiu");
        assert_eq!(Ending::Exited(3).describe(), "o processo saiu com código 3");
        assert_eq!(
            Ending::Signaled("SIGKILL".to_string()).describe(),
            "encerrado pelo sinal SIGKILL"
        );
        assert_eq!(
            Ending::Closed.describe(),
            "encerrado ao fechar a aba ou o CLT"
        );
        assert_eq!(
            Ending::Lost.describe(),
            "fim não registrado: o CLT foi interrompido"
        );
    }
}
