//! Perfis de agentes e abertura de terminais.
//!
//! O seletor de "novo terminal" lista os perfis guardados e o shell. É por
//! ele que um perfil é criado, editado e removido, e que um agente é aberto
//! — do zero ou continuando a conversa mais recente que o CLI guardou.
//!
//! Duas regras valem aqui:
//!
//! - uma aba de agente guarda o que foi pedido ao CLI quando abriu
//!   ([`AgentInstance`]): editar ou remover o perfil depois não a altera;
//! - o CLT não reduz confirmações de um agente por conta própria. Um perfil
//!   só leva opções desse tipo se o usuário as escolheu, e salvá-las pede
//!   uma confirmação explícita.

use std::env;
use std::ffi::OsString;

use super::form::Form;
use super::{
    App, Confirm, LaunchTarget, LauncherEntry, Meter, NoticeLevel, Overlay, TabKind, file_name,
    user_shell,
};
use crate::agents::{
    self, AgentInstance, LaunchMode, Profile, ProfileId, ProfileSettings, Provider,
};
use crate::config::display_path;
use crate::sessions::Timestamp;
use crate::terminal::{SpawnSpec, Terminal, TerminalId};

/// Perfil à espera da confirmação de salvar.
pub(super) struct PendingProfile {
    id: Option<ProfileId>,
    settings: ProfileSettings,
    /// Opções que reduzem confirmações e ainda não estavam no perfil.
    added: Vec<String>,
    /// O formulário de que o pedido veio.
    form: Box<Form>,
}

impl App {
    // -- consultas -----------------------------------------------------------

    /// Perfis de agentes, do mais antigo para o mais novo.
    pub fn profiles(&self) -> &[Profile] {
        &self.profiles
    }

    pub fn profile(&self, id: ProfileId) -> Option<&Profile> {
        self.profiles.iter().find(|profile| profile.id == id)
    }

    /// Quantas abas abertas com este perfil ainda têm o processo vivo.
    pub fn running_of_profile(&self, id: ProfileId) -> usize {
        self.chats
            .iter()
            .flat_map(|chat| chat.tabs.iter())
            .filter(|tab| tab.agent.as_ref().is_some_and(|agent| agent.profile == id))
            .filter(|tab| {
                self.manager
                    .get(tab.terminal)
                    .is_some_and(Terminal::is_running)
            })
            .count()
    }

    /// O perfil que espera a confirmação de salvar: nome e opções que
    /// reduzem confirmações.
    pub fn pending_profile(&self) -> Option<(&str, &[String])> {
        self.pending_profile
            .as_ref()
            .map(|pending| (pending.settings.name.as_str(), pending.added.as_slice()))
    }

    // -- abertura de terminais ----------------------------------------------

    /// Abre um agente (conversa nova) ou um shell em uma nova aba e a
    /// seleciona.
    pub fn open(&mut self, target: LaunchTarget) -> Result<(), String> {
        self.open_as(target, LaunchMode::New)
    }

    /// Onde os executáveis dos perfis são procurados.
    pub(super) fn agent_search_path(&self) -> Option<OsString> {
        self.agent_path.clone().or_else(|| env::var_os("PATH"))
    }

    /// Abre `target` do modo pedido. O shell só abre novo.
    pub fn open_as(&mut self, target: LaunchTarget, mode: LaunchMode) -> Result<(), String> {
        let cwd = self.spawn_dir()?;
        match target {
            LaunchTarget::Shell => {
                let shell = user_shell().ok_or_else(|| {
                    crate::tr!(
                        "Shell: unavailable: no shell found",
                        "Shell: indisponível: nenhum shell encontrado"
                    )
                    .to_string()
                })?;
                let spec = SpawnSpec::new(shell.to_string_lossy()).cwd(&cwd);
                self.spawn_tab(
                    TabKind::Shell,
                    file_name(&shell),
                    spec,
                    None,
                    Meter::default(),
                )
                .map_err(|error| error.to_string())
            }
            LaunchTarget::Profile(id) => {
                let index = self.chat_index().ok_or_else(|| {
                    crate::tr!(
                        "select a chat to open an agent",
                        "selecione um chat para abrir um agente"
                    )
                    .to_string()
                })?;
                let profile = self.profile(id).cloned().ok_or_else(|| {
                    crate::tr!("the profile no longer exists", "o perfil não existe mais")
                        .to_string()
                })?;
                self.launch_profile(index, &profile, mode, true).map(drop)
            }
        }
    }

