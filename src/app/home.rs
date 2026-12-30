//! A tela inicial de um chat sem abas, o agente padrão e a escolha do tema.
//!
//! Em um chat sem abas a área de entrada já aceita um prompt: ele abre o
//! agente escolhido ali (com Tab) ou, sem escolha, o agente padrão, e segue
//! para ele quando o CLI terminar de abrir.

use std::env;
use std::time::{Duration, Instant};

use super::{App, Mode, NoticeLevel, Overlay};
use crate::agents::LaunchMode;
use crate::agents::profile::{Profile, ProfileId};
use crate::chats::ChatId;
use crate::config::settings::{DEFAULT_AGENT, Key, THEMES};
use crate::sessions::Timestamp;
use crate::terminal::TerminalId;

/// De quanto em quanto tempo se confere se o agente recém-aberto já pode
/// receber o prompt.
const FIRST_TICK: Duration = Duration::from_millis(150);
/// Quanto a tela do agente precisa ficar parada para ele ser dado como
/// pronto.
const FIRST_SETTLE: Duration = Duration::from_millis(700);
/// Depois disto sem ficar pronto, o prompt volta para a área de entrada.
const FIRST_LIMIT: Duration = Duration::from_secs(60);

/// Um prompt escrito na tela inicial, à espera de o agente abrir.
#[derive(Debug)]
pub(super) struct FirstPrompt {
    terminal: TerminalId,
    chat: ChatId,
    /// O que vai para o agente.
    text: String,
    /// O que foi digitado (volta para o rascunho se o envio não acontecer).
    typed: String,
    opened: Instant,
}

impl App {
    // -- tela inicial ---------------------------------------------------------

    /// O chat selecionado não tem abas: a tela inicial é a que aparece.
    pub fn is_home(&self) -> bool {
        self.selected_chat()
            .is_some_and(|chat| chat.tabs().is_empty())
    }

    /// O CLI do perfil está instalado?
    pub fn profile_installed(&self, profile: &Profile) -> bool {
        let (path, home) = (self.agent_search_path(), env::var_os("HOME"));
        profile
            .settings
            .resolve_executable(path.as_deref(), home.as_deref())
            .is_ok()
    }

    /// O perfil definido como padrão, se ainda existir.
    pub fn chosen_default_agent(&self) -> Option<&Profile> {
        self.settings
            .default_agent()
            .and_then(|id| self.profile(ProfileId(id)))
    }

    /// O agente aberto quando nenhum é escolhido: o definido como padrão;
    /// sem isso, o primeiro perfil cujo CLI está instalado; sem nenhum
    /// instalado, o primeiro perfil.
    pub fn default_agent(&self) -> Option<&Profile> {
        self.chosen_default_agent()
            .or_else(|| {
                self.profiles()
                    .iter()
                    .find(|profile| self.profile_installed(profile))
            })
            .or_else(|| self.profiles().first())
    }

    /// O agente que um prompt escrito na tela inicial vai abrir.
    pub fn home_agent(&self) -> Option<&Profile> {
        self.home_choice
            .and_then(|id| self.profile(id))
            .or_else(|| self.default_agent())
    }

    /// Um comando sobre o agente, dado na tela inicial: abre o agente dela e
    /// roda `line` quando a conversa estiver aberta (é o agente que diz os
    /// modelos, os esforços e os modos que oferece).
    pub(super) fn open_home_agent_then(&mut self, line: String) -> Result<(), String> {
        let index = self
            .chat_index()
            .ok_or(crate::tr!("select a chat", "selecione um chat"))?;
        let profile = self
            .home_agent()
            .cloned()
            .ok_or(crate::tr!("no agent profile", "nenhum perfil de agente"))?;
        let terminal = self.launch_profile(index, &profile, LaunchMode::New, true)?;
        let line = line.trim().to_string();
        if self.talks.contains_key(&terminal) {
            self.after_ready = Some((terminal, line));
            return Ok(());
        }
        self.run_command_line(&line)
    }

    /// O modelo, o esforço e o resto do perfil, como a tela inicial os
    /// mostra: sem `default` — no lugar dele, o que o agente informou na
    /// última conversa deste perfil, se informou.
    pub fn home_summary(&self, profile: &Profile) -> Vec<String> {
        let settings = &profile.settings;
        let set = |value: &str| !value.is_empty() && value != "default";
        let mut parts = Vec::new();
        for (asked, what) in [(&settings.model, "model"), (&settings.effort, "effort")] {
            if set(asked) {
                parts.push(asked.clone());
            } else if let Some(seen) = self.seen_settings.get(&seen_key(profile.id, what)) {
                parts.push(seen.clone());
            }
        }
        let permissions = settings.permissions.iter().map(|(_, value)| value);
        parts.extend(permissions.filter(|value| set(value)).cloned());
        parts
    }

