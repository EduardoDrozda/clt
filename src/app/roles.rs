//! Roles dentro da aplicação: criar, editar, remover, listar e entregar.
//!
//! O perfil cita a role pelo nome; o texto dela é buscado aqui na hora de
//! abrir o agente. Numa conversa de chat, `/role` dá uma role ao agente sem
//! mexer no perfil: ela vai junto com o próximo prompt.

use super::form::{Form, Request};
use super::palette::InfoLine;
use super::{App, Confirm, NoticeLevel, Overlay};
use crate::roles::{Role, RoleId, RoleSettings, is_none_name};
use crate::sessions::Timestamp;
use crate::terminal::TerminalId;
use crate::{tr, trf};

impl App {
    pub fn roles(&self) -> &[Role] {
        &self.roles
    }

    pub fn role(&self, id: RoleId) -> Option<&Role> {
        self.roles.iter().find(|role| role.id == id)
    }

    /// A role de nome `name`, sem diferenciar maiúsculas.
    pub(super) fn role_called(&self, name: &str) -> Option<&Role> {
        self.roles.iter().find(|role| role.is_named(name))
    }

    pub(super) fn role_named(&self, name: &str) -> Result<RoleId, String> {
        self.role_called(name).map(|role| role.id).ok_or_else(|| {
            let known: Vec<&str> = self.roles.iter().map(|role| role.name.as_str()).collect();
            trf!(
                "no role named \"{}\" (roles: {})",
                "nenhuma role chamada \"{}\" (roles: {})",
                name.trim(),
                known.join(", ")
            )
        })
    }

    /// Os perfis que citam a role.
    pub fn profiles_with_role(&self, role: &Role) -> Vec<&str> {
        self.profiles
            .iter()
            .filter(|profile| role.is_named(&profile.settings.role))
            .map(|profile| profile.settings.name.as_str())
            .collect()
    }