    /// Abre um agente do perfil `profile` em uma aba nova do chat de
    /// posição `index`. Com `focus`, a aba passa a ser a ativa e recebe as
    /// teclas, como quando o usuário a abre; sem, ela abre ao fundo — o que
    /// o usuário está fazendo não muda (é como a equipe abre os agentes
    /// das tarefas).
    pub(super) fn launch_profile(
        &mut self,
        index: usize,
        profile: &Profile,
        mode: LaunchMode,
        focus: bool,
    ) -> Result<TerminalId, String> {
        let chat = &self.chats[index];
        let cwd = chat.work_dir().to_path_buf();
        if !cwd.is_dir() {
            return Err(crate::trf!(
                "the chat's working directory no longer exists: {}",
                "o diretório de trabalho do chat não existe mais: {}",
                crate::config::display_path(&cwd)
            ));
        }
        if profile.settings.interface == crate::agents::Interface::Chat {
            return self.open_talk(index, profile, mode, focus, &profile.settings.name);
        }
        let profile = &self.staffed(chat.session(), profile);
        let project = self
            .session(chat.session())
            .map(|session| session.project_dir.clone());
        let settings = &profile.settings;
        let (path, home) = (self.agent_search_path(), env::var_os("HOME"));
        let executable = settings
            .resolve_executable(path.as_deref(), home.as_deref())
            .map_err(|reason| {
                crate::trf!(
                    "{}: unavailable: {reason}",
                    "{}: indisponível: {reason}",
                    settings.name
                )
            })?;
        // O que o CLT acrescenta para acompanhar o consumo desta
        // abertura, e por onde ele vai chegar.
        let plan = settings.track(mode, agents::fresh_session_id());
        // Onde está a memória do projeto: um aviso, não o conteúdo.
        let (notice, memory) = self.memory_notice(project.as_deref(), &cwd, settings, mode);
        let spec = settings
            .spawn_spec(&executable, &cwd, mode, None, &plan.args, notice.as_deref())
            .map_err(|error| format!("{}: {error}", settings.name))?;
        let mut instance = AgentInstance::new(profile, mode, Timestamp::now(), plan.tracking);
        instance.memory = memory;
        // As perguntas ao CLI e a leitura dos arquivos dele usam o
        // mesmo executável e o mesmo ambiente desta abertura.
        let env = settings.env_vars().unwrap_or_default();
        let meter = Meter::opened(
            self.agent_data_dir(settings.provider, &env),
            executable.clone(),
            env,
        );
        // O registro não leva a linha de comando: as instruções do
        // perfil fazem parte dela.
        tracing::info!(
            profile = %settings.name,
            provider = settings.provider.key(),
            continued = mode == LaunchMode::ContinueLast,
            unattended = ?instance.unattended,
            "abrindo agente"
        );
        let terminal = self
            .spawn_tab_in(
                index,
                TabKind::Agent(settings.provider),
                settings.name.clone(),
                spec,
                Some(instance),
                meter,
                focus,
            )
            .map_err(|error| error.to_string())?;
        // A execução fica registrada: é o que volta, como aba guardada,
        // na próxima vez que o CLT for aberto.
        self.record_opened(terminal, None);
        Ok(terminal)
    }

    /// Abre pelo nome: um perfil (sem diferenciar maiúsculas), `shell`, ou o
    /// nome de um provedor (`codex`, `claude`, `antigravity`), que vale pelo
    /// primeiro perfil dele.
    pub fn open_named(&mut self, name: &str) -> Result<(), String> {
        let wanted = name.trim().to_lowercase();
        let by_name = self
            .profiles
            .iter()
            .find(|profile| profile.settings.name.to_lowercase() == wanted)
            .map(|profile| profile.id);
        let target = if let Some(id) = by_name {
            LaunchTarget::Profile(id)
        } else if wanted == "shell" {
            LaunchTarget::Shell
        } else if let Some(provider) = Provider::from_key(&wanted) {
            let first = self
                .profiles
                .iter()
                .find(|profile| profile.settings.provider == provider)
                .ok_or_else(|| {
                    crate::trf!(
                        "no profile uses {}; create one in the picker (n, a)",
                        "nenhum perfil usa o {}; crie um no seletor (n, a)",
                        provider.adapter().display_name()
                    )
                })?;
            LaunchTarget::Profile(first.id)
        } else {
            let names: Vec<&str> = self
                .profiles
                .iter()
                .map(|profile| profile.settings.name.as_str())
                .collect();
            return Err(crate::trf!(
                "no profile named \"{name}\" (profiles: {}; or shell)",
                "nenhum perfil chamado \"{name}\" (perfis: {}; ou shell)",
                names.join(", ")
            ));
        };
        self.open(target)
    }

