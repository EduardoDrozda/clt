//! A execução de um plano: o agendador.
//!
//! O agendador é uma máquina de estados sem efeitos: a cada passo recebe o
//! que foi observado de cada agente ([`Seen`]) e devolve o que deve ser
//! feito ([`Step`]). Quem abre agentes, envia pedidos e lê arquivos é a
//! aplicação. Assim as regras — a ordem das dependências, os limites, o que
//! conta como "terminou" — são testadas sem terminal nenhum.
//!
//! Regras:
//!
//! - uma tarefa só começa quando todas as de que depende terminaram;
//! - no máximo `parallel` agentes da execução ficam abertos ao mesmo tempo;
//! - o pedido só é enviado a um agente que **informou** que está em repouso
//!   e assim ficou por um instante ([`SETTLE`]) — nunca a um que pede
//!   aprovação, e nunca a um de que nada se sabe;
//! - a tarefa termina quando o arquivo de resultado existe **e** o agente
//!   parou de trabalhar; um agente que para sem escrevê-lo fica à espera do
//!   usuário, não é dado por concluído;
//! - "parou" é o que o agente disse **depois** de receber o pedido: o
//!   repouso de antes do pedido não vale ([`Seen::fresh`]);
//! - cada pedido é enviado uma vez; nada é reenviado nem reaberto sem o
//!   usuário pedir, e mesmo a pedido há um teto de tentativas;
//! - o tempo de trabalho de cada tarefa tem limite; ao passar dele, o
//!   agente é encerrado;
//! - o que falha não derruba o resto: as tarefas que não dependem da que
//!   falhou seguem, e as que dependem esperam a decisão do usuário.

use std::time::{Duration, Instant};

use super::plan::{Plan, TaskSpec};
use crate::agents::state::AgentState;

/// Quanto tempo um agente recém-aberto pode ficar sem informar o estado
/// antes de a tarefa falhar. O pedido não é enviado a um programa de que
/// nada se sabe: na tela pode haver um diálogo, e o Enter o confirmaria.
pub const READY_LIMIT: Duration = Duration::from_secs(120);
/// Quanto tempo um agente fica em repouso, sem o arquivo de resultado,
/// antes de a tarefa ser mostrada como parada.
pub const IDLE_GRACE: Duration = Duration::from_secs(3);
/// Quanto tempo o agente tem de ficar em repouso antes de receber o pedido.
/// Um programa pode dizer que está pronto e, logo depois, abrir um diálogo
/// (uma atualização, a confiança na pasta): o pedido não deve cair nele.
pub const SETTLE: Duration = Duration::from_secs(1);
/// Quanto tempo o agente pode ficar sem dizer nada depois de o pedido ter
/// sido enviado antes de a tarefa esperar o usuário.
pub const QUIET_LIMIT: Duration = Duration::from_secs(30);
/// Quantas vezes um agente pode ser aberto para a mesma tarefa (a primeira
/// e as que o usuário pedir com `/team retry`).
pub const MAX_ATTEMPTS: u32 = 3;
/// Quantas vezes o pedido de uma tarefa pode ser entregue ao mesmo agente.
pub const MAX_SENDS: u32 = 3;
/// O maior intervalo contado entre dois passos: se o CLT ficou parado (a
/// máquina dormiu), esse tempo não entra no limite de ninguém.
const MAX_STEP: Duration = Duration::from_secs(5);

/// O agente de uma tarefa, como a aplicação o identifica.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct AgentRef(pub u64);

/// O que se observa do agente de uma tarefa.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentView {
    /// A aba dele não existe mais.
    Gone,
    /// O processo terminou.
    Exited,
    Alive(AgentState),
}

/// O que se observa do arquivo de resultado de uma tarefa.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResultView {
    Missing,
    /// Um arquivo comum, com algo escrito.
    Ready,
    /// Há algo com esse nome que não é um arquivo comum (um atalho, uma
    /// pasta): não vale como resultado.
    Odd,
}

/// O que foi observado de uma tarefa em andamento.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seen {
    pub agent: AgentView,
    pub result: ResultView,
    /// O agente informou o estado depois de ter recebido o pedido: o Enter
    /// do pedido saiu (ou ficou para o usuário dar) e, depois disso, ele
    /// disse algo. Sem isso, o "repouso" que se vê é o de antes do pedido.
    /// Só importa com o pedido já enviado.
    pub fresh: bool,
}

/// Por que uma tarefa falhou.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// O agente não pôde ser aberto.
    Launch,
    /// O processo do agente terminou sem entregar o resultado.
    Exited,
    /// A aba do agente foi fechada sem o resultado.
    Closed,
    /// O tempo de trabalho passou do limite, e o agente foi encerrado.
    TimedOut,
    /// O agente não informou que estava pronto para receber o pedido.
    NotReady,
    /// O pedido não pôde ser entregue.
    NotSent,
    /// O plano foi cancelado com a tarefa em andamento.
    Cancelled,
}

impl Failure {
    pub fn describe(self) -> &'static str {
        match self {
            Failure::Launch => crate::tr!(
                "the agent could not be opened",
                "o agente não pôde ser aberto"
            ),
            Failure::Exited => crate::tr!(
                "the agent exited without delivering the result",
                "o agente encerrou sem entregar o resultado"
            ),
            Failure::Closed => crate::tr!(
                "the agent tab was closed without the result",
                "a aba do agente foi fechada sem o resultado"
            ),
            Failure::TimedOut => crate::tr!(
                "exceeded the time limit; the agent was stopped",
                "passou do limite de tempo; o agente foi encerrado"
            ),
            Failure::NotReady => crate::tr!(
                "the agent did not get ready to receive the request",
                "o agente não ficou pronto para receber o pedido"
            ),
            Failure::NotSent => crate::tr!(
                "the request could not be delivered",
                "o pedido não pôde ser entregue"
            ),
            Failure::Cancelled => crate::tr!("cancelled with the plan", "cancelada com o plano"),
        }
    }
}

/// Em que ponto uma tarefa está.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Espera as dependências ou uma vaga.
    Pending,
    /// O agente foi aberto; o pedido segue quando ele informar que está
    /// em repouso.
    Opening,
    /// O pedido foi enviado.
    Running,
    Done {
        /// Dada por concluída pelo usuário (`/team done`), e não pelo
        /// arquivo de resultado.
        manual: bool,
    },
    Failed(Failure),
}

