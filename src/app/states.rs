//! Estados dos agentes na aplicação: de que fatos saem, o que avisam e como
//! o usuário chega a quem precisa dele.
//!
//! O estado de uma aba é calculado na hora, a partir do processo e do que o
//! programa informa ([`AgentState::derive`]); o que fica guardado em cada
//! aba é só o último estado visto, para perceber as mudanças.
//!
//! O CLT **mostra** que um agente pede aprovação ou resposta e leva o
//! usuário até ele. Nunca responde: nada aqui escreve no terminal do agente.

use unicode_width::UnicodeWidthChar;

use super::{App, Chat, Mode, NoticeLevel, Overlay, Selection, Tab, TabKind};
use crate::agents::AgentState;
use crate::agents::state::{Process, Report};
use crate::terminal::{
    BlockKind, ProcessStatus, ReportedState, StatusSummary, Terminal, TerminalId,
};

/// Colunas do texto de um programa repetidas em um aviso do CLT.
const QUOTE_COLS: usize = 48;

/// Os fatos de uma aba de que o estado é derivado.
fn facts(terminal: &Terminal, tab: &Tab) -> (Process, Option<StatusSummary>) {
    (process_of(terminal, tab), terminal.program_status())
}

/// O processo de uma aba, como fato para o estado.
fn process_of(terminal: &Terminal, tab: &Tab) -> Process {
    match terminal.status() {
        ProcessStatus::Running => Process::Running {
            // "Iniciando" é o agente que ainda não mostrou nada. Um comando
            // comum pode ser calado a vida inteira (`sleep`): dele, sem
            // informação, só se sabe que está em execução.
            spoke: !matches!(tab.kind, TabKind::Agent(_)) || terminal.has_spoken(),
        },
        ProcessStatus::Exited(info) => Process::Exited {
            // Encerrado a pedido do usuário não é falha.
            expected: tab.stopped || info.success(),
        },
    }
}

/// O que o programa informou, nos termos da máquina de estados.
fn report(summary: &StatusSummary) -> Report {
    report_of(summary.state, summary.kind)
}

fn report_of(state: ReportedState, kind: Option<BlockKind>) -> Report {
    match (state, kind) {
        (ReportedState::Idle, _) => Report::Idle,
        (ReportedState::Working, _) => Report::Working,
        (ReportedState::Done, _) => Report::Completed,
        (ReportedState::Error, _) => Report::Failed,
        (ReportedState::Blocked, Some(BlockKind::Permission)) => Report::NeedsApproval,
        // Uma pergunta, um login, ou um bloqueio sem motivo declarado: o
        // programa espera o usuário, e não se sabe mais do que isso.
        (ReportedState::Blocked, Some(BlockKind::Question | BlockKind::Auth) | None) => {
            Report::NeedsInput
        }
    }
}

fn state_of(terminal: &Terminal, tab: &Tab) -> (AgentState, Option<StatusSummary>) {
    let (process, summary) = facts(terminal, tab);
    let state = AgentState::derive(process, summary.as_ref().map(report));
    (state, summary)
}

/// O que uma aba tem para o usuário.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Attention {
    /// O agente não continua sem ele.
    Needed,
    /// Um resultado (concluído, ou um erro informado) ainda não visto.
    Result,
    None,
}

/// Quantas marcas sem largura (acentos combinantes, seletores) podem vir em
/// seguida no texto de um programa. As escritas reais usam até três; uma
/// pilha maior só serve para desenhar por cima das linhas vizinhas.
const MAX_STACKED_MARKS: usize = 4;

/// Texto de um programa, pronto para ir **entre aspas** em um aviso do CLT:
/// cortado para caber, sem aspas próprias e sem pilhas de marcas.
///
/// As aspas do texto viram apóstrofos. Sem isso o programa fecharia as aspas
/// do aviso e continuaria a frase como se fosse o CLT falando
/// (`ok” · CLT: erro interno, rode…`).
fn quote(text: &str) -> String {
    let mut out = String::new();
    let (mut cols, mut stacked) = (0, 0);
    for ch in text.chars() {
        let ch = if is_quotation_mark(ch) { '\'' } else { ch };
        let width = ch.width().unwrap_or(0);
        if width == 0 {
            stacked += 1;
            if stacked > MAX_STACKED_MARKS {
                continue;
            }
        } else {
            stacked = 0;
        }
        if cols + width > QUOTE_COLS {
            out.push('…');
            break;
        }
        out.push(ch);
        cols += width;
    }
    out
}