    // -- seletor --------------------------------------------------------------

    /// Monta as opções do seletor a partir dos perfis e do que está
    /// instalado agora.
    pub(super) fn launcher_entries(&self) -> Vec<LauncherEntry> {
        let (path, home) = (self.agent_search_path(), env::var_os("HOME"));
        let mut entries: Vec<LauncherEntry> = self
            .profiles
            .iter()
            .map(|profile| {
                let settings = &profile.settings;
                let adapter = settings.provider.adapter();
                let executable = settings.resolve_executable(path.as_deref(), home.as_deref());
                let detail = match &executable {
                    Ok(found) => {
                        let mut parts = vec![adapter.display_name().to_string()];
                        if !settings.role.is_empty() {
                            parts.push(settings.role.clone());
                        }
                        let asked = settings.summary();
                        if asked.is_empty() {
                            // Nada pedido: mostra onde o CLI está.
                            parts.push(display_path(found));
                        } else {
                            parts.extend(asked);
                        }
                        parts.join(" · ")
                    }
                    Err(reason) => crate::trf!("unavailable: {reason}", "indisponível: {reason}"),
                };
                LauncherEntry {
                    target: LaunchTarget::Profile(profile.id),
                    icon: settings.icon().to_string(),
                    label: settings.name.clone(),
                    detail,
                    unattended: settings.unattended(),
                    executable: executable.ok(),
                }
            })
            .collect();

        let shell = user_shell();
        entries.push(LauncherEntry {
            target: LaunchTarget::Shell,
            icon: ">".to_string(),
            label: "Shell".to_string(),
            detail: match &shell {
                Some(path) => display_path(path),
                None => crate::tr!(
                    "unavailable: no shell found",
                    "indisponível: nenhum shell encontrado"
                )
                .to_string(),
            },
            unattended: Vec::new(),
            executable: shell,
        });
        entries
    }

    /// Abre o seletor com `select` escolhido; sem ele (ou se ele não existe
    /// mais), com o primeiro item disponível.
    pub(super) fn show_launcher(&mut self, select: Option<LaunchTarget>) -> bool {
        self.profile_by_command = false;
        self.launcher = self.launcher_entries();
        let position = |target: LaunchTarget| self.launcher.iter().position(|e| e.target == target);
        let selected = select
            .and_then(position)
            .or_else(|| self.launcher.iter().position(LauncherEntry::is_available))
            .unwrap_or(0);
        self.set_overlay(Overlay::Launcher { selected })
    }

    /// O item escolhido no seletor aberto.
    fn launcher_target(&self) -> Option<LaunchTarget> {
        let Overlay::Launcher { selected } = self.overlay else {
            return None;
        };
        self.launcher.get(selected).map(|entry| entry.target)
    }

    /// `r` no seletor: abre o perfil escolhido continuando a conversa mais
    /// recente que o CLI guardou.
    pub(super) fn continue_selected(&mut self) -> bool {
        match self.launcher_target() {
            None => return false,
            Some(LaunchTarget::Shell) => self.notify(
                crate::tr!(
                    "continuing a conversation applies to agents; the shell always opens new",
                    "continuar uma conversa vale para agentes; o shell abre sempre novo"
                ),
                NoticeLevel::Info,
            ),
            Some(target) => {
                // Qual conversa é "a mais recente" quem decide é o CLI; o
                // aviso diz o que foi pedido, não o que ele fez.
                let asked = match target {
                    LaunchTarget::Profile(id) => self.profile(id).map(|profile| {
                        crate::trf!(
                            "{}: asked the CLI to continue {}",
                            "{}: pedido ao CLI — continuar {}",
                            profile.settings.name,
                            profile.settings.provider.adapter().continue_scope()
                        )
                    }),
                    LaunchTarget::Shell => None,
                };
                match self.open_as(target, LaunchMode::ContinueLast) {
                    Ok(()) => {
                        if let Some(asked) = asked {
                            self.notify(asked, NoticeLevel::Info);
                        }
                    }
                    Err(message) => self.notify(message, NoticeLevel::Error),
                }
            }
        }
        true
    }

    // -- criação, edição e remoção de perfis -----------------------------------