/// O que segura uma tarefa em andamento. Não é uma falha: quem resolve é o
/// usuário, no terminal do agente.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hold {
    /// O agente pede aprovação ou uma resposta. O CLT não responde.
    User(AgentState),
    /// O agente informou um erro e continua aberto.
    AgentError,
    /// O agente parou sem escrever o arquivo de resultado.
    NoResult,
    /// O texto do pedido foi escrito no agente, mas o Enter não foi enviado.
    Unsent,
    /// O pedido foi enviado e o agente não disse mais nada.
    Quiet,
    /// O que há no lugar do resultado não é um arquivo comum.
    OddResult,
}

impl Hold {
    pub fn describe(self) -> &'static str {
        match self {
            Hold::User(AgentState::AwaitingApproval) => crate::tr!(
                "the agent is asking for approval",
                "o agente pede aprovação"
            ),
            Hold::User(_) => crate::tr!(
                "the agent is waiting for an answer",
                "o agente espera uma resposta"
            ),
            Hold::AgentError => {
                crate::tr!("the agent reported an error", "o agente informou um erro")
            }
            Hold::NoResult => crate::tr!(
                "the agent stopped without writing the result",
                "o agente parou sem escrever o resultado"
            ),
            Hold::Unsent => crate::tr!(
                "the request is written in the agent, without Enter",
                "o pedido está escrito no agente, sem o Enter"
            ),
            Hold::Quiet => crate::tr!(
                "the agent did not react to the request",
                "o agente não reagiu ao pedido"
            ),
            Hold::OddResult => crate::tr!(
                "the result is not a regular file",
                "o resultado não é um arquivo comum"
            ),
        }
    }
}

/// Como uma execução terminou.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// Todas as tarefas terminaram.
    Finished,
    /// O usuário cancelou.
    Cancelled,
    /// O CLT foi fechado com a execução em andamento.
    Interrupted,
}

/// O que a aplicação deve fazer, ou ficar sabendo, depois de um passo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Abrir o agente da tarefa, e responder com [`Run::opened`] ou
    /// [`Run::open_failed`].
    Open(usize),
    /// Enviar o pedido da tarefa, e responder com [`Run::sent`] ou
    /// [`Run::send_failed`].
    Send(usize),
    /// Encerrar o agente da tarefa.
    Stop(usize),
    /// A tarefa terminou.
    Done(usize),
    /// A tarefa falhou.
    Failed(usize),
    /// A tarefa passou a esperar o usuário ([`Task::hold`]).
    Held(usize),
    /// Todas as tarefas terminaram.
    Finished,
    /// Nada mais anda sem o usuário: há tarefas que falharam, e as que
    /// restam dependem delas.
    Stalled,
}

/// Uma tarefa em uma execução.
#[derive(Clone, Debug)]
pub struct Task {
    pub spec: TaskSpec,
    pub phase: Phase,
    pub hold: Option<Hold>,
    /// O que mais se sabe de uma falha (o erro ao abrir o agente).
    pub detail: Option<String>,
    /// O agente aberto para a tarefa. Fica depois de ela terminar: a aba
    /// continua lá.
    pub agent: Option<AgentRef>,
    /// Quantas vezes um agente foi aberto para ela.
    pub attempts: u32,
    /// Quantas vezes o pedido foi entregue ao agente atual.
    sends: u32,
    /// O texto do pedido ficou no agente sem o Enter.
    unsent: bool,
    /// Tempo sem o agente informar o estado, desde que foi aberto.
    unready: Duration,
    /// Tempo de trabalho contado para o limite.
    worked: Duration,
    /// Tempo em repouso sem o arquivo de resultado.
    idle: Duration,
    /// Há quanto tempo o agente está em repouso, à espera do pedido.
    /// `None`: não está.
    rested: Option<Duration>,
    /// O agente disse algo depois de receber o pedido.
    reacted: bool,
    /// Tempo desde o envio sem o agente dizer nada.
    quiet: Duration,
}

impl Task {
    fn new(spec: TaskSpec) -> Self {
        Self {
            spec,
            phase: Phase::Pending,
            hold: None,
            detail: None,
            agent: None,
            attempts: 0,
            sends: 0,
            unsent: false,
            unready: Duration::ZERO,
            worked: Duration::ZERO,
            idle: Duration::ZERO,
            rested: None,
            reacted: false,
            quiet: Duration::ZERO,
        }
    }

    /// Tem um agente aberto por conta da execução.
    pub fn is_active(&self) -> bool {
        matches!(self.phase, Phase::Opening | Phase::Running)
    }

    pub fn is_done(&self) -> bool {
        matches!(self.phase, Phase::Done { .. })
    }

    /// Tempo de trabalho contado até aqui.
    pub fn worked(&self) -> Duration {
        self.worked
    }

    fn fail(&mut self, why: Failure) {
        self.phase = Phase::Failed(why);
        self.hold = None;
    }
}

/// A execução de um plano.
#[derive(Clone, Debug)]
pub struct Run {
    /// O número da execução dentro do chat.
    pub number: u32,
    pub name: Option<String>,
    tasks: Vec<Task>,
    parallel: usize,
    limit: Option<Duration>,
    started: Instant,
    last: Instant,
    ended: Option<(End, Instant)>,
    stalled: bool,
}

impl Run {
    /// Uma execução de `plan`, com no máximo `parallel` agentes abertos por
    /// vez e `limit` de tempo de trabalho por tarefa (`None`: sem limite).
    pub fn new(
        number: u32,
        plan: Plan,
        parallel: usize,
        limit: Option<Duration>,
        now: Instant,
    ) -> Self {
        Self {
            number,
            name: plan.name,
            tasks: plan.tasks.into_iter().map(Task::new).collect(),
            parallel: parallel.max(1),
            limit,
            started: now,
            last: now,
            ended: None,
            stalled: false,
        }
    }

    pub fn tasks(&self) -> &[Task] {
        &self.tasks
    }

    pub fn parallel(&self) -> usize {
        self.parallel
    }

    pub fn limit(&self) -> Option<Duration> {
        self.limit
    }

    /// Como terminou, se terminou.
    pub fn ended(&self) -> Option<End> {
        self.ended.map(|(end, _)| end)
    }

    /// Ainda há o que acompanhar.
    pub fn is_live(&self) -> bool {
        self.ended.is_none()
    }

    /// Nada anda sem o usuário (ver [`Step::Stalled`]).
    pub fn is_stalled(&self) -> bool {
        self.stalled
    }

    /// Quanto durou, ou dura até `now`.
    pub fn elapsed(&self, now: Instant) -> Duration {
        let end = self.ended.map_or(now, |(_, at)| at);
        end.saturating_duration_since(self.started)
    }