    /// Passa ao perfil seguinte (ou anterior) na tela inicial. A escolha
    /// vale até o CLT ser fechado; o padrão não muda.
    pub(super) fn cycle_home_agent(&mut self, delta: isize) -> bool {
        let count = self.profiles().len() as isize;
        let Some(current) = self.home_agent().map(|profile| profile.id) else {
            return false;
        };
        let at = self
            .profiles()
            .iter()
            .position(|profile| profile.id == current)
            .unwrap_or(0) as isize;
        let next = (at + delta).rem_euclid(count.max(1)) as usize;
        self.home_choice = self.profiles().get(next).map(|profile| profile.id);
        true
    }

    /// Define (ou, com `None`, esquece) o agente padrão.
    pub(super) fn set_default_agent(&mut self, id: Option<ProfileId>) -> Result<(), String> {
        let saved = match id {
            Some(id) => self
                .store
                .set_setting(DEFAULT_AGENT, &id.0.to_string(), Timestamp::now()),
            None => self.store.unset_setting(DEFAULT_AGENT),
        };
        saved.map_err(|error| {
            crate::trf!(
                "default agent: not saved — {error}",
                "agente padrão: não foi gravado — {error}"
            )
        })?;
        self.settings.set_default_agent(id.map(|id| id.0));
        // A escolha feita na tela inicial dá lugar ao padrão novo.
        self.home_choice = None;
        let said = match self.default_agent() {
            Some(profile) if id.is_some() => crate::trf!(
                "default agent: {}",
                "agente padrão: {}",
                profile.settings.name
            ),
            Some(profile) => crate::trf!(
                "default agent: the first installed ({})",
                "agente padrão: o primeiro instalado ({})",
                profile.settings.name
            ),
            None => crate::tr!(
                "default agent: no profile exists",
                "agente padrão: nenhum perfil existe"
            )
            .to_string(),
        };
        self.notify(said, NoticeLevel::Info);
        Ok(())
    }

    /// Um prompt enviado da tela inicial do chat de posição `index`: abre o
    /// agente e guarda o prompt até ele ficar pronto.
    pub(super) fn submit_home(&mut self, index: usize, text: String, typed: &str) -> bool {
        let Some(profile) = self.home_agent().cloned() else {
            self.notify(
                crate::tr!(
                    "no agent profile: create one in the picker (Esc, n, a)",
                    "nenhum perfil de agente: crie um no seletor (Esc, n, a)"
                ),
                NoticeLevel::Info,
            );
            return true;
        };
        let name = profile.settings.name.clone();
        match self.launch_profile(index, &profile, LaunchMode::New, true) {
            Ok(terminal) => {
                self.load_history(index);
                let chat = &mut self.chats[index];
                let (origin, kept) = (chat.id(), chat.history.push(typed));
                chat.draft.take();
                self.draft_sent(index);
                if kept {
                    self.store_prompt(origin, typed);
                }
                // Numa aba de chat a própria conversa guarda o prompt até
                // abrir.
                if self.queue_talk(terminal, &text) {
                    return true;
                }
                self.first_prompts.push(FirstPrompt {
                    terminal,
                    chat: origin,
                    text,
                    typed: typed.to_string(),
                    opened: Instant::now(),
                });
                self.first_wake = Some(Instant::now() + FIRST_TICK);
                self.notify(
                    crate::trf!(
                        "{name}: opening — the prompt is sent when the agent is ready",
                        "{name}: abrindo — o prompt segue quando o agente estiver pronto"
                    ),
                    NoticeLevel::Info,
                );
            }
            // O rascunho fica: nada foi enviado.
            Err(message) => self.notify(message, NoticeLevel::Error),
        }
        true
    }

    /// Quando conferir de novo os prompts à espera. `None`: não há nenhum.
    pub fn first_due(&self) -> Option<Instant> {
        (!self.first_prompts.is_empty()).then(|| self.first_wake.unwrap_or_else(Instant::now))
    }

    /// A hora marcada chegou: entrega o que já pode ser entregue. Devolve
    /// se a tela mudou.
    pub fn first_tick(&mut self) -> bool {
        self.first_wake = Some(Instant::now() + FIRST_TICK);
        self.first_step(Instant::now())
    }

