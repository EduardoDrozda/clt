//! Formulário da equipe de um projeto: as roles que entram e o agente de cada
//! uma.
//!
//! Só estado e regras, como os demais formulários ([`super::form`]). Quem
//! lidera entra sempre: não se desmarca, só se muda o que faz.

use super::form::{FooterLine, FormLine};
use super::prompt::EditOp;
use crate::sessions::SessionId;
use crate::team::members::{Member, Members};

/// Uma role oferecida na janela.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seat {
    pub role: String,
    /// O que ela faz, em poucas palavras.
    pub summary: String,
    pub chosen: bool,
    /// O nome do perfil de agente.
    pub agent: String,
    /// O prompt que vale agora: o do projeto, se há um, ou o da role.
    pub text: String,
    /// Já existe um prompt desta role no projeto.
    pub in_project: bool,
    /// O usuário mudou o texto nesta janela.
    pub edited: bool,
}

/// O que gravar: a equipe e os prompts que vão para o projeto.
pub type TeamDraft = (Members, Vec<(String, String)>);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TeamForm {
    pub session: SessionId,
    /// A primeira é a que lidera.
    seats: Vec<Seat>,
    /// Os agentes que podem ser escolhidos.
    agents: Vec<String>,
    at: usize,
    dirty: bool,
}

impl TeamForm {
    pub fn new(session: SessionId, seats: Vec<Seat>, agents: Vec<String>) -> Self {
        Self {
            session,
            seats,
            agents,
            at: 0,
            dirty: false,
        }
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// A role em foco: a posição e ela.
    pub fn focused(&self) -> Option<(usize, &Seat)> {
        self.seats.get(self.at).map(|seat| (self.at, seat))
    }

    pub fn step(&mut self, forward: bool) {
        let count = self.seats.len().max(1);
        self.at = (self.at + if forward { 1 } else { count - 1 }) % count;
    }

    /// Espaço marca e desmarca; ←/→ trocam o agente. Devolve se algo mudou,
    /// ou por que não.
    pub fn apply(&mut self, op: &EditOp) -> Result<bool, &'static str> {
        let leads = self.at == 0;
        let Some(seat) = self.seats.get_mut(self.at) else {
            return Ok(false);
        };
        match op {
            EditOp::Insert(text) if text == " " => {
                if leads {
                    return Err(crate::tr!(
                        "whoever leads is always in the team; e changes what it does",
                        "quem lidera está sempre na equipe; e muda o que ela faz"
                    ));
                }
                seat.chosen = !seat.chosen;
            }
            EditOp::Left | EditOp::Right => {
                let count = self.agents.len();
                if count == 0 {
                    return Ok(false);
                }
                let forward = *op == EditOp::Right;
                let next = match self.agents.iter().position(|name| *name == seat.agent) {
                    Some(at) => (at + if forward { 1 } else { count - 1 }) % count,
                    None => 0,
                };
                seat.agent.clone_from(&self.agents[next]);
            }
            _ => return Ok(false),
        }
        self.dirty = true;
        Ok(true)
    }

    /// O prompt da role `at` neste projeto passa a ser `text`.
    pub fn set_text(&mut self, at: usize, text: String) {
        if let Some(seat) = self.seats.get_mut(at)
            && seat.text != text
        {
            seat.text = text;
            seat.edited = true;
            self.dirty = true;
        }
    }

    /// Confere a janela e devolve o que gravar.
    pub fn submit(&self) -> Result<TeamDraft, String> {
        let chosen: Vec<&Seat> = self.seats.iter().filter(|seat| seat.chosen).collect();
        let Some(leader) = self.seats.first().filter(|_| chosen.len() >= 2) else {
            return Err(crate::tr!(
                "choose at least one more role (space)",
                "escolha pelo menos mais uma role (espaço)"
            )
            .to_string());
        };
        if chosen.len() > crate::team::members::MAX_MEMBERS {
            return Err(crate::trf!(
                "the team can have at most {} members",
                "a equipe pode ter no máximo {} membros",
                crate::team::members::MAX_MEMBERS
            ));
        }
        for (index, seat) in chosen.iter().enumerate() {
            if !self.agents.contains(&seat.agent) {
                return Err(crate::trf!(
                    "{}: agent \"{}\" is not available: choose another (←/→)",
                    "{}: o agente \"{}\" não está disponível: escolha outro (←/→)",
                    seat.role,
                    seat.agent
                ));
            }
            // Dois nomes que dão o mesmo arquivo teriam o mesmo prompt.
            let file = |seat: &Seat| crate::team::members::role_file(&seat.role).to_lowercase();
            if let Some(other) = chosen[..index].iter().find(|o| file(o) == file(seat)) {
                return Err(crate::trf!(
                    "{} and {} would use the same file: rename one of the roles",
                    "{} e {} usariam o mesmo arquivo: renomeie uma das roles",
                    other.role,
                    seat.role
                ));
            }
        }
        let members = Members {
            leader: leader.role.clone(),
            list: chosen
                .iter()
                .map(|seat| Member {
                    role: seat.role.clone(),
                    agent: seat.agent.clone(),
                })
                .collect(),
        };
        // O prompt que já está no projeto só é trocado se foi mudado aqui.
        let prompts = chosen
            .iter()
            .filter(|seat| seat.edited || !seat.in_project)
            .filter(|seat| !seat.text.is_empty())
            .map(|seat| (seat.role.clone(), seat.text.clone()))
            .collect();
        Ok((members, prompts))
    }

