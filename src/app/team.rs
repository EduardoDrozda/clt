//! A equipe na aplicação: os comandos `/team`, a execução dos passos do
//! agendador e a janela de acompanhamento.
//!
//! O agendador ([`crate::team::run`]) decide; aqui se faz o que ele pede:
//! abrir o agente de uma tarefa ao fundo, entregar o pedido pelo mesmo
//! caminho protegido de um prompt digitado, encerrar um agente que passou
//! do limite. Nada daqui responde a um pedido de aprovação de um agente, e
//! nenhuma opção é acrescentada à linha de comando dele: as permissões de
//! cada agente são as do perfil.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::palette::InfoLine;
use super::usage::{muted, note, paragraph, row};
use super::{App, Confirm, NoticeLevel, Overlay};
use crate::agents::LaunchMode;
use crate::agents::profile::{Profile, ProfileId};
use crate::agents::state::AgentState;
use crate::chats::ChatId;
use crate::config::settings::Key;
use crate::memory::plain_line;
use crate::team::files::{self, TeamError};
use crate::team::plan::{self, Plan};
use crate::team::text::{self, Delivered, Roster};
use crate::team::{
    AgentRef, AgentView, End, Hold, Phase, ResultView, Run, Seen, Step, Task, TaskSpec,
};
use crate::terminal::{HeldPrompt, TerminalId};

/// As ações de `/team`, com o que cada uma faz.
pub const ACTIONS: &[(&str, crate::i18n::Text)] = &[
    (
        "on",
        crate::tx!(
            "chooses this project's team: roles, agents and what each one does",
            "escolhe a equipe deste projeto: roles, agentes e o que cada um faz"
        ),
    ),
    (
        "off",
        crate::tx!(
            "this project goes back to working without a team",
            "este projeto volta a trabalhar sem equipe"
        ),
    ),
    (
        "chat-off",
        crate::tx!(
            "turns the team off in this chat only",
            "desliga a equipe só neste chat"
        ),
    ),
    (
        "chat-on",
        crate::tx!(
            "turns the team back on in this chat",
            "liga de novo a equipe neste chat"
        ),
    ),
    (
        "start",
        crate::tx!(
            "hands the request over, or continues after a pause",
            "entrega o pedido pronto, ou continua depois de uma pausa"
        ),
    ),
    (
        "init",
        crate::tx!(
            "creates this chat's plan file, with a template",
            "cria o arquivo do plano deste chat, com um modelo"
        ),
    ),
    (
        "plan",
        crate::tx!(
            "prepares the request for an agent to write the plan",
            "prepara o pedido para um agente escrever o plano"
        ),
    ),
    (
        "run",
        crate::tx!(
            "checks the plan and, once confirmed, starts the run",
            "confere o plano e, confirmado, inicia a execução"
        ),
    ),
    (
        "cancel",
        crate::tx!(
            "pauses the team; in a plan, ends the run and its agents",
            "põe a equipe em pausa; num plano, encerra a execução"
        ),
    ),
    (
        "done",
        crate::tx!(
            "marks a task as done, on your own call",
            "dá uma tarefa por concluída, por sua conta"
        ),
    ),
    (
        "retry",
        crate::tx!(
            "opens another agent for a failed task",
            "abre outro agente para uma tarefa que falhou"
        ),
    ),
];

/// De quanto em quanto tempo o agendador confere as tarefas em andamento.
/// Só enquanto há alguma: sem execução, o CLT continua sem acordar.
pub const TEAM_TICK: Duration = Duration::from_secs(1);

/// Uma execução em um chat, com o que a aplicação guarda dela.
pub(super) struct Team {
    run: Run,
    /// O diretório de trabalho do chat quando a execução começou.
    work_dir: PathBuf,
    /// O perfil de cada tarefa: o identificador e o nome, como eram no
    /// começo.
    profiles: Vec<(ProfileId, String)>,
    /// O relatório gravado ao fim, ou por que não foi.
    report: Option<Result<String, String>>,
    /// O pedido de cada tarefa, como foi entregue ao terminal do agente
    /// dela. `None`: ainda não foi (nesta tentativa).
    sent: Vec<Option<Sent>>,
}

/// O pedido de uma tarefa no terminal do agente.
#[derive(Clone, Copy, Debug)]
struct Sent {
    /// O número do prompt naquele terminal (ver `Terminal::submit`).
    seq: u64,
    /// O Enter foi retido com o texto já no agente: quantas vezes o agente
    /// tinha informado o estado até ali. O que ele disser depois é reação
    /// ao pedido — o usuário concluiu o envio.
    held_at: Option<u64>,
}

/// Um plano conferido, à espera da confirmação do usuário. O que será
/// executado é este texto — não o que estiver no arquivo na hora do "sim".
pub(super) struct PendingTeam {
    chat: ChatId,
    text: String,
    plan: Plan,
    profiles: Vec<(ProfileId, String)>,
}

/// O que a janela de confirmação diz de um plano à espera.
pub struct PendingView<'a> {
    pub name: Option<&'a str>,
    pub tasks: usize,
    /// Os perfis usados, sem repetir.
    pub profiles: Vec<&'a str>,
    /// Dos perfis usados, os que dispensam confirmações do agente, com as
    /// opções que fazem isso. Só há algum com `team.unattended` ligado.
    pub unattended: Vec<(&'a str, String)>,
    pub parallel: usize,
    pub limit: Option<Duration>,
    /// Onde os resultados ficam, relativo ao diretório do chat.
    pub place: String,
}

/// Quem faz uma tarefa.
struct Worker<'a> {
    profile: &'a Profile,
    /// Como é chamado na janela, na confirmação e no relatório.
    name: String,
    /// A role da equipe, com o nome que ela tem lá.
    role: Option<String>,
}

/// O plano de um chat, como está no arquivo.
enum PlanState {
    Missing,
    /// O arquivo não pôde ser lido.
    Unreadable(String),
    /// Lido, com o que há de errado nele.
    Invalid(Vec<String>),
    Ready {
        text: String,
        plan: Plan,
        profiles: Vec<(ProfileId, String)>,
    },
}

impl App {
    // -- consultas ---------------------------------------------------------------

    /// O chat tem uma execução em andamento.
    pub fn team_is_live(&self, chat: ChatId) -> bool {
        self.teams.get(&chat).is_some_and(|team| team.run.is_live())
    }

    /// A tarefa em andamento que o agente da aba `id` faz.
    pub fn team_task_of(&self, id: TerminalId) -> Option<&str> {
        self.teams.values().find_map(|team| {
            let index = team.run.active_task_of(AgentRef(id.0))?;
            Some(team.run.tasks()[index].spec.id.as_str())
        })
    }

    /// A execução do chat em texto: a situação dela e, de cada tarefa, o
    /// id e a situação. `None`: o chat não teve execução desde que o CLT
    /// foi aberto.
    pub fn team_status(&self, chat: ChatId) -> Option<(String, Vec<(String, String)>)> {
        let run = &self.teams.get(&chat)?.run;
        let tasks = (0..run.tasks().len())
            .map(|index| {
                (
                    run.tasks()[index].spec.id.clone(),
                    text::phase_text(run, index),
                )
            })
            .collect();
        Some((text::run_text(run), tasks))
    }