    pub(super) fn first_step(&mut self, now: Instant) -> bool {
        let mut changed = false;
        for pending in std::mem::take(&mut self.first_prompts) {
            let label = self
                .tab_label(pending.terminal)
                .unwrap_or(crate::tr!("agent", "agente"))
                .to_string();
            let terminal = self
                .manager
                .get(pending.terminal)
                .filter(|terminal| terminal.is_running());
            let failure = match terminal {
                None => Some(
                    crate::tr!(
                        "the agent exited before receiving the prompt",
                        "o agente encerrou antes de receber o prompt"
                    )
                    .to_string(),
                ),
                Some(terminal) => {
                    // Pronto por indício: já escreveu algo e a tela parou.
                    // Um prompt de várias linhas espera a colagem
                    // delimitada — sem ela cada quebra sairia como um Enter.
                    let pasting = terminal.input_modes().bracketed_paste;
                    let ready = terminal.has_spoken()
                        && terminal.since_last_output() >= FIRST_SETTLE
                        && (pasting || !pending.text.contains('\n'));
                    if ready {
                        terminal.submit(&pending.text).err().map(|e| e.to_string())
                    } else if now.duration_since(pending.opened) >= FIRST_LIMIT {
                        Some(
                            crate::tr!(
                                "the agent did not become ready to receive the prompt",
                                "o agente não ficou pronto para receber o prompt"
                            )
                            .to_string(),
                        )
                    } else {
                        self.first_prompts.push(pending);
                        continue;
                    }
                }
            };
            changed = true;
            if let Some(why) = failure {
                // O texto volta para a área de entrada do chat, se ela
                // estiver vazia: o que o usuário escreveu depois não some.
                if let Some(chat) = self
                    .chats
                    .iter_mut()
                    .find(|chat| chat.id() == pending.chat)
                    .filter(|chat| chat.draft.is_blank())
                {
                    chat.draft.set_text(&pending.typed);
                }
                self.notify(
                    crate::trf!(
                        "{label}: {why} — it went back to the input area",
                        "{label}: {why} — ele voltou para a área de entrada"
                    ),
                    NoticeLevel::Error,
                );
            }
        }
        if self.first_prompts.is_empty() {
            self.first_wake = None;
        }
        changed
    }

    // -- temas ----------------------------------------------------------------

    /// Nome do tema a desenhar: o que está sendo experimentado na janela de
    /// temas ou, fora dela, o das configurações.
    pub fn theme_name(&self) -> &'static str {
        self.theme_preview.unwrap_or_else(|| self.settings.theme())
    }

    /// Na primeira abertura do CLT (ninguém escolheu um tema ainda),
    /// oferece a escolha. Devolve se a janela foi aberta.
    pub fn offer_theme(&mut self) -> bool {
        if self.settings.theme_chosen() || *self.overlay() != Overlay::None {
            return false;
        }
        self.show_themes();
        true
    }

    /// Abre a janela de temas, com o tema em uso marcado.
    pub(super) fn show_themes(&mut self) {
        let current = self.settings.theme();
        let selected = THEMES.iter().position(|name| *name == current).unwrap_or(0);
        self.theme_preview = Some(THEMES[selected]);
        self.set_overlay(Overlay::Themes { selected });
    }

    /// Marca outro tema na janela: a tela já passa a usá-lo, para ver.
    pub(super) fn move_themes(&mut self, delta: isize) -> bool {
        let Overlay::Themes { selected } = self.overlay else {
            return false;
        };
        let next = (selected as isize + delta).rem_euclid(THEMES.len() as isize) as usize;
        self.pick_theme(next)
    }

    pub(super) fn pick_theme(&mut self, index: usize) -> bool {
        if !matches!(self.overlay, Overlay::Themes { .. }) || index >= THEMES.len() {
            return false;
        }
        self.overlay = Overlay::Themes { selected: index };
        self.theme_preview = Some(THEMES[index]);
        true
    }

    /// Enter na janela de temas: o tema marcado passa a ser o do CLT.
    pub(super) fn accept_theme(&mut self, selected: usize) -> bool {
        self.theme_preview = None;
        self.overlay = Overlay::None;
        let name = THEMES.get(selected).copied().unwrap_or(THEMES[0]);
        if let Err(message) = self.change_setting(Key::Theme, name) {
            self.notify(message, NoticeLevel::Error);
        }
        self.offer_team();
        true
    }

    /// Esc na janela de temas: fica o tema que estava. Na primeira
    /// abertura isso também é uma escolha — a janela não volta sozinha.
    pub(super) fn cancel_themes(&mut self) -> bool {
        self.theme_preview = None;
        self.overlay = Overlay::None;
        if !self.settings.theme_chosen() {
            let kept = self.settings.theme();
            // Se não der para gravar, a janela volta na próxima abertura.
            let _ = self.change_setting(Key::Theme, kept);
            self.notify(
                crate::tr!(
                    "theme: keeping the default — /settings theme changes it anytime",
                    "tema: fica o padrão — /settings theme muda quando quiser"
                ),
                NoticeLevel::Info,
            );
        }
        if self.mode == Mode::Terminal && !self.can_focus_terminal() {
            self.mode = Mode::Navigation;
        }
        self.offer_team();
        true
    }
}

/// A chave com que o que um agente informou é guardado.
pub(super) fn seen_key(profile: ProfileId, what: &str) -> String {
    format!("seen:{}:{what}", profile.0)
}
