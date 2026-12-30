//! O trabalho em equipe de um chat dentro da aplicação: quem é o chat
//! principal, as abas da equipe, e o que o CLT leva de uma para a outra.
//!
//! As regras estão em [`crate::team::flow`]. Aqui se abrem as abas (ao fundo:
//! o que o usuário está fazendo não muda), entregam-se os prompts e mostram-se
//! os recados. Um pedido de aprovação de um agente nunca é respondido aqui.

use std::collections::HashMap;

use super::palette::InfoLine;
use super::persist::Past;
use super::talk::{Phase, Talk};
use super::usage::{muted, note, paragraph, row};
use super::{App, Confirm, NoticeLevel, Overlay};
use crate::agents::{Interface, LaunchMode, Profile};
use crate::chats::ChatId;
use crate::roles::same_name;
use crate::sessions::{SessionId, Timestamp};
use crate::team::AgentRef;
use crate::team::flow::{self, Delivery, Effect, Flow, TurnEnd};
use crate::team::members::Members;
use crate::terminal::TerminalId;
use crate::{tr, trf};

/// Colunas de um recado repetidas no aviso do rodapé.
const NOTICE_CHARS: usize = 90;

/// O trabalho em equipe de cada chat, e como ele está no banco.
#[derive(Default)]
pub(super) struct Flows {
    chats: HashMap<ChatId, Flow>,
    stored: HashMap<ChatId, String>,
    /// Recados à espera de o chat principal parar de responder.
    posts: HashMap<ChatId, Vec<(String, String)>>,
}

fn tab_ref(id: TerminalId) -> AgentRef {
    AgentRef(id.0)
}

impl App {
    // -- consultas -------------------------------------------------------------

    fn flow(&self, chat: ChatId) -> Option<&Flow> {
        self.flows.chats.get(&chat)
    }

    fn chat_of_tab(&self, id: TerminalId) -> Option<ChatId> {
        self.find_tab(id).map(|(chat, _)| chat.id())
    }

    /// A equipe do projeto do chat, se ela vale neste chat.
    fn flow_team(&self, chat: ChatId) -> Option<&Members> {
        if self.flow(chat).is_some_and(|flow| flow.off) {
            return None;
        }
        self.project_team(self.chat(chat)?.session())
    }

    /// O chat trabalha em equipe?
    pub fn chat_has_team(&self, chat: ChatId) -> bool {
        self.flow_team(chat).is_some()
    }

    /// Alguém da equipe trabalha agora em um chat do projeto?
    pub(super) fn flow_is_running_in(&self, session: SessionId) -> bool {
        self.chats_of(session)
            .any(|chat| self.flow(chat.id()).is_some_and(Flow::is_running))
    }

    /// O trabalho em equipe de algum chat espera o usuário?
    pub(super) fn flow_waits(&self) -> bool {
        self.flows
            .chats
            .iter()
            .any(|(chat, flow)| flow.waits() && self.chat_has_team(*chat))
    }

    /// O pedido que espera a confirmação do usuário no chat.
    pub fn flow_brief(&self, chat: ChatId) -> Option<(&str, &str)> {
        let brief = self.flow(chat)?.brief.as_deref()?;
        Some((self.flow_team(chat)?.leader.as_str(), brief))
    }

    /// A role que a aba `id` tem na equipe do chat dela.
    fn flow_role(&self, id: TerminalId) -> Option<&str> {
        let flow = self.flow(self.chat_of_tab(id)?)?;
        flow.seat_at(tab_ref(id)).map(|seat| seat.role.as_str())
    }

    /// O perfil com que a conversa da aba `id` é aberta de novo: com a role
    /// que ela tem na equipe.
    pub(super) fn seated(&self, id: TerminalId, profile: &Profile) -> Profile {
        let mut profile = profile.clone();
        if let Some(role) = self.flow_role(id) {
            profile.settings.role = role.to_string();
        }
        profile
    }

    // -- o que o usuário escreve -------------------------------------------------

