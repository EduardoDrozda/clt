//! A aba de chat na tela: a conversa com o agente, pintada pelo CLT.
//!
//! As linhas vêm prontas de [`Talk::rows`]; aqui cada uma só ganha a cor do
//! seu tom. A conversa fica ancorada no fim, como num terminal: o mais
//! recente embaixo, e o que não cabe rola para cima.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

use super::theme::{self, Theme};
use crate::acp::chat::ToolStatus;
use crate::app::App;
use crate::app::talk::{Mark, Talk, Tone};

/// Margem, em colunas, de cada lado da conversa.
const MARGIN: u16 = 1;

fn style_of(tone: Tone, theme: &Theme) -> Style {
    let on = |color| theme.style(color, theme::BG);
    match tone {
        Tone::You => on(theme::BLUE).add_modifier(Modifier::BOLD),
        Tone::Agent => on(theme::PURPLE).add_modifier(Modifier::BOLD),
        Tone::Text | Tone::Blank => theme.base(),
        Tone::Thought => theme.dim().add_modifier(Modifier::ITALIC),
        Tone::Tool(_) => theme.base(),
        Tone::Asking => on(theme::ORANGE).add_modifier(Modifier::BOLD),
        Tone::Keys => on(theme::ORANGE),
        Tone::Note | Tone::Same => theme.dim(),
        Tone::Error | Tone::Removed => on(theme::RED),
        Tone::Added => on(theme::GREEN),
        Tone::Heading => on(theme::PURPLE).add_modifier(Modifier::BOLD),
        Tone::Path => theme.base().add_modifier(Modifier::BOLD),
        Tone::Code | Tone::Output => theme.style(theme::TEXT, theme::BG_ALT),
    }
}

/// A cor do estado de uma ferramenta, à direita da linha dela.
fn status_style(status: ToolStatus, theme: &Theme) -> Style {
    match status {
        ToolStatus::Pending => theme.dim(),
        ToolStatus::Running => theme.style(theme::ORANGE, theme::BG),
        ToolStatus::Done => theme.style(theme::GREEN, theme::BG),
        ToolStatus::Failed => theme.style(theme::RED, theme::BG),
    }
}

pub fn render(frame: &mut Frame, app: &App, theme: &Theme, area: Rect, talk: &Talk) {
    if area.width <= 2 * MARGIN || area.height == 0 {
        return;
    }
    let width = area.width - 2 * MARGIN;
    let label = app.active_tab().map_or("agente", |tab| tab.label.as_str());
    let typing = app.draft().is_some_and(|draft| !draft.is_blank());
    let rows = talk.rows(usize::from(width), label, typing);

    // A janela visível: as últimas linhas, menos o que foi rolado.
    let page = usize::from(area.height);
    let scroll = talk.scroll.min(rows.len().saturating_sub(page));
    let end = rows.len() - scroll;
    let start = end.saturating_sub(page);

    let buf = frame.buffer_mut();
    for (offset, row) in rows[start..end].iter().enumerate() {
        let y = area.y + offset as u16;
        let x = area.x + MARGIN;
        let base = style_of(row.tone, theme);
        if row.marks.is_empty() {
            buf.set_stringn(x, y, &row.text, usize::from(width), base);
        } else {
            // Os trechos destacados, na ordem, com o texto comum entre eles.
            let chars: Vec<char> = row.text.chars().collect();
            let piece = |from: usize, to: usize| -> String {
                chars[from.min(chars.len())..to.min(chars.len())]
                    .iter()
                    .collect()
            };
            let mut spans = Vec::new();
            let mut at = 0;
            for (start, len, mark) in &row.marks {
                spans.push(Span::styled(piece(at, *start), base));
                let style = match mark {
                    Mark::Bold => base.add_modifier(Modifier::BOLD),
                    Mark::Code => theme.style(theme::TEXT, theme::BG_ALT),
                    Mark::Plain => base,
                };
                spans.push(Span::styled(piece(*start, start + len), style));
                at = start + len;
            }
            spans.push(Span::styled(piece(at, chars.len()), base));
            buf.set_line(x, y, &Line::from(spans), width);
        }
        if let (Some(right), Tone::Tool(status)) = (&row.right, row.tone) {
            let size = right.width() as u16;
            if size < width {
                buf.set_string(x + width - size, y, right, status_style(status, theme));
            }
        }
    }
    if scroll > 0 && area.width >= 12 {
        let text = format!(" ↑ {scroll} ");
        let size = text.width() as u16;
        buf.set_string(
            area.x + area.width - size,
            area.y,
            text,
            theme.badge(theme::ORANGE),
        );
    }
}
