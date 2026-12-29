//! Barra lateral: as sessões e os chats de cada uma.
//!
//! Uma sessão ocupa uma linha com o seu nome; logo abaixo vêm os chats dela,
//! um por linha:
//!
//! ```text
//!   Nome da sessão
//! ▌● 01 ⌘ ✳ Nome do chat  +2 •
//! ```
//!
//! indicador de seleção, estado do chat, número, ícones dos agentes, nome,
//! quantidade de terminais comuns (`+N`) e um marcador de saída não vista
//! (`•`) ou de campainha (`!`).
//!
//! O estado do chat resume o de todas as abas dele (ver
//! [`crate::agents::AgentState`]). Quando algum agente espera o usuário, a
//! linha inteira do chat pisca em âmbar.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use unicode_width::UnicodeWidthStr;

use super::indicator::{self, Blink};
use super::theme::{self, Theme};
use super::view::{RowHit, ViewState};
use crate::agents::AgentState;
use crate::app::{App, Chat, Mode, Row};
use crate::sessions::Session;
use crate::terminal::Rgb;

/// Linhas ocupadas pelo título acima da lista.
const HEADER_ROWS: u16 = 1;
/// Colunas do começo da linha: seleção, situação, espaço, id (2), espaço.
const PREFIX_COLS: usize = 6;
/// Colunas mínimas reservadas ao nome antes de cortar ícones.
const MIN_NAME_COLS: usize = 4;
const TITLE: &str = " SESSÕES";

pub fn render(
    frame: &mut Frame,
    app: &App,
    theme: &Theme,
    area: Rect,
    divider: Rect,
    state: &mut ViewState,
) {
    state.row_hits.clear();
    if area.width == 0 || area.height == 0 {
        return;
    }
    let buf = frame.buffer_mut();
    buf.set_style(area, theme.base());
    for y in divider.y..divider.y + divider.height {
        buf.set_string(divider.x, y, "│", theme.style(theme::BORDER, theme::BG));
    }

    let rows = app.rows();
    let selected = app.selected_row();
    let visible = usize::from(area.height.saturating_sub(HEADER_ROWS));

    // A lista rola o mínimo necessário para manter a seleção à vista.
    let mut offset = state.sidebar_offset.min(rows.len().saturating_sub(visible));
    if let Some(selected) = selected {
        if selected < offset {
            offset = selected;
        } else if visible > 0 && selected >= offset + visible {
            offset = selected + 1 - visible;
        }
    }
    state.sidebar_offset = offset;

    // Título e, quando a lista não cabe, a posição dentro dela.
    let mut title = vec![Span::styled(TITLE, theme.dim())];
    if rows.len() > visible {
        let position = format!("{}/{} ", selected.map_or(0, |s| s + 1), rows.len());
        let gap = usize::from(area.width).saturating_sub(TITLE.width() + position.width());
        title.push(Span::styled(" ".repeat(gap), theme.dim()));
        title.push(Span::styled(position, theme.dim()));
    }
    frame.render_widget(
        Paragraph::new(Line::from(title)),
        Rect::new(area.x, area.y, area.width, 1),
    );
    if rows.is_empty() && visible > 0 {
        let hint = Line::from(Span::styled(" nenhuma · S cria uma", theme.dim()));
        frame.render_widget(
            Paragraph::new(hint),
            Rect::new(area.x, area.y + HEADER_ROWS, area.width, 1),
        );
        return;
    }

    let width = usize::from(area.width);
    for (line, (index, row)) in rows
        .iter()
        .enumerate()
        .skip(offset)
        .take(visible)
        .enumerate()
    {
        let y = area.y + HEADER_ROWS + line as u16;
        let is_selected = selected == Some(index);
        let content = match row {
            Row::Session(session) => session_line(app, theme, session, is_selected, width),
            Row::Chat(chat) => chat_line(app, theme, chat, is_selected, width, &mut state.blink),
        };
        frame.render_widget(Paragraph::new(content), Rect::new(area.x, y, area.width, 1));
        state.row_hits.push(RowHit { y, index });
    }
}

/// O indicador de seleção ganha a cor do modo quando a navegação tem o foco;
/// fora dela continua visível, mas discreto.
fn selection_bar<'a>(app: &App, theme: &Theme, selected: bool, bg: Rgb) -> Span<'a> {
    match (selected, app.mode()) {
        (false, _) => Span::styled(" ", theme.style(theme::TEXT_DIM, bg)),
        (true, Mode::Navigation) => Span::styled("▌", theme.style(theme::BLUE, bg)),
        (true, _) => Span::styled("▌", theme.style(theme::BORDER, bg)),
    }
}

fn session_line<'a>(
    app: &App,
    theme: &Theme,
    session: &Session,
    selected: bool,
    width: usize,
) -> Line<'a> {
    let bg = if selected { theme::SELECTED } else { theme::BG };
    let name = truncate(&session.name, width.saturating_sub(2));
    let padding = width.saturating_sub(2 + name.width());
    Line::from(vec![
        selection_bar(app, theme, selected, bg),
        Span::styled(" ", theme.style(theme::TEXT, bg)),
        Span::styled(
            name,
            theme.style(theme::TEXT, bg).add_modifier(Modifier::BOLD),
        ),
        Span::styled(" ".repeat(padding), theme.style(theme::TEXT, bg)),
    ])
}

