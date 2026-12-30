//! Barra de contexto: o que se sabe sobre o agente ou terminal selecionado.

use crate::acp::chat::SettingKind;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use super::indicator;
use super::theme::{self, Theme};
use super::view::{SEPARATOR, ViewState, unavailable};
use crate::acp::usage::Level;
use crate::agents::{AgentState, Provider, Source};
use crate::app::{self, App, TabKind};

pub fn render(frame: &mut Frame, app: &App, theme: &Theme, area: Rect, state: &ViewState) {
    let bar = theme.bar();
    frame.buffer_mut().set_style(area, bar);
    if let (Some(tab), Some(talk)) = (app.active_tab(), app.active_talk()) {
        talk_bar(frame, app, theme, area, tab, talk);
        return;
    }
    let (Some(tab), Some(terminal)) = (app.active_tab(), app.active_terminal()) else {
        // Sem terminal: só o que se sabe da sessão ou do chat selecionado.
        let separator = || Span::styled(SEPARATOR, theme.style(theme::BORDER, theme::BG_ALT));
        let mut spans = match (app.selected_chat(), app.selected_session()) {
            (Some(chat), _) => {
                let mut spans = vec![Span::styled(
                    format!(" Chat {:02} · {}", chat.id(), chat.name()),
                    bar,
                )];
                if chat.record().worktree {
                    spans.push(separator());
                    spans.push(Span::styled("worktree", bar));
                }
                spans
            }
            (None, Some(session)) => vec![Span::styled(
                crate::trf!(" Session {}", " Sessão {}", app.session_title(session)),
                bar,
            )],
            (None, None) => {
                let line = Line::from(Span::styled(
                    crate::tr!(" no session", " nenhuma sessão"),
                    bar,
                ));
                frame.render_widget(Paragraph::new(line), area);
                return;
            }
        };
        spans.push(separator());
        spans.push(Span::styled("Branch: ", bar));
        spans.push(Span::styled(
            app.branch().unwrap_or(unavailable()).to_string(),
            bar,
        ));
        frame.render_widget(Paragraph::new(Line::from(spans)), area);
        return;
    };

    let value = theme.style(theme::TEXT, theme::BG_ALT);
    let value_style = value;
    // Cada campo tem uma prioridade (menor = mais importante). Quando a
    // largura não basta, saem primeiro os menos importantes; a ordem de
    // exibição não muda.
    let mut fields: Vec<(u8, Vec<Span>)> = vec![(
        0,
        vec![Span::styled(
            format!("{} {}", tab.icon(), tab.label),
            theme
                .style(theme::PURPLE, theme::BG_ALT)
                .add_modifier(Modifier::BOLD),
        )],
    )];
    let mut field = |priority: u8, name: &str, text: String, style: Style| {
        fields.push((
            priority,
            vec![
                Span::styled(format!("{name}: "), bar),
                Span::styled(text, style),
            ],
        ));
    };

    // Para shells, nada disto se aplica.
    if matches!(tab.kind, TabKind::Agent(_)) {
        let agent = tab.agent.as_ref();
        // O perfil reduz as confirmações do agente: fica sempre à vista.
        if agent.is_some_and(|agent| !agent.unattended.is_empty()) {
            field(
                1,
                crate::tr!("Confirmations", "Confirmações"),
                crate::tr!("reduced", "reduzidas").to_string(),
                theme.style(theme::RED, theme::BG_ALT),
            );
        }
        // Modelo e esforço: o que o próprio CLI informa (no título ou no
        // arquivo de sessão). Na falta disso, o que o perfil pediu — e a
        // marca "(perfil)" avisa que o CLI pode estar usando outro. Sem
        // nenhum dos dois, não se sabe: N/D, nunca uma estimativa.
        let known = |shown: Option<(String, Source)>| match shown {
            Some((value, Source::Profile)) => (
                crate::trf!("{value} (profile)", "{value} (perfil)"),
                value_style,
            ),
            Some((value, _)) => (app::plain_effort(&value).to_string(), value_style),
            None => (unavailable().to_string(), bar),
        };
        let (model, model_style) = known(agent.and_then(|agent| agent.model_shown()));
        field(5, crate::tr!("Model", "Modelo"), model, model_style);
        let (effort, effort_style) = known(agent.and_then(|agent| agent.effort_shown()));
        field(6, crate::tr!("Effort", "Esforço"), effort, effort_style);
        // Contexto e tokens só existem quando o CLI os informa.
        let measured = |text: Option<String>| match text {
            Some(text) => (text, value_style),
            None => (unavailable().to_string(), bar),
        };
        let tracking = agent.map(|agent| &agent.tracking);
        let (context, context_style) = measured(tracking.and_then(|t| t.context_brief()));
        field(7, crate::tr!("Context", "Contexto"), context, context_style);
        let (tokens, tokens_style) = measured(tracking.and_then(|t| t.tokens_brief()));
        field(8, "Tokens", tokens, tokens_style);
        if let Some(role) = agent.and_then(|agent| agent.role.as_ref()) {
            field(9, "Role", role.clone(), bar);
        }
    }
    field(
        4,
        "Branch",
        app.branch().unwrap_or(unavailable()).to_string(),
        if app.branch().is_some() { value } else { bar },
    );
    // O estado é o que o programa informa, ou o fim do processo. Sem
    // informação, um agente fica com N/D — e, ao lado, o que se sabe: o
    // processo está em execução, o que não quer dizer que esteja
    // trabalhando. Um shell sem informação não tem estado a mostrar.
    let agent_state = app.tab_state(tab);
    if agent_state == AgentState::Unknown {
        if matches!(tab.kind, TabKind::Agent(_)) {
            field(
                2,
                crate::tr!("State", "Estado"),
                unavailable().to_string(),
                bar,
            );
        }
        field(
            3,
            crate::tr!("Process", "Processo"),
            app::status_text(terminal),
            value,
        );
    } else {
        field(
            2,
            crate::tr!("State", "Estado"),
            app.state_text(tab),
            theme.style(indicator::text_color(agent_state), theme::BG_ALT),
        );
    }
    if let (true, Some(pid)) = (terminal.is_running(), terminal.pid()) {
        field(10, "PID", pid.to_string(), bar);
    }
    fields.push((
        11,
        vec![Span::styled(
            format!("{}×{}", state.snapshot.cols, state.snapshot.rows),
            bar,
        )],
    ));
    // O título que o programa se deu. Quando o CLT pediu um título com os
    // números do consumo, eles já estão nos campos acima: aqui fica só o
    // nome que o CLI deu à conversa.
    if let Some(title) = app.tab_title(tab).filter(|t| !t.trim().is_empty()) {
        fields.push((12, vec![Span::styled(title, bar)]));
    }

    let total = |fields: &[(u8, Vec<Span>)]| -> usize {
        let content: usize = fields
            .iter()
            .flat_map(|(_, spans)| spans.iter().map(Span::width))
            .sum();
        1 + content + SEPARATOR.chars().count() * fields.len().saturating_sub(1)
    };
    while fields.len() > 1 && total(&fields) > usize::from(area.width) {
        let least = fields
            .iter()
            .enumerate()
            .max_by_key(|(_, (priority, _))| *priority)
            .map(|(index, _)| index)
            .unwrap_or(0);
        fields.remove(least);
    }

    let separator = Span::styled(SEPARATOR, theme.style(theme::BORDER, theme::BG_ALT));
    let mut spans = vec![Span::styled(" ", bar)];
    for (index, (_, field)) in fields.into_iter().enumerate() {
        if index > 0 {
            spans.push(separator.clone());
        }
        spans.extend(field);
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

/// A barra de uma aba de chat: o agente, o estado da conversa e o quanto do
/// contexto ela ocupa — quando o agente informa; sem isso, N/D.
fn talk_bar(
    frame: &mut Frame,
    app: &App,
    theme: &Theme,
    area: Rect,
    tab: &app::Tab,
    talk: &app::talk::Talk,
) {
    let bar = theme.bar();
    let on = |color| theme.style(color, theme::BG_ALT);
    let separator = || Span::styled(SEPARATOR, on(theme::BORDER));
    let state = app.tab_state(tab);
    let mut spans = vec![
        Span::styled(
            format!(" {} {}", tab.icon(), tab.label),
            on(theme::PURPLE).add_modifier(Modifier::BOLD),
        ),
        separator(),
        Span::styled(crate::tr!("State: ", "Estado: "), bar),
        Span::styled(app.state_text(tab), on(indicator::text_color(state))),
        separator(),
        Span::styled(crate::tr!("Context: ", "Contexto: "), bar),
    ];
    match talk.context {
        (Some(used), Some(window)) if window > 0 => {
            let percent = used.saturating_mul(100) / window;
            let color = match percent {
                95.. => theme::RED,
                80.. => theme::ORANGE,
                _ => theme::TEXT,
            };
            spans.push(Span::styled(format!("{percent}%"), on(color)));
            spans.push(Span::styled(
                crate::trf!(" of {}k", " de {} mil", window / 1000),
                bar,
            ));
        }
        // Sem a janela, o que o agente contou.
        (Some(used), _) => spans.push(Span::styled(
            crate::trf!("{}k tokens", "{} mil tokens", used / 1000),
            on(theme::TEXT),
        )),
        _ => spans.push(Span::styled(unavailable(), bar)),
    }
    // Os limites da assinatura, da última leitura (sem leitura, nada).
    let limits = app.plan_limits(
        tab.agent
            .as_ref()
            .map_or(Provider::Codex, |agent| agent.provider),
    );
    if tab.agent.is_some() && !limits.is_empty() {
        spans.push(separator());
        spans.push(Span::styled(crate::tr!("Usage: ", "Uso: "), bar));
        for (index, (name, used, level)) in limits.iter().enumerate() {
            if index > 0 {
                spans.push(Span::styled(" · ", bar));
            }
            let color = match level {
                Level::Critical => theme::RED,
                Level::Warn => theme::ORANGE,
                Level::Ok => theme::TEXT,
            };
            spans.push(Span::styled(format!("{name} "), bar));
            spans.push(Span::styled(format!("{}%", used / 10), on(color)));
        }
    }
    // O que vale na conversa, como o agente o chama.
    let short = |text: &str| -> String { text.chars().take(24).collect() };
    if let Some(model) = talk.current(SettingKind::Model) {
        spans.push(separator());
        spans.push(Span::styled(crate::tr!("Model: ", "Modelo: "), bar));
        let effort = talk.current(SettingKind::Effort);
        let shown = match effort {
            Some(effort) => format!("{} · {}", short(model), short(effort)),
            None => short(model),
        };
        spans.push(Span::styled(shown, on(theme::TEXT)));
    }
    if let Some(mode) = talk.current(SettingKind::Mode) {
        spans.push(separator());
        spans.push(Span::styled(crate::tr!("Mode: ", "Modo: "), bar));
        spans.push(Span::styled(short(mode), on(theme::TEXT)));
    }
    spans.push(separator());
    spans.push(Span::styled("Branch: ", bar));
    spans.push(Span::styled(
        app.branch().unwrap_or(unavailable()).to_string(),
        bar,
    ));
    if let Some(role) = tab.agent.as_ref().and_then(|agent| agent.role.as_ref()) {
        spans.push(separator());
        spans.push(Span::styled(format!("Role: {role}"), bar));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}