    /// A tarefa de nome `id`.
    pub fn position(&self, id: &str) -> Option<usize> {
        let wanted = id.trim();
        self.tasks.iter().position(|task| task.spec.id == wanted)
    }

    /// A tarefa em andamento cujo agente é `agent`.
    pub fn active_task_of(&self, agent: AgentRef) -> Option<usize> {
        self.tasks
            .iter()
            .position(|task| task.is_active() && task.agent == Some(agent))
    }

    /// Quantas tarefas terminaram.
    pub fn done_count(&self) -> usize {
        self.tasks.iter().filter(|task| task.is_done()).count()
    }

    /// Quantas tarefas em andamento esperam o usuário.
    pub fn held_count(&self) -> usize {
        self.tasks
            .iter()
            .filter(|task| task.is_active() && task.hold.is_some())
            .count()
    }

    /// A tarefa que falhou e impede `index` de começar: uma de que ela
    /// depende, diretamente ou não.
    pub fn blocked_by(&self, index: usize) -> Option<usize> {
        // O plano não tem ciclos: a descida termina.
        self.tasks
            .get(index)?
            .spec
            .needs
            .iter()
            .find_map(|&need| match self.tasks[need].phase {
                Phase::Failed(_) => Some(need),
                Phase::Pending => self.blocked_by(need),
                _ => None,
            })
    }

    fn ready(&self, index: usize) -> bool {
        let task = &self.tasks[index];
        task.phase == Phase::Pending
            && task
                .spec
                .needs
                .iter()
                .all(|&need| self.tasks[need].is_done())
    }

    // -- o passo ---------------------------------------------------------------

    /// Um passo do agendador. `see` diz o que se observa de uma tarefa em
    /// andamento; só é chamada para as que têm agente.
    pub fn advance(
        &mut self,
        now: Instant,
        see: &mut dyn FnMut(usize, &Task) -> Seen,
    ) -> Vec<Step> {
        let step = now.saturating_duration_since(self.last).min(MAX_STEP);
        self.last = now;
        let mut steps = Vec::new();
        if self.ended.is_some() {
            return steps;
        }
        for index in 0..self.tasks.len() {
            if !self.tasks[index].is_active() {
                continue;
            }
            if self.tasks[index].agent.is_none() {
                // A abertura foi pedida e ninguém respondeu.
                self.tasks[index].fail(Failure::Launch);
                steps.push(Step::Failed(index));
                continue;
            }
            let seen = see(index, &self.tasks[index]);
            self.observe(index, seen, step, &mut steps);
        }

        // Novas tarefas, na ordem do plano, enquanto houver vaga.
        let mut active = self.tasks.iter().filter(|task| task.is_active()).count();
        for index in 0..self.tasks.len() {
            if active >= self.parallel {
                break;
            }
            if self.ready(index) && self.tasks[index].attempts < MAX_ATTEMPTS {
                let task = &mut self.tasks[index];
                task.phase = Phase::Opening;
                task.attempts += 1;
                task.agent = None;
                task.sends = 0;
                task.unsent = false;
                task.unready = Duration::ZERO;
                task.worked = Duration::ZERO;
                task.idle = Duration::ZERO;
                task.rested = None;
                task.reacted = false;
                task.quiet = Duration::ZERO;
                task.detail = None;
                active += 1;
                steps.push(Step::Open(index));
            }
        }

        if self.tasks.iter().all(Task::is_done) {
            self.ended = Some((End::Finished, now));
            self.stalled = false;
            steps.push(Step::Finished);
        } else {
            let stalled = active == 0;
            if stalled && !self.stalled {
                steps.push(Step::Stalled);
            }
            self.stalled = stalled;
        }
        steps
    }

    /// Aplica a uma tarefa em andamento o que foi observado dela.
    fn observe(&mut self, index: usize, seen: Seen, step: Duration, steps: &mut Vec<Step>) {
        let limit = self.limit;
        let task = &mut self.tasks[index];
        let before = task.hold;
        let over = |task: &Task| limit.is_some_and(|limit| task.worked >= limit);
        // O fim do processo e o sumiço da aba valem para as duas fases —
        // com o resultado escrito, a tarefa terminou mesmo assim.
        if matches!(seen.agent, AgentView::Gone | AgentView::Exited) {
            if task.phase == Phase::Running && seen.result == ResultView::Ready {
                task.phase = Phase::Done { manual: false };
                task.hold = None;
                steps.push(Step::Done(index));
            } else {
                task.fail(if seen.agent == AgentView::Gone {
                    Failure::Closed
                } else {
                    Failure::Exited
                });
                steps.push(Step::Failed(index));
            }
            return;
        }
        let AgentView::Alive(state) = seen.agent else {
            return;
        };
        let resting = matches!(state, AgentState::Idle | AgentState::Completed);
        let silent = matches!(state, AgentState::Starting | AgentState::Unknown);
        match task.phase {
            Phase::Opening => {
                if !resting {
                    task.rested = None;
                }
                if state.needs_user() {
                    task.hold = Some(Hold::User(state));
                } else if state == AgentState::Error {
                    task.hold = Some(Hold::AgentError);
                } else if resting {
                    task.hold = None;
                    // A primeira vez que o repouso é visto não conta tempo:
                    // o intervalo desde o passo anterior não foi de repouso.
                    let rested = task.rested.map_or(Duration::ZERO, |rested| rested + step);
                    task.rested = Some(rested);
                    if rested >= SETTLE {
                        steps.push(Step::Send(index));
                    }
                } else if silent {
                    task.hold = None;
                    task.unready += step;
                    if task.unready >= READY_LIMIT {
                        task.fail(Failure::NotReady);
                        steps.push(Step::Stop(index));
                        steps.push(Step::Failed(index));
                    }
                } else {
                    // Trabalhando antes do pedido: as instruções do perfil
                    // foram a primeira mensagem. O tempo conta.
                    task.hold = None;
                    task.worked += step;
                    if over(task) {
                        task.fail(Failure::TimedOut);
                        steps.push(Step::Stop(index));
                        steps.push(Step::Failed(index));
                    }
                }
            }
            Phase::Running => {
                if seen.fresh {
                    task.reacted = true;
                }
                if state.needs_user() {
                    task.idle = Duration::ZERO;
                    task.hold = Some(Hold::User(state));
                } else if state == AgentState::Error {
                    task.idle = Duration::ZERO;
                    task.hold = Some(Hold::AgentError);
                } else if resting && !task.reacted {
                    // O repouso que se vê é o de antes do pedido: o Enter
                    // ainda não saiu, ou o agente ainda não disse nada depois
                    // dele. Não é "parou", com ou sem arquivo de resultado.
                    task.idle = Duration::ZERO;
                    if task.unsent {
                        task.hold = Some(Hold::Unsent);
                    } else {
                        task.quiet += step;
                        if task.quiet >= QUIET_LIMIT {
                            task.hold = Some(Hold::Quiet);
                        }
                    }
                } else if resting {
                    match seen.result {
                        ResultView::Ready => {
                            task.phase = Phase::Done { manual: false };
                            task.hold = None;
                            steps.push(Step::Done(index));
                            return;
                        }
                        ResultView::Odd => task.hold = Some(Hold::OddResult),
                        ResultView::Missing => {
                            task.idle += step;
                            if task.idle >= IDLE_GRACE {
                                task.hold = Some(if task.unsent {
                                    Hold::Unsent
                                } else {
                                    Hold::NoResult
                                });
                            }
                        }
                    }
                } else {
                    // Trabalhando (ou sem dizer nada depois de ter dito).
                    task.idle = Duration::ZERO;
                    task.hold = None;
                    if state == AgentState::Working {
                        task.unsent = false;
                    }
                    task.worked += step;
                    if over(task) {
                        task.fail(Failure::TimedOut);
                        steps.push(Step::Stop(index));
                        steps.push(Step::Failed(index));
                    }
                }
            }
            _ => {}
        }
        let task = &self.tasks[index];
        if task.is_active() && task.hold.is_some() && task.hold != before {
            steps.push(Step::Held(index));
        }
    }