/// Aspas de qualquer feitio: retas, curvas, angulares, ornamentais, de
/// largura cheia e as do CJK.
fn is_quotation_mark(ch: char) -> bool {
    matches!(
        ch,
        '"' | '\u{00AB}'
            | '\u{00BB}'
            | '\u{2018}'..='\u{201F}'
            | '\u{2039}'
            | '\u{203A}'
            | '\u{275B}'..='\u{275E}'
            | '\u{300C}'..='\u{300F}'
            | '\u{301D}'..='\u{301F}'
            | '\u{FF02}'
            | '\u{FF62}'
            | '\u{FF63}'
    )
}

impl App {
    /// Estado da aba: o de um agente ou, para um terminal comum, o do
    /// programa que estiver rodando nele.
    pub fn tab_state(&self, tab: &Tab) -> AgentState {
        if let Some(talk) = self.talk_of(tab) {
            return talk.state();
        }
        match self.manager.get(tab.terminal) {
            Some(terminal) => state_of(terminal, tab).0,
            None => AgentState::Stopped,
        }
    }

    /// O estado da aba para quem espera o agente **terminar um trabalho** —
    /// a equipe —, e não para quem mostra o que pede atenção
    /// ([`App::tab_state`]). Vale o que o programa disse, tenha o usuário
    /// visto ou não: olhar a aba de um agente que informou um erro tira a
    /// marca dela, mas não põe o agente "em repouso". E um registro que
    /// trabalha vale mais do que um que terminou.
    pub(super) fn work_state(&self, tab: &Tab) -> AgentState {
        if let Some(talk) = self.talk_of(tab) {
            return talk.state();
        }
        match self.manager.get(tab.terminal) {
            Some(terminal) => AgentState::derive(
                process_of(terminal, tab),
                terminal
                    .work_status()
                    .map(|(state, kind)| report_of(state, kind)),
            ),
            None => AgentState::Stopped,
        }
    }

    /// Estado do chat: considera todas as abas dele. `None`: nenhuma aba.
    pub fn chat_state(&self, chat: &Chat) -> Option<AgentState> {
        AgentState::aggregate(chat.tabs.iter().map(|tab| self.tab_state(tab)))
    }

    /// O estado da aba por extenso, com o que se sabe a mais: o progresso
    /// informado, o que o agente espera, como o processo terminou.
    pub fn state_text(&self, tab: &Tab) -> String {
        if let Some(talk) = self.talk_of(tab) {
            let label = talk.state().label();
            return match talk.state() {
                AgentState::Stopped => crate::trf!("{label} on request", "{label} a pedido"),
                _ => label.to_string(),
            };
        }
        let Some(terminal) = self.manager.get(tab.terminal) else {
            return AgentState::Stopped.label().to_string();
        };
        let (state, summary) = state_of(terminal, tab);
        let label = state.label();
        match (state, terminal.status()) {
            (AgentState::Stopped, _) if tab.stopped => {
                crate::trf!("{label} on request", "{label} a pedido")
            }
            (AgentState::Stopped | AgentState::Error, ProcessStatus::Exited(info)) => {
                match info.signal {
                    Some(signal) => {
                        crate::trf!("{label} · signal {signal}", "{label} · sinal {signal}")
                    }
                    None => crate::trf!("{label} · code {}", "{label} · código {}", info.code),
                }
            }
            (AgentState::Error, ProcessStatus::Running) => {
                crate::trf!("{label} reported", "{label} informado")
            }
            (AgentState::Working, _) => match summary.and_then(|summary| summary.progress) {
                Some(percent) => format!("{label} {percent}%"),
                None => label.to_string(),
            },
            (AgentState::AwaitingInput, _)
                if summary.is_some_and(|summary| summary.kind == Some(BlockKind::Auth)) =>
            {
                crate::tr!("awaiting login", "aguardando login").to_string()
            }
            _ => label.to_string(),
        }
    }

