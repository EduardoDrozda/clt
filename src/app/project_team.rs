//! A equipe de um projeto dentro da aplicação: a pergunta em um projeto novo,
//! a janela que a monta e o que muda nos agentes abertos com ela ligada.
//!
//! Quem faz parte e os prompts ficam no projeto ([`crate::team::members`]);
//! se a equipe está ligada é uma escolha de cada um, e fica no banco: um
//! repositório clonado não liga nada sozinho.

use std::collections::HashMap;

use super::form::Form;
use super::palette::InfoLine;
use super::prompt::EditOp;
use super::team_form::{Seat, TeamDraft, TeamForm};
use super::usage::{muted, note, paragraph, row};
use super::{App, Confirm, NoticeLevel, Overlay};
use crate::agents::Profile;
use crate::agents::profile::role_text;
use crate::roles::{Builtin, same_name};
use crate::sessions::{Session, SessionId, Timestamp};
use crate::team::members::{self, Members};
use crate::{tr, trf};

/// Quantos agentes são precisos para haver uma equipe.
pub const MIN_AGENTS: usize = 2;

/// As equipes ligadas, por projeto. `Err`: o que há no projeto não serve.
pub(super) type ProjectTeams = HashMap<SessionId, Result<Members, String>>;

fn load(session: &Session) -> Result<Members, String> {
    members::load(&session.project_dir)?.ok_or_else(|| {
        trf!(
            "{} no longer exists: /team on makes the team again",
            "{} não existe mais: /team on monta a equipe de novo",
            members::team_place()
        )
    })
}

/// As equipes que estavam ligadas da última vez.
pub(super) fn load_all(sessions: &[Session], on: &[SessionId]) -> ProjectTeams {
    sessions
        .iter()
        .filter(|session| on.contains(&session.id))
        .map(|session| (session.id, load(session)))
        .collect()
}

impl App {
    // -- consultas ------------------------------------------------------------

    /// Os agentes que podem trabalhar: os perfis com o CLI instalado.
    fn ready_agents(&self) -> Vec<String> {
        self.profiles
            .iter()
            .filter(|profile| self.profile_installed(profile))
            .map(|profile| profile.settings.name.clone())
            .collect()
    }

    /// Há agentes bastantes para uma equipe?
    pub fn enough_for_a_team(&self) -> bool {
        self.ready_agents().len() >= MIN_AGENTS
    }

    /// A equipe do projeto está ligada?
    pub fn team_is_on(&self, session: SessionId) -> bool {
        self.project_teams.contains_key(&session)
    }

    /// A equipe ligada no projeto, se o que há nele serve.
    pub fn project_team(&self, session: SessionId) -> Option<&Members> {
        self.project_teams.get(&session)?.as_ref().ok()
    }

    /// Lê de novo a equipe do projeto selecionado: o arquivo pode ter mudado
    /// fora do CLT.
    pub(super) fn reload_team(&mut self) {
        let Some(session) = self.selected_session().cloned() else {
            return;
        };
        if let Some(team) = self.project_teams.get_mut(&session.id) {
            *team = load(&session);
        }
    }

    /// As instruções da role `name` para um agente do projeto: com a equipe
    /// ligada, as que estão nele; senão, as da role guardada no CLT.
    pub(super) fn role_words(&self, session: SessionId, name: &str) -> Option<String> {
        if self.team_is_on(session)
            && let Some(project) = self.session(session)
        {
            match members::role_prompt(&project.project_dir, name) {
                Ok(Some(text)) => return Some(text),
                Ok(None) => {}
                Err(error) => tracing::warn!(%error, "prompt da role no projeto não lido"),
            }
        }
        self.role_called(name)
            .map(|role| role.instructions().to_string())
    }

    /// O perfil como ele vai para a abertura: com as instruções da role que
    /// ele cita. Um nome que não é de nenhuma role vai sozinho.
    pub(super) fn staffed(&self, session: SessionId, profile: &Profile) -> Profile {
        let name = profile.settings.role.trim();
        match self.role_words(session, name).filter(|_| !name.is_empty()) {
            Some(text) => Profile {
                id: profile.id,
                settings: profile.settings.with_role(&text),
            },
            None => profile.clone(),
        }
    }

    /// O texto de uma role para um agente do projeto, com o nome dela.
    pub(super) fn role_message(&self, session: SessionId, name: &str) -> String {
        role_text(name, &self.role_words(session, name).unwrap_or_default())
    }

    // -- a pergunta de um projeto novo ------------------------------------------

