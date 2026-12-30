//! Área de entrada de prompts do chat selecionado: o chat do CLT.
//!
//! É uma caixa com borda, para não se perder ao lado da caixa de entrada
//! que o próprio agente desenha no terminal dele. A borda diz para quem o
//! prompt vai e muda de cor com o foco: apagada na navegação, roxa enquanto
//! se escreve, laranja quando o agente espera uma resposta do usuário (e o
//! prompt não seria aceito).
//!
//! Sem foco tem uma linha de texto. Com foco (modo Entrada) cresce conforme
//! o rascunho, até o limite definido pelo layout, e rola para manter o
//! cursor à vista.

use ratatui::Frame;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Padding, Paragraph};
use unicode_width::UnicodeWidthStr;

use super::theme::{self, Theme};
use super::view::ViewState;
use crate::app::prompt::{self, Row, TAB_WIDTH};
use crate::app::{App, Mode, Overlay, PROMPT_PREFIX_COLS, VoiceStatus};
use crate::terminal::CursorShape;

/// Linhas visuais do rascunho e posição do cursor, calculadas uma vez por
/// quadro.
#[derive(Debug)]
pub struct PromptLayout {
    pub rows: Vec<Row>,
    /// Linha visual e coluna do cursor.
    pub cursor: (usize, usize),
}

pub fn measure(app: &App) -> PromptLayout {
    let (text, at) = app
        .draft()
        .map_or(("", 0), |draft| (draft.text(), draft.cursor()));
    let rows = prompt::layout(text, app.prompt_width());
    let cursor = prompt::cursor_position(text, &rows, at);
    PromptLayout { rows, cursor }
}

/// Quantas linhas a área de entrada pede neste quadro.
pub fn wanted_rows(app: &App, layout: &PromptLayout) -> u16 {
    if app.mode() == Mode::Input {
        u16::try_from(layout.rows.len()).unwrap_or(u16::MAX)
    } else {
        1
    }
}

/// A borda da caixa: para quem o prompt vai e, durante o ditado, o que ele
/// está fazendo — com a bolinha de gravação piscando.
fn title_line(app: &App, theme: &Theme, frame: Style, state: &mut ViewState) -> Line<'static> {
    let mut spans = vec![Span::styled(format!(" {} ", title(app)), frame)];
    let red = theme
        .style(theme::RED, theme::BG)
        .add_modifier(Modifier::BOLD);
    match app.voice_status() {
        Some(VoiceStatus::Recording(since)) => {
            let dot = if state.blink.phase() { "● " } else { "  " };
            let seconds = since.elapsed().as_secs();
            spans.push(Span::styled(format!(" {dot}"), red));
            spans.push(Span::styled(
                crate::trf!(
                    "REC {}:{:02} · F2 stops ",
                    "REC {}:{:02} · F2 para ",
                    seconds / 60,
                    seconds % 60
                ),
                red,
            ));
            // Sem pisca-pisca, o relógio ainda anda.
            if state.blink.still {
                let next = std::time::Instant::now() + std::time::Duration::from_secs(1);
                state.wake_at = Some(state.wake_at.map_or(next, |at| at.min(next)));
            }
        }
        Some(VoiceStatus::Transcribing) => spans.push(Span::styled(
            crate::tr!(" transcribing… ", " transcrevendo… "),
            theme.style(theme::ORANGE, theme::BG),
        )),
        Some(VoiceStatus::Downloading(percent)) => spans.push(Span::styled(
            crate::trf!(
                " downloading voice model: {percent}% ",
                " baixando o modelo de voz: {percent}% "
            ),
            theme.style(theme::ORANGE, theme::BG),
        )),
        None => {}
    }
    Line::from(spans)
}

/// O que a borda da caixa diz: para quem o prompt vai.
fn title(app: &App) -> String {
    match (app.selected_chat(), app.active_tab()) {
        (None, _) => "Prompt".to_string(),
        (Some(_), Some(tab)) => crate::trf!(
            "Prompt for {} {}",
            "Prompt para {} {}",
            tab.icon(),
            tab.label
        ),
        (Some(_), None) => match app.home_agent() {
            Some(profile) => crate::trf!(
                "Prompt for {} {}",
                "Prompt para {} {}",
                profile.settings.icon(),
                profile.settings.name
            ),
            None => crate::tr!("Prompt (no open tab)", "Prompt (nenhuma aba aberta)").to_string(),
        },
    }
}