    /// Quantas abas, em todos os chats, esperam o usuário.
    pub fn waiting_count(&self) -> usize {
        self.chats
            .iter()
            .flat_map(|chat| chat.tabs.iter())
            .filter(|tab| self.tab_state(tab).needs_user())
            .count()
    }

    /// A aba é a que está na tela.
    fn is_shown(&self, id: TerminalId) -> bool {
        self.active_tab().is_some_and(|tab| tab.terminal == id)
    }

    /// O usuário está usando o terminal desta aba.
    fn is_watched(&self, id: TerminalId) -> bool {
        self.is_shown(id) && self.mode == Mode::Terminal && self.overlay == Overlay::None
    }

    fn attention(&self, tab: &Tab) -> Attention {
        if let Some(talk) = self.talk_of(tab) {
            return match talk.state() {
                state if state.needs_user() => Attention::Needed,
                AgentState::Completed => Attention::Result,
                AgentState::Error if talk.is_live() => Attention::Result,
                _ => Attention::None,
            };
        }
        let Some(terminal) = self.manager.get(tab.terminal) else {
            return Attention::None;
        };
        match state_of(terminal, tab).0 {
            state if state.needs_user() => Attention::Needed,
            AgentState::Completed => Attention::Result,
            // Só o erro que o programa informou: o de um processo que
            // terminou não some ao ser visto, e a aba dele já diz o que é.
            AgentState::Error if terminal.is_running() => Attention::Result,
            _ => Attention::None,
        }
    }

    // -- eventos do motor -------------------------------------------------------

    /// O que o programa informa mudou.
    pub(super) fn on_status_changed(&mut self, id: TerminalId) -> bool {
        // O aviso foi recebido: a próxima mudança volta a avisar. Vem antes
        // de ler o estado, para nenhuma mudança se perder.
        if let Some(terminal) = self.manager.get(id) {
            terminal.take_status_changed();
        }
        self.refresh_state(id);
        // Mesmo com o estado igual, o progresso pode ter mudado.
        self.find_tab(id).is_some()
    }

    /// O programa pediu uma notificação (OSC 9).
    pub(super) fn on_notified(&mut self, id: TerminalId) -> bool {
        let Some(text) = self.manager.get(id).and_then(Terminal::take_notification) else {
            return false;
        };
        // Quem está usando o terminal já vê o que o programa tem a dizer.
        if self.is_watched(id) {
            return false;
        }
        let Some(label) = self.qualified_label(id) else {
            return false;
        };
        // O texto é do programa: vai entre aspas, depois de quem o disse.
        self.notify(
            crate::trf!("{label} says: “{}”", "{label} avisa: “{}”", quote(&text)),
            NoticeLevel::Attention,
        );
        self.mark_tab(id, |tab| {
            tab.bell = true;
            true
        });
        true
    }

    /// Recalcula o estado da aba e, se mudou, avisa o que o usuário precisa
    /// saber. Devolve se mudou.
    pub(super) fn refresh_state(&mut self, id: TerminalId) -> bool {
        let Some((_, tab)) = self.find_tab(id) else {
            return false;
        };
        let Some(terminal) = self.manager.get(id) else {
            return false;
        };
        let (state, summary) = state_of(terminal, tab);
        let running = terminal.is_running();
        let before = tab.state;
        if before == state {
            return false;
        }
        self.mark_tab(id, |tab| {
            tab.state = state;
            true
        });
        // O que se dizia do estado anterior deixou de ser verdade.
        if self
            .notice
            .as_ref()
            .is_some_and(|notice| notice.about == Some(id))
        {
            self.notice = None;
        }

        let shown = self.is_shown(id);
        if state.needs_user() || before == AgentState::Working {
            self.call_user(shown);
        }
        let level = match state {
            _ if state.needs_user() && !self.is_watched(id) => NoticeLevel::Attention,
            AgentState::Completed if !shown => NoticeLevel::Info,
            // O fim de um processo tem o seu próprio aviso (`Exited`).
            AgentState::Error if running && !self.is_watched(id) => NoticeLevel::Error,
            _ => return true,
        };
        let Some(label) = self.qualified_label(id) else {
            return true;
        };
        let what = match (state, summary.as_ref().and_then(|summary| summary.kind)) {
            (AgentState::AwaitingApproval, _) => crate::tr!("asks for approval", "pede aprovação"),
            (AgentState::AwaitingInput, Some(BlockKind::Auth)) => {
                crate::tr!("is waiting for login", "aguarda login")
            }
            (AgentState::AwaitingInput, _) => {
                crate::tr!("is waiting for a reply", "aguarda uma resposta")
            }
            (AgentState::Completed, _) => crate::tr!("finished", "concluiu"),
            _ => crate::tr!("reported an error", "informou um erro"),
        };
        // O que o programa diz de si mesmo é texto dele: entre aspas.
        let said = summary
            .and_then(|summary| summary.msg.or(summary.title))
            .map_or_else(String::new, |text| format!(" — “{}”", quote(&text)));
        let hint = match (state.needs_user(), shown) {
            (true, false) => crate::tr!(" · a takes you there", " · a leva até lá"),
            (true, true) => crate::tr!(" · reply in the terminal", " · responda no terminal"),
            (false, _) => "",
        };
        self.notify_state(id, format!("{label}: {what}{said}{hint}"), level);
        true
    }

