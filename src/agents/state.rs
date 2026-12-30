//! Estados de um agente.
//!
//! O estado **não é guardado nem adivinhado**: é função dos fatos que o CLT
//! observa — a situação do processo e o que o programa informa por um canal
//! estruturado. Cada mudança de estado é a mudança de um desses fatos:
//!
//! ```text
//!              o processo escreve algo            o programa informa
//!   Starting ───────────────────────────▶ Unknown ──────────────────┐
//!       │                                                           ▼
//!       └── o programa informa ──▶  Idle ⇄ Working ⇄ AwaitingApproval
//!                                     ▲       │    ⇄ AwaitingInput
//!                  o usuário viu      │       ▼
//!                  o resultado        └── Completed / Error
//!
//!   de qualquer estado, o processo termina ──▶ Stopped (esperado) ou Error
//! ```
//!
//! Sem informação do programa, o estado de um processo em execução é
//! [`AgentState::Unknown`]: um processo vivo não está necessariamente
//! trabalhando, e uma tela que muda não é sinal de trabalho. Nenhum estado é
//! deduzido do texto que o agente escreve.

/// Estado de um agente.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AgentState {
    /// O processo foi iniciado e ainda não escreveu nada.
    Starting,
    /// Em repouso, à espera de uma instrução.
    Idle,
    /// Executando uma instrução.
    Working,
    /// Pede aprovação para fazer algo. O CLT mostra o pedido; nunca responde.
    AwaitingApproval,
    /// Precisa de uma resposta do usuário (uma pergunta, um login).
    AwaitingInput,
    /// Terminou uma instrução, e o usuário ainda não viu o resultado.
    Completed,
    /// Falhou: o programa informou um erro, ou o processo terminou sem que
    /// isso fosse esperado.
    Error,
    /// O processo terminou com sucesso ou a pedido do usuário.
    Stopped,
    /// O processo está em execução e o programa não informa o que faz.
    Unknown,
}

/// Situação do processo de um agente.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Process {
    Running {
        /// Já escreveu alguma coisa no terminal.
        spoke: bool,
    },
    Exited {
        /// Terminou com sucesso, ou porque o usuário pediu.
        expected: bool,
    },
}

/// O que o programa do agente informa sobre si mesmo, qualquer que seja o
/// canal (hoje, o protocolo de estado do terminal).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Report {
    Idle,
    Working,
    /// Terminou uma instrução (e o resultado ainda não foi visto).
    Completed,
    Failed,
    NeedsApproval,
    /// Espera uma resposta: uma pergunta, credenciais, ou um bloqueio cujo
    /// motivo o programa não disse.
    NeedsInput,
}

impl AgentState {
    /// O estado que decorre dos fatos observados.
    pub fn derive(process: Process, report: Option<Report>) -> Self {
        match (process, report) {
            // O fim do processo vale mais do que a última coisa que ele
            // disse: ninguém trabalha nem espera em um processo encerrado.
            (Process::Exited { expected: true }, _) => Self::Stopped,
            (Process::Exited { expected: false }, _) => Self::Error,
            (Process::Running { .. }, Some(report)) => match report {
                Report::Idle => Self::Idle,
                Report::Working => Self::Working,
                Report::Completed => Self::Completed,
                Report::Failed => Self::Error,
                Report::NeedsApproval => Self::AwaitingApproval,
                Report::NeedsInput => Self::AwaitingInput,
            },
            (Process::Running { spoke: false }, None) => Self::Starting,
            (Process::Running { spoke: true }, None) => Self::Unknown,
        }
    }

    /// O agente não continua enquanto o usuário não agir.
    pub fn needs_user(self) -> bool {
        matches!(self, Self::AwaitingApproval | Self::AwaitingInput)
    }

    /// Precedência ao resumir vários agentes em um estado só: primeiro o que
    /// pede o usuário, depois o que falhou, o que terminou, o que trabalha.
    /// "Desconhecido" vem antes de "ocioso": com um agente de que nada se
    /// sabe, não se pode dizer que o conjunto está em repouso.
    fn rank(self) -> u8 {
        match self {
            Self::AwaitingApproval => 8,
            Self::AwaitingInput => 7,
            Self::Error => 6,
            Self::Completed => 5,
            Self::Working => 4,
            Self::Starting => 3,
            Self::Unknown => 2,
            Self::Idle => 1,
            Self::Stopped => 0,
        }
    }

    /// O estado de um conjunto de agentes (os de um chat). `None` se não há
    /// nenhum.
    pub fn aggregate(states: impl IntoIterator<Item = Self>) -> Option<Self> {
        states.into_iter().max_by_key(|state| state.rank())
    }

