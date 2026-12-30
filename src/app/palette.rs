//! A janela da biblioteca de comandos (`/`) e a janela de informações.
//!
//! A biblioteca é uma linha de comando com uma lista por baixo: enquanto o
//! nome é digitado a lista mostra os comandos que combinam; depois, os
//! valores que existem para o argumento da vez. `Tab` completa, `Enter`
//! executa. As duas últimas linhas da janela acompanham o que está sendo
//! digitado: a sintaxe do comando e o que o argumento significa — ou o
//! motivo de a última tentativa não ter sido executada.

use super::commands::registry;
use super::prompt::{EditOp, Outcome, PromptEditor};
use super::{App, Mode, Overlay};
use crate::chats::ChatId;
use crate::commands::complete::{self, Completion, Stage, Suggestion};
use crate::commands::parser::{self, Input};
use crate::commands::{ArgKind, Availability, Catalog};
use crate::terminal::{ScrollTarget, TerminalId};

/// A linha de comando não quebra: a largura só existe para o editor.
const LINE_WIDTH: usize = 4096;

/// Estado da biblioteca de comandos aberta.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Palette {
    line: PromptEditor,
    /// Opção marcada na lista. Nada fica marcado enquanto um argumento
    /// opcional está vazio: ali, `Enter` executa o comando sem ele.
    selected: Option<usize>,
    /// A opção marcada foi escolhida com as setas.
    picked: bool,
    /// Por que a última tentativa não foi executada.
    error: Option<String>,
    /// Chat em cuja área de entrada a barra foi digitada. A linha executada
    /// entra no histórico de prompts dele; `None` quando a biblioteca foi
    /// aberta pela navegação.
    origin: Option<ChatId>,
}

/// O que a renderização precisa saber da biblioteca aberta.
#[derive(Clone, Debug)]
pub struct PaletteView<'a> {
    pub line: &'a str,
    /// Posição do cursor na linha, em bytes.
    pub cursor: usize,
    pub items: Vec<Suggestion>,
    pub selected: Option<usize>,
    /// A sintaxe do comando em questão ou, depois de uma tentativa que não
    /// foi executada, o motivo.
    pub headline: String,
    pub failed: bool,
    /// O que o comando faz, ou o que o argumento da vez significa.
    pub hint: String,
    /// O que dizer no lugar da lista quando não há opções a escolher: um
    /// argumento de texto livre é digitado na própria linha de comando.
    pub empty: Option<String>,
}

/// Uma linha da janela de informações.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InfoLine {
    Heading(String),
    /// Duas colunas: o item e o que se diz dele.
    Row {
        left: String,
        right: String,
        /// O item existe mas não pode ser usado agora.
        muted: bool,
    },
    Text(String),
    /// Um limite com barra: o nome, quanto já foi usado (em milésimos) e o
    /// que se diz dele (quando volta, um aviso).
    Meter {
        label: String,
        used_permille: Option<u16>,
        note: String,
    },
    /// Uma observação sobre a linha de cima: recuada e apagada, na largura
    /// toda da janela.
    Note(String),
    Blank,
}

/// Janela de leitura, com rolagem: a lista dos comandos, os agentes abertos.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Info {
    pub title: String,
    pub lines: Vec<InfoLine>,
    /// Primeira linha visível.
    pub scroll: usize,
    /// A janela é a de uso (`/usage`), e de qual aba ela mostra o detalhe:
    /// ela é refeita quando chega a resposta de um CLI.
    pub(super) usage_of: Option<Option<TerminalId>>,
    /// A janela é a da equipe (`/team`) deste chat: ela é refeita quando o
    /// andamento do plano muda.
    pub(super) team_of: Option<ChatId>,
}

impl App {
    // -- biblioteca de comandos -------------------------------------------------

    /// Abre a biblioteca com a barra já digitada.
    pub(super) fn open_palette(&mut self, origin: Option<ChatId>) -> bool {
        self.open_palette_with(origin, "/")
    }

    /// Abre a biblioteca com `text` já na linha de comando e o cursor no
    /// fim: falta só escolher o argumento.
    pub(super) fn open_palette_with(&mut self, origin: Option<ChatId>, text: &str) -> bool {
        let mut line = PromptEditor::default();
        line.set_text(text);
        let mut palette = Palette {
            line,
            selected: None,
            picked: false,
            error: None,
            origin,
        };
        palette.selected = self.default_selection(&palette);
        self.set_overlay(Overlay::Commands(palette))
    }