    /// Grava a role do formulário aberto.
    pub(super) fn submit_role(&mut self, request: Request) -> bool {
        let (id, settings) = match request {
            Request::SaveRole { id, settings } => (id, settings),
            Request::SetBehavior { seat, text } => return self.back_to_team(Some((seat, text))),
            _ => return false,
        };
        let name = settings.name.clone();
        match self.store_role(id, settings) {
            Ok(()) => {
                self.set_overlay(Overlay::None);
                // Com a equipe ligada, aqui vale o prompt do projeto.
                let own = self
                    .selected_session()
                    .and_then(|session| self.project_team(session.id))
                    .is_some_and(|team| team.with_role(&name).is_some());
                let said = if own {
                    trf!(
                        "role \"{name}\" saved; this project's team keeps its own text (/team on, e)",
                        "role \"{name}\" salva; a equipe deste projeto segue com o texto dela (/team on, e)"
                    )
                } else {
                    trf!("role \"{name}\" saved", "role \"{name}\" salva")
                };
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

    fn store_role(&mut self, id: Option<RoleId>, settings: RoleSettings) -> Result<(), String> {
        let now = Timestamp::now();
        let Some(id) = id else {
            let role = self
                .store
                .create_role(&settings, now)
                .map_err(|error| error.to_string())?;
            self.roles.push(role);
            return Ok(());
        };
        self.store
            .update_role(id, &settings, now)
            .map_err(|error| error.to_string())?;
        if let Some(role) = self.roles.iter_mut().find(|role| role.id == id) {
            // O banco já trocou o nome nos perfis que a usam.
            for profile in &mut self.profiles {
                if role.is_named(&profile.settings.role) {
                    profile.settings.role.clone_from(&settings.name);
                }
            }
            role.name = settings.name;
            role.own = settings.own;
        }
        Ok(())
    }

    pub(super) fn remove_role(&mut self, id: RoleId) {
        self.set_overlay(Overlay::None);
        let Some(name) = self.role(id).map(|role| role.name.clone()) else {
            return;
        };
        match self.store.delete_role(id) {
            Ok(()) => {
                self.roles.retain(|role| role.id != id);
                self.notify(
                    trf!("role \"{name}\" removed", "role \"{name}\" removida"),
                    NoticeLevel::Info,
                );
            }
            Err(error) => self.notify(
                trf!(
                    "the role was not removed: {error}",
                    "a role não foi removida: {error}"
                ),
                NoticeLevel::Error,
            ),
        }
    }

    /// As linhas de `/list-roles`.
    fn role_lines(&self) -> Vec<InfoLine> {
        let mut lines = Vec::new();
        for role in &self.roles {
            lines.push(InfoLine::Row {
                left: role.name.clone(),
                right: role.summary().to_string(),
                muted: false,
            });
            let users = self.profiles_with_role(role);
            if !users.is_empty() {
                lines.push(InfoLine::Row {
                    left: String::new(),
                    right: trf!("used by: {}", "usada por: {}", users.join(", ")),
                    muted: true,
                });
            }
        }
        if self.roles.is_empty() {
            lines.push(InfoLine::Text(
                tr!(
                    "None. /create-role creates one.",
                    "Nenhuma. /create-role cria uma."
                )
                .to_string(),
            ));
        }
        lines.push(InfoLine::Blank);
        for text in [
            tr!(
                "/role <role> gives one to the agent in the active tab.",
                "/role <role> dá uma ao agente da aba ativa."
            ),
            tr!(
                "/create-agent creates an agent that always has it.",
                "/create-agent cria um agente que já abre com ela."
            ),
            tr!(
                "/create-role, /edit-role and /remove-role change this list.",
                "/create-role, /edit-role e /remove-role mudam esta lista."
            ),
        ] {
            lines.push(InfoLine::Text(text.to_string()));
        }
        lines
    }

    /// Dá ao agente da aba `id`, uma conversa de chat, a role `role` (vazio:
    /// nenhuma). Devolve o nome dela, como está guardado.
    pub(super) fn give_role(&mut self, id: TerminalId, role: &str) -> Result<String, String> {
        let session = self.find_tab(id).map(|(chat, _)| chat.session());
        let (name, text) = if role.is_empty() {
            (String::new(), None)
        } else {
            let role = self
                .role(self.role_named(role)?)
                .ok_or_else(|| tr!("the role no longer exists", "a role não existe mais"))?;
            let name = role.name.clone();
            let text = session.map(|session| self.role_message(session, &name));
            (name, text)
        };
        let talk = self.talks.get_mut(&id).ok_or_else(|| {
            tr!(
                "in a terminal tab, the role comes from the agent's profile: /edit-agent",
                "em uma aba de terminal, a role vem do perfil do agente: /edit-agent"
            )
        })?;
        if !talk.is_live() {
            return Err(tr!("the conversation has ended", "a conversa acabou").to_string());
        }
        talk.take_role(&name, text);
        self.mark_tab(id, |tab| {
            if let Some(agent) = &mut tab.agent {
                agent.role = Some(name.clone()).filter(|name| !name.is_empty());
            }
            true
        });
        Ok(name)
    }
}

/// `/create-role [nome]`.
pub(super) fn create(app: &mut App, args: &[String]) -> Result<(), String> {
    let name = args.first().map_or("", |name| name.trim());
    app.set_overlay(Overlay::Form(Box::new(Form::new_role(name))));
    Ok(())
}

/// `/edit-role <role>`: sem o nome, a lista de roles volta aberta.
pub(super) fn edit(app: &mut App, args: &[String]) -> Result<(), String> {
    let Some(name) = args.first() else {
        app.palette_reopen = Some("/edit-role ".to_string());
        return Ok(());
    };
    let id = app.role_named(name)?;
    if let Some(form) = app.role(id).map(Form::edit_role) {
        app.set_overlay(Overlay::Form(Box::new(form)));
    }
    Ok(())
}

/// `/remove-role <role>`, com confirmação.
pub(super) fn remove(app: &mut App, args: &[String]) -> Result<(), String> {
    let Some(name) = args.first() else {
        app.palette_reopen = Some("/remove-role ".to_string());
        return Ok(());
    };
    let id = app.role_named(name)?;
    app.set_overlay(Overlay::Confirm(Confirm::RemoveRole(id)));
    Ok(())
}

/// `/list-roles`.
pub(super) fn list(app: &mut App, _: &[String]) -> Result<(), String> {
    let lines = app.role_lines();
    app.show_info("Roles".to_string(), lines);
    Ok(())
}

/// `/role [role]`: a role do agente da aba ativa, só nesta conversa.
pub(super) fn assign(app: &mut App, args: &[String]) -> Result<(), String> {
    if app.is_home() {
        return app.open_home_agent_then(format!("/role {}", args.join(" ")));
    }
    let Some(name) = args.first() else {
        app.palette_reopen = Some("/role ".to_string());
        return Ok(());
    };
    let (id, label) = app
        .active_tab()
        .map(|tab| (tab.terminal, tab.label.clone()))
        .ok_or(tr!("no open tab", "nenhuma aba aberta"))?;
    let wanted = if is_none_name(name) { "" } else { name.trim() };
    let given = app.give_role(id, wanted)?;
    let said = if given.is_empty() {
        trf!(
            "{label}: no role, from the next prompt on",
            "{label}: sem role, a partir do próximo prompt"
        )
    } else {
        trf!(
            "{label}: role {given}, from the next prompt on",
            "{label}: role {given}, a partir do próximo prompt"
        )
    };
    app.notify(said, NoticeLevel::Info);
    Ok(())
}
