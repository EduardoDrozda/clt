//! Indicadores de estado dos agentes: a marca e a cor de cada estado, e o
//! relógio dos que piscam.
//!
//! Cada estado tem uma marca que o identifica mesmo com o quadro parado: a
//! animação reforça um estado informado pelo agente, nunca o substitui.
//! Só piscam os estados que o programa informou (trabalhando, aguardando o
//! usuário); um processo de que nada se sabe tem a marca fixa.

use std::time::{Duration, Instant};

use super::theme;
use crate::agents::AgentState;
use crate::terminal::Rgb;

/// Meio período do pisca-pisca.
pub const BLINK_INTERVAL: Duration = Duration::from_millis(500);

/// Marca e cor de um estado. `None` é um chat sem abas. `on` é a fase do
/// pisca-pisca, que só muda a marca de quem trabalha.
pub fn mark(state: Option<AgentState>, on: bool) -> (&'static str, Rgb) {
    match state {
        None => ("○", theme::TEXT_DIM),
        Some(AgentState::Starting) => ("○", theme::BLUE),
        // Em execução, sem informação do programa: o azul de sempre.
        Some(AgentState::Unknown) => ("●", theme::BLUE),
        Some(AgentState::Idle) => ("●", theme::TEXT_DIM),
        Some(AgentState::Working) if on => ("●", theme::GREEN),
        Some(AgentState::Working) => ("○", theme::GREEN),
        Some(AgentState::AwaitingApproval) => ("▲", theme::ORANGE),
        Some(AgentState::AwaitingInput) => ("?", theme::ORANGE),
        Some(AgentState::Completed) => ("●", theme::ORANGE),
        Some(AgentState::Error) => ("●", theme::RED),
        Some(AgentState::Stopped) => ("■", theme::TEXT_DIM),
    }
}

/// O indicador deste estado pisca.
pub fn blinks(state: Option<AgentState>) -> bool {
    state.is_some_and(|state| state == AgentState::Working || state.needs_user())
}

/// Cor do nome do estado, por extenso, em uma faixa.
pub fn text_color(state: AgentState) -> Rgb {
    match state {
        AgentState::Working => theme::GREEN,
        AgentState::AwaitingApproval | AgentState::AwaitingInput | AgentState::Completed => {
            theme::ORANGE
        }
        AgentState::Error => theme::RED,
        AgentState::Starting | AgentState::Idle => theme::TEXT,
        AgentState::Stopped | AgentState::Unknown => theme::TEXT_DIM,
    }
}

/// Relógio do pisca-pisca. A fase é calculada uma vez por quadro, para todos
/// os indicadores piscarem juntos; o quadro seguinte só é agendado se algum
/// indicador que pisca foi de fato desenhado — em repouso, nada acorda.
#[derive(Debug, Default)]
pub struct Blink {
    /// Fase fixa, para testes. `None`: segue o relógio.
    pub fixed: Option<bool>,
    /// O pisca-pisca está desligado nas configurações: os indicadores
    /// ficam acesos, e nenhum quadro é pedido por causa deles.
    pub still: bool,
    epoch: Option<Instant>,
    on: bool,
    next: Option<Instant>,
    used: bool,
}

impl Blink {
    /// Começa um quadro.
    pub fn begin(&mut self, now: Instant) {
        let epoch = *self.epoch.get_or_insert(now);
        let half = BLINK_INTERVAL.as_millis().max(1);
        let elapsed = now.saturating_duration_since(epoch).as_millis() / half;
        let steps = u32::try_from(elapsed).unwrap_or(u32::MAX - 1);
        self.on = self.fixed.unwrap_or(self.still || steps % 2 == 0);
        self.next = epoch.checked_add(BLINK_INTERVAL.saturating_mul(steps + 1));
        self.used = false;
    }

    /// A fase deste quadro, para um indicador que pisca e **vai ser
    /// desenhado**: aceso ou apagado. Pede o quadro seguinte.
    pub fn phase(&mut self) -> bool {
        self.drawn();
        self.on
    }

    /// A fase deste quadro, sem pedir o quadro seguinte: para quem monta um
    /// indicador que pode acabar fora da tela (ver [`Blink::drawn`]).
    pub fn peek(&self) -> bool {
        self.on
    }

    /// Um indicador que pisca foi de fato desenhado neste quadro.
    pub fn drawn(&mut self) {
        self.used = true;
    }