    /// Antes de um prompt do usuário seguir para a aba `id`: a primeira
    /// conversa em que ele escreve é o chat principal, e fica sabendo da
    /// equipe e das notícias dela junto com o prompt.
    pub(super) fn flow_brief_front(&mut self, id: TerminalId) {
        let Some(chat) = self.chat_of_tab(id) else {
            return;
        };
        let Some(team) = self.flow_team(chat).cloned() else {
            return;
        };
        if !self.talks.get(&id).is_some_and(Talk::takes_prompt) {
            return;
        }
        let flow = self.flows.chats.entry(chat).or_default();
        let tab = tab_ref(id);
        if flow.seat_at(tab).is_some() {
            return;
        }
        if flow.front.is_none() {
            flow.front = Some(tab);
            flow.front_told = false;
        }
        if flow.front != Some(tab) {
            return;
        }
        let mut parts = Vec::new();
        if !std::mem::replace(&mut flow.front_told, true) {
            parts.push(flow::front_guide(&team));
        }
        let heard = std::mem::take(&mut flow.heard);
        if !heard.is_empty() {
            parts.push(trf!(
                "[CLT] News from the team since your last answer (the user already saw it):\n\n{}",
                "[CLT] Notícias da equipe desde a sua última resposta (o usuário já as viu):\n\n{}",
                heard.join("\n\n")
            ));
        }
        if let Some(talk) = self.talks.get_mut(&id) {
            talk.add_preface(parts);
        }
        self.save_flow(chat);
    }

    /// O usuário escreveu `text` na aba `id`, e o prompt seguiu.
    pub(super) fn flow_user_said(&mut self, id: TerminalId, text: &str) {
        if let Some(chat) = self.chat_of_tab(id)
            && let Some(flow) = self.flows.chats.get_mut(&chat)
            && flow.seat_at(tab_ref(id)).is_some()
        {
            flow.user_said(tab_ref(id), text);
            self.flow_step(chat);
        }
    }

    // -- o que os agentes fazem ----------------------------------------------------

    /// O turno da aba `id` terminou. Devolve se isso é assunto só da equipe:
    /// o usuário não é chamado para ver o fim de cada tarefa.
    pub(super) fn flow_ended(&mut self, id: TerminalId, end: &TurnEnd, shown: bool) -> bool {
        let Some(chat) = self.chat_of_tab(id) else {
            return false;
        };
        let Some(team) = self.flow_team(chat).cloned() else {
            // A equipe deixou de valer com o turno em andamento.
            let flow = self.flows.chats.get_mut(&chat);
            if let Some(seat) = flow.and_then(|flow| flow.seat_at_mut(tab_ref(id))) {
                seat.running = false;
            }
            return false;
        };
        let Some(talk) = self.talks.get(&id) else {
            return false;
        };
        let (all, last) = talk.turn_text();
        let tab = tab_ref(id);
        let Some(flow) = self.flows.chats.get_mut(&chat) else {
            return false;
        };
        if flow.front == Some(tab) {
            let ready = *end == TurnEnd::Completed && flow.front_answered(&all);
            self.flow_flush(chat);
            if ready {
                self.flow_offer(chat, id, shown);
            }
            self.save_flow(chat);
            return false;
        }
        let Some(seat) = flow.seat_at(tab) else {
            return false;
        };
        let by_user = seat.said.is_some();
        let effects = flow.ended(tab, end, &all, &last, &team);
        let calls = !effects.is_empty();
        self.flow_apply(chat, Some(id), effects);
        self.flow_step(chat);
        *end == TurnEnd::Completed && !by_user && !calls
    }

    /// O pedido está pronto: pergunta se é para começar, se o usuário está
    /// olhando e não está escrevendo; senão, deixa dito.
    fn flow_offer(&mut self, chat: ChatId, id: TerminalId, shown: bool) {
        if let Some(talk) = self.talks.get_mut(&id) {
            talk.tell(tr!(
                "request ready for the team — /team start hands it over",
                "pedido pronto para a equipe — /team start entrega"
            ));
        }
        let blank = self.draft().is_none_or(|draft| draft.is_blank())
            && !self.talks.get(&id).is_some_and(Talk::has_waiting);
        if shown && blank && self.overlay == Overlay::None {
            self.set_overlay(Overlay::Confirm(Confirm::TeamStart(chat)));
        } else {
            self.call_user(shown);
            self.notify(
                tr!(
                    "request ready for the team · /team start hands it over",
                    "pedido pronto para a equipe · /team start entrega"
                ),
                NoticeLevel::Attention,
            );
        }
    }