    /// A opção que o usuário escolheu na lista, pelo texto que ela põe na
    /// linha. Serve para reencontrá-la depois de a lista mudar: ver
    /// [`Self::palette_refreshed`].
    pub(super) fn palette_picked(&self) -> Option<String> {
        let Overlay::Commands(palette) = &self.overlay else {
            return None;
        };
        let index = palette.selected.filter(|_| palette.picked)?;
        let item = self.completion_of(palette).items.into_iter().nth(index)?;
        Some(item.insert)
    }

    /// As opções da lista mudaram por fora (chegou a resposta de um CLI): a
    /// opção marcada é refeita. Se o usuário já tinha escolhido uma
    /// (`picked`, tirado de [`Self::palette_picked`] antes da mudança), a
    /// marca acompanha **a opção**, e não a posição: `Enter` não pode
    /// executar outra coisa porque a lista cresceu por baixo dela.
    pub(super) fn palette_refreshed(&mut self, picked: Option<String>) {
        let Some(mut palette) = self.take_palette() else {
            return;
        };
        let again = picked.and_then(|insert| {
            self.completion_of(&palette)
                .items
                .iter()
                .position(|item| item.insert == insert)
        });
        match again {
            Some(index) => palette.selected = Some(index),
            None => {
                // A opção escolhida saiu da lista: volta-se à marca padrão.
                palette.picked = false;
                palette.selected = self.default_selection(&palette);
            }
        }
        self.overlay = Overlay::Commands(palette);
    }

    /// Tira a biblioteca da tela para trabalhar nela; quem chama a devolve.
    fn take_palette(&mut self) -> Option<Palette> {
        if !matches!(self.overlay, Overlay::Commands(_)) {
            return None;
        }
        match std::mem::replace(&mut self.overlay, Overlay::None) {
            Overlay::Commands(palette) => Some(palette),
            _ => None,
        }
    }

    fn completion_of(&self, palette: &Palette) -> Completion {
        complete::complete(registry(), self, palette.line.text(), palette.line.cursor())
    }

    /// A opção que fica marcada sem o usuário escolher: a que coincide com o
    /// que está escrito ou, na falta dela, a primeira.
    fn default_selection(&self, palette: &Palette) -> Option<usize> {
        let completion = self.completion_of(palette);
        if completion.items.is_empty() {
            return None;
        }
        match completion.stage {
            Stage::Beyond => None,
            Stage::Name => {
                // Vale o nome inteiro que está na linha, e não só o trecho
                // antes do cursor: com o cursor no meio de `/remove-session`
                // a opção marcada não pode ser outro comando.
                let word = complete::command_word(palette.line.text()).unwrap_or_default();
                let listed = completion
                    .items
                    .iter()
                    .position(|item| item.insert.strip_prefix('/') == Some(word.as_str()));
                match listed {
                    Some(index) => Some(index),
                    // Um comando que a lista não mostra (um apelido, com o
                    // cursor logo depois da barra): nada fica marcado.
                    None if registry().find(&word).is_some() => None,
                    None => Some(0),
                }
            }
            Stage::Argument { spec, .. } => {
                let typed = completion.typed.trim().to_lowercase();
                if typed.is_empty() {
                    // Num ajuste, a marca começa no valor em uso: `↓` vai ao
                    // seguinte, e `Enter` sem mais nada não troca nada.
                    let setting = matches!(
                        spec.kind,
                        ArgKind::Mode | ArgKind::Model | ArgKind::Effort | ArgKind::SettingValue
                    );
                    return completion.items.iter().position(|item| {
                        setting && item.detail.starts_with(crate::tr!("in use", "em uso"))
                    });
                }
                let exact = |item: &Suggestion| item.label.to_lowercase() == typed;
                match completion.items.iter().position(exact) {
                    Some(index) => Some(index),
                    // Um modelo ou nível fora da lista vale como foi
                    // escrito: nada fica marcado, e `Enter` não o troca por
                    // uma opção parecida.
                    None if matches!(spec.kind, ArgKind::Model | ArgKind::Effort)
                        && self.check(spec.kind, completion.typed.trim()).is_ok() =>
                    {
                        None
                    }
                    None => Some(0),
                }
            }
        }
    }

    /// A biblioteca foi aberta na área de entrada do chat selecionado, e é
    /// para lá que volta um texto que não seja um comando.
    fn palette_in_input(&self, palette: &Palette) -> bool {
        self.mode == Mode::Input
            && palette
                .origin
                .is_some_and(|origin| self.selected_chat().is_some_and(|c| c.id() == origin))
    }