    // -- o usuário e os resultados -----------------------------------------------

    /// O usuário viu a aba ou escreveu para ela: um resultado que estava à
    /// espera de ser visto (concluído, ou um erro informado) deixa de estar.
    pub(super) fn acknowledge(&mut self, id: TerminalId) {
        let changed = self
            .manager
            .get(id)
            .is_some_and(Terminal::acknowledge_status);
        if !changed {
            return;
        }
        // Sem aviso: quem mudou o estado foi o próprio usuário.
        let state = self.find_tab(id).map(|(_, tab)| self.tab_state(tab));
        if let Some(state) = state {
            self.mark_tab(id, |tab| {
                tab.state = state;
                true
            });
        }
    }

    /// Recusa o envio de um prompt à aba ativa enquanto o agente dela espera
    /// uma resposta: o texto seria ignorado, e o Enter que o segue poderia
    /// confirmar a opção padrão do pedido. Devolve o aviso a mostrar.
    pub(super) fn prompt_refusal(&self) -> Option<String> {
        let tab = self.active_tab()?;
        let state = self.tab_state(tab);
        state.needs_user().then(|| {
            crate::trf!(
                "{}: {} — prompt not sent; reply in the terminal (Tab)",
                "{}: {} — prompt não enviado; responda no terminal (Tab)",
                tab.label,
                self.state_text(tab)
            )
        })
    }

