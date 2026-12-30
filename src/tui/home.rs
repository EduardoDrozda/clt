//! Tela inicial de um chat sem abas: a marca, a caixa do prompt no meio da
//! tela e, abaixo dela, o agente que o prompt vai abrir.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use unicode_width::UnicodeWidthStr;

use super::mascot;
use super::sidebar::truncate;
use super::theme::{self, Theme};
use super::view::ViewState;
use crate::app::{App, Mode};

/// A marca, em três linhas cheias (seis pixels, a altura do mascote).
const WORDMARK: [&str; 3] = ["█▀▀ █   ▀█▀", "█   █    █ ", "█▄▄ █▄▄  █ "];
/// Linhas da marca: as três do desenho e uma em branco antes da caixa do
/// prompt.
pub const LOGO_ROWS: u16 = 4;
/// Linhas abaixo da caixa: o agente, uma em branco e as teclas.
pub const BELOW_ROWS: u16 = 3;
/// Colunas entre o mascote e a marca (o desenho dele já tem uma de folga).
const MASCOT_GAP: u16 = 1;

/// Desenha a marca no fim de `area` (logo acima da caixa do prompt), com o
/// mascote à esquerda dela. Sem altura para tudo, fica o que couber da
/// marca, de baixo para cima, sem o mascote.
pub fn logo(frame: &mut Frame, theme: &Theme, area: Rect, state: &mut ViewState) {
    let accent = theme
        .style(theme::PURPLE, theme::BG)
        .add_modifier(Modifier::BOLD);
    let mark = WORDMARK[0].width() as u16;
    let cols = mascot::SMALL.width();
    let pair = cols + MASCOT_GAP + mark;
    if area.height >= LOGO_ROWS && area.width >= pair {
        let x = area.x + (area.width - pair) / 2;
        let y = area.y + area.height - LOGO_ROWS;
        // Ele pisca de vez em quando, a não ser com a animação desligada.
        let moving = !state.blink.still && state.blink.fixed.is_none();
        let (closed, next) = mascot::wink(std::time::Instant::now());
        let sprite = if moving && closed {
            &mascot::SMALL_WINK
        } else {
            &mascot::SMALL
        };
        if moving {
            state.wake_at = Some(state.wake_at.map_or(next, |at| at.min(next)));
        }
        let buf = frame.buffer_mut();
        for (row, line) in sprite.lines(theme).iter().enumerate() {
            buf.set_line(x, y + row as u16, line, cols);
        }
        for (row, text) in WORDMARK.iter().enumerate() {
            buf.set_string(x + cols + MASCOT_GAP, y + row as u16, text, accent);
        }
        return;
    }
    let mut lines: Vec<Line> = WORDMARK
        .iter()
        .map(|row| Line::from(Span::styled(*row, accent)).centered())
        .collect();
    lines.push(Line::default());
    let shown = usize::from(area.height).min(lines.len());
    let lines = lines.split_off(lines.len() - shown);
    let target = Rect::new(
        area.x,
        area.y + area.height - shown as u16,
        area.width,
        shown as u16,
    );
    frame.render_widget(Paragraph::new(lines).style(theme.base()), target);
}