    /// Edição da linha de comando.
    pub(super) fn edit_palette(&mut self, op: &EditOp) -> bool {
        let Some(mut palette) = self.take_palette() else {
            return false;
        };
        let before = palette.line.clone();
        // A linha é uma só: quebras coladas viram espaços.
        let flattened;
        let op = match op {
            EditOp::Newline | EditOp::Up | EditOp::Down => {
                self.overlay = Overlay::Commands(palette);
                return false;
            }
            EditOp::Insert(text)
                if text.contains(['\n', '\r'])
                    && self.palette_in_input(&palette)
                    && !typing_arguments(palette.line.text()) =>
            {
                // Um texto de várias linhas colado na área de entrada é um
                // prompt, e não um comando: vai para o rascunho como foi
                // colado, com as quebras de linha. Menos quando o comando já
                // está escrito e o que se cola são os argumentos dele (a
                // nota de `/memory add`): aí as quebras viram espaços, como
                // em qualquer linha de comando — senão a nota seguiria para
                // o agente como um prompt.
                let width = self.prompt_width();
                let (line, cursor) = (palette.line.text().to_string(), palette.line.cursor());
                if let Some(chat) = self.chat_mut() {
                    chat.draft.set_text(&line);
                    chat.draft.set_cursor(cursor);
                    chat.draft.apply(op, width);
                    chat.history.reset();
                }
                self.sync_focus();
                return true;
            }
            EditOp::Insert(text) if text.contains(['\n', '\r', '\t']) => {
                flattened = EditOp::Insert(text.replace(['\n', '\r', '\t'], " "));
                &flattened
            }
            other => other,
        };
        let outcome = palette.line.apply(op, LINE_WIDTH);

        if !palette.line.text().starts_with('/') {
            if before.text() == "/" {
                // Apagar a barra fecha a biblioteca.
                self.sync_focus();
                return true;
            }
            // Qualquer outra edição que leve a barra junto (apagar a
            // palavra, apagar até o início) deixa a barra.
            let rest = palette.line.text().to_string();
            palette.line.set_text(&format!("/{rest}"));
            palette.line.set_cursor(1);
        }
        if parser::classify(palette.line.text()) != Input::Command {
            // Deixou de ser um comando: `//…` e caminhos são texto para o
            // agente. Vindo da área de entrada, é lá que o texto continua.
            if self.palette_in_input(&palette) {
                let (text, cursor) = (palette.line.text().to_string(), palette.line.cursor());
                if let Some(chat) = self.chat_mut() {
                    chat.draft.set_text(&text);
                    chat.draft.set_cursor(cursor);
                    chat.history.reset();
                }
                self.sync_focus();
                return true;
            }
            palette.line = before;
            palette.error = Some(
                crate::tr!(
                    "only commands go here; to write to the agent: Esc, then i",
                    "aqui só entram comandos; para escrever ao agente: Esc e depois i"
                )
                .to_string(),
            );
            self.overlay = Overlay::Commands(palette);
            return true;
        }
        // O cursor não fica antes da barra.
        if palette.line.cursor() == 0 {
            palette.line.set_cursor(1);
        }
        if outcome.edited() {
            palette.error = None;
        }
        palette.picked = false;
        palette.selected = self.default_selection(&palette);
        let changed = palette.line != before;
        self.overlay = Overlay::Commands(palette);
        changed || outcome != Outcome::Unchanged
    }

    /// ↑↓: percorre a lista de opções.
    pub(super) fn move_palette(&mut self, delta: isize) -> bool {
        let Some(mut palette) = self.take_palette() else {
            return false;
        };
        let count = self.completion_of(&palette).items.len() as isize;
        let moved = count > 0;
        if moved {
            let next = match palette.selected {
                None if delta > 0 => 0,
                None => count - 1,
                Some(current) => (current as isize + delta).rem_euclid(count),
            };
            palette.selected = Some(next as usize);
            palette.picked = true;
        }
        self.overlay = Overlay::Commands(palette);
        moved
    }

    /// Troca o trecho em edição pela opção marcada (ou pela primeira).
    fn accept_suggestion(&self, palette: &mut Palette) -> bool {
        let completion = self.completion_of(palette);
        let Some(item) = completion.items.get(palette.selected.unwrap_or(0)) else {
            return false;
        };
        let (text, cursor) = complete::apply(palette.line.text(), &completion, item);
        palette.line.set_text(&text);
        palette.line.set_cursor(cursor);
        palette.picked = false;
        palette.selected = self.default_selection(palette);
        true
    }

    /// `Tab`: completa com a opção marcada.
    pub(super) fn complete_palette(&mut self) -> bool {
        let Some(mut palette) = self.take_palette() else {
            return false;
        };
        let changed = self.accept_suggestion(&mut palette);
        if changed {
            palette.error = None;
        }
        self.overlay = Overlay::Commands(palette);
        changed
    }