    /// Quando o quadro precisa ser refeito por causa do pisca-pisca.
    pub fn wake_at(&self) -> Option<Instant> {
        if self.used && self.fixed.is_none() && !self.still {
            self.next
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [AgentState; 9] = [
        AgentState::Starting,
        AgentState::Idle,
        AgentState::Working,
        AgentState::AwaitingApproval,
        AgentState::AwaitingInput,
        AgentState::Completed,
        AgentState::Error,
        AgentState::Stopped,
        AgentState::Unknown,
    ];

    #[test]
    fn every_state_is_told_apart_without_the_animation() {
        // Em qualquer fase, marca e cor juntas identificam o estado.
        for on in [true, false] {
            let mut seen = vec![mark(None, on)];
            for state in ALL {
                let this = mark(Some(state), on);
                assert!(!seen.contains(&this), "{state:?} repete {this:?}");
                seen.push(this);
            }
        }
        // O que a especificação fixa: verde trabalhando, laranja concluído,
        // âmbar aguardando, vermelho erro, cinza encerrado.
        assert_eq!(mark(Some(AgentState::Working), true), ("●", theme::GREEN));
        assert_eq!(mark(Some(AgentState::Completed), true).1, theme::ORANGE);
        assert_eq!(
            mark(Some(AgentState::AwaitingApproval), true).1,
            theme::ORANGE
        );
        assert_eq!(
            mark(Some(AgentState::AwaitingInput), false).1,
            theme::ORANGE
        );
        assert_eq!(mark(Some(AgentState::Error), true), ("●", theme::RED));
        assert_eq!(mark(Some(AgentState::Stopped), true).1, theme::TEXT_DIM);
    }

    #[test]
    fn only_states_reported_by_the_program_blink() {
        let blinking: Vec<AgentState> = ALL
            .into_iter()
            .filter(|state| blinks(Some(*state)))
            .collect();
        assert_eq!(
            blinking,
            [
                AgentState::Working,
                AgentState::AwaitingApproval,
                AgentState::AwaitingInput
            ]
        );
        assert!(!blinks(None));
        // O concluído é fixo: a fase não muda nada nele.
        for state in ALL {
            if !blinks(Some(state)) {
                assert_eq!(mark(Some(state), true), mark(Some(state), false));
            }
        }
        // Quem trabalha pisca trocando a marca, sem perder a cor.
        assert_ne!(
            mark(Some(AgentState::Working), true),
            mark(Some(AgentState::Working), false)
        );
    }

    #[test]
    fn the_legend_shown_to_the_user_matches_the_marks() {
        // A legenda (`/list-agents`) é texto da aplicação; as marcas são
        // daqui. Uma linha por estado, e cada linha diz a marca, a cor e o
        // pisca-pisca que este módulo desenha para aquele estado.
        let legend = crate::app::commands::STATE_LEGEND;
        assert_eq!(legend.len(), ALL.len());
        for state in ALL {
            let lines: Vec<_> = legend.iter().filter(|line| line.0 == state).collect();
            assert_eq!(lines.len(), 1, "{state:?}: uma linha na legenda");
            let (_, shown, meaning) = *lines[0];
            let (glyph, color) = mark(Some(state), true);
            let color = match color {
                theme::GREEN => "verde",
                theme::ORANGE => "laranja",
                theme::RED => "vermelho",
                theme::BLUE => "azul",
                theme::TEXT_DIM => "cinza",
                other => panic!("{state:?}: cor sem nome na legenda ({other:?})"),
            };
            let expected = if blinks(Some(state)) {
                format!("{glyph} {color}, piscando")
            } else {
                format!("{glyph} {color}")
            };
            assert_eq!(shown.pt, expected, "{state:?}");
            // O significado começa pelo nome do estado; quem não tem estado
            // informado é descrito pelo que se sabe dele.
            if state == AgentState::Unknown {
                assert!(meaning.pt.contains("N/D"), "{meaning}");
            } else {
                assert!(
                    meaning.get().starts_with(state.label()),
                    "{state:?}: {meaning}"
                );
            }
        }
    }

    #[test]
    fn the_clock_alternates_and_only_wakes_when_something_blinks() {
        let start = Instant::now();
        let mut blink = Blink::default();
        blink.begin(start);
        // Nada que pisca foi desenhado: ninguém acorda.
        assert_eq!(blink.wake_at(), None);
        assert!(blink.phase());
        assert_eq!(blink.wake_at(), Some(start + BLINK_INTERVAL));

        // Meio período depois, a fase vira; todos os indicadores do quadro
        // recebem a mesma.
        blink.begin(start + BLINK_INTERVAL);
        assert_eq!(blink.wake_at(), None);
        assert!(!blink.phase());
        assert!(!blink.phase());
        assert_eq!(blink.wake_at(), Some(start + BLINK_INTERVAL * 2));
        blink.begin(start + BLINK_INTERVAL * 2 + Duration::from_millis(20));
        assert!(blink.phase());
        assert_eq!(blink.wake_at(), Some(start + BLINK_INTERVAL * 3));

        // Com a fase fixa (testes), não há o que agendar.
        let mut fixed = Blink {
            fixed: Some(false),
            ..Blink::default()
        };
        fixed.begin(start);
        assert!(!fixed.phase());
        assert_eq!(fixed.wake_at(), None);
    }

    #[test]
    fn with_blinking_turned_off_the_marks_stay_lit_and_ask_for_no_frame() {
        let start = Instant::now();
        let mut blink = Blink {
            still: true,
            ..Blink::default()
        };
        for step in 0..4 {
            blink.begin(start + BLINK_INTERVAL * step);
            assert!(blink.phase(), "aceso na fase {step}");
            assert_eq!(blink.wake_at(), None);
        }
        // Ligado de novo, volta a alternar e a pedir o quadro seguinte.
        blink.still = false;
        blink.begin(start + BLINK_INTERVAL);
        assert!(!blink.phase());
        assert!(blink.wake_at().is_some());
    }
}
