//! Abas do chat selecionado: uma por agente ou terminal.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use unicode_width::UnicodeWidthStr;

use super::indicator;
use super::sidebar::truncate;
use super::theme::{self, Theme};
use super::view::{TabHit, ViewState};
use crate::app::App;

/// Colunas de uma aba além do nome (indicador, ícone, marca de atividade e
/// espaços), mais as marcas de rolagem da barra.
const TAB_CHROME: usize = 16;
/// Maior e menor largura do nome de uma aba.
const MAX_TAB_LABEL: usize = 28;
const MIN_TAB_LABEL: usize = 4;

/// O nome de uma aba em `room` colunas. O número que distingue as instâncias
/// de um mesmo perfil ("Revisor 2") fica: o corte é feito antes dele.
fn fit_label(label: &str, room: usize) -> String {
    if label.width() <= room {
        return label.to_string();
    }
    let numbered = label.rsplit_once(' ').filter(|(_, number)| {
        !number.is_empty()
            && number.bytes().all(|byte| byte.is_ascii_digit())
            && number.len() + 3 <= room
    });
    match numbered {
        Some((base, number)) => {
            format!("{} {number}", truncate(base, room - number.len() - 1))
        }
        None => truncate(label, room),
    }
}

pub fn render(
    frame: &mut Frame,
    app: &App,
    theme: &Theme,
    area: Rect,
    pad: u16,
    rule: Rect,
    state: &mut ViewState,
) {
    let accent = theme::mode_accent(app.mode());
    // A faixa de uma aba: a linha do nome e o respiro em volta.
    let (top, height) = (area.y - pad, area.height + 2 * pad);
    let rule_style = theme.style(theme::BORDER, theme::BG);
    frame
        .buffer_mut()
        .set_string(rule.x, rule.y, "━".repeat(rule.width.into()), rule_style);

    if app.tabs().is_empty() {
        let text = match (app.selected_chat(), app.selected_session()) {
            (Some(_), _) => crate::tr!(" no open terminal", " nenhum terminal aberto").to_string(),
            (None, Some(session)) => match app.chats_of(session.id).count() {
                0 => crate::tr!(" session with no chats", " sessão sem chats").to_string(),
                1 => crate::tr!(" session · 1 chat", " sessão · 1 chat").to_string(),
                count => crate::trf!(" session · {count} chats", " sessão · {count} chats"),
            },
            (None, None) => String::new(),
        };
        let hint = Span::styled(text, theme.dim());
        frame.render_widget(Paragraph::new(Line::from(hint)), area);
        return;
    }

    // Um nome de aba (o do perfil) pode ser maior que a barra: é cortado
    // para que a aba ativa sempre caiba, com as marcas de rolagem.
    let label_room = usize::from(area.width)
        .saturating_sub(TAB_CHROME)
        .clamp(MIN_TAB_LABEL, MAX_TAB_LABEL);

    // Monta cada aba como uma sequência de trechos e mede a sua largura. A
    // terceira parte diz se a aba pisca: só as que couberem na barra pedem o
    // quadro seguinte.
    let built: Vec<(Vec<Span>, u16, bool, Style)> = app
        .tabs()
        .iter()
        .enumerate()
        .map(|(index, tab)| {
            let active = index == app.active_index();
            // O indicador é o estado da aba (ver `indicator`). A de um
            // agente que espera o usuário pisca inteira em âmbar.
            let tab_state = Some(app.tab_state(tab));
            let blinking = indicator::blinks(tab_state);
            let on = !blinking || state.blink.peek();
            let alert = tab_state.is_some_and(|state| state.needs_user());
            let lit = alert && on;
            let bg = match (lit, active) {
                (true, _) => theme::ORANGE,
                (false, true) => theme::SELECTED,
                (false, false) => theme::BG,
            };
            let over = |color| theme.style(if lit { theme::BG } else { color }, bg);
            let label_fg = match (alert, active) {
                (true, _) => theme::ORANGE,
                (false, true) => theme::TEXT,
                (false, false) => theme::TEXT_DIM,
            };
            let mut label_style = over(label_fg);
            if active || lit {
                label_style = label_style.add_modifier(Modifier::BOLD);
            }
            let (mark, mark_color) = indicator::mark(tab_state, on);
            let mut spans = vec![
                Span::styled(format!("   {mark} "), over(mark_color)),
                Span::styled(
                    format!("{} {}", tab.icon(), fit_label(&tab.label, label_room)),
                    label_style,
                ),
            ];
            if tab.bell {
                spans.push(Span::styled(" !", over(theme::ORANGE)));
            } else if tab.unseen {
                spans.push(Span::styled(" •", over(theme::PURPLE)));
            }
            spans.push(Span::styled("   ", over(label_fg)));
            let width = spans.iter().map(Span::width).sum::<usize>() as u16;
            (spans, width, blinking, over(label_fg))
        })
        .collect();

    // Se as abas não couberem, descarta as primeiras até a ativa aparecer.
    let active = app.active_index();
    let mut first = 0;
    let visible_width =
        |from: usize| -> u16 { built[from..=active].iter().map(|tab| tab.1 + 1).sum() };
    while first < active && visible_width(first) + 2 > area.width {
        first += 1;
    }

    let mut x = area.x;
    if first > 0 {
        frame.buffer_mut().set_string(x, area.y, "‹ ", theme.dim());
        x += 2;
    }
    for (index, (spans, width, blinking, fill)) in built.into_iter().enumerate().skip(first) {
        if x + width > area.x + area.width {
            let last = area.x + area.width - 1;
            frame
                .buffer_mut()
                .set_string(last, area.y, "›", theme.dim());
            break;
        }
        if blinking {
            state.blink.drawn();
        }
        // O fundo da aba ocupa a faixa inteira; o nome fica no meio.
        frame
            .buffer_mut()
            .set_style(Rect::new(x, top, width, height), fill);
        frame.render_widget(
            Paragraph::new(Line::from(spans)),
            Rect::new(x, area.y, width, 1),
        );
        state.tab_hits.push(TabHit {
            start: x,
            end: x + width,
            index,
        });
        if index == active {
            frame.buffer_mut().set_string(
                x,
                rule.y,
                "━".repeat(width.into()),
                theme.style(accent, theme::BG),
            );
        }
        x += width + 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cut_label_keeps_its_instance_number() {
        assert_eq!(fit_label("Codex", 28), "Codex");
        assert_eq!(fit_label("Codex 2", 28), "Codex 2");
        let long = "Um perfil com um nome realmente comprido";
        assert_eq!(fit_label(long, 20), "Um perfil com um no…");
        assert_eq!(fit_label(&format!("{long} 2"), 20), "Um perfil com um … 2");
        assert_eq!(fit_label(&format!("{long} 12"), 20), "Um perfil com um… 12");
        // Caracteres de duas colunas: a largura é respeitada.
        let wide = format!("{} 3", "漢".repeat(20));
        let cut = fit_label(&wide, 12);
        assert!(cut.ends_with("… 3"), "{cut}");
        assert!(cut.width() <= 12, "{cut}");
        // No menor espaço da barra o número ainda fica; sem espaço nem para
        // ele, corta tudo.
        assert_eq!(fit_label("abcdefgh 2", MIN_TAB_LABEL), "a… 2");
        assert_eq!(fit_label("abcdefgh 2", 3), "ab…");
    }
}