    /// Pergunta, em um projeto recém-criado, se o usuário quer trabalhar em
    /// equipe. Com menos de [`MIN_AGENTS`] agentes não pergunta. Devolve se a
    /// janela foi aberta.
    pub fn offer_team(&mut self) -> bool {
        if self.overlay != Overlay::None {
            return false;
        }
        let Some(session) = self.new_project.take() else {
            return false;
        };
        if self.session(session).is_none() || self.team_is_on(session) || !self.enough_for_a_team()
        {
            return false;
        }
        self.set_overlay(Overlay::Confirm(Confirm::TeamMode(session)))
    }

    /// "Sim" à pergunta: a janela da equipe.
    pub(super) fn accept_team_mode(&mut self, session: SessionId) {
        self.set_overlay(Overlay::None);
        if let Err(message) = self.show_team_form(session) {
            self.notify(message, NoticeLevel::Error);
        }
    }

    // -- a janela -----------------------------------------------------------------

    /// `/team on`: monta (ou muda) a equipe do projeto selecionado.
    pub(super) fn team_on(&mut self) -> Result<(), String> {
        let session = self
            .selected_session()
            .map(|session| session.id)
            .ok_or_else(|| tr!("select a session", "selecione uma sessão"))?;
        if self.is_talks(session) {
            return Err(tr!(
                "a standalone conversation has no project: the team belongs to a project",
                "uma conversa solta não tem projeto: a equipe é de um projeto"
            )
            .to_string());
        }
        self.show_team_form(session)
    }

    fn show_team_form(&mut self, session: SessionId) -> Result<(), String> {
        let agents = self.ready_agents();
        let project = self
            .session(session)
            .ok_or_else(|| tr!("the session no longer exists", "a sessão não existe mais"))?;
        let saved = members::load(&project.project_dir)?;
        let leader = saved
            .as_ref()
            .map(|team| team.leader.clone())
            .unwrap_or_else(|| self.lead_role());
        let mut names = vec![leader.clone()];
        let known = self.roles.iter().map(|role| &role.name);
        let theirs = saved.iter().flat_map(|team| &team.list).map(|m| &m.role);
        for name in known.chain(theirs) {
            if !names.iter().any(|seen| same_name(seen, name)) {
                names.push(name.clone());
            }
        }
        let mut seats = Vec::new();
        for role in names {
            let member = saved.as_ref().and_then(|team| team.with_role(&role));
            let own = members::role_prompt(&project.project_dir, &role)
                .map_err(|error| error.to_string())?;
            let stored = self.role_called(&role);
            seats.push(Seat {
                summary: stored.map_or(String::new(), |role| role.summary().to_string()),
                chosen: member.is_some() || role == leader,
                agent: member.map_or_else(|| self.agent_for(&role, &agents), |m| m.agent.clone()),
                in_project: own.is_some(),
                text: own
                    .or_else(|| stored.map(|role| role.instructions().to_string()))
                    .unwrap_or_default(),
                edited: false,
                role,
            });
        }
        let form = Form::team(&project.name, TeamForm::new(session, seats, agents));
        self.set_overlay(Overlay::Form(Box::new(form)));
        Ok(())
    }

    /// O nome da role que lidera: a TechLead que vem com o CLT, com o nome
    /// que o usuário lhe deu.
    fn lead_role(&self) -> String {
        let lead = Builtin::from_key("techlead");
        self.roles
            .iter()
            .find(|role| role.builtin.is_some() && role.builtin == lead)
            .map(|role| role.name.clone())
            .or_else(|| lead.map(|lead| lead.name.to_string()))
            .unwrap_or_default()
    }

    /// O agente sugerido para a role: um que já a tenha no perfil ou o padrão.
    fn agent_for(&self, role: &str, ready: &[String]) -> String {
        let with_it = self
            .profiles
            .iter()
            .find(|profile| same_name(&profile.settings.role, role));
        with_it
            .into_iter()
            .chain(self.default_agent())
            .map(|profile| &profile.settings.name)
            .find(|name| ready.contains(name))
            .or(ready.first())
            .cloned()
            .unwrap_or_default()
    }

    /// Uma tecla na janela da equipe: `e` abre o prompt da role em foco.
    /// Devolve `None` quando a tecla é da própria janela.
    pub(super) fn team_form_key(&mut self, op: &EditOp) -> Option<bool> {
        let EditOp::Insert(text) = op else {
            return None;
        };
        if !text.eq_ignore_ascii_case("e") {
            return None;
        }
        let Overlay::Form(form) = &mut self.overlay else {
            return None;
        };
        let (at, seat) = form.team_mut()?.focused()?;
        let editor = Form::role_in_project(&seat.role, &seat.text, at);
        // A janela da equipe espera, com o que já foi escolhido nela.
        if let Overlay::Form(form) = std::mem::replace(&mut self.overlay, Overlay::None) {
            self.team_draft = Some(form);
        }
        self.set_overlay(Overlay::Form(Box::new(editor)));
        Some(true)
    }