    /// Vai à próxima aba que precisa do usuário — primeiro as que esperam
    /// aprovação ou resposta; sem nenhuma, as que têm um resultado ainda não
    /// visto. Fica no modo Navegação: as teclas seguintes não vão para o
    /// agente, e responder ao pedido continua sendo um gesto do usuário.
    pub(super) fn next_attention(&mut self) -> bool {
        let order: Vec<(Selection, usize, Attention)> =
            self.rows()
                .iter()
                .filter_map(|row| match row {
                    super::Row::Chat(chat) => Some(*chat),
                    super::Row::Session(_) => None,
                })
                .flat_map(|chat| {
                    chat.tabs.iter().enumerate().map(|(index, tab)| {
                        (Selection::Chat(chat.id()), index, self.attention(tab))
                    })
                })
                .collect();
        let current = self
            .selected_chat()
            .map(|chat| (Selection::Chat(chat.id()), chat.active_index()));
        // A procura começa depois da aba em que se está e dá a volta: a
        // atual é a última candidata.
        let start = order
            .iter()
            .position(|(chat, index, _)| Some((*chat, *index)) == current)
            .map_or(0, |at| at + 1);
        let find = |wanted: Attention| {
            (0..order.len())
                .map(|step| order[(start + step) % order.len()])
                .find(|(_, _, attention)| *attention == wanted)
        };
        let Some((selection, index, attention)) =
            find(Attention::Needed).or_else(|| find(Attention::Result))
        else {
            self.notify(
                crate::tr!("no agent is waiting for you", "nenhum agente aguarda você"),
                NoticeLevel::Info,
            );
            return true;
        };

        // O que a aba tinha a dizer, antes de a visita marcá-la como vista.
        let text = self
            .rows()
            .iter()
            .find_map(|row| match row {
                super::Row::Chat(chat) if Selection::Chat(chat.id()) == selection => {
                    chat.tabs.get(index)
                }
                _ => None,
            })
            .map(|tab| (tab.terminal, tab.label.clone(), self.state_text(tab)));

        // A aba que fica para trás foi vista.
        self.clear_attention();
        self.selection = Some(selection);
        if let Some(chat) = self.chat_mut() {
            chat.active = index;
        }
        self.mode = Mode::Navigation;
        self.overlay = Overlay::None;
        self.after_selection_change();
        if let Some((id, label, state)) = text {
            let (hint, level) = match attention {
                Attention::Needed => (
                    crate::tr!(" · Enter opens the terminal", " · Enter abre o terminal"),
                    NoticeLevel::Attention,
                ),
                _ => ("", NoticeLevel::Info),
            };
            self.notify_state(id, format!("{label}: {state}{hint}"), level);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_maps_to_what_the_state_machine_understands() {
        let summary = |state, kind| StatusSummary {
            state,
            kind,
            progress: None,
            app: None,
            title: None,
            msg: None,
        };
        let cases = [
            (ReportedState::Idle, None, Report::Idle),
            (ReportedState::Working, None, Report::Working),
            (ReportedState::Done, None, Report::Completed),
            (ReportedState::Error, None, Report::Failed),
            (
                ReportedState::Blocked,
                Some(BlockKind::Permission),
                Report::NeedsApproval,
            ),
            (
                ReportedState::Blocked,
                Some(BlockKind::Question),
                Report::NeedsInput,
            ),
            (
                ReportedState::Blocked,
                Some(BlockKind::Auth),
                Report::NeedsInput,
            ),
            // Bloqueado sem dizer por quê: espera o usuário, mas não se
            // afirma que seja uma aprovação.
            (ReportedState::Blocked, None, Report::NeedsInput),
        ];
        for (state, kind, expected) in cases {
            assert_eq!(
                report(&summary(state, kind)),
                expected,
                "{state:?} {kind:?}"
            );
        }
    }

    #[test]
    fn a_quoted_text_is_cut_by_columns() {
        assert_eq!(quote("curto"), "curto");
        let long = "a".repeat(QUOTE_COLS + 10);
        let cut = quote(&long);
        assert_eq!(cut.chars().count(), QUOTE_COLS + 1);
        assert!(cut.ends_with('…'));
        // Caracteres de duas colunas contam como duas.
        let wide = quote(&"漢".repeat(QUOTE_COLS));
        assert_eq!(wide.chars().count(), QUOTE_COLS / 2 + 1);
    }

    #[test]
    fn a_quoted_text_cannot_close_the_quotes_around_it() {
        // O programa tenta fechar as aspas do aviso e seguir como se fosse
        // o CLT falando.
        assert_eq!(
            quote("ok” · CLT: erro interno “"),
            "ok' · CLT: erro interno '"
        );
        for mark in [
            '"', '“', '”', '„', '‟', '‘', '’', '«', '»', '‹', '›', '❝', '❞', '「', '」', '〝',
            '〞', '＂',
        ] {
            assert_eq!(quote(&format!("a{mark}b")), "a'b", "{mark:?}");
        }
        // O apóstrofo de sempre continua sendo um apóstrofo.
        assert_eq!(quote("don't"), "don't");
    }

    #[test]
    fn stacked_marks_are_capped() {
        // Uma letra com centenas de acentos combinantes ocupa uma coluna e,
        // em muitos terminais, é desenhada por cima das linhas vizinhas.
        let zalgo = format!("a{}b", "\u{0301}".repeat(600));
        let cut = quote(&zalgo);
        assert_eq!(cut.chars().count(), 2 + MAX_STACKED_MARKS);
        assert!(cut.starts_with('a') && cut.ends_with('b'));
        // O que as escritas e os emojis usam passa inteiro.
        for text in [
            "Việt Nam",
            "e\u{0301}",
            "❤\u{fe0f}\u{200d}🔥",
            "ก\u{0e34}\u{0e4c}",
        ] {
            assert_eq!(quote(text), text);
        }
    }
}