/// Texto exibido enquanto o rascunho está vazio: diz para onde o prompt vai
/// — ou, com `true`, que o agente espera o usuário e não aceita prompts.
fn placeholder(app: &App) -> (String, bool) {
    if app.selected_chat().is_none() {
        let text = crate::tr!(
            "Select a chat to write a prompt",
            "Selecione um chat para escrever um prompt"
        );
        return (text.to_string(), false);
    }
    // Numa aba de chat, o que a conversa espera de quem escreve.
    if let (Some(tab), Some(talk)) = (app.active_tab(), app.active_talk()) {
        use crate::app::talk::Phase;
        let label = &tab.label;
        return match &talk.phase {
            _ if talk.pending_approval().is_some() => (
                crate::trf!(
                    "{label} asks approval: answer with the request keys",
                    "{label} pede aprovação: responda com as teclas do pedido"
                ),
                true,
            ),
            Phase::Opening => (
                crate::trf!(
                    "{label}: opening conversation · prompt follows when open",
                    "{label}: abrindo a conversa · o prompt segue quando ela abrir"
                ),
                false,
            ),
            Phase::Working => (
                crate::trf!(
                    "{label} is answering · Enter queues · Esc interrupts",
                    "{label} está respondendo · Enter põe na fila · Esc interrompe"
                ),
                false,
            ),
            Phase::Closed { .. } => (
                crate::trf!(
                    "{label}: conversation ended (x closes the tab)",
                    "{label}: a conversa acabou (x fecha a aba)"
                ),
                false,
            ),
            Phase::Idle if app.mode() == Mode::Input => (
                crate::tr!(
                    "Type the prompt · Enter sends · / opens commands",
                    "Digite o prompt · Enter envia · / abre os comandos"
                )
                .to_string(),
                false,
            ),
            Phase::Idle => (
                crate::tr!(
                    "Press i to write a prompt · / opens commands",
                    "Tecle i para escrever um prompt · / abre os comandos"
                )
                .to_string(),
                false,
            ),
        };
    }
    match (app.active_tab(), app.active_terminal()) {
        (Some(tab), Some(_)) if app.tab_state(tab).needs_user() => (
            crate::trf!(
                "{} {}: answer in its terminal",
                "{} {}: responda no terminal dele",
                tab.label,
                app.state_text(tab)
            ),
            true,
        ),
        // A borda já diz para quem o prompt vai; aqui, como escrever.
        (Some(_), Some(terminal)) if terminal.is_running() => {
            let hint = if app.mode() == Mode::Input {
                crate::tr!(
                    "Type the prompt · Enter sends · / opens commands",
                    "Digite o prompt · Enter envia · / abre os comandos"
                )
            } else {
                crate::tr!(
                    "Press i to write a prompt · / opens commands",
                    "Tecle i para escrever um prompt · / abre os comandos"
                )
            };
            (hint.to_string(), false)
        }
        (Some(tab), None) if tab.saved.is_some() => (
            crate::trf!(
                "{}: saved conversation — Esc and Enter resume",
                "{}: conversa guardada — Esc e Enter retomam",
                tab.label
            ),
            false,
        ),
        (Some(tab), _) => (
            crate::trf!(
                "{}: the process ended",
                "{}: o processo encerrou",
                tab.label
            ),
            false,
        ),
        // A tela inicial: o prompt abre o agente mostrado abaixo da caixa.
        _ => {
            let hint = match (app.home_agent(), app.mode() == Mode::Input) {
                (Some(_), true) => crate::tr!(
                    "Type the prompt · Enter opens the agent and sends",
                    "Digite o prompt · Enter abre o agente e envia"
                ),
                (Some(_), false) => crate::tr!(
                    "Press i and type: the prompt opens the agent below",
                    "Tecle i e escreva: o prompt abre o agente abaixo"
                ),
                (None, _) => crate::tr!(
                    "Open an agent or shell (n) to send prompts",
                    "Abra um agente ou shell (n) para enviar prompts"
                ),
            };
            (hint.to_string(), false)
        }
    }
}