    /// `a` (novo) ou `e` (editar) no seletor.
    pub(super) fn open_profile_form(&mut self, edit: bool) -> bool {
        let Some(target) = self.launcher_target() else {
            return false;
        };
        let selected = match target {
            LaunchTarget::Profile(id) => self.profile(id),
            LaunchTarget::Shell => None,
        };
        let form = match (edit, selected) {
            (true, Some(profile)) => Form::edit_profile(profile),
            (true, None) => {
                self.notify(
                    crate::tr!(
                        "the shell is not a profile: there is nothing to edit",
                        "o shell não é um perfil: não há o que editar"
                    ),
                    NoticeLevel::Info,
                );
                return true;
            }
            // Um perfil novo começa no provedor do item escolhido.
            (false, _) => Form::new_profile(
                selected.map_or(Provider::Codex, |profile| profile.settings.provider),
            ),
        };
        self.profile_by_command = false;
        self.launcher_return = Some(target);
        self.set_overlay(Overlay::Form(Box::new(form)))
    }

    /// Confirmação de um formulário de perfil. Opções que reduzem as
    /// confirmações do agente, quando novas no perfil, pedem um "sim"
    /// explícito antes de serem guardadas.
    pub(super) fn submit_profile(
        &mut self,
        id: Option<ProfileId>,
        settings: ProfileSettings,
    ) -> bool {
        if settings.name.eq_ignore_ascii_case("shell") {
            if let Overlay::Form(form) = &mut self.overlay {
                form.set_error(crate::tr!(
                    "the name \"Shell\" is reserved for the plain terminal",
                    "o nome \"Shell\" é reservado ao terminal comum"
                ));
            }
            return true;
        }
        // O "sim" dado antes vale para aquele CLI: se o provedor ou o
        // executável mudou, as mesmas opções passam a ser outra coisa, e
        // tudo é perguntado de novo.
        let before = id
            .and_then(|id| self.profile(id))
            .filter(|profile| {
                profile.settings.provider == settings.provider
                    && profile.settings.executable == settings.executable
            })
            .map(|profile| profile.settings.unattended())
            .unwrap_or_default();
        let added: Vec<String> = settings
            .unattended()
            .into_iter()
            .filter(|option| !before.contains(option))
            .collect();
        if added.is_empty() {
            match self.store_profile(id, settings) {
                Ok(saved) => {
                    self.end_profile_flow(
                        Some(LaunchTarget::Profile(saved)),
                        crate::tr!("saved", "salvo"),
                    );
                }
                Err(message) => {
                    if let Overlay::Form(form) = &mut self.overlay {
                        form.set_error(message);
                    }
                }
            }
            return true;
        }
        let Overlay::Form(form) = std::mem::replace(&mut self.overlay, Overlay::None) else {
            return false;
        };
        self.pending_profile = Some(PendingProfile {
            id,
            settings,
            added,
            form,
        });
        self.set_overlay(Overlay::Confirm(Confirm::SaveProfile));
        true
    }

    /// O usuário confirmou salvar um perfil que reduz confirmações.
    pub(super) fn save_pending_profile(&mut self) {
        let Some(pending) = self.pending_profile.take() else {
            self.set_overlay(Overlay::None);
            return;
        };
        let name = pending.settings.name.clone();
        match self.store_profile(pending.id, pending.settings) {
            Ok(saved) => {
                tracing::warn!(
                    profile = %name,
                    options = ?pending.added,
                    "perfil salvo com confirmações reduzidas, a pedido do usuário"
                );
                self.end_profile_flow(
                    Some(LaunchTarget::Profile(saved)),
                    crate::tr!("saved", "salvo"),
                );
            }
            Err(message) => {
                let mut form = pending.form;
                form.set_error(message);
                self.set_overlay(Overlay::Form(form));
            }
        }
    }

    /// Grava um perfil novo ou as alterações de um existente.
    pub(super) fn store_profile(
        &mut self,
        id: Option<ProfileId>,
        settings: ProfileSettings,
    ) -> Result<ProfileId, String> {
        let now = Timestamp::now();
        match id {
            None => {
                let profile = self
                    .store
                    .create_profile(&settings, now)
                    .map_err(|error| error.to_string())?;
                let id = profile.id;
                self.profiles.push(profile);
                Ok(id)
            }
            Some(id) => {
                self.store
                    .update_profile(id, &settings, now)
                    .map_err(|error| error.to_string())?;
                if let Some(profile) = self.profiles.iter_mut().find(|p| p.id == id) {
                    profile.settings = settings;
                }
                Ok(id)
            }
        }
    }