/// Desenha, abaixo da caixa do prompt, o agente que ela vai abrir e as
/// teclas que valem ali.
pub fn below(frame: &mut Frame, app: &App, theme: &Theme, area: Rect) {
    if area.height == 0 || area.width == 0 {
        return;
    }
    let room = usize::from(area.width);
    let dim = theme.dim();
    let key = theme.style(theme::TEXT, theme::BG);

    // À direita, as teclas; à esquerda, o agente, no espaço que sobra.
    let hints: Vec<Span> = if app.mode() == Mode::Input {
        vec![
            Span::styled("tab", key),
            Span::styled(crate::tr!(" agents  ", " agentes  "), dim),
            Span::styled("/", key),
            Span::styled(crate::tr!(" commands ", " comandos "), dim),
        ]
    } else {
        vec![
            Span::styled("i", key),
            Span::styled(crate::tr!(" write  ", " escrever  "), dim),
            Span::styled("n", key),
            Span::styled(crate::tr!(" choose ", " escolher "), dim),
        ]
    };
    let hints_width: usize = hints.iter().map(Span::width).sum();
    let left = room.saturating_sub(hints_width + 1);

    let mut agent: Vec<Span> = vec![Span::raw(" ")];
    match app.home_agent() {
        Some(profile) => {
            let settings = &profile.settings;
            agent.push(Span::styled(
                format!("{} {}", settings.icon(), settings.name),
                theme
                    .style(theme::BLUE, theme::BG)
                    .add_modifier(Modifier::BOLD),
            ));
            let installed = app.profile_installed(profile);
            // A role e a equipe vêm antes: não podem ser cortadas.
            let mut parts = Vec::new();
            if !settings.role.trim().is_empty() {
                parts.push(settings.role.clone());
            }
            if app
                .selected_chat()
                .is_some_and(|chat| app.chat_has_team(chat.id()))
            {
                parts.push(crate::tr!("with the team", "com a equipe").to_string());
            }
            parts.push(settings.provider.adapter().display_name().to_string());
            parts.extend(app.home_summary(profile));
            if app
                .chosen_default_agent()
                .is_some_and(|chosen| chosen.id == profile.id)
            {
                parts.push(crate::tr!("default", "padrão").to_string());
            }
            let detail = format!(" · {}", parts.join(" · "));
            if installed {
                agent.push(Span::styled(detail, dim));
            } else {
                agent.push(Span::styled(
                    crate::tr!(
                        " · unavailable: CLI not installed",
                        " · indisponível: o CLI não está instalado"
                    ),
                    theme.style(theme::ORANGE, theme::BG),
                ));
            }
        }
        None => agent.push(Span::styled(
            crate::tr!("no agent profile", "nenhum perfil de agente"),
            dim,
        )),
    }
    // O que não couber do agente é cortado; as teclas ficam.
    let mut used = 0;
    let mut fitted: Vec<Span> = Vec::new();
    for span in agent {
        let free = left.saturating_sub(used);
        if free == 0 {
            break;
        }
        let text = truncate(&span.content, free);
        used += text.width();
        fitted.push(Span::styled(text, span.style));
    }
    if hints_width < room {
        fitted.push(Span::raw(" ".repeat(room - hints_width - used)));
        fitted.extend(hints);
    }
    frame.render_widget(
        Paragraph::new(Line::from(fitted)).style(theme.base()),
        Rect::new(area.x, area.y, area.width, 1),
    );

    if area.height >= 3 {
        let green = theme.style(theme::GREEN, theme::BG);
        let mut tips: Vec<Span> = vec![Span::raw(" ")];
        // As teclas que valem agora: escrevendo, as letras são texto.
        let keys: Vec<(&str, &str)> = if app.mode() == Mode::Input {
            vec![
                (
                    "Enter",
                    crate::tr!("open agent and send", "abre o agente e envia"),
                ),
                ("Esc", crate::tr!("back to navigation", "volta à navegação")),
            ]
        } else {
            vec![
                (
                    "n",
                    crate::tr!("open an agent or shell", "abrir um agente ou shell"),
                ),
                ("c", crate::tr!("new chat", "novo chat")),
                ("?", crate::tr!("help", "ajuda")),
                ("q", crate::tr!("quit", "sair")),
            ]
        };
        for (key, action) in keys.into_iter() {
            tips.push(Span::styled(key, green));
            tips.push(Span::styled(format!(" {action}   "), dim));
        }
        frame.render_widget(
            Paragraph::new(Line::from(tips).centered()).style(theme.base()),
            Rect::new(area.x, area.y + 2, area.width, 1),
        );
    }
}