    fn flow_apply(&mut self, chat: ChatId, about: Option<TerminalId>, effects: Vec<Effect>) {
        for effect in effects {
            let (from, text, level) = match effect {
                Effect::Post { from, text } => {
                    if let Some(flow) = self.flows.chats.get_mut(&chat) {
                        flow.heard.push(format!("{from}: {text}"));
                    }
                    (from, text, NoticeLevel::Attention)
                }
                Effect::Halted(why) => (
                    "CLT".to_string(),
                    trf!(
                        "the team stopped — {why}. /team start continues.",
                        "a equipe parou — {why}. /team start continua."
                    ),
                    NoticeLevel::Error,
                ),
                Effect::Paused => {
                    self.notify(
                        tr!(
                            "team paused · write to whoever you stopped, or /team start continues",
                            "equipe em pausa · escreva a quem você parou, ou /team start continua"
                        ),
                        NoticeLevel::Info,
                    );
                    continue;
                }
            };
            let first = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
            let short: String = first.chars().take(NOTICE_CHARS).collect();
            let said = format!("{from}: {}", short.trim());
            self.flows.posts.entry(chat).or_default().push((from, text));
            self.call_user(false);
            match about {
                Some(id) => self.notify_state(id, said, level),
                None => self.notify(said, level),
            }
        }
        self.flow_flush(chat);
    }

    /// Mostra no chat principal os recados que esperam. Enquanto ele responde,
    /// esperam: um recado no meio da resposta a partiria em duas.
    fn flow_flush(&mut self, chat: ChatId) {
        let Some(front) = self.flow(chat).and_then(|flow| flow.front) else {
            return;
        };
        let id = TerminalId(front.0);
        let Some(talk) = self
            .talks
            .get_mut(&id)
            .filter(|talk| talk.phase != Phase::Working)
        else {
            return;
        };
        let posts = self.flows.posts.remove(&chat).unwrap_or_default();
        if posts.is_empty() {
            return;
        }
        for (from, text) in posts {
            talk.hear(from, text);
        }
        self.save_talk(id, None);
    }

    /// Entrega tudo o que pode ser entregue agora no chat.
    pub(super) fn flow_step(&mut self, chat: ChatId) {
        let parallel = self.settings.team_parallel();
        while let Some(team) = self.flow_team(chat).cloned() {
            let Some(mut flow) = self.flows.chats.remove(&chat) else {
                break;
            };
            let next = flow.next(
                &team,
                parallel,
                |tab| {
                    self.talks.get(&TerminalId(tab.0)).is_none_or(|talk| {
                        // O que o usuário deixou na fila vem antes.
                        matches!(talk.phase, Phase::Idle | Phase::Closed { .. })
                            && !talk.has_waiting()
                    })
                },
                |role| {
                    self.role_called(role)
                        .map_or(String::new(), |role| role.summary().to_string())
                },
            );
            self.flows.chats.insert(chat, flow);
            let Some(next) = next else {
                break;
            };
            match self.flow_deliver(chat, &team, &next) {
                // A conversa está sendo retomada: a entrega é feita quando ela
                // abrir, sabendo o que o agente ainda lembra.
                Ok(None) => {}
                Ok(Some(id)) => {
                    if let Some(flow) = self.flows.chats.get_mut(&chat) {
                        flow.delivered(&next, tab_ref(id));
                    }
                }
                Err(why) => {
                    if let Some(flow) = self.flows.chats.get_mut(&chat) {
                        flow.paused = true;
                    }
                    let why = format!("{}: {why}", next.role);
                    self.flow_apply(chat, None, vec![Effect::Halted(why)]);
                }
            }
        }
        self.save_flow(chat);
        self.team_refresh_window();
    }