    /// `d` no seletor: remover um perfil pede confirmação.
    pub(super) fn request_remove_profile(&mut self) -> bool {
        match self.launcher_target() {
            None => false,
            Some(LaunchTarget::Shell) => {
                self.notify(
                    crate::tr!(
                        "the shell is not a profile: there is nothing to remove",
                        "o shell não é um perfil: não há o que remover"
                    ),
                    NoticeLevel::Info,
                );
                true
            }
            Some(target @ LaunchTarget::Profile(id)) => {
                self.profile_by_command = false;
                self.launcher_return = Some(target);
                self.set_overlay(Overlay::Confirm(Confirm::RemoveProfile(id)))
            }
        }
    }

    /// Remove o registro de um perfil e volta ao seletor. As abas abertas
    /// com ele continuam como estão; nada é apagado nos CLIs.
    pub(super) fn remove_profile(&mut self, id: ProfileId) {
        let name = self
            .profile(id)
            .map(|profile| profile.settings.name.clone());
        match self.store.delete_profile(id) {
            Ok(()) => {
                self.profiles.retain(|profile| profile.id != id);
                let done = name.map(|name| {
                    crate::trf!("profile \"{name}\" removed", "perfil \"{name}\" removido")
                });
                self.close_profile_flow(None, done);
            }
            Err(error) => {
                self.close_profile_flow(None, None);
                self.notify(
                    crate::trf!(
                        "the profile was not removed: {error}",
                        "o perfil não foi removido: {error}"
                    ),
                    NoticeLevel::Error,
                );
            }
        }
    }

    /// Um comando (`/create-agent`, `/edit-agent`, `/remove-agent`) vai abrir
    /// um formulário ou uma confirmação de perfil sem passar pelo seletor.
    pub(super) fn begin_profile_flow(&mut self) {
        self.launcher_return = None;
        self.profile_by_command = true;
    }

    /// Fim de um fluxo de perfil que gravou `select`: quem veio do seletor
    /// volta a ele, com o perfil escolhido; quem veio de um comando volta
    /// para onde estava, com um aviso do que foi feito.
    fn end_profile_flow(&mut self, select: Option<LaunchTarget>, done: &str) -> bool {
        let saved = match select {
            Some(LaunchTarget::Profile(id)) => self.profile(id),
            _ => None,
        };
        let notice = saved.map(|profile| {
            crate::trf!(
                "profile \"{}\" {done}",
                "perfil \"{}\" {done}",
                profile.settings.name
            )
        });
        self.close_profile_flow(select, notice)
    }

    fn close_profile_flow(&mut self, select: Option<LaunchTarget>, done: Option<String>) -> bool {
        // O perfil gravado tem prioridade sobre o item de que se partiu.
        let back = select.or(self.launcher_return);
        self.launcher_return = None;
        if !std::mem::take(&mut self.profile_by_command) {
            return self.show_launcher(back);
        }
        if let Some(done) = done {
            self.notify(done, NoticeLevel::Info);
        }
        self.set_overlay(Overlay::None)
    }

    /// Esc (ou uma negativa) na janela aberta. O que saiu do seletor volta a
    /// ele; um formulário de perfil com alterações avisa antes de fechar.
    pub(super) fn cancel_overlay(&mut self) -> bool {
        if matches!(self.overlay, Overlay::Side(_)) {
            return self.leave_side();
        }
        if matches!(self.overlay, Overlay::Themes { .. }) {
            return self.cancel_themes();
        }
        match &mut self.overlay {
            Overlay::Form(form) if form.is_profile() => {
                if !form.try_cancel() {
                    return true;
                }
                self.close_profile_flow(None, None)
            }
            Overlay::Form(form) if form.is_role() => {
                if !form.try_cancel() {
                    return true;
                }
                // O prompt de uma role da equipe volta à janela dela.
                self.back_to_team(None) || self.set_overlay(Overlay::None)
            }
            Overlay::Form(form) if form.is_team() => {
                form.try_cancel() && self.set_overlay(Overlay::None) || true
            }
            Overlay::Confirm(Confirm::SaveProfile) => match self.pending_profile.take() {
                Some(pending) => self.set_overlay(Overlay::Form(pending.form)),
                None => self.set_overlay(Overlay::None),
            },
            Overlay::Confirm(Confirm::RemoveProfile(_)) => self.close_profile_flow(None, None),
            Overlay::Confirm(Confirm::TeamRun(_)) => {
                // O plano conferido não espera mais nada.
                self.team_forget_pending();
                self.set_overlay(Overlay::None)
            }
            _ => self.set_overlay(Overlay::None),
        }
    }
}
