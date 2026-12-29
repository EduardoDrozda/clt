//! A aba de chat na tela: a conversa com o agente, pintada pelo CLT.
//!
//! As linhas vêm prontas de [`Talk::rows`]; aqui cada uma só ganha a cor do
//! seu tom. A conversa fica ancorada no fim, como num terminal: o mais
//! recente embaixo, e o que não cabe rola para cima.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use unicode_width::UnicodeWidthStr;

use super::theme::{self, Theme};
use crate::acp::chat::ToolStatus;
use crate::app::App;
use crate::app::talk::{Talk, Tone};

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
        Tone::Note => theme.dim(),
        Tone::Error => on(theme::RED),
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
        buf.set_stringn(
            x,
            y,
            &row.text,
            usize::from(width),
            style_of(row.tone, theme),
        );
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