    pub fn lines(&self) -> Vec<FormLine<'_>> {
        self.seats
            .iter()
            .enumerate()
            .map(|(index, seat)| FormLine::Seat {
                role: &seat.role,
                agent: &seat.agent,
                chosen: seat.chosen,
                note: match (index == 0, seat.edited, seat.in_project) {
                    (_, true, _) => crate::tr!("changed", "mudada"),
                    (true, ..) => crate::tr!("leads", "lidera"),
                    (_, _, true) => crate::tr!("from the project", "do projeto"),
                    _ => "",
                },
                focused: index == self.at,
                missing: !self.agents.contains(&seat.agent),
            })
            .collect()
    }

    pub fn focus_line(&self) -> usize {
        self.at
    }

    pub fn footer(&self) -> Vec<FooterLine> {
        let Some((_, seat)) = self.focused() else {
            return Vec::new();
        };
        let place = crate::team::members::role_place(&seat.role);
        let about = if seat.in_project {
            crate::trf!("prompt in {place}", "prompt em {place}")
        } else {
            crate::trf!(
                "the prompt is copied to {place}",
                "o prompt é copiado para {place}"
            )
        };
        [seat.summary.clone(), about]
            .into_iter()
            .map(|text| FooterLine { text, alert: false })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form() -> TeamForm {
        let seat = |role: &str, chosen: bool| Seat {
            role: role.into(),
            summary: String::new(),
            chosen,
            agent: "Claude".into(),
            text: format!("prompt {role}"),
            in_project: false,
            edited: false,
        };
        TeamForm::new(
            SessionId(1),
            vec![seat("TechLead", true), seat("QA", false), seat("UX", false)],
            vec!["Claude".into(), "Codex".into()],
        )
    }

    fn space() -> EditOp {
        EditOp::Insert(" ".into())
    }

    #[test]
    fn whoever_leads_stays_and_someone_else_is_needed() {
        let mut form = form();
        assert!(form.apply(&space()).is_err());
        assert!(form.submit().unwrap_err().contains("mais uma role"));
        assert!(!form.is_dirty());
        form.step(true);
        assert_eq!(form.apply(&space()), Ok(true));
        assert_eq!(form.apply(&EditOp::Right), Ok(true));
        let (members, prompts) = form.submit().unwrap();
        assert_eq!(members.leader, "TechLead");
        let list: Vec<(&str, &str)> = members
            .list
            .iter()
            .map(|m| (m.role.as_str(), m.agent.as_str()))
            .collect();
        assert_eq!(list, [("TechLead", "Claude"), ("QA", "Codex")]);
        assert_eq!(prompts.len(), 2);
        assert_eq!(form.apply(&space()), Ok(true));
        assert!(form.submit().is_err());
    }

    #[test]
    fn a_prompt_already_in_the_project_is_only_written_when_changed() {
        let mut form = form();
        for seat in &mut form.seats {
            seat.chosen = true;
            seat.in_project = true;
        }
        assert!(form.submit().unwrap().1.is_empty());
        form.set_text(0, "prompt TechLead".into());
        assert!(!form.is_dirty(), "o mesmo texto não é uma mudança");
        form.set_text(0, "outro".into());
        assert_eq!(
            form.submit().unwrap().1,
            [("TechLead".to_string(), "outro".to_string())]
        );
    }

    #[test]
    fn a_missing_agent_and_a_shared_file_are_refused() {
        let mut form = form();
        form.seats[1].chosen = true;
        form.seats[1].agent = "Sumido".into();
        assert!(form.submit().unwrap_err().contains("Sumido"));
        form.seats[1].agent = "Codex".into();
        form.seats[1].role = "a/b".into();
        form.seats[2].chosen = true;
        form.seats[2].role = "A-B".into();
        assert!(form.submit().unwrap_err().contains("mesmo arquivo"));
    }
}