    /// `Enter`: executa a linha.
    ///
    /// Uma opção da lista só entra no lugar do que está escrito em dois
    /// casos: o usuário a escolheu com as setas, ou o cursor está no fim do
    /// trecho — ele ainda o estava digitando. Aí o nome vale pela opção
    /// marcada (`/he` executa `/help`), e um argumento que não existe, pela
    /// opção que o completa (`/add-agent co` abre o Codex). Com o cursor no meio
    /// do trecho, a linha é executada como está escrita: nunca um comando
    /// diferente do que se lê nela. Um número também nunca é completado: `0`
    /// não vira `10`.
    pub(super) fn run_palette(&mut self) -> bool {
        let Some(mut palette) = self.take_palette() else {
            return false;
        };
        let completion = self.completion_of(&palette);
        let typing = palette.line.cursor() >= completion.end;
        let completes = match completion.stage {
            Stage::Name => true,
            Stage::Argument { spec, .. } => {
                let typed = completion.typed.trim();
                // Sem nada escrito, só há marca no valor em uso de um
                // ajuste: `Enter` o confirma.
                typed.is_empty() && palette.selected.is_some()
                    || !matches!(spec.kind, ArgKind::Chat | ArgKind::Tab)
                        && !typed.is_empty()
                        && self.check(spec.kind, typed).is_err()
            }
            Stage::Beyond => false,
        };
        let by_suggestion = palette.picked || (typing && completes);
        if by_suggestion && palette.selected.is_some() {
            self.accept_suggestion(&mut palette);
        }
        let line = palette.line.text().trim().to_string();
        match self.run_command_line(&line) {
            Ok(()) => {
                // O comando pediu para o argumento ser escolhido na lista: a
                // biblioteca volta, com a linha pronta para isso.
                if let Some(next) = self.palette_reopen.take() {
                    self.open_palette_with(palette.origin, &next);
                    return true;
                }
                // O que foi digitado na área de entrada fica no histórico
                // dela, como qualquer prompt.
                if let Some(origin) = palette.origin
                    && let Some(index) = self.chats.iter().position(|chat| chat.id() == origin)
                {
                    self.load_history(index);
                    if self.chats[index].history.push(&line) {
                        self.store_prompt(origin, &line);
                    }
                }
                self.sync_focus();
                self.offer_team();
            }
            Err(message) => {
                palette.error = Some(message);
                palette.picked = false;
                palette.selected = self.default_selection(&palette);
                self.overlay = Overlay::Commands(palette);
            }
        }
        true
    }