    // -- respostas da aplicação -----------------------------------------------------

    /// O agente da tarefa foi aberto.
    pub fn opened(&mut self, index: usize, agent: AgentRef) {
        if let Some(task) = self.tasks.get_mut(index)
            && task.phase == Phase::Opening
        {
            task.agent = Some(agent);
        }
    }

    /// O agente da tarefa não pôde ser aberto.
    pub fn open_failed(&mut self, index: usize, detail: String) {
        if let Some(task) = self.tasks.get_mut(index)
            && task.phase == Phase::Opening
        {
            task.fail(Failure::Launch);
            task.detail = Some(detail);
        }
    }

    /// O pedido da tarefa foi entregue ao terminal do agente.
    pub fn sent(&mut self, index: usize) {
        if let Some(task) = self.tasks.get_mut(index)
            && task.phase == Phase::Opening
        {
            task.phase = Phase::Running;
            task.sends += 1;
            task.idle = Duration::ZERO;
            task.rested = None;
            task.reacted = false;
            task.quiet = Duration::ZERO;
            task.hold = None;
        }
    }

    /// O pedido da tarefa não pôde ser entregue.
    pub fn send_failed(&mut self, index: usize, detail: String) {
        if let Some(task) = self.tasks.get_mut(index)
            && task.phase == Phase::Opening
        {
            task.fail(Failure::NotSent);
            task.detail = Some(detail);
        }
    }

    /// O terminal segurou o pedido já enviado. Com `delivered`, o texto
    /// chegou ao agente e só o Enter ficou de fora: reenviar duplicaria o
    /// texto, e quem conclui é o usuário. Sem `delivered`, nada chegou: o
    /// pedido volta a esperar o agente ficar em repouso — até
    /// [`MAX_SENDS`] vezes. Devolve `false` se a tarefa falhou por isso.
    pub fn held(&mut self, index: usize, delivered: bool) -> bool {
        let Some(task) = self.tasks.get_mut(index) else {
            return true;
        };
        if task.phase != Phase::Running {
            return true;
        }
        if delivered {
            task.unsent = true;
            return true;
        }
        if task.sends >= MAX_SENDS {
            task.fail(Failure::NotSent);
            return false;
        }
        task.phase = Phase::Opening;
        task.rested = None;
        task.hold = None;
        true
    }

    // -- o usuário -------------------------------------------------------------------

    /// Cancela: nada mais é aberto nem enviado, e os agentes das tarefas em
    /// andamento devem ser encerrados ([`Step::Stop`]).
    pub fn cancel(&mut self, now: Instant) -> Vec<Step> {
        let mut steps = Vec::new();
        if self.ended.is_some() {
            return steps;
        }
        for (index, task) in self.tasks.iter_mut().enumerate() {
            if task.is_active() {
                task.fail(Failure::Cancelled);
                if task.agent.is_some() {
                    steps.push(Step::Stop(index));
                }
            }
        }
        self.ended = Some((End::Cancelled, now));
        self.stalled = false;
        steps
    }

    /// O CLT está fechando: a execução termina como está.
    pub fn interrupt(&mut self, now: Instant) {
        if self.ended.is_none() {
            self.ended = Some((End::Interrupted, now));
            self.stalled = false;
        }
    }

    /// O usuário dá a tarefa por concluída, com ou sem o arquivo de
    /// resultado. O agente dela, se houver, continua aberto.
    pub fn mark_done(&mut self, index: usize) -> Result<(), String> {
        if self.ended.is_some() {
            return Err(
                crate::tr!("the run has already ended", "a execução já terminou").to_string(),
            );
        }
        let task = self
            .tasks
            .get_mut(index)
            .ok_or_else(|| crate::tr!("unknown task", "tarefa desconhecida").to_string())?;
        if task.is_done() {
            return Err(crate::trf!(
                "task {} has already finished",
                "a tarefa {} já terminou",
                task.spec.id
            ));
        }
        task.phase = Phase::Done { manual: true };
        task.hold = None;
        Ok(())
    }