    /// Nome do estado, para exibição.
    pub fn label(self) -> &'static str {
        match self {
            Self::Starting => crate::tr!("starting", "iniciando"),
            Self::Idle => crate::tr!("idle", "ocioso"),
            Self::Working => crate::tr!("working", "trabalhando"),
            Self::AwaitingApproval => crate::tr!("awaiting approval", "aguardando aprovação"),
            Self::AwaitingInput => crate::tr!("awaiting reply", "aguardando resposta"),
            Self::Completed => crate::tr!("done", "concluído"),
            Self::Error => crate::tr!("error", "erro"),
            Self::Stopped => crate::tr!("stopped", "encerrado"),
            Self::Unknown => crate::tr!("unknown", "desconhecido"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUNNING: Process = Process::Running { spoke: true };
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
    const REPORTS: [Report; 6] = [
        Report::Idle,
        Report::Working,
        Report::Completed,
        Report::Failed,
        Report::NeedsApproval,
        Report::NeedsInput,
    ];

    #[test]
    fn a_running_process_that_says_nothing_is_never_assumed_to_be_working() {
        let silent = AgentState::derive(Process::Running { spoke: false }, None);
        assert_eq!(silent, AgentState::Starting);
        // Escrever na tela não é informar um estado.
        assert_eq!(AgentState::derive(RUNNING, None), AgentState::Unknown);
    }

    #[test]
    fn what_the_program_reports_is_the_state_while_it_runs() {
        let expected = [
            (Report::Idle, AgentState::Idle),
            (Report::Working, AgentState::Working),
            (Report::Completed, AgentState::Completed),
            (Report::Failed, AgentState::Error),
            (Report::NeedsApproval, AgentState::AwaitingApproval),
            (Report::NeedsInput, AgentState::AwaitingInput),
        ];
        for (report, state) in expected {
            // Com ou sem saída na tela: o que o programa informa basta.
            for spoke in [false, true] {
                let process = Process::Running { spoke };
                assert_eq!(AgentState::derive(process, Some(report)), state);
            }
        }
    }

    #[test]
    fn the_end_of_the_process_overrides_whatever_it_last_reported() {
        for report in REPORTS.map(Some).into_iter().chain([None]) {
            assert_eq!(
                AgentState::derive(Process::Exited { expected: true }, report),
                AgentState::Stopped,
                "{report:?}"
            );
            assert_eq!(
                AgentState::derive(Process::Exited { expected: false }, report),
                AgentState::Error,
                "{report:?}"
            );
        }
    }

    #[test]
    fn every_state_can_be_reached_from_the_facts() {
        let mut reached = Vec::new();
        let processes = [
            Process::Running { spoke: false },
            RUNNING,
            Process::Exited { expected: true },
            Process::Exited { expected: false },
        ];
        for process in processes {
            for report in REPORTS.map(Some).into_iter().chain([None]) {
                reached.push(AgentState::derive(process, report));
            }
        }
        for state in ALL {
            assert!(reached.contains(&state), "{state:?}");
        }
    }

    #[test]
    fn a_chat_shows_first_the_agent_that_needs_the_user() {
        use AgentState::*;
        assert_eq!(AgentState::aggregate([]), None);
        assert_eq!(AgentState::aggregate([Idle]), Some(Idle));
        // Qualquer agente à espera do usuário vence todos os outros.
        for other in ALL {
            if !other.needs_user() {
                assert_eq!(
                    AgentState::aggregate([other, AwaitingInput, other]),
                    Some(AwaitingInput),
                    "{other:?}"
                );
            }
            assert_eq!(
                AgentState::aggregate([other, AwaitingApproval]),
                Some(AwaitingApproval),
                "{other:?}"
            );
        }
        // Depois: erro, concluído, trabalhando.
        assert_eq!(
            AgentState::aggregate([Working, Completed, Error, Idle]),
            Some(Error)
        );
        assert_eq!(
            AgentState::aggregate([Working, Completed, Idle, Stopped]),
            Some(Completed)
        );
        assert_eq!(
            AgentState::aggregate([Idle, Working, Unknown, Starting]),
            Some(Working)
        );
        // Um agente de que nada se sabe impede dizer que o chat está ocioso.
        assert_eq!(
            AgentState::aggregate([Idle, Unknown, Stopped]),
            Some(Unknown)
        );
        assert_eq!(AgentState::aggregate([Idle, Stopped]), Some(Idle));
        assert_eq!(AgentState::aggregate([Stopped, Stopped]), Some(Stopped));
        // A ordem dos agentes não muda o resultado.
        assert_eq!(
            AgentState::aggregate([Error, AwaitingApproval]),
            AgentState::aggregate([AwaitingApproval, Error])
        );
    }

    #[test]
    fn every_state_has_its_own_name() {
        let mut names: Vec<&str> = ALL.iter().map(|state| state.label()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), ALL.len());
        assert_eq!(
            ALL.iter().filter(|state| state.needs_user()).count(),
            2,
            "só aprovação e resposta esperam o usuário"
        );
    }
}