pub fn render(
    frame: &mut Frame,
    app: &App,
    theme: &Theme,
    area: Rect,
    layout: &PromptLayout,
    state: &mut ViewState,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    frame.buffer_mut().set_style(area, theme.base());
    let focused = app.mode() == Mode::Input && *app.overlay() == Overlay::None;
    // A caixa: a cor da borda diz se o que for digitado vem para cá.
    let waiting = app
        .active_tab()
        .is_some_and(|tab| app.tab_state(tab).needs_user());
    let frame_color = match (app.mode() == Mode::Input, waiting) {
        (_, true) => theme::ORANGE,
        (true, false) => theme::PURPLE,
        (false, false) => theme::TEXT_DIM,
    };
    let mut frame_style = theme.style(frame_color, theme::BG);
    if app.mode() == Mode::Input {
        frame_style = frame_style.add_modifier(Modifier::BOLD);
    }
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(frame_style)
        .padding(Padding::horizontal(1))
        .title(title_line(app, theme, frame_style, state));
    let boxed = block.inner(area);
    // Em uma janela sem espaço para a borda, só o texto é desenhado.
    let area = if boxed.width > PROMPT_PREFIX_COLS && boxed.height > 0 {
        frame.render_widget(block, area);
        boxed
    } else {
        area
    };
    let mark_style = if app.mode() == Mode::Input {
        theme
            .style(theme::PURPLE, theme::BG)
            .add_modifier(Modifier::BOLD)
    } else {
        theme.dim()
    };
    let text = app.draft().map_or("", |draft| draft.text());

    if text.is_empty() {
        state.input_offset = 0;
        let (hint, waiting) = placeholder(app);
        let hint_style = if waiting {
            theme.style(theme::ORANGE, theme::BG)
        } else {
            theme.dim()
        };
        let line = Line::from(vec![
            Span::styled("> ", mark_style),
            Span::styled(hint, hint_style),
        ]);
        frame.render_widget(Paragraph::new(line), area);
    } else {
        let height = usize::from(area.height);
        let (cursor_row, _) = layout.cursor;
        // Sem foco só a primeira linha aparece; com foco, a janela rola o
        // mínimo necessário para manter o cursor visível.
        let mut offset = 0;
        if app.mode() == Mode::Input {
            offset = state
                .input_offset
                .min(layout.rows.len().saturating_sub(height));
            if cursor_row < offset {
                offset = cursor_row;
            } else if cursor_row >= offset + height {
                offset = cursor_row + 1 - height;
            }
        }
        state.input_offset = offset;

        let last = layout.rows.len().saturating_sub(1);
        for (line, (index, row)) in layout
            .rows
            .iter()
            .enumerate()
            .skip(offset)
            .take(height)
            .enumerate()
        {
            let y = area.y + line as u16;
            // O marcador indica o início do prompt; setas indicam que há
            // linhas fora da janela.
            let scrolling = app.mode() == Mode::Input;
            let hidden_above = scrolling && line == 0 && index > 0;
            let hidden_below = scrolling && line + 1 == height && index < last;
            let mark = match (index, hidden_above, hidden_below) {
                (_, true, _) => Span::styled("↑ ", theme.dim()),
                (_, _, true) => Span::styled("↓ ", theme.dim()),
                (0, _, _) => Span::styled("> ", mark_style),
                _ => Span::styled("  ", mark_style),
            };
            let shown = text[row.start..row.end].replace('\t', &" ".repeat(TAB_WIDTH));
            frame.render_widget(
                Paragraph::new(Line::from(vec![mark, Span::styled(shown, theme.base())])),
                Rect::new(area.x, y, area.width, 1),
            );
        }

        // Rascunho de várias linhas sem foco: avisa quanto ficou de fora.
        if app.mode() != Mode::Input && layout.rows.len() > 1 {
            let more = crate::trf!(" +{} lines ", " +{} linhas ", layout.rows.len() - 1);
            let width = more.width() as u16;
            if width + PROMPT_PREFIX_COLS < area.width {
                frame.buffer_mut().set_string(
                    area.x + area.width - width,
                    area.y,
                    more,
                    theme.style(theme::TEXT_DIM, theme::SELECTED),
                );
            }
        }
    }

    if focused {
        let (row, col) = layout.cursor;
        let line = row.saturating_sub(state.input_offset);
        let x = (usize::from(area.x) + usize::from(PROMPT_PREFIX_COLS) + col)
            .min(usize::from(area.x + area.width - 1));
        let y = usize::from(area.y) + line.min(usize::from(area.height) - 1);
        frame.set_cursor_position(Position::new(x as u16, y as u16));
        state.cursor = Some(CursorShape::Beam);
    }
}