    /// Quantas execuções estão em andamento, em todos os chats.
    pub fn team_live_count(&self) -> usize {
        self.teams
            .values()
            .filter(|team| team.run.is_live())
            .count()
    }

    /// O que um plano em andamento espera do usuário **e nenhuma aba
    /// mostra**: uma execução parada depois de uma falha, ou uma tarefa que
    /// espera por um motivo que não é um pedido do agente (parou sem o
    /// resultado, o pedido ficou sem o Enter). Fica no cabeçalho enquanto
    /// durar: um aviso do rodapé some em segundos. (Um agente que pede
    /// aprovação ou resposta já aparece em "aguardando".)
    pub fn team_alert(&self) -> Option<&'static str> {
        let live = || self.teams.values().filter(|team| team.run.is_live());
        if live().any(|team| team.run.is_stalled()) {
            return Some(crate::tr!("plan stalled", "plano parado"));
        }
        let held = live().any(|team| {
            team.run.tasks().iter().any(|task| {
                task.is_active()
                    && matches!(task.hold, Some(hold) if !matches!(hold, Hold::User(_)))
            })
        });
        if held {
            return Some(crate::tr!("plan waiting for you", "plano espera você"));
        }
        self.flow_waits()
            .then_some(crate::tr!("team waiting for you", "equipe espera você"))
    }

    /// O plano à espera de confirmação, para a janela que a pede.
    pub fn team_pending(&self) -> Option<PendingView<'_>> {
        let pending = self.pending_team.as_ref()?;
        let mut profiles: Vec<&str> = Vec::new();
        let mut unattended = Vec::new();
        for (id, name) in &pending.profiles {
            if profiles.contains(&name.as_str()) {
                continue;
            }
            profiles.push(name);
            let options = self
                .profile(*id)
                .map(|profile| profile.settings.unattended())
                .unwrap_or_default();
            if !options.is_empty() {
                unattended.push((name.as_str(), options.join(", ")));
            }
        }
        Some(PendingView {
            name: pending.plan.name.as_deref(),
            tasks: pending.plan.tasks.len(),
            profiles,
            unattended,
            parallel: self.settings.team_parallel(),
            limit: self.settings.team_task_limit(),
            place: files::chat_place(pending.chat.0),
        })
    }

    /// O que a confirmação de cancelar diz: o número da execução e quantos
    /// agentes serão encerrados.
    pub fn team_cancel_view(&self, chat: ChatId) -> Option<(u32, usize)> {
        let team = self.teams.get(&chat)?;
        let open = team
            .run
            .tasks()
            .iter()
            .filter(|task| task.is_active() && task.agent.is_some())
            .count();
        Some((team.run.number, open))
    }

    /// O chat selecionado, para os comandos da equipe.
    fn team_chat(&self) -> Result<(ChatId, PathBuf), String> {
        let chat = self.selected_chat().ok_or_else(|| {
            crate::tr!(
                "select a chat: the team plan belongs to the chat",
                "selecione um chat: o plano de equipe é do chat"
            )
            .to_string()
        })?;
        let dir = chat.work_dir().to_path_buf();
        if !dir.is_dir() {
            return Err(crate::trf!(
                "the chat's working directory no longer exists: {}",
                "o diretório de trabalho do chat não existe mais: {}",
                crate::config::display_path(&dir)
            ));
        }
        Ok((chat.id(), dir))
    }

    /// Quem pode fazer as tarefas de um plano do chat: as roles da equipe do
    /// projeto, se ela está ligada, ou os perfis que existem.
    fn team_roster(&self, chat: ChatId) -> Result<Roster, String> {
        let session = self.chat(chat).map(|chat| chat.session());
        let team = session.and_then(|session| self.project_teams.get(&session));
        if let Some(team) = team {
            let team = team.as_ref().map_err(Clone::clone)?;
            let about = |role: &str| {
                self.role_called(role)
                    .map_or(String::new(), |role| role.summary().to_string())
            };
            return Ok(Roster::Roles(
                team.list
                    .iter()
                    .map(|member| (member.role.clone(), about(&member.role)))
                    .collect(),
            ));
        }
        Ok(Roster::Profiles(
            self.profiles
                .iter()
                .map(|profile| (profile.settings.name.clone(), profile.settings.role.clone()))
                .collect(),
        ))
    }

    /// Quem faz a tarefa: o perfil, e como ele é chamado no plano. Uma
    /// tarefa que cita uma role vai para o agente que a tem na equipe do
    /// projeto — ou para o perfil que ela citar junto.
    fn team_worker(&self, chat: ChatId, task: &TaskSpec) -> Result<Worker<'_>, String> {
        let Some(role) = &task.role else {
            let profile = self.team_profile(&task.profile)?;
            return Ok(Worker {
                profile,
                name: profile.settings.name.clone(),
                role: None,
            });
        };
        let session = self.chat(chat).map(|chat| chat.session());
        let team = session
            .and_then(|session| self.project_teams.get(&session))
            .ok_or_else(|| {
                crate::tr!(
                    "role only works with the project's team on (/team on)",
                    "role só vale com a equipe do projeto ligada (/team on)"
                )
                .to_string()
            })?
            .as_ref()
            .map_err(Clone::clone)?;
        let member = team.with_role(role).ok_or_else(|| {
            let known: Vec<&str> = team.list.iter().map(|m| m.role.as_str()).collect();
            crate::trf!(
                "the team has no role \"{}\" (roles: {})",
                "a equipe não tem a role \"{}\" (roles: {})",
                plain_line(role, 40),
                known.join(", ")
            )
        })?;
        let agent = match task.profile.as_str() {
            "" => &member.agent,
            named => named,
        };
        let profile = self.team_profile(agent)?;
        Ok(Worker {
            profile,
            name: format!("{} ({})", member.role, profile.settings.name),
            role: Some(member.role.clone()),
        })
    }

    /// O perfil de nome `name`, escrito exatamente (as maiúsculas não
    /// contam).
    fn team_profile(&self, name: &str) -> Result<&Profile, String> {
        let wanted = name.trim().to_lowercase();
        let mut found = self
            .profiles
            .iter()
            .filter(|profile| profile.settings.name.trim().to_lowercase() == wanted);
        match (found.next(), found.next()) {
            (Some(profile), None) => Ok(profile),
            (Some(_), Some(_)) => Err(crate::trf!(
                "there is more than one profile named \"{}\"",
                "há mais de um perfil chamado \"{}\"",
                plain_line(name, 40)
            )),
            (None, _) => {
                // Quem errou o nome precisa ver os que existem.
                let mut known: Vec<String> = self
                    .profiles
                    .iter()
                    .take(8)
                    .map(|profile| plain_line(&profile.settings.name, 30))
                    .collect();
                if self.profiles.len() > known.len() {
                    known.push("…".to_string());
                }
                Err(crate::trf!(
                    "no profile named \"{}\" (profiles: {})",
                    "nenhum perfil chamado \"{}\" (perfis: {})",
                    plain_line(name, 40),
                    known.join(", ")
                ))
            }
        }
    }

    /// Por que o perfil não pode fazer uma tarefa agora, se não pode: o CLI
    /// dele não está instalado, ou ele dispensa as confirmações do agente e
    /// a configuração não aceita isso em um plano.
    fn team_profile_obstacle(&self, profile: &Profile) -> Option<String> {
        let settings = &profile.settings;
        let (path, home) = (self.agent_search_path(), std::env::var_os("HOME"));
        if let Err(reason) = settings.resolve_executable(path.as_deref(), home.as_deref()) {
            return Some(crate::trf!(
                "profile {} is unavailable: {reason}",
                "o perfil {} está indisponível: {reason}",
                settings.name
            ));
        }
        let unattended = settings.unattended();
        if !unattended.is_empty() && !self.settings.team_unattended() {
            return Some(crate::trf!(
                "profile {} skips agent confirmations ({}): a plan only uses it with team.unattended on (/settings)",
                "o perfil {} dispensa confirmações do agente ({}): um plano só o usa com \
                 team.unattended ligado (/settings)",
                settings.name,
                unattended.join(", ")
            ));
        }
        None
    }

    /// Lê e confere o plano do chat: o arquivo, as tarefas e os perfis.
    fn team_plan_state(&self, chat: ChatId, work_dir: &std::path::Path) -> PlanState {
        let text = match files::read_plan(work_dir, chat.0) {
            Ok(Some(text)) => text,
            Ok(None) => return PlanState::Missing,
            Err(error) => return PlanState::Unreadable(error.to_string()),
        };
        let mut plan = match plan::parse(&text) {
            Ok(plan) => plan,
            Err(problems) => return PlanState::Invalid(problems),
        };
        // O mesmo problema em várias tarefas é dito uma vez, com todas elas.
        let mut found: Vec<(String, Vec<&str>)> = Vec::new();
        let mut profiles = Vec::new();
        let mut roles = Vec::new();
        for task in &plan.tasks {
            let problem = match self.team_worker(chat, task) {
                Ok(worker) => {
                    profiles.push((worker.profile.id, worker.name));
                    roles.push(worker.role);
                    self.team_profile_obstacle(worker.profile)
                }
                Err(error) => Some(error),
            };
            if let Some(problem) = problem {
                match found.iter_mut().find(|(known, _)| *known == problem) {
                    Some((_, tasks)) => tasks.push(&task.id),
                    None => found.push((problem, vec![&task.id])),
                }
            }
        }
        let problems: Vec<String> = found
            .into_iter()
            .map(|(problem, tasks)| match tasks.as_slice() {
                [one] => crate::trf!("task {one}: {problem}", "tarefa {one}: {problem}"),
                many => crate::trf!(
                    "tasks {}: {problem}",
                    "tarefas {}: {problem}",
                    many.join(", ")
                ),
            })
            .collect();
        if problems.is_empty() {
            // Dali em diante a role tem o nome que a equipe lhe dá: é ele que
            // leva ao prompt no projeto.
            for (task, role) in plan.tasks.iter_mut().zip(roles) {
                task.role = role;
            }
            PlanState::Ready {
                text,
                plan,
                profiles,
            }
        } else {
            PlanState::Invalid(problems)
        }
    }

    // -- /team ---------------------------------------------------------------------

    /// `/team`: o plano do chat e a execução dele, se houver.
    pub(super) fn show_team(&mut self) -> Result<(), String> {
        let (chat, _) = self.team_chat()?;
        let lines = self.team_lines(chat);
        self.show_info(
            crate::trf!("Team — chat {chat:02}", "Equipe — chat {chat:02}"),
            lines,
        );
        if let Overlay::Info(info) = &mut self.overlay {
            info.team_of = Some(chat);
        }
        Ok(())
    }

    /// Refaz a janela da equipe, se é ela que está aberta: o andamento
    /// muda sem o usuário pedir.
    pub(super) fn team_refresh_window(&mut self) -> bool {
        let Overlay::Info(info) = &self.overlay else {
            return false;
        };
        let Some(chat) = info.team_of else {
            return false;
        };
        let lines = self.team_lines(chat);
        let Overlay::Info(info) = &mut self.overlay else {
            return false;
        };
        if info.lines == lines {
            return false;
        }
        info.scroll = info.scroll.min(lines.len().saturating_sub(1));
        info.lines = lines;
        true
    }

    fn team_lines(&self, chat: ChatId) -> Vec<InfoLine> {
        let mut lines = Vec::new();
        let work_dir = self.chat(chat).map(|chat| chat.work_dir().to_path_buf());

        if let Some(team) = self.teams.get(&chat) {
            let run = &team.run;
            lines.push(InfoLine::Heading(match &run.name {
                Some(name) => crate::trf!(
                    "Run {} — {}",
                    "Execução {} — {}",
                    run.number,
                    plain_line(name, 50)
                ),
                None => crate::trf!("Run {}", "Execução {}", run.number),
            }));
            lines.push(row(crate::tr!("Status", "Situação"), text::run_text(run)));
            lines.push(row(
                crate::tr!("Duration", "Duração"),
                text::duration_text(run.elapsed(Instant::now())),
            ));
            for (index, task) in run.tasks().iter().enumerate() {
                let line = row(format!("  {}", task.spec.id), text::phase_text(run, index));
                lines.push(match task.phase {
                    Phase::Pending => muted_like(line),
                    _ => line,
                });
                let mut about = vec![team.profiles[index].1.clone()];
                if let Some(tab) = task
                    .agent
                    .and_then(|agent| self.tab_label(TerminalId(agent.0)))
                {
                    about.push(crate::trf!("tab {tab}", "aba {tab}"));
                }
                if task.attempts > 0 {
                    about.push(crate::trf!(
                        "work {}",
                        "trabalho {}",
                        text::duration_text(task.worked())
                    ));
                }
                if task.attempts > 1 {
                    about.push(crate::trf!("attempt {}", "{}ª tentativa", task.attempts));
                }
                note(&mut lines, &about.join(" · "));
            }
            lines.push(row(
                crate::tr!("Results", "Resultados"),
                files::run_place(chat.0, run.number),
            ));
            match &team.report {
                Some(Ok(place)) => {
                    lines.push(row(crate::tr!("Report", "Relatório"), place.clone()))
                }
                Some(Err(why)) => lines.push(muted(
                    crate::tr!("Report", "Relatório"),
                    crate::trf!("not saved: {why}", "não gravado: {why}"),
                )),
                None => {}
            }
            if run.is_live() {
                let hint = if run.is_stalled() {
                    crate::tr!(
                        "Nothing moves without you: /team retry <task> opens another agent for the failed one, /team done <task> marks it as done, /team cancel ends it.",
                        "Nada anda sem você: /team retry <tarefa> abre outro agente para a que \
                     falhou, /team done <tarefa> a dá por concluída, /team cancel encerra."
                    )
                } else if run.held_count() > 0 {
                    crate::tr!(
                        "A task waiting for you is resolved in its agent's terminal (a takes you there). CLT does not answer approval requests.",
                        "Uma tarefa que espera você se resolve no terminal do agente dela (a leva \
                     até lá). O CLT não responde a pedidos de aprovação."
                    )
                } else {
                    crate::tr!(
                        "Each agent gets the request when it reports being ready, and the task ends when it writes the result file and stops.",
                        "Cada agente recebe o pedido quando informa que está pronto, e a tarefa \
                     termina quando ele escreve o arquivo de resultado e para."
                    )
                };
                paragraph(&mut lines, hint);
            }
            lines.push(InfoLine::Blank);
        }

        if let Some(session) = self.chat(chat).map(|chat| chat.session()) {
            lines.extend(self.team_member_lines(session));
            lines.extend(self.flow_lines(chat));
        }
        lines.push(InfoLine::Heading(crate::tr!("Plan", "Plano").to_string()));
        lines.push(row(
            crate::tr!("File", "Arquivo"),
            files::plan_place(chat.0),
        ));
        match work_dir {
            None => lines.push(muted(
                crate::tr!("Status", "Situação"),
                crate::tr!("the chat no longer exists", "o chat não existe mais"),
            )),
            Some(dir) => match self.team_plan_state(chat, &dir) {
                PlanState::Missing => {
                    lines.push(muted(
                        crate::tr!("Status", "Situação"),
                        crate::tr!("does not exist yet", "ainda não existe"),
                    ));
                    paragraph(
                        &mut lines,
                        crate::tr!(
                            "/team init creates the file with a template for you to fill in; /team plan <goal> prepares the request for an agent to write it.",
                            "/team init cria o arquivo com um modelo para você preencher; \
                         /team plan <objetivo> prepara o pedido para um agente escrevê-lo."
                        ),
                    );
                }
                PlanState::Unreadable(why) => {
                    lines.push(muted(crate::tr!("Status", "Situação"), why))
                }
                PlanState::Invalid(problems) => {
                    lines.push(muted(
                        crate::tr!("Status", "Situação"),
                        match problems.len() {
                            1 => crate::tr!(
                                "1 problem: cannot be run",
                                "1 problema: não pode ser executado"
                            )
                            .to_string(),
                            count => crate::trf!(
                                "{count} problems: cannot be run",
                                "{count} problemas: não pode ser executado"
                            ),
                        },
                    ));
                    for problem in &problems {
                        note(&mut lines, &format!("· {problem}"));
                    }
                }
                PlanState::Ready { plan, profiles, .. } => {
                    lines.push(row(
                        crate::tr!("Status", "Situação"),
                        match plan.tasks.len() {
                            1 => crate::tr!("ready: 1 task", "pronto: 1 tarefa").to_string(),
                            count => crate::trf!("ready: {count} tasks", "pronto: {count} tarefas"),
                        },
                    ));
                    if let Some(name) = &plan.name {
                        lines.push(row(crate::tr!("Name", "Nome"), plain_line(name, 60)));
                    }
                    for (index, task) in plan.tasks.iter().enumerate() {
                        let needs: Vec<&str> = task
                            .needs
                            .iter()
                            .map(|&need| plan.tasks[need].id.as_str())
                            .collect();
                        let after = if needs.is_empty() {
                            String::new()
                        } else {
                            crate::trf!(" · after {}", " · depois de {}", needs.join(", "))
                        };
                        lines.push(row(
                            format!("  {}", task.id),
                            format!("{}{after}", profiles[index].1),
                        ));
                        note(&mut lines, &plain_line(&task.prompt, 140));
                    }
                }
            },
        }

        lines.push(InfoLine::Blank);
        lines.push(InfoLine::Heading(
            crate::tr!("Limits", "Limites").to_string(),
        ));
        for key in [Key::TeamParallel, Key::TeamTaskMinutes, Key::TeamUnattended] {
            let spec = key.spec();
            let (value, source) = self.settings.value(key);
            lines.push(row(
                spec.name,
                format!("{} · {}", spec.shown(value), source.label()),
            ));
        }
        note(
            &mut lines,
            &crate::trf!(
                "Fixed: up to {} tasks per plan; each request is sent once; up to {} attempts per task, and only when you ask.",
                "Fixos: até {} tarefas por plano; cada pedido é enviado uma vez; até {} \
                 tentativas por tarefa, e só a seu pedido.",
                plan::MAX_TASKS,
                crate::team::run::MAX_ATTEMPTS
            ),
        );

        lines.push(InfoLine::Blank);
        lines.push(InfoLine::Heading(
            crate::tr!("Commands", "Comandos").to_string(),
        ));
        for (syntax, what) in [
            (
                "/team on, /team off",
                crate::tr!(
                    "this project's team; without one, by profile",
                    "a equipe deste projeto; sem ela, por perfil"
                ),
            ),
            (
                "/team init",
                crate::tr!(
                    "creates the plan file, with a template",
                    "cria o arquivo do plano, com um modelo"
                ),
            ),
            (
                crate::tr!("/team plan <goal>", "/team plan <objetivo>"),
                crate::tr!(
                    "asks an agent for the plan (you send it)",
                    "pede o plano a um agente (você envia)"
                ),
            ),
            (
                "/team run",
                crate::tr!(
                    "checks the plan and, once confirmed, starts",
                    "confere o plano e, confirmado, inicia"
                ),
            ),
            (
                "/team cancel",
                crate::tr!(
                    "ends the run and its agents",
                    "encerra a execução e os agentes dela"
                ),
            ),
            (
                crate::tr!("/team done <task>", "/team done <tarefa>"),
                crate::tr!("marks the task as done", "dá a tarefa por concluída"),
            ),
            (
                crate::tr!("/team retry <task>", "/team retry <tarefa>"),
                crate::tr!(
                    "another agent for the failed one",
                    "outro agente para a que falhou"
                ),
            ),
        ] {
            lines.push(row(syntax, what));
        }
        paragraph(
            &mut lines,
            crate::tr!(
                "Each task opens an agent of the given profile, in a tab of this chat; you can use any of them at any time. Each agent's permissions are those of its profile: CLT adds none and approves nothing for you.",
                "Cada tarefa abre um agente do perfil indicado, em uma aba deste chat; você pode \
             usar qualquer uma delas a qualquer momento. As permissões de cada agente são as \
             do perfil dele: o CLT não acrescenta nenhuma e não aprova nada por você."
            ),
        );
        lines
    }

    /// `/team init`: cria o arquivo do plano do chat, com um modelo.
    pub(super) fn team_init(&mut self) -> Result<(), String> {
        let (chat, dir) = self.team_chat()?;
        let template = text::plan_template(&self.team_roster(chat)?);
        let (_, created) =
            files::init_plan(&dir, chat.0, &template).map_err(|error| error.to_string())?;
        let place = files::plan_place(chat.0);
        self.notify(
            if created {
                crate::trf!(
                    "plan created in {place}: fill in the tasks and check with /team",
                    "plano criado em {place}: preencha as tarefas e confira com /team"
                )
            } else {
                crate::trf!(
                    "the plan already exists in {place}: nothing was changed",
                    "o plano já existe em {place}: nada foi alterado"
                )
            },
            NoticeLevel::Info,
        );
        Ok(())
    }

    /// `/team plan <objetivo>`: põe na área de entrada o pedido para um
    /// agente escrever o plano. Quem envia, confere e inicia é o usuário.
    pub(super) fn team_plan(&mut self, goal: &str) -> Result<(), String> {
        let (chat, _) = self.team_chat()?;
        if goal.trim().is_empty() {
            return Err(crate::tr!(
                "state the goal: /team plan <what the team should do>",
                "diga o objetivo: /team plan <o que a equipe deve fazer>"
            )
            .to_string());
        }
        let roster = self.team_roster(chat)?;
        if self.profiles.is_empty() {
            return Err(crate::tr!(
                "there are no agent profiles: create one (/create-agent) before planning",
                "não há perfis de agente: crie um (/create-agent) antes de planejar"
            )
            .to_string());
        }
        let request = text::plan_request(chat.0, goal, &roster);
        self.offer_in_prompt(&request)?;
        self.notify(
            crate::tr!("planning request in the prompt: review and send it to an agent; then /team shows the plan", "pedido de planejamento no prompt: revise e envie a um agente; depois, /team \
             mostra o plano"),
            NoticeLevel::Info,
        );
        Ok(())
    }

    /// `/team run`: confere o plano e pede a confirmação. Nada é aberto
    /// antes do "sim".
    pub(super) fn team_request_run(&mut self) -> Result<(), String> {
        let (chat, dir) = self.team_chat()?;
        if self.team_is_live(chat) {
            return Err(crate::tr!(
                "this chat already has a plan running: /team shows it, /team cancel ends it",
                "este chat já tem um plano em execução: /team mostra, /team cancel encerra"
            )
            .to_string());
        }
        match self.team_plan_state(chat, &dir) {
            PlanState::Missing => Err(crate::trf!(
                "this chat has no plan: /team init creates {}",
                "este chat não tem plano: /team init cria {}",
                files::plan_place(chat.0)
            )),
            PlanState::Unreadable(why) => Err(why),
            PlanState::Invalid(problems) => Err(match problems.len() {
                1 => crate::trf!(
                    "the plan cannot be run: {}",
                    "o plano não pode ser executado: {}",
                    problems[0]
                ),
                count => crate::trf!(
                    "the plan has {count} problems (/team shows them all): {}",
                    "o plano tem {count} problemas (/team mostra todos): {}",
                    problems[0]
                ),
            }),
            PlanState::Ready {
                text,
                plan,
                profiles,
            } => {
                self.pending_team = Some(PendingTeam {
                    chat,
                    text,
                    plan,
                    profiles,
                });
                self.set_overlay(Overlay::Confirm(Confirm::TeamRun(chat)));
                Ok(())
            }
        }
    }

    /// `/team run`, confirmado: cria a pasta da execução e começa.
    pub(super) fn team_run(&mut self, chat: ChatId) -> Result<(), String> {
        let Some(pending) = self
            .pending_team
            .take()
            .filter(|pending| pending.chat == chat)
        else {
            return Ok(());
        };
        if self.team_is_live(chat) {
            return Err(crate::tr!(
                "this chat already has a plan running",
                "este chat já tem um plano em execução"
            )
            .to_string());
        }
        let work_dir = self
            .chat(chat)
            .map(|chat| chat.work_dir().to_path_buf())
            .ok_or_else(|| {
                crate::tr!(
                    "the plan's chat no longer exists",
                    "o chat do plano não existe mais"
                )
                .to_string()
            })?;
        let number =
            files::new_run(&work_dir, chat.0, &pending.text).map_err(|error| error.to_string())?;
        let now = Instant::now();
        let count = pending.plan.tasks.len();
        let run = Run::new(
            number,
            pending.plan,
            self.settings.team_parallel(),
            self.settings.team_task_limit(),
            now,
        );
        tracing::info!(
            chat = chat.0,
            run = number,
            tasks = count,
            "plano de equipe iniciado"
        );
        self.teams.insert(
            chat,
            Team {
                run,
                work_dir,
                profiles: pending.profiles,
                report: None,
                sent: vec![None; count],
            },
        );
        self.notify(
            crate::trf!(
                "plan started: {} — /team follows it",
                "plano iniciado: {} — /team acompanha",
                match count {
                    1 => crate::tr!("1 task", "1 tarefa").to_string(),
                    count => crate::trf!("{count} tasks", "{count} tarefas"),
                }
            ),
            NoticeLevel::Info,
        );
        self.team_step_chat(chat, now);
        self.team_wake = Some(now + TEAM_TICK);
        Ok(())
    }

    /// A confirmação de `/team run` foi negada: o plano à espera some.
    pub(super) fn team_forget_pending(&mut self) {
        self.pending_team = None;
    }

    /// `/team cancel`: pede a confirmação.
    pub(super) fn team_request_cancel(&mut self) -> Result<(), String> {
        let (chat, _) = self.team_chat()?;
        if !self.team_is_live(chat) && self.flow_pause(chat) {
            return Ok(());
        }
        if !self.team_is_live(chat) {
            return Err(crate::tr!(
                "nobody is working in this chat",
                "ninguém está trabalhando neste chat"
            )
            .to_string());
        }
        self.set_overlay(Overlay::Confirm(Confirm::TeamCancel(chat)));
        Ok(())
    }

    /// `/team cancel`, confirmado: nada mais é aberto nem enviado, e os
    /// agentes das tarefas em andamento são encerrados. As abas ficam.
    pub(super) fn team_cancel(&mut self, chat: ChatId) {
        let Some(mut team) = self.teams.remove(&chat) else {
            return;
        };
        let now = Instant::now();
        let steps = team.run.cancel(now);
        for step in steps {
            if let Step::Stop(index) = step {
                self.team_stop(&team, index);
            }
        }
        if team.run.ended() == Some(End::Cancelled) && team.report.is_none() {
            self.team_write_report(chat, &mut team, now);
            self.notify(
                crate::trf!(
                    "plan cancelled: {} of {} tasks done",
                    "plano cancelado: {} de {} tarefas concluídas",
                    team.run.done_count(),
                    team.run.tasks().len()
                ),
                NoticeLevel::Info,
            );
        }
        self.teams.insert(chat, team);
        self.team_refresh_window();
    }

    /// A tarefa `id` da execução em andamento no chat selecionado.
    fn team_live_task(&self, id: &str) -> Result<(ChatId, usize), String> {
        let (chat, _) = self.team_chat()?;
        let team = self
            .teams
            .get(&chat)
            .filter(|team| team.run.is_live())
            .ok_or_else(|| {
                crate::tr!(
                    "this chat has no plan running",
                    "este chat não tem um plano em execução"
                )
                .to_string()
            })?;
        if id.trim().is_empty() {
            let ids: Vec<&str> = team
                .run
                .tasks()
                .iter()
                .map(|task| task.spec.id.as_str())
                .collect();
            return Err(crate::trf!(
                "say which task: {}",
                "diga qual tarefa: {}",
                ids.join(", ")
            ));
        }
        let index = team.run.position(id).ok_or_else(|| {
            crate::trf!(
                "the plan has no task named \"{}\"",
                "o plano não tem uma tarefa chamada \"{}\"",
                plain_line(id, 40)
            )
        })?;
        Ok((chat, index))
    }

    /// `/team done <tarefa>`: o usuário dá a tarefa por concluída.
    pub(super) fn team_done(&mut self, id: &str) -> Result<(), String> {
        let (chat, index) = self.team_live_task(id)?;
        let Some(team) = self.teams.get_mut(&chat) else {
            return Ok(());
        };
        team.run.mark_done(index)?;
        let name = team.run.tasks()[index].spec.id.clone();
        self.notify(
            crate::trf!(
                "plan: task {name} marked as done by you",
                "plano: tarefa {name} dada por concluída por você"
            ),
            NoticeLevel::Info,
        );
        self.team_step_chat(chat, Instant::now());
        self.team_wake.get_or_insert_with(Instant::now);
        Ok(())
    }

    /// `/team retry <tarefa>`: outro agente para uma tarefa que falhou.
    pub(super) fn team_retry(&mut self, id: &str) -> Result<(), String> {
        let (chat, index) = self.team_live_task(id)?;
        let Some(team) = self.teams.get_mut(&chat) else {
            return Ok(());
        };
        team.run.retry(index)?;
        let name = team.run.tasks()[index].spec.id.clone();
        self.notify(
            crate::trf!(
                "plan: task {name} goes back to the queue",
                "plano: tarefa {name} volta para a fila"
            ),
            NoticeLevel::Info,
        );
        self.team_step_chat(chat, Instant::now());
        self.team_wake.get_or_insert_with(Instant::now);
        Ok(())
    }

    // -- o agendador -------------------------------------------------------------------

    /// Quando o agendador deve conferir as tarefas de novo. `None`: nenhuma
    /// execução tem agente aberto, e não há o que conferir.
    pub fn team_due(&self) -> Option<Instant> {
        let watching = self
            .teams
            .values()
            .any(|team| team.run.is_live() && team.run.tasks().iter().any(Task::is_active));
        watching.then(|| self.team_wake.unwrap_or_else(Instant::now))
    }

    /// A hora marcada chegou: um passo de cada execução em andamento.
    /// Devolve se a tela mudou.
    pub fn team_tick(&mut self) -> bool {
        let now = Instant::now();
        self.team_wake = Some(now + TEAM_TICK);
        self.team_step(now)
    }

    /// Um passo de cada execução em andamento.
    pub(super) fn team_step(&mut self, now: Instant) -> bool {
        let live: Vec<ChatId> = self
            .teams
            .iter()
            .filter(|(_, team)| team.run.is_live())
            .map(|(chat, _)| *chat)
            .collect();
        let mut changed = false;
        for chat in live {
            changed |= self.team_step_chat(chat, now);
        }
        changed
    }

    /// Um passo da execução do chat: observa, decide e faz. Devolve se
    /// algo mudou na tela.
    fn team_step_chat(&mut self, chat: ChatId, now: Instant) -> bool {
        // A execução sai do mapa enquanto o passo é dado: o que ela pede
        // (abrir abas, enviar pedidos) mexe no resto da aplicação.
        let Some(mut team) = self.teams.remove(&chat) else {
            return false;
        };
        let (work_dir, number) = (team.work_dir.clone(), team.run.number);
        let mut changed = false;
        // Uma abertura ou um envio que falha muda o que o agendador pode
        // fazer (abrir a tarefa seguinte, dar a execução por parada): o
        // passo é repetido. Cada tarefa falha assim no máximo uma vez por
        // tentativa, e as tentativas só voltam a pedido do usuário.
        for _ in 0..=team.run.tasks().len() {
            let sent = team.sent.clone();
            let steps = team.run.advance(now, &mut |index, task| Seen {
                agent: self.team_agent_view(task),
                result: match task.phase {
                    Phase::Running => files::result_view(&work_dir, chat.0, number, &task.spec.id),
                    _ => ResultView::Missing,
                },
                fresh: self.team_reacted(task, sent.get(index).copied().flatten()),
            });
            changed |= !steps.is_empty();
            if !self.team_do(chat, &mut team, steps, now) {
                break;
            }
        }
        self.teams.insert(chat, team);
        changed |= self.team_refresh_window();
        changed
    }

    /// Faz o que o agendador pediu. Devolve `true` se uma abertura ou um
    /// envio falhou: o agendador precisa de outro passo.
    fn team_do(&mut self, chat: ChatId, team: &mut Team, steps: Vec<Step>, now: Instant) -> bool {
        let number = team.run.number;
        let mut again = false;
        for step in steps {
            match step {
                Step::Open(index) => again |= !self.team_open(chat, team, index),
                Step::Send(index) => again |= !self.team_send(chat, team, index),
                Step::Stop(index) => self.team_stop(team, index),
                Step::Done(index) => {
                    let run = &team.run;
                    self.notify(
                        crate::trf!(
                            "plan: task {} done ({} of {})",
                            "plano: tarefa {} concluída ({} de {})",
                            run.tasks()[index].spec.id,
                            run.done_count(),
                            run.tasks().len()
                        ),
                        NoticeLevel::Info,
                    );
                }
                Step::Failed(index) => {
                    let task = &team.run.tasks()[index];
                    tracing::warn!(
                        chat = chat.0,
                        run = number,
                        task = %task.spec.id,
                        phase = ?task.phase,
                        "tarefa do plano falhou"
                    );
                    self.notify(
                        crate::trf!(
                            "plan: task {} {} — /team shows it",
                            "plano: tarefa {} {} — /team mostra",
                            task.spec.id,
                            text::phase_text(&team.run, index)
                        ),
                        NoticeLevel::Error,
                    );
                }
                Step::Held(index) => {
                    let task = &team.run.tasks()[index];
                    // Um pedido de aprovação ou de resposta já é anunciado
                    // pelo estado do agente; aqui, o que só a equipe sabe.
                    if let Some(hold) = task.hold
                        && !matches!(hold, Hold::User(_))
                    {
                        let tab = task
                            .agent
                            .and_then(|agent| self.tab_label(TerminalId(agent.0)))
                            .unwrap_or(crate::tr!("the agent", "o agente"))
                            .to_string();
                        self.notify(
                            crate::trf!(
                                "plan: task {} is waiting for you — {} (tab {tab})",
                                "plano: tarefa {} espera você — {} (aba {tab})",
                                task.spec.id,
                                hold.describe()
                            ),
                            NoticeLevel::Attention,
                        );
                    }
                }
                Step::Finished => {
                    self.team_write_report(chat, team, now);
                    let place = match &team.report {
                        Some(Ok(place)) => crate::trf!("report in {place}", "relatório em {place}"),
                        _ => crate::tr!(
                            "the report could not be saved (/team says why)",
                            "o relatório não pôde ser gravado (/team diz por quê)"
                        )
                        .to_string(),
                    };
                    self.notify(
                        crate::trf!(
                            "plan finished: {} tasks in {} — {place}",
                            "plano concluído: {} tarefas em {} — {place}",
                            team.run.tasks().len(),
                            text::duration_text(team.run.elapsed(now))
                        ),
                        NoticeLevel::Info,
                    );
                }
                Step::Stalled => {
                    let failed: Vec<&str> = team
                        .run
                        .tasks()
                        .iter()
                        .filter(|task| matches!(task.phase, Phase::Failed(_)))
                        .map(|task| task.spec.id.as_str())
                        .collect();
                    self.notify(
                        crate::trf!(
                            "plan stalled: {} — /team retry, /team done or /team cancel",
                            "plano parado: {} — /team retry, /team done ou /team cancel",
                            match failed.as_slice() {
                                [one] => crate::trf!("task {one} failed", "a tarefa {one} falhou"),
                                many => crate::trf!(
                                    "tasks {} failed",
                                    "as tarefas {} falharam",
                                    many.join(", ")
                                ),
                            }
                        ),
                        NoticeLevel::Attention,
                    );
                }
            }
        }
        again
    }

    /// Avisa de uma tarefa que falhou sem o agendador ter visto: ao abrir
    /// o agente ou ao enviar o pedido.
    fn team_failed_notice(&mut self, chat: ChatId, team: &Team, index: usize) {
        let task = &team.run.tasks()[index];
        tracing::warn!(
            chat = chat.0,
            run = team.run.number,
            task = %task.spec.id,
            phase = ?task.phase,
            detail = ?task.detail,
            "tarefa do plano falhou"
        );
        self.notify(
            crate::trf!(
                "plan: task {} {} — /team shows it",
                "plano: tarefa {} {} — /team mostra",
                task.spec.id,
                text::phase_text(&team.run, index)
            ),
            NoticeLevel::Error,
        );
    }

    /// O que se observa do agente de uma tarefa.
    fn team_agent_view(&self, task: &Task) -> AgentView {
        let Some(id) = task.agent.map(|agent| TerminalId(agent.0)) else {
            return AgentView::Gone;
        };
        let Some((_, tab)) = self.find_tab(id) else {
            return AgentView::Gone;
        };
        let Some(terminal) = self
            .manager
            .get(id)
            .filter(|terminal| terminal.is_running())
        else {
            return AgentView::Exited;
        };
        // O estado "de trabalho": o que o agente disse, tenha o usuário
        // visto ou não. Olhar a aba não põe o agente em repouso.
        match self.work_state(tab) {
            AgentState::Stopped => AgentView::Exited,
            // O pedido tem várias linhas. Sem colagem delimitada, cada
            // quebra de linha sairia como um Enter, sem a guarda que
            // confere a tela antes dele: o agente ainda não está pronto.
            AgentState::Idle | AgentState::Completed
                if task.phase == Phase::Opening && !terminal.input_modes().bracketed_paste =>
            {
                AgentView::Alive(AgentState::Starting)
            }
            state => AgentView::Alive(state),
        }
    }

    /// O agente da tarefa informou o estado depois de receber o pedido: o
    /// Enter do pedido saiu e, depois dele, o agente disse algo. Antes
    /// disso, o "repouso" que se lê dele é o de antes do pedido.
    fn team_reacted(&self, task: &Task, sent: Option<Sent>) -> bool {
        let terminal = task
            .agent
            .and_then(|agent| self.manager.get(TerminalId(agent.0)));
        let (Some(terminal), Some(sent)) = (terminal, sent) else {
            return false;
        };
        let changes = terminal.status_changes();
        match sent.held_at {
            // O Enter ficou para o usuário: vale o que veio depois.
            Some(mark) => changes > mark,
            None => {
                let (seq, mark) = terminal.delivered();
                seq >= sent.seq && changes > mark
            }
        }
    }

    /// Abre o agente da tarefa `index`, ao fundo, na aba dele. Devolve se
    /// abriu.
    fn team_open(&mut self, chat: ChatId, team: &mut Team, index: usize) -> bool {
        if let Some(sent) = team.sent.get_mut(index) {
            *sent = None;
        }
        let role = team.run.tasks()[index].spec.role.clone();
        let opened = self.team_launch(chat, team.profiles[index].0, role);
        match opened {
            Ok(id) => {
                team.run.opened(index, AgentRef(id.0));
                true
            }
            Err(why) => {
                team.run.open_failed(index, why);
                self.team_failed_notice(chat, team, index);
                false
            }
        }
    }

    fn team_launch(
        &mut self,
        chat: ChatId,
        profile: ProfileId,
        role: Option<String>,
    ) -> Result<TerminalId, String> {
        let at = self
            .chats
            .iter()
            .position(|known| known.id() == chat)
            .ok_or_else(|| {
                crate::tr!("the chat no longer exists", "o chat não existe mais").to_string()
            })?;
        // O perfil é lido de novo: pode ter mudado desde a confirmação.
        let profile = self.profile(profile).cloned().ok_or_else(|| {
            crate::tr!("the profile was removed", "o perfil foi removido").to_string()
        })?;
        if let Some(obstacle) = self.team_profile_obstacle(&profile) {
            return Err(obstacle);
        }
        // Os planos de equipe conduzem os agentes pelo terminal, seja qual
        // for a interface do perfil.
        let mut profile = profile;
        profile.settings.interface = crate::agents::Interface::Terminal;
        if let Some(role) = role {
            profile.settings.role = role;
        }
        self.launch_profile(at, &profile, LaunchMode::New, false)
    }

    /// Entrega o pedido da tarefa `index` ao agente dela. Devolve se o
    /// terminal aceitou o pedido.
    fn team_send(&mut self, chat: ChatId, team: &mut Team, index: usize) -> bool {
        let request = text::task_prompt(&team.run, chat.0, index);
        let terminal = team.run.tasks()[index]
            .agent
            .and_then(|agent| self.manager.get(TerminalId(agent.0)))
            .filter(|terminal| terminal.is_running());
        // O que já estiver no lugar do resultado não foi escrito por quem
        // vai receber o pedido agora (é de uma tentativa anterior, ou de
        // outro agente): sai do caminho, sem ser apagado. Sem isso a tarefa
        // seria dada por concluída com um resultado que não é dela.
        let id = team.run.tasks()[index].spec.id.clone();
        let aside = files::set_aside_result(&team.work_dir, chat.0, team.run.number, &id);
        // O mesmo caminho de um prompt digitado: o texto, a pausa, e o
        // Enter só se a tela do agente reagiu ao texto.
        let failure = match (aside, terminal) {
            (Err(error), _) => error.to_string(),
            (Ok(_), None) => crate::tr!(
                "the agent is no longer running",
                "o agente não está mais em execução"
            )
            .to_string(),
            (Ok(aside), Some(terminal)) => match terminal.submit(&request) {
                Ok(seq) => {
                    if let Some(sent) = team.sent.get_mut(index) {
                        *sent = Some(Sent { seq, held_at: None });
                    }
                    team.run.sent(index);
                    if let Some(name) = aside {
                        tracing::warn!(
                            chat = chat.0,
                            run = team.run.number,
                            task = %id,
                            aside = %name,
                            "havia algo no lugar do resultado antes do pedido"
                        );
                        self.notify(
                            crate::trf!("plan: task {id}: something was already where the result goes — kept as {name}", "plano: tarefa {id}: já havia algo no lugar do resultado — \
                                 guardado como {name}"
                            ),
                            NoticeLevel::Info,
                        );
                    }
                    return true;
                }
                Err(error) => error.to_string(),
            },
        };
        team.run.send_failed(index, failure);
        self.team_failed_notice(chat, team, index);
        false
    }

    /// Encerra o agente da tarefa `index`. A aba fica.
    fn team_stop(&mut self, team: &Team, index: usize) {
        if let Some(agent) = team.run.tasks()[index].agent {
            self.stop_agent(TerminalId(agent.0));
        }
    }

    /// O terminal segurou um pedido. Devolve `true` se o pedido era de uma
    /// tarefa: o aviso é o da equipe, não o de um prompt digitado.
    pub(super) fn team_prompt_held(&mut self, id: TerminalId, why: HeldPrompt, seq: u64) -> bool {
        let found = self.teams.iter().find_map(|(chat, team)| {
            let index = team.run.active_task_of(AgentRef(id.0))?;
            Some((*chat, index))
        });
        let Some((chat, index)) = found else {
            return false;
        };
        let changes = self
            .manager
            .get(id)
            .map_or(0, |terminal| terminal.status_changes());
        let Some(team) = self.teams.get_mut(&chat) else {
            return false;
        };
        // Só o pedido da tarefa: o usuário também escreve para o agente
        // dela, e um prompt dele que fique retido não muda a tarefa — nem
        // faz o pedido, que já chegou, ser enviado de novo.
        let ours = team.sent.get(index).copied().flatten();
        if team.run.tasks()[index].phase != Phase::Running || ours.map(|sent| sent.seq) != Some(seq)
        {
            return false;
        }
        let delivered = !matches!(why, HeldPrompt::NotSent);
        if delivered && let Some(Some(sent)) = team.sent.get_mut(index) {
            sent.held_at = Some(changes);
        }
        let alive = team.run.held(index, delivered);
        let name = team.run.tasks()[index].spec.id.clone();
        let tab = self
            .tab_label(id)
            .unwrap_or(crate::tr!("the agent", "o agente"))
            .to_string();
        let what = match (why, alive) {
            (_, false) => crate::tr!(
                "the request could not be delivered; the task failed",
                "o pedido não pôde ser entregue; a tarefa falhou"
            )
            .to_string(),
            (HeldPrompt::NotSent, true) => crate::trf!(
                "{tab} started waiting for you before the request — it will be sent when the agent is idle",
                "{tab} passou a esperar você antes do pedido — ele segue quando o agente \
                 ficar em repouso"
            ),
            (HeldPrompt::NoReaction, true) => crate::trf!(
                "{tab} did not react to the request text — Enter was not sent. Check the terminal",
                "{tab} não reagiu ao texto do pedido — o Enter não foi enviado. Veja o terminal"
            ),
            (HeldPrompt::AwaitingUser, true) => {
                crate::trf!(
                    "{tab} started waiting for you — the request was left written in it, without Enter",
                    "{tab} passou a esperar você — o pedido ficou escrito nele, sem o Enter"
                )
            }
        };
        self.notify(
            crate::trf!("plan: task {name}: {what}", "plano: tarefa {name}: {what}"),
            NoticeLevel::Error,
        );
        // A tarefa pode ter falhado, e a execução, parado.
        self.team_step_chat(chat, Instant::now());
        true
    }

    // -- o fim --------------------------------------------------------------------------

    /// Monta e grava o relatório da execução.
    fn team_write_report(&mut self, chat: ChatId, team: &mut Team, now: Instant) {
        let run = &team.run;
        let delivered: Vec<Delivered> = run
            .tasks()
            .iter()
            .map(|task| {
                // Só de quem recebeu o pedido: antes disso não há resultado
                // desta execução.
                if task.attempts == 0 {
                    return Delivered::Nothing;
                }
                match files::read_result(&team.work_dir, chat.0, run.number, &task.spec.id) {
                    Some((body, cut)) if !body.trim().is_empty() => Delivered::Text(body, cut),
                    _ => Delivered::Nothing,
                }
            })
            .collect();
        let profiles: Vec<String> = team.profiles.iter().map(|(_, name)| name.clone()).collect();
        let report = text::report(
            run,
            chat.0,
            &super::memory::today(),
            run.elapsed(now),
            &profiles,
            &delivered,
        );
        team.report = Some(
            files::write_report(&team.work_dir, chat.0, run.number, &report)
                .map(|_| {
                    format!(
                        "{}/{}",
                        files::run_place(chat.0, run.number),
                        files::REPORT_FILE
                    )
                })
                .map_err(|error: TeamError| {
                    tracing::warn!(%error, "relatório do plano não gravado");
                    error.to_string()
                }),
        );
    }

    /// O chat vai ser removido: a execução dele termina, com o relatório, e
    /// deixa de ser acompanhada. Os terminais são fechados por quem remove.
    pub(super) fn team_drop(&mut self, chat: ChatId) {
        let Some(mut team) = self.teams.remove(&chat) else {
            return;
        };
        if team.run.is_live() {
            let now = Instant::now();
            team.run.cancel(now);
            self.team_write_report(chat, &mut team, now);
        }
        if self
            .pending_team
            .as_ref()
            .is_some_and(|pending| pending.chat == chat)
        {
            self.pending_team = None;
        }
    }

    /// O CLT está fechando: as execuções em andamento terminam como estão,
    /// e o relatório de cada uma diz isso.
    pub(super) fn team_interrupt_all(&mut self) {
        let now = Instant::now();
        let live: Vec<ChatId> = self
            .teams
            .iter()
            .filter(|(_, team)| team.run.is_live())
            .map(|(chat, _)| *chat)
            .collect();
        for chat in live {
            if let Some(mut team) = self.teams.remove(&chat) {
                team.run.interrupt(now);
                self.team_write_report(chat, &mut team, now);
                self.teams.insert(chat, team);
            }
        }
    }
}

/// A mesma linha, apagada: o item ainda não começou.
fn muted_like(line: InfoLine) -> InfoLine {
    match line {
        InfoLine::Row { left, right, .. } => InfoLine::Row {
            left,
            right,
            muted: true,
        },
        other => other,
    }
}

/// As execuções de todos os chats.
pub(super) type Teams = HashMap<ChatId, Team>;