    /// Entrega uma mensagem, abrindo (ou retomando) a aba de quem a recebe.
    fn flow_deliver(
        &mut self,
        chat: ChatId,
        team: &Members,
        next: &Delivery,
    ) -> Result<Option<TerminalId>, String> {
        let gone = || tr!("the chat no longer exists", "o chat não existe mais").to_string();
        let index = self
            .chats
            .iter()
            .position(|known| known.id() == chat)
            .ok_or_else(gone)?;
        let tab = self
            .flow(chat)
            .and_then(|flow| flow.seat(&next.role)?.tab)
            .map(|tab| TerminalId(tab.0))
            .filter(|id| self.talks.contains_key(id));
        let id = match tab {
            Some(id) if self.talk_is_live(id) => id,
            Some(id) => {
                let tabs = &self.chats[index].tabs;
                let position = tabs
                    .iter()
                    .position(|tab| tab.terminal == id)
                    .ok_or_else(gone)?;
                let past = Past::of(&tabs[position]).ok_or_else(gone)?;
                let profile = self.profile(past.profile).cloned().ok_or_else(|| {
                    tr!("the profile was removed", "o perfil foi removido").to_string()
                })?;
                self.resume_talk(index, position, &profile, &past, false)?;
                return Ok(None);
            }
            None => {
                let agent = team
                    .with_role(&next.role)
                    .map(|member| member.agent.as_str())
                    .ok_or_else(|| {
                        tr!(
                            "this role left the team (/team on)",
                            "esta role saiu da equipe (/team on)"
                        )
                        .to_string()
                    })?;
                let mut profile = self
                    .profiles
                    .iter()
                    .find(|profile| same_name(&profile.settings.name, agent))
                    .cloned()
                    .ok_or_else(|| {
                        trf!(
                            "agent \"{agent}\" does not exist (/team on chooses another)",
                            "o agente \"{agent}\" não existe (/team on escolhe outro)"
                        )
                    })?;
                profile.settings.role.clone_from(&next.role);
                // É no chat do CLT que se sabe quando um agente terminou.
                profile.settings.interface = Interface::Chat;
                let label = format!("{} · {}", next.role, profile.settings.name);
                self.open_talk(index, &profile, LaunchMode::New, false, &label)?
            }
        };
        let talk = self.talks.get_mut(&id).ok_or_else(gone)?;
        talk.deliver(&next.from, &next.text)?;
        self.talk_changed(id, false);
        Ok(Some(id))
    }

    /// A aba `id` foi fechada.
    pub(super) fn flow_tab_closed(&mut self, chat: ChatId, id: TerminalId) {
        if let Some(flow) = self.flows.chats.get_mut(&chat) {
            let effects = flow.tab_closed(tab_ref(id));
            self.flow_apply(chat, None, effects);
            self.flow_step(chat);
        }
    }

    /// A conversa da aba `id` foi aberta do zero.
    pub(super) fn flow_forgot(&mut self, id: TerminalId) {
        if let Some(chat) = self.chat_of_tab(id)
            && let Some(flow) = self.flows.chats.get_mut(&chat)
        {
            flow.forgot(tab_ref(id));
        }
    }

    /// A aba `id` mudou de registro ou de situação: grava, e entrega o que
    /// esperava por ela.
    pub(super) fn flow_moved(&mut self, id: TerminalId) {
        if let Some(chat) = self.chat_of_tab(id)
            && self.flows.chats.contains_key(&chat)
        {
            self.flow_step(chat);
        }
    }

    // -- /team -------------------------------------------------------------------

    fn flow_chat(&self) -> Result<ChatId, String> {
        let chat = self
            .selected_chat()
            .ok_or_else(|| tr!("select a chat", "selecione um chat"))?;
        let session = chat.session();
        match self.project_teams.get(&session) {
            Some(Ok(_)) => Ok(chat.id()),
            Some(Err(why)) => Err(why.clone()),
            None => Err(tr!(
                "the team is off in this project: /team on turns it on",
                "a equipe está desligada neste projeto: /team on liga"
            )
            .to_string()),
        }
    }

    /// `/team start`: entrega o pedido pronto, ou continua de onde parou.
    pub(super) fn flow_start(&mut self) -> Result<(), String> {
        let chat = self.flow_chat()?;
        self.flow_begin(chat)
    }