    /// Volta à janela da equipe, se ela espera. `behavior`: o prompt novo de
    /// uma role.
    pub(super) fn back_to_team(&mut self, behavior: Option<(usize, String)>) -> bool {
        let Some(mut form) = self.team_draft.take() else {
            return false;
        };
        if let (Some((seat, text)), Some(team)) = (behavior, form.team_mut()) {
            team.set_text(seat, text);
        }
        self.set_overlay(Overlay::Form(form));
        true
    }

    /// Grava a equipe no projeto e a liga.
    pub(super) fn submit_team(&mut self, session: SessionId, draft: TeamDraft) -> bool {
        let (team, prompts) = draft;
        match self.save_team(session, team, &prompts) {
            Ok(said) => {
                self.set_overlay(Overlay::None);
                self.sync_focus();
                self.notify(said, NoticeLevel::Info);
            }
            Err(message) => {
                if let Overlay::Form(form) = &mut self.overlay {
                    form.set_error(message);
                }
            }
        }
        true
    }

    fn save_team(
        &mut self,
        session: SessionId,
        team: Members,
        prompts: &[(String, String)],
    ) -> Result<String, String> {
        let project = self
            .session(session)
            .ok_or_else(|| tr!("the session no longer exists", "a sessão não existe mais"))?;
        members::save(&project.project_dir, &team, prompts).map_err(|error| error.to_string())?;
        self.store
            .set_team(session, true, Timestamp::now())
            .map_err(|error| error.to_string())?;
        let who: Vec<String> = team.list.iter().map(|member| member.role.clone()).collect();
        self.project_teams.insert(session, Ok(team));
        Ok(trf!(
            "team on: {} · talk normally; the team starts when you confirm",
            "equipe ligada: {} · converse normalmente; ela começa quando você confirmar",
            who.join(", ")
        ))
    }

    /// `/team off`: o projeto volta a trabalhar sem equipe. Os arquivos ficam.
    pub(super) fn team_off(&mut self) -> Result<(), String> {
        let session = self
            .selected_session()
            .map(|session| session.id)
            .ok_or_else(|| tr!("select a session", "selecione uma sessão"))?;
        if !self.team_is_on(session) {
            return Err(tr!(
                "the team is already off in this project",
                "a equipe já está desligada neste projeto"
            )
            .to_string());
        }
        if self
            .chats_of(session)
            .any(|chat| self.team_is_live(chat.id()))
        {
            return Err(tr!(
                "a plan of this project is running: /team cancel ends it",
                "há um plano deste projeto em execução: /team cancel encerra"
            )
            .to_string());
        }
        if self.flow_is_running_in(session) {
            return Err(tr!(
                "the team is working in this project: /team cancel pauses it",
                "a equipe está trabalhando neste projeto: /team cancel a põe em pausa"
            )
            .to_string());
        }
        self.store
            .set_team(session, false, Timestamp::now())
            .map_err(|error| error.to_string())?;
        self.project_teams.remove(&session);
        self.notify(
            trf!(
                "team off; {} and the prompts stay in the project",
                "equipe desligada; {} e os prompts ficam no projeto",
                members::team_place()
            ),
            NoticeLevel::Info,
        );
        Ok(())
    }

    /// A parte da janela `/team` que fala da equipe do projeto.
    pub(super) fn team_member_lines(&self, session: SessionId) -> Vec<InfoLine> {
        let mut lines = Vec::new();
        if self.is_talks(session) {
            return lines;
        }
        lines.push(InfoLine::Heading(tr!("Team", "Equipe").to_string()));
        match self.project_teams.get(&session) {
            None => {
                lines.push(muted(
                    tr!("Status", "Situação"),
                    tr!("off in this project", "desligada neste projeto"),
                ));
                paragraph(
                    &mut lines,
                    tr!(
                        "/team on chooses the roles, the agent of each one and what each one does here.",
                        "/team on escolhe as roles, o agente de cada uma e o que cada uma faz aqui."
                    ),
                );
            }
            Some(Err(why)) => lines.push(muted(tr!("Status", "Situação"), why.clone())),
            Some(Ok(team)) => {
                let ready = self.ready_agents();
                for member in &team.list {
                    let mut about = member.agent.clone();
                    if same_name(&member.role, &team.leader) {
                        about.push_str(tr!(" · leads", " · lidera"));
                    }
                    if !ready.iter().any(|name| same_name(name, &member.agent)) {
                        about.push_str(tr!(
                            " · unavailable: /team on chooses another",
                            " · indisponível: /team on escolhe outro"
                        ));
                    }
                    lines.push(row(format!("  {}", member.role), about));
                }
                note(
                    &mut lines,
                    &trf!(
                        "prompts in {}/ — /team on changes them",
                        "prompts em {}/ — /team on os muda",
                        members::roles_place()
                    ),
                );
            }
        }
        lines.push(InfoLine::Blank);
        lines
    }
}