    /// O usuário pede outra tentativa de uma tarefa que falhou: outro
    /// agente será aberto para ela.
    pub fn retry(&mut self, index: usize) -> Result<(), String> {
        if self.ended.is_some() {
            return Err(
                crate::tr!("the run has already ended", "a execução já terminou").to_string(),
            );
        }
        let task = self
            .tasks
            .get_mut(index)
            .ok_or_else(|| crate::tr!("unknown task", "tarefa desconhecida").to_string())?;
        if !matches!(task.phase, Phase::Failed(_)) {
            return Err(crate::trf!(
                "task {} did not fail: there is nothing to retry",
                "a tarefa {} não falhou: não há o que tentar de novo",
                task.spec.id
            ));
        }
        if task.attempts >= MAX_ATTEMPTS {
            return Err(crate::trf!(
                "task {} has already had {MAX_ATTEMPTS} attempts; mark it done yourself (/team done {}) or cancel the plan",
                "a tarefa {} já teve {MAX_ATTEMPTS} tentativas; conclua-a você \
                 (/team done {}) ou cancele o plano",
                task.spec.id,
                task.spec.id
            ));
        }
        task.phase = Phase::Pending;
        task.hold = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::team::plan;

    const SECOND: Duration = Duration::from_secs(1);

    fn plan_of(tasks: &[(&str, &[&str])]) -> Plan {
        let mut text = String::new();
        for (id, needs) in tasks {
            let needs: Vec<String> = needs.iter().map(|need| format!("\"{need}\"")).collect();
            text.push_str(&format!(
                "[[task]]\nid = \"{id}\"\nprofile = \"P\"\nneeds = [{}]\nprompt = \"faça {id}\"\n",
                needs.join(", ")
            ));
        }
        plan::parse(&text).expect("plano de teste")
    }

    /// O mundo visto pelo agendador: o estado de cada agente e quais
    /// resultados existem.
    struct World {
        run: Run,
        now: Instant,
        agents: Vec<AgentView>,
        results: Vec<ResultView>,
        /// O agente disse algo depois de receber o pedido.
        fresh: Vec<bool>,
        /// O agente não reage sozinho ao pedido: fica como estava até o
        /// teste dizer ([`World::react`]). Sem isso, o pedido chega e o
        /// agente passa a trabalhar no mesmo instante.
        lazy: bool,
        next_agent: u64,
        /// O que a aplicação faria: tarefas abertas, pedidos enviados,
        /// agentes encerrados, na ordem.
        opened: Vec<usize>,
        sent: Vec<usize>,
        stopped: Vec<usize>,
        notes: Vec<Step>,
        /// Abrir o agente destas tarefas falha.
        broken: Vec<usize>,
    }

    impl World {
        fn new(plan: Plan, parallel: usize, limit: Option<Duration>) -> Self {
            let now = Instant::now();
            let count = plan.tasks.len();
            Self {
                run: Run::new(1, plan, parallel, limit, now),
                now,
                agents: vec![AgentView::Gone; count],
                results: vec![ResultView::Missing; count],
                fresh: vec![false; count],
                lazy: false,
                next_agent: 0,
                opened: Vec::new(),
                sent: Vec::new(),
                stopped: Vec::new(),
                notes: Vec::new(),
                broken: Vec::new(),
            }
        }

        /// Um passo, `after` depois do anterior, com a aplicação fazendo o
        /// que foi pedido.
        fn step(&mut self, after: Duration) -> Vec<Step> {
            self.now += after;
            let (agents, results) = (self.agents.clone(), self.results.clone());
            let fresh = self.fresh.clone();
            let steps = self.run.advance(self.now, &mut |index, _| Seen {
                agent: agents[index],
                result: results[index],
                fresh: fresh[index],
            });
            self.apply(&steps);
            steps
        }

        fn apply(&mut self, steps: &[Step]) {
            for step in steps {
                match *step {
                    Step::Open(index) if self.broken.contains(&index) => {
                        self.run.open_failed(index, "não encontrado".to_string());
                    }
                    Step::Open(index) => {
                        self.next_agent += 1;
                        self.run.opened(index, AgentRef(self.next_agent));
                        self.agents[index] = AgentView::Alive(AgentState::Starting);
                        self.fresh[index] = false;
                        self.opened.push(index);
                    }
                    Step::Send(index) => {
                        self.run.sent(index);
                        self.fresh[index] = !self.lazy;
                        if !self.lazy {
                            self.agents[index] = AgentView::Alive(AgentState::Working);
                        }
                        self.sent.push(index);
                    }
                    Step::Stop(index) => {
                        self.agents[index] = AgentView::Exited;
                        self.stopped.push(index);
                    }
                    note => self.notes.push(note),
                }
            }
        }

        /// O que se vê do agente muda — sem dizer se foi antes ou depois de
        /// o pedido chegar a ele.
        fn state(&mut self, index: usize, state: AgentState) {
            self.agents[index] = AgentView::Alive(state);
        }

        /// O agente recebeu o pedido e informa um estado.
        fn react(&mut self, index: usize, state: AgentState) {
            self.fresh[index] = true;
            self.state(index, state);
        }

        /// Os agentes ficam em repouso pelo tempo que o pedido exige, e o
        /// recebem.
        fn settle(&mut self, tasks: &[usize]) {
            for &index in tasks {
                self.state(index, AgentState::Idle);
            }
            self.step(SECOND);
            self.step(SECOND);
        }

        /// O agente escreve o resultado e para.
        fn finish(&mut self, index: usize) {
            self.results[index] = ResultView::Ready;
            self.state(index, AgentState::Completed);
        }

        fn phase(&self, index: usize) -> Phase {
            self.run.tasks()[index].phase
        }

        fn hold(&self, index: usize) -> Option<Hold> {
            self.run.tasks()[index].hold
        }

        /// Abre, deixa pronto e envia o pedido das tarefas que couberem.
        fn start(&mut self) {
            self.step(SECOND);
            let opening: Vec<usize> = (0..self.agents.len())
                .filter(|&index| self.phase(index) == Phase::Opening)
                .collect();
            self.settle(&opening);
        }
    }

    #[test]
    fn tasks_follow_their_dependencies() {
        // a → b → d, a → c → d
        let mut w = World::new(
            plan_of(&[("a", &[]), ("b", &["a"]), ("c", &["a"]), ("d", &["b", "c"])]),
            4,
            None,
        );
        w.start();
        assert_eq!(w.opened, [0], "só a tarefa sem dependências começa");
        assert_eq!(w.sent, [0]);
        assert_eq!(w.phase(0), Phase::Running);
        assert_eq!(w.phase(1), Phase::Pending);

        w.finish(0);
        w.step(SECOND);
        assert_eq!(w.phase(0), Phase::Done { manual: false });
        assert_eq!(w.opened, [0, 1, 2], "b e c começam juntas");
        w.settle(&[1, 2]);
        w.finish(1);
        w.step(SECOND);
        assert_eq!(w.phase(3), Phase::Pending, "d espera as duas");
        w.finish(2);
        w.step(SECOND);
        assert_eq!(w.opened, [0, 1, 2, 3]);
        w.settle(&[3]);
        w.finish(3);
        let steps = w.step(SECOND);
        assert!(steps.contains(&Step::Finished));
        assert_eq!(w.run.ended(), Some(End::Finished));
        assert_eq!(w.sent, [0, 1, 2, 3], "cada pedido foi enviado uma vez");
        // Depois do fim, nada mais acontece.
        assert!(w.step(SECOND).is_empty());
    }

    #[test]
    fn the_number_of_open_agents_is_capped() {
        let mut w = World::new(
            plan_of(&[("a", &[]), ("b", &[]), ("c", &[]), ("d", &[])]),
            2,
            None,
        );
        w.start();
        assert_eq!(w.opened, [0, 1]);
        // Um agente que espera o usuário continua ocupando a vaga.
        w.state(0, AgentState::AwaitingApproval);
        w.step(SECOND);
        assert_eq!(w.opened, [0, 1]);
        w.finish(1);
        w.step(SECOND);
        assert_eq!(w.opened, [0, 1, 2], "a vaga de b passou para c");
    }

    #[test]
    fn the_request_only_goes_to_an_agent_that_said_it_is_idle() {
        let mut w = World::new(plan_of(&[("a", &[])]), 1, None);
        w.step(SECOND);
        // Iniciando, sem dizer nada, trabalhando: nada é enviado.
        for state in [
            AgentState::Starting,
            AgentState::Unknown,
            AgentState::Working,
        ] {
            w.state(0, state);
            w.step(SECOND);
            assert!(w.sent.is_empty(), "{state:?}");
            assert_eq!(w.hold(0), None);
        }
        // Um diálogo de confiança: espera o usuário, sem prazo.
        w.state(0, AgentState::AwaitingApproval);
        let steps = w.step(SECOND);
        assert!(steps.contains(&Step::Held(0)));
        assert_eq!(w.hold(0), Some(Hold::User(AgentState::AwaitingApproval)));
        for _ in 0..600 {
            w.step(SECOND);
        }
        assert!(w.sent.is_empty());
        assert_eq!(w.phase(0), Phase::Opening);
        // O usuário respondeu, e o agente ficou em repouso — e o repouso
        // tem de durar: o pedido não vai no instante em que é visto.
        w.state(0, AgentState::Idle);
        w.step(SECOND);
        assert!(w.sent.is_empty(), "o repouso acabou de ser visto");
        assert_eq!(w.hold(0), None);
        w.step(SECOND);
        assert_eq!(w.sent, [0]);
        assert_eq!(w.phase(0), Phase::Running);
        assert_eq!(w.hold(0), None);
    }

    #[test]
    fn the_request_waits_for_a_rest_that_lasts() {
        // O agente diz que está pronto e, em seguida, abre um diálogo (uma
        // atualização, a confiança na pasta): o pedido não pode cair nele.
        let mut w = World::new(plan_of(&[("a", &[])]), 1, None);
        w.step(SECOND);
        w.state(0, AgentState::Idle);
        w.step(SECOND);
        w.state(0, AgentState::AwaitingApproval);
        w.step(SECOND);
        assert!(w.sent.is_empty());
        assert_eq!(w.hold(0), Some(Hold::User(AgentState::AwaitingApproval)));
        // Respondido, o repouso é contado do começo.
        w.state(0, AgentState::Idle);
        w.step(Duration::from_millis(400));
        w.step(Duration::from_millis(400));
        assert!(w.sent.is_empty(), "0,4 s de repouso não bastam");
        w.step(Duration::from_millis(400));
        w.step(Duration::from_millis(400));
        assert_eq!(w.sent, [0]);
        // Um passo longo logo ao ver o repouso também não basta: o tempo
        // antes dele não foi de repouso.
        let mut w = World::new(plan_of(&[("a", &[])]), 1, None);
        w.step(SECOND);
        w.state(0, AgentState::Idle);
        w.step(Duration::from_secs(4));
        assert!(w.sent.is_empty());
    }

    #[test]
    fn a_rest_from_before_the_request_does_not_finish_the_task() {
        // O pedido foi entregue ao terminal, mas o Enter ainda não saiu: o
        // que se vê do agente é o repouso de antes. Com um arquivo já no
        // lugar do resultado, a tarefa seria dada por concluída sem o agente
        // ter feito nada.
        let mut w = World::new(plan_of(&[("a", &[]), ("b", &["a"])]), 1, None);
        w.lazy = true;
        w.start();
        assert_eq!(w.phase(0), Phase::Running);
        w.results[0] = ResultView::Ready;
        for _ in 0..10 {
            w.step(SECOND);
        }
        assert_eq!(w.phase(0), Phase::Running, "repouso de antes do pedido");
        assert_eq!(w.hold(0), None);
        // Um estado que muda sem ser depois do pedido também não vale.
        w.state(0, AgentState::Completed);
        w.step(SECOND);
        assert_eq!(w.phase(0), Phase::Running);
        assert_eq!(w.opened, [0], "a dependente não começou");
        // Passado o prazo sem o agente dizer nada, quem decide é o usuário.
        let mut held = 0;
        for _ in 0..QUIET_LIMIT.as_secs() {
            held += w
                .step(SECOND)
                .iter()
                .filter(|s| **s == Step::Held(0))
                .count();
        }
        assert_eq!(held, 1, "avisado uma vez");
        assert_eq!(w.hold(0), Some(Hold::Quiet));
        assert_eq!(w.phase(0), Phase::Running);
        // O agente enfim reage: trabalha, e entrega.
        w.react(0, AgentState::Working);
        w.step(SECOND);
        assert_eq!(w.hold(0), None);
        w.react(0, AgentState::Completed);
        w.step(SECOND);
        assert_eq!(w.phase(0), Phase::Done { manual: false });
    }

    #[test]
    fn the_agent_is_not_said_to_have_stopped_before_the_request_arrives() {
        // Sem resultado e com o repouso de antes do pedido: não é "parou sem
        // escrever o resultado" — o Enter pode nem ter saído.
        let mut w = World::new(plan_of(&[("a", &[])]), 1, None);
        w.lazy = true;
        w.start();
        for _ in 0..IDLE_GRACE.as_secs() * 3 {
            w.step(SECOND);
        }
        assert_eq!(w.hold(0), None);
        // Depois de reagir, o repouso sem resultado passa a contar.
        w.react(0, AgentState::Completed);
        for _ in 0..=IDLE_GRACE.as_secs() {
            w.step(SECOND);
        }
        assert_eq!(w.hold(0), Some(Hold::NoResult));
    }

    #[test]
    fn an_agent_that_never_reports_does_not_get_the_request() {
        let mut w = World::new(plan_of(&[("a", &[]), ("b", &["a"])]), 1, None);
        w.step(SECOND);
        w.state(0, AgentState::Unknown);
        let mut failed = false;
        for _ in 0..READY_LIMIT.as_secs() + 2 {
            failed |= w.step(SECOND).contains(&Step::Failed(0));
        }
        assert!(failed);
        assert!(w.sent.is_empty());
        assert_eq!(w.phase(0), Phase::Failed(Failure::NotReady));
        assert_eq!(w.stopped, [0], "o agente é encerrado");
        assert_eq!(w.phase(1), Phase::Pending);
        assert_eq!(w.run.blocked_by(1), Some(0));
        assert!(w.run.is_stalled());
    }

    #[test]
    fn done_needs_the_result_file_and_a_resting_agent() {
        let mut w = World::new(plan_of(&[("a", &[])]), 1, None);
        w.start();
        // O arquivo existe, mas o agente ainda trabalha.
        w.results[0] = ResultView::Ready;
        w.step(SECOND);
        assert_eq!(w.phase(0), Phase::Running);
        // O agente parou, mas o que há no lugar não é um arquivo comum.
        w.results[0] = ResultView::Odd;
        w.state(0, AgentState::Completed);
        let steps = w.step(SECOND);
        assert_eq!(w.hold(0), Some(Hold::OddResult));
        assert!(steps.contains(&Step::Held(0)));
        w.results[0] = ResultView::Ready;
        let steps = w.step(SECOND);
        assert_eq!(w.phase(0), Phase::Done { manual: false });
        assert!(steps.contains(&Step::Done(0)));
        assert_eq!(w.hold(0), None);
    }

    #[test]
    fn an_agent_that_stops_without_the_result_waits_for_the_user() {
        let mut w = World::new(plan_of(&[("a", &[]), ("b", &["a"])]), 2, None);
        w.start();
        w.state(0, AgentState::Completed);
        // Dentro da carência, nada é dito.
        w.step(SECOND);
        assert_eq!(w.hold(0), None);
        let mut held = 0;
        for _ in 0..10 {
            held += w
                .step(SECOND)
                .iter()
                .filter(|s| **s == Step::Held(0))
                .count();
        }
        assert_eq!(held, 1, "avisado uma vez");
        assert_eq!(w.hold(0), Some(Hold::NoResult));
        assert_eq!(w.phase(0), Phase::Running, "não é dada por concluída");
        assert_eq!(w.phase(1), Phase::Pending);
        assert!(!w.run.is_stalled(), "há uma tarefa em andamento");
        // O usuário pede ao agente que termine; ele volta a trabalhar e
        // entrega.
        w.state(0, AgentState::Working);
        w.step(SECOND);
        assert_eq!(w.hold(0), None);
        w.finish(0);
        w.step(SECOND);
        assert_eq!(w.phase(0), Phase::Done { manual: false });
    }

    #[test]
    fn approval_and_questions_hold_the_task_and_never_time_out() {
        let limit = Duration::from_secs(60);
        let mut w = World::new(plan_of(&[("a", &[])]), 1, Some(limit));
        w.start();
        w.state(0, AgentState::AwaitingApproval);
        w.step(SECOND);
        assert_eq!(w.hold(0), Some(Hold::User(AgentState::AwaitingApproval)));
        for _ in 0..3600 {
            w.step(SECOND);
        }
        assert_eq!(
            w.phase(0),
            Phase::Running,
            "esperar o usuário não tem prazo"
        );
        assert!(w.stopped.is_empty());
        w.state(0, AgentState::AwaitingInput);
        let steps = w.step(SECOND);
        assert!(steps.contains(&Step::Held(0)), "o motivo mudou");
        w.state(0, AgentState::Error);
        w.step(SECOND);
        assert_eq!(w.hold(0), Some(Hold::AgentError));
        assert_eq!(w.run.held_count(), 1);
    }

    #[test]
    fn working_time_has_a_limit_and_the_agent_is_stopped() {
        let limit = Duration::from_secs(30);
        let mut w = World::new(plan_of(&[("a", &[]), ("b", &[])]), 2, Some(limit));
        w.start();
        // `b` passa quase todo o tempo esperando o usuário.
        w.state(1, AgentState::AwaitingInput);
        let mut failed_at = None;
        for second in 0..40 {
            if w.step(SECOND).contains(&Step::Failed(0)) {
                failed_at = Some(second);
            }
        }
        let failed_at = failed_at.expect("a tarefa a estoura o limite");
        assert!((28..=31).contains(&failed_at), "{failed_at}");
        assert_eq!(w.phase(0), Phase::Failed(Failure::TimedOut));
        assert_eq!(w.stopped, [0]);
        assert_eq!(w.phase(1), Phase::Running, "o tempo de b não contou");
        assert!(w.run.tasks()[1].worked() < Duration::from_secs(3));
    }

    #[test]
    fn time_the_clt_was_not_running_does_not_count() {
        let limit = Duration::from_secs(60);
        let mut w = World::new(plan_of(&[("a", &[])]), 1, Some(limit));
        w.start();
        // A máquina dormiu uma hora.
        w.step(Duration::from_secs(3600));
        assert_eq!(w.phase(0), Phase::Running);
        assert!(w.run.tasks()[0].worked() <= Duration::from_secs(10));
    }

    #[test]
    fn a_failure_does_not_stop_what_does_not_depend_on_it() {
        // a → c ; b sozinha.
        let mut w = World::new(plan_of(&[("a", &[]), ("b", &[]), ("c", &["a"])]), 2, None);
        w.start();
        w.agents[0] = AgentView::Exited;
        let steps = w.step(SECOND);
        assert!(steps.contains(&Step::Failed(0)));
        assert_eq!(w.phase(0), Phase::Failed(Failure::Exited));
        assert!(!steps.contains(&Step::Stalled), "b ainda anda");
        w.finish(1);
        let steps = w.step(SECOND);
        assert!(steps.contains(&Step::Stalled));
        assert_eq!(w.run.ended(), None, "espera a decisão do usuário");
        assert_eq!(w.run.blocked_by(2), Some(0));
        assert_eq!(w.opened, [0, 1], "c não foi aberta");
        // Avisado uma vez só.
        assert!(!w.step(SECOND).contains(&Step::Stalled));
    }

    #[test]
    fn a_closed_tab_fails_the_task_unless_the_result_is_there() {
        let mut w = World::new(plan_of(&[("a", &[]), ("b", &[])]), 2, None);
        w.start();
        w.agents[0] = AgentView::Gone;
        w.results[1] = ResultView::Ready;
        w.agents[1] = AgentView::Gone;
        w.step(SECOND);
        assert_eq!(w.phase(0), Phase::Failed(Failure::Closed));
        assert_eq!(w.phase(1), Phase::Done { manual: false });
    }

    #[test]
    fn an_agent_that_cannot_be_opened_fails_the_task() {
        let mut w = World::new(plan_of(&[("a", &[]), ("b", &[])]), 2, None);
        w.broken = vec![0];
        w.step(SECOND);
        assert_eq!(w.phase(0), Phase::Failed(Failure::Launch));
        assert_eq!(w.run.tasks()[0].detail.as_deref(), Some("não encontrado"));
        assert_eq!(w.phase(1), Phase::Opening);
    }

    #[test]
    fn retry_opens_another_agent_up_to_a_ceiling() {
        let mut w = World::new(plan_of(&[("a", &[])]), 1, None);
        assert!(w.run.retry(0).is_err(), "só o que falhou");
        for attempt in 1..=MAX_ATTEMPTS {
            w.start();
            assert_eq!(w.run.tasks()[0].attempts, attempt);
            w.agents[0] = AgentView::Exited;
            w.step(SECOND);
            assert_eq!(w.phase(0), Phase::Failed(Failure::Exited));
            if attempt < MAX_ATTEMPTS {
                w.run.retry(0).expect("outra tentativa");
            }
        }
        let error = w.run.retry(0).expect_err("teto de tentativas");
        assert!(error.contains("/team done a"), "{error}");
        assert_eq!(w.opened.len(), MAX_ATTEMPTS as usize);
        assert_eq!(w.sent.len(), MAX_ATTEMPTS as usize);
    }

    #[test]
    fn the_user_can_take_a_task_as_done() {
        let mut w = World::new(plan_of(&[("a", &[]), ("b", &["a"])]), 1, None);
        w.start();
        w.agents[0] = AgentView::Exited;
        w.step(SECOND);
        assert!(w.run.is_stalled());
        w.run.mark_done(0).expect("dar por concluída");
        assert_eq!(w.phase(0), Phase::Done { manual: true });
        assert!(w.run.mark_done(0).is_err(), "já terminou");
        w.step(SECOND);
        assert_eq!(w.opened, [0, 1], "a dependente começou");
        assert!(!w.run.is_stalled());
        assert_eq!(w.run.blocked_by(1), None);
    }

    #[test]
    fn cancel_stops_open_agents_and_opens_nothing_else() {
        let mut w = World::new(plan_of(&[("a", &[]), ("b", &[]), ("c", &["a"])]), 2, None);
        w.start();
        w.finish(1);
        w.step(SECOND);
        let now = w.now;
        let steps = w.run.cancel(now);
        assert_eq!(steps, [Step::Stop(0)], "só o que estava em andamento");
        assert_eq!(w.phase(0), Phase::Failed(Failure::Cancelled));
        assert_eq!(w.phase(1), Phase::Done { manual: false });
        assert_eq!(w.phase(2), Phase::Pending);
        assert_eq!(w.run.ended(), Some(End::Cancelled));
        assert!(w.step(SECOND).is_empty());
        assert!(w.run.retry(0).is_err());
        assert!(w.run.mark_done(2).is_err());
        assert!(w.run.cancel(now).is_empty());
    }

    #[test]
    fn a_request_the_terminal_held_back_is_not_sent_twice() {
        let mut w = World::new(plan_of(&[("a", &[])]), 1, None);
        w.lazy = true;
        w.start();
        // O texto chegou, o Enter não: quem conclui é o usuário.
        assert!(w.run.held(0, true));
        let steps = w.step(SECOND);
        assert!(steps.contains(&Step::Held(0)), "dito na hora");
        assert_eq!(w.hold(0), Some(Hold::Unsent));
        for _ in 0..QUIET_LIMIT.as_secs() + 5 {
            w.step(SECOND);
        }
        assert_eq!(w.hold(0), Some(Hold::Unsent));
        assert_eq!(w.sent, [0], "não foi reenviado");
        // O usuário apertou Enter: o agente trabalha e entrega.
        w.react(0, AgentState::Working);
        w.step(SECOND);
        assert_eq!(w.hold(0), None);
        w.results[0] = ResultView::Ready;
        w.react(0, AgentState::Completed);
        w.step(SECOND);
        assert_eq!(w.phase(0), Phase::Done { manual: false });
    }

    #[test]
    fn a_request_that_never_arrived_is_sent_again_a_few_times() {
        let mut w = World::new(plan_of(&[("a", &[])]), 1, None);
        w.start();
        for send in 1..MAX_SENDS {
            assert!(w.run.held(0, false), "envio {send}");
            assert_eq!(w.phase(0), Phase::Opening);
            // O agente pede algo ao usuário, e depois fica em repouso.
            w.state(0, AgentState::AwaitingInput);
            w.step(SECOND);
            assert_eq!(w.sent.len(), send as usize);
            w.state(0, AgentState::Idle);
            w.step(SECOND);
            w.step(SECOND);
            assert_eq!(w.sent.len(), send as usize + 1);
        }
        assert!(!w.run.held(0, false), "teto de envios");
        assert_eq!(w.phase(0), Phase::Failed(Failure::NotSent));
    }

    #[test]
    fn the_first_message_of_a_profile_is_not_taken_for_the_task() {
        // O agente trabalha ao abrir (as instruções do perfil são a
        // primeira mensagem) e só depois fica em repouso.
        let mut w = World::new(plan_of(&[("a", &[])]), 1, Some(Duration::from_secs(600)));
        w.step(SECOND);
        w.state(0, AgentState::Working);
        for _ in 0..10 {
            w.step(SECOND);
        }
        assert!(w.sent.is_empty());
        assert!(w.run.tasks()[0].worked() >= Duration::from_secs(9));
        w.state(0, AgentState::Completed);
        w.step(SECOND);
        w.step(SECOND);
        assert_eq!(w.sent, [0]);
    }

    #[test]
    fn interrupting_keeps_the_tasks_as_they_are() {
        let mut w = World::new(plan_of(&[("a", &[]), ("b", &["a"])]), 1, None);
        w.start();
        let now = w.now + Duration::from_secs(5);
        w.run.interrupt(now);
        assert_eq!(w.run.ended(), Some(End::Interrupted));
        assert_eq!(w.phase(0), Phase::Running);
        assert_eq!(w.run.elapsed(now + SECOND), Duration::from_secs(8));
        assert!(w.step(SECOND).is_empty());
    }
}