    pub(super) fn flow_begin(&mut self, chat: ChatId) -> Result<(), String> {
        let team = self.flow_team(chat).cloned().ok_or_else(|| {
            tr!(
                "the team is off in this chat: /team chat-on turns it on",
                "a equipe está desligada neste chat: /team chat-on liga"
            )
            .to_string()
        })?;
        let flow = self.flows.chats.entry(chat).or_default();
        flow.start(&team.leader)?;
        self.notify(
            trf!(
                "the team is working; {} tells you the news here",
                "a equipe está trabalhando; {} avisa das novidades aqui",
                team.leader
            ),
            NoticeLevel::Info,
        );
        self.flow_step(chat);
        Ok(())
    }

    /// `/team chat-off` e `/team chat-on`: só neste chat.
    pub(super) fn flow_switch(&mut self, on: bool) -> Result<(), String> {
        let chat = self.flow_chat()?;
        if !on && self.flow(chat).is_some_and(Flow::is_running) {
            return Err(tr!(
                "the team is working in this chat: /team cancel pauses it",
                "a equipe está trabalhando neste chat: /team cancel a põe em pausa"
            )
            .to_string());
        }
        let flow = self.flows.chats.entry(chat).or_default();
        if flow.off != on {
            return Err(if on {
                tr!(
                    "the team is already on in this chat",
                    "a equipe já está ligada neste chat"
                )
            } else {
                tr!(
                    "the team is already off in this chat",
                    "a equipe já está desligada neste chat"
                )
            }
            .to_string());
        }
        flow.off = !on;
        // A conversa é avisada: ela já podia saber da equipe.
        let front = flow.front.map(|tab| TerminalId(tab.0));
        if !on && std::mem::take(&mut flow.front_told) {
            flow.brief = None;
            if let Some(talk) = front.and_then(|id| self.talks.get_mut(&id)) {
                talk.add_preface(vec![
                    tr!(
                        "[CLT] The user turned the team off in this chat: do the work yourself, without the \"clt\" blocks.",
                        "[CLT] O usuário desligou a equipe neste chat: faça o trabalho você mesmo, sem os blocos \"clt\"."
                    )
                    .to_string(),
                ]);
            }
        }
        self.save_flow(chat);
        self.notify(
            if on {
                tr!(
                    "team on in this chat: talk normally, and confirm when the request is ready",
                    "equipe ligada neste chat: converse normalmente e confirme quando o pedido estiver pronto"
                )
            } else {
                tr!(
                    "team off in this chat only; /team chat-on turns it back on",
                    "equipe desligada só neste chat; /team chat-on liga de novo"
                )
            },
            NoticeLevel::Info,
        );
        Ok(())
    }

    /// `/team cancel` sem um plano em execução: interrompe quem trabalha e põe
    /// a equipe em pausa. Devolve se havia o que parar.
    pub(super) fn flow_pause(&mut self, chat: ChatId) -> bool {
        let Some(flow) = self.flows.chats.get_mut(&chat) else {
            return false;
        };
        if flow.paused || !(flow.is_running() || flow.has_work()) {
            return false;
        }
        flow.paused = true;
        let tabs: Vec<TerminalId> = flow
            .seats
            .iter()
            .filter(|seat| seat.running)
            .filter_map(|seat| seat.tab.map(|tab| TerminalId(tab.0)))
            .collect();
        for id in tabs {
            self.take_back_waiting(id);
            if let Some(talk) = self.talks.get_mut(&id) {
                talk.cancel();
            }
        }
        self.notify(
            tr!(
                "team paused · /team start continues",
                "equipe em pausa · /team start continua"
            ),
            NoticeLevel::Info,
        );
        self.save_flow(chat);
        true
    }