fn chat_line<'a>(
    app: &App,
    theme: &Theme,
    chat: &'a Chat,
    selected: bool,
    width: usize,
    blink: &mut Blink,
) -> Line<'a> {
    let chat_state = app.chat_state(chat);
    // Só quem pisca consulta o relógio: sem nada piscando na tela, nenhum
    // quadro é agendado.
    let on = !indicator::blinks(chat_state) || blink.phase();
    let alert = chat_state.is_some_and(AgentState::needs_user);
    // Algum agente espera o usuário: a linha do chat acende em âmbar, com o
    // texto escuro por cima, e apaga — sem deixar de dizer, apagada, o que é.
    let lit = alert && on;
    let bg = match (lit, selected) {
        (true, _) => theme::ORANGE,
        (false, true) => theme::SELECTED,
        (false, false) => theme::BG,
    };
    let over = |color: Rgb| theme.style(if lit { theme::BG } else { color }, bg);
    let secondary = over(theme::TEXT_DIM);
    let mut name_style = over(if alert { theme::ORANGE } else { theme::TEXT });
    if selected || lit {
        name_style = name_style.add_modifier(Modifier::BOLD);
    }

    let bar = if lit {
        Span::styled(if selected { "▌" } else { " " }, over(theme::BG))
    } else {
        selection_bar(app, theme, selected, bg)
    };
    let (mark, mark_color) = indicator::mark(chat_state, on);

    // Fim da linha: terminais comuns e marcador de atenção.
    let mut suffix = Vec::new();
    let plain = chat.plain_terminals();
    if plain > 0 {
        suffix.push(Span::styled(format!(" +{plain}"), secondary));
    }
    if chat.has_bell() {
        suffix.push(Span::styled(" !", over(theme::ORANGE)));
    } else if chat.has_unseen() {
        suffix.push(Span::styled(" •", over(theme::PURPLE)));
    }
    let suffix_cols: usize = suffix.iter().map(Span::width).sum();

    // Ícones dos agentes: entram os que couberem sem espremer o nome.
    let icons: Vec<&str> = chat.agents().map(|tab| tab.icon()).collect();
    let room = width.saturating_sub(PREFIX_COLS + suffix_cols + MIN_NAME_COLS);
    let mut shown = icons.len().min(room / 2);
    let cut = shown < icons.len();
    if cut && shown > 0 {
        // Uma das posições passa a indicar que há mais agentes.
        shown -= 1;
    }
    let mut icon_text: String = icons[..shown]
        .iter()
        .map(|icon| format!("{icon} "))
        .collect();
    if cut && room >= 2 {
        icon_text.push_str("… ");
    }

    let used = PREFIX_COLS + icon_text.width() + suffix_cols;
    let name = truncate(chat.name(), width.saturating_sub(used));
    let padding = width.saturating_sub(used + name.width());

    let mut spans = vec![
        bar,
        Span::styled(mark, over(mark_color)),
        Span::styled(format!(" {:02} ", chat.id()), secondary),
        Span::styled(icon_text, over(theme::PURPLE)),
        Span::styled(name, name_style),
        Span::styled(" ".repeat(padding), secondary),
    ];
    spans.extend(suffix);
    Line::from(spans)
}

/// Corta `text` para caber em `max` colunas, indicando o corte com reticências.
pub fn truncate(text: &str, max: usize) -> String {
    if text.width() <= max {
        return text.to_string();
    }
    if max == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut used = 0;
    for ch in text.chars() {
        let w = ch.to_string().width();
        if used + w > max - 1 {
            break;
        }
        out.push(ch);
        used += w;
    }
    out.push('…');
    out
}

/// Corta o começo de `text` para caber em `max` colunas, mantendo o fim (a
/// parte que distingue um caminho de outro).
pub fn truncate_start(text: &str, max: usize) -> String {
    if text.width() <= max {
        return text.to_string();
    }
    if max == 0 {
        return String::new();
    }
    let mut kept = Vec::new();
    let mut used = 0;
    for ch in text.chars().rev() {
        let w = ch.to_string().width();
        if used + w > max - 1 {
            break;
        }
        kept.push(ch);
        used += w;
    }
    std::iter::once('…').chain(kept.into_iter().rev()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_start_keeps_the_end_of_a_path() {
        assert_eq!(truncate_start("~/a/b", 10), "~/a/b");
        assert_eq!(
            truncate_start("~/projetos/loja/feature-x", 12),
            "…a/feature-x"
        );
        assert_eq!(truncate_start("abc", 1), "…");
        assert_eq!(truncate_start("abc", 0), "");
        assert!(truncate_start("日本語テキスト", 6).width() <= 6);
    }

    #[test]
    fn truncate_marks_the_cut_and_respects_wide_characters() {
        assert_eq!(truncate("Agendamento", 20), "Agendamento");
        assert_eq!(truncate("Agendamento", 6), "Agend…");
        assert_eq!(truncate("Agendamento", 1), "…");
        assert_eq!(truncate("Agendamento", 0), "");
        // Um ideograma ocupa duas colunas: o corte nunca passa da largura.
        assert_eq!(truncate("日本語テキスト", 6), "日本…");
        assert!(truncate("日本語テキスト", 6).width() <= 6);
    }
}