    /// A biblioteca aberta, pronta para desenhar.
    pub fn palette_view(&self) -> Option<PaletteView<'_>> {
        let Overlay::Commands(palette) = &self.overlay else {
            return None;
        };
        let completion = self.completion_of(palette);
        let chosen = palette
            .selected
            .and_then(|index| completion.items.get(index));
        let named = |name: &str| registry().find(name.trim_start_matches('/'));
        // Sem opção marcada, vale o nome que está escrito na linha.
        let written = complete::command_word(palette.line.text()).unwrap_or_default();
        let name = chosen.map_or(written.as_str(), |item| item.insert.as_str());
        let (syntax, hint) = match completion.stage {
            // Uma opção listada sob o comando: `/team run`.
            Stage::Name if name.contains(' ') => (
                name.split_whitespace()
                    .next()
                    .and_then(named)
                    .map_or_else(String::new, |command| command.syntax()),
                chosen.map_or_else(String::new, |item| format!("{}.", item.detail)),
            ),
            Stage::Name => match named(name) {
                Some(command) => {
                    let hint = match command.availability {
                        Availability::Planned { phase, topic } => crate::trf!(
                            "Doesn't exist yet: it arrives in Phase {phase} ({topic}).",
                            "Ainda não existe: chega na Fase {phase} ({topic})."
                        ),
                        Availability::Ready => match command.context.requirement() {
                            Some(requirement) if !self.has(command.context) => {
                                crate::trf!("Not now: {requirement}.", "Agora não: {requirement}.")
                            }
                            _ => format!("{}.", command.summary),
                        },
                    };
                    (command.syntax_as(name.trim_start_matches('/')), hint)
                }
                None => (
                    crate::tr!(
                        "No command with that name.",
                        "Nenhum comando com esse nome."
                    )
                    .to_string(),
                    crate::tr!(
                        "To send the agent text that starts with /, type //text in the prompt.",
                        "Para enviar ao agente um texto que começa com /, escreva //texto no prompt."
                    )
                    .to_string(),
                ),
            },
            Stage::Argument { command, spec } => (
                named(command).map_or_else(String::new, |c| c.syntax()),
                // O que se sabe da lista que o CLI fornece vem no lugar da
                // explicação: é o que o usuário precisa saber agora.
                match self.list_status(spec.kind) {
                    Some(status) => format!("{}: {status}.", spec.name),
                    None => format!("{}: {}.", spec.name, spec.help),
                },
            ),
            Stage::Beyond => {
                let first = palette.line.text().split_whitespace().next().unwrap_or("/");
                match named(first) {
                    Some(command) => (command.syntax(), format!("{}.", command.summary)),
                    None => (
                        crate::tr!(
                            "No command with that name.",
                            "Nenhum comando com esse nome."
                        )
                        .to_string(),
                        crate::tr!("/help lists the commands.", "/help lista os comandos.")
                            .to_string(),
                    ),
                }
            }
        };
        let (headline, failed) = match &palette.error {
            Some(error) => (error.clone(), true),
            None => (syntax, false),
        };
        let empty = match completion.stage {
            Stage::Argument { spec, .. } if completion.items.is_empty() => {
                Some(match (spec.kind, completion.typed.trim().is_empty()) {
                    (ArgKind::Text, true) => crate::trf!(
                        "Type the {} here, after the command, and press Enter.",
                        "Escreva o {} aqui, depois do comando, e tecle Enter.",
                        spec.name
                    ),
                    (ArgKind::Text | ArgKind::Copy | ArgKind::DefaultAgent, false) => {
                        crate::tr!("Press Enter to confirm.", "Tecle Enter para confirmar.")
                            .to_string()
                    }
                    // Um nome fora da lista vale como foi escrito: o CLT
                    // não conhece todos os modelos de cada CLI.
                    (ArgKind::Model, false) => crate::tr!(
                        "Not in the list: Enter uses the name as typed.",
                        "Fora da lista: Enter usa o nome como está escrito."
                    )
                    .to_string(),
                    (ArgKind::Effort, false)
                        if self.check(spec.kind, completion.typed.trim()).is_ok() =>
                    {
                        crate::tr!(
                            "Not in the list: Enter uses the level as typed.",
                            "Fora da lista: Enter usa o nível como está escrito."
                        )
                        .to_string()
                    }
                    _ => crate::tr!(
                        "No option matches what was typed.",
                        "Nenhuma opção corresponde ao que foi digitado."
                    )
                    .to_string(),
                })
            }
            _ => None,
        };
        Some(PaletteView {
            line: palette.line.text(),
            cursor: palette.line.cursor(),
            items: completion.items,
            selected: palette.selected,
            headline,
            failed,
            hint,
            empty,
        })
    }

    // -- janela de informações ----------------------------------------------------

    pub(super) fn show_info(&mut self, title: String, lines: Vec<InfoLine>) -> bool {
        self.set_overlay(Overlay::Info(Box::new(Info {
            title,
            lines,
            scroll: 0,
            usage_of: None,
            team_of: None,
        })))
    }

    /// Linhas da janela de informações visíveis de cada vez. A renderização
    /// usa o mesmo número, para a rolagem parar onde o texto acaba.
    pub fn info_page(&self) -> usize {
        usize::from(self.panel.rows).max(1)
    }

    pub(super) fn scroll_info(&mut self, target: ScrollTarget) -> bool {
        let page = self.info_page();
        let Overlay::Info(info) = &mut self.overlay else {
            return false;
        };
        let last = info.lines.len().saturating_sub(page);
        let step = page.saturating_sub(1).max(1);
        let next = match target {
            // Como no terminal: positivo rola para trás.
            ScrollTarget::Lines(lines) if lines >= 0 => {
                info.scroll.saturating_sub(lines.unsigned_abs() as usize)
            }
            ScrollTarget::Lines(lines) => info.scroll + lines.unsigned_abs() as usize,
            ScrollTarget::PageUp => info.scroll.saturating_sub(step),
            ScrollTarget::PageDown => info.scroll + step,
            ScrollTarget::Top => 0,
            ScrollTarget::Bottom => last,
        }
        .min(last);
        let changed = next != info.scroll;
        info.scroll = next;
        changed
    }
}

/// A linha já tem um comando conhecido e um espaço depois dele: o que vier
/// são argumentos.
fn typing_arguments(line: &str) -> bool {
    line.split_once(char::is_whitespace)
        .is_some_and(|(name, _)| registry().find(name.trim_start_matches('/')).is_some())
}