    /// A parte da janela `/team` que fala do trabalho neste chat.
    pub(super) fn flow_lines(&self, chat: ChatId) -> Vec<InfoLine> {
        let mut lines = Vec::new();
        let on = self
            .chat(chat)
            .is_some_and(|chat| self.project_team(chat.session()).is_some());
        if !on {
            return lines;
        }
        lines.push(InfoLine::Heading(tr!("This chat", "Este chat").to_string()));
        let empty = Flow::default();
        let flow = self.flow(chat).unwrap_or(&empty);
        let status = if flow.off {
            tr!(
                "off only here — /team chat-on turns it on",
                "desligada só aqui — /team chat-on liga"
            )
        } else if flow.brief.is_some() {
            tr!(
                "request ready — /team start hands it over",
                "pedido pronto — /team start entrega"
            )
        } else if flow.waits() {
            tr!(
                "paused — /team start continues",
                "em pausa — /team start continua"
            )
        } else if flow.is_running() || flow.has_work() {
            tr!("working", "trabalhando")
        } else {
            tr!("on, with nothing to do", "ligada, sem trabalho")
        };
        lines.push(muted(tr!("Status", "Situação"), status));
        for seat in &flow.seats {
            let about = if seat.running {
                match seat.tab.and_then(|t| self.talks.get(&TerminalId(t.0))) {
                    Some(talk) if talk.pending_approval().is_some() => tr!(
                        "waits for your approval, in its tab",
                        "espera a sua aprovação, na aba dela"
                    ),
                    _ => tr!("working", "trabalhando"),
                }
            } else if seat.task.is_some() {
                tr!("interrupted", "interrompida")
            } else if !seat.inbox.is_empty() {
                tr!("waiting for its turn", "espera a vez")
            } else if flow
                .results
                .iter()
                .any(|result| same_name(&result.role, &seat.role))
            {
                tr!(
                    "done; the others are still working",
                    "terminou; os demais ainda trabalham"
                )
            } else {
                tr!("free", "livre")
            };
            lines.push(row(format!("  {}", seat.role), about));
        }
        if flow.seats.is_empty() && !flow.off {
            paragraph(
                &mut lines,
                tr!(
                    "Talk normally in this chat. When the request is ready, CLT asks you to confirm and hands it to whoever leads.",
                    "Converse normalmente neste chat. Quando o pedido estiver pronto, o CLT pede a sua confirmação e o entrega para quem lidera."
                ),
            );
        } else if !flow.off {
            note(
                &mut lines,
                tr!(
                    "you can talk to anyone in their tab; whoever leads is told",
                    "você pode falar com qualquer um na aba dele; quem lidera é avisado"
                ),
            );
        }
        lines.push(InfoLine::Blank);
        lines
    }

    // -- banco ---------------------------------------------------------------------

    /// Traz do banco o trabalho em equipe de cada chat, já com as abas.
    pub(super) fn restore_flows(&mut self) {
        let saved = match self.store.flows() {
            Ok(saved) => saved,
            Err(error) => {
                tracing::warn!(%error, "trabalho em equipe não lido");
                return;
            }
        };
        for (chat, text) in saved {
            let Some(known) = self.chat(chat) else {
                continue;
            };
            let tab = |record: u64| {
                known
                    .tabs
                    .iter()
                    .find(|tab| tab.record().is_some_and(|id| u64::from(id.0) == record))
                    .map(|tab| tab_ref(tab.terminal))
            };
            if let Some(flow) = Flow::decode(&text, tab) {
                self.flows.chats.insert(chat, flow);
                self.flows.stored.insert(chat, text);
            }
        }
    }

    /// Grava o trabalho em equipe do chat, se mudou.
    pub(super) fn save_flow(&mut self, chat: ChatId) {
        let Some(flow) = self.flow(chat) else {
            return;
        };
        let text = flow.encode(|tab| {
            let (_, tab) = self.find_tab(TerminalId(tab.0))?;
            tab.record().map(|record| u64::from(record.0))
        });
        if self.flows.stored.get(&chat) == Some(&text) {
            return;
        }
        match self.store.save_flow(chat, &text, Timestamp::now()) {
            Ok(()) => {
                self.flows.stored.insert(chat, text);
            }
            Err(error) => tracing::warn!(%error, "trabalho em equipe não gravado"),
        }
    }

    /// Na saída: o que estava em andamento volta em pausa na próxima vez.
    pub(super) fn save_flows(&mut self) {
        let chats: Vec<ChatId> = self.flows.chats.keys().copied().collect();
        for chat in chats {
            self.save_flow(chat);
        }
    }

    /// O chat foi removido.
    pub(super) fn drop_flow(&mut self, chat: ChatId) {
        self.flows.chats.remove(&chat);
        self.flows.stored.remove(&chat);
        self.flows.posts.remove(&chat);
    }
}
