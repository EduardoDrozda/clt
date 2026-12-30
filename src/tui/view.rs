//! Composição da tela a partir do estado da aplicação.

use ratatui::Frame;
use ratatui::layout::{Position, Rect};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph, Wrap};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use super::indicator::Blink;
use super::layout::{self, Regions};
use super::sidebar::{truncate, truncate_start};
use super::theme::{self, Theme};
use super::{chat, context_bar, sidebar, tabs, terminal};
use crate::acp::usage::{Level, bar_cells};
use crate::agents::usage::percent;
use crate::app::form::{Form, FormLine};
use crate::app::palette::{Info, InfoLine};
use crate::app::prompt::{self, TAB_WIDTH};
use crate::app::{App, Confirm, Mode, NoticeLevel, Overlay};
use crate::config::display_path;
use crate::terminal::{CursorShape, Rgb, Snapshot};

pub use crate::app::UNAVAILABLE;

/// Separador entre os campos das barras.
pub const SEPARATOR: &str = "   ";

/// Intervalo de colunas ocupado por uma aba, para os cliques do mouse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TabHit {
    pub start: u16,
    pub end: u16,
    pub index: usize,
}

/// Linha da tela ocupada por uma linha da barra lateral (sessão ou chat),
/// para os cliques do mouse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowHit {
    pub y: u16,
    /// Posição em [`App::rows`].
    pub index: usize,
}

/// Estado da renderização que sobrevive entre quadros.
#[derive(Debug, Default)]
pub struct ViewState {
    /// Cópia reutilizável da tela do terminal ativo.
    pub snapshot: Snapshot,
    pub regions: Regions,
    pub tab_hits: Vec<TabHit>,
    pub row_hits: Vec<RowHit>,
    /// Quanto da roda sobre a barra lateral já foi aplicado.
    pub sidebar_wheel: isize,
    /// A seleção e a altura que a barra lateral já acompanhou.
    pub sidebar_followed: (Option<usize>, usize),
    /// Primeira linha visível da barra lateral.
    pub sidebar_offset: usize,
    /// Primeira linha visual do rascunho visível na área de entrada.
    pub input_offset: usize,
    /// Primeira linha visual visível do campo de várias linhas de um
    /// formulário.
    pub area_offset: usize,
    /// Forma do cursor a aplicar no terminal hospedeiro neste quadro.
    pub cursor: Option<CursorShape>,
    /// Instante em que a tela deve ser redesenhada mesmo sem novos eventos.
    pub wake_at: Option<std::time::Instant>,
    /// Relógio dos indicadores que piscam.
    pub blink: Blink,
}

/// Desenha um quadro completo.
pub fn render(frame: &mut Frame, app: &App, theme: &Theme, state: &mut ViewState) {
    state.blink.still = !app.settings().blink();
    state.blink.begin(std::time::Instant::now());
    state.wake_at = app.notice().map(|notice| notice.until);
    draw(frame, app, theme, state);
    // Se algum indicador que pisca foi desenhado, o quadro é refeito quando
    // a fase dele muda — ou antes, se outra parte da tela pediu.
    state.wake_at = match (state.wake_at, state.blink.wake_at()) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    };
}

fn draw(frame: &mut Frame, app: &App, theme: &Theme, state: &mut ViewState) {
    let area = frame.area();
    state.tab_hits.clear();
    state.row_hits.clear();
    state.cursor = None;
    frame.buffer_mut().set_style(area, theme.base());

    if !Regions::fits(area) {
        // Mesmo sem lugar para a interface, quem espera o usuário aparece.
        let mut lines = Vec::new();
        let waiting = app.waiting_count();
        if waiting > 0 {
            lines.push(Line::from(Span::styled(
                format!("▲ {waiting} aguardando"),
                theme
                    .style(theme::ORANGE, theme::BG)
                    .add_modifier(Modifier::BOLD),
            )));
        }
        if let Some(team) = app.team_alert() {
            lines.push(Line::from(Span::styled(
                format!("▲ {team}"),
                theme
                    .style(theme::ORANGE, theme::BG)
                    .add_modifier(Modifier::BOLD),
            )));
        }
        lines.push(Line::from(Span::styled(
            "Janela pequena demais para o CLT",
            theme.dim(),
        )));
        let message = Paragraph::new(lines).wrap(Wrap { trim: true });
        frame.render_widget(message, area);
        return;
    }

    let prompt = chat::measure(app);
    let wanted = chat::wanted_rows(app, &prompt);
    let mut regions = Regions::compute(area, layout::Side::of(app), wanted);
    // Um chat sem abas mostra a tela inicial, com o prompt no meio.
    let home = app.is_home();
    if home {
        regions = regions.home(crate::app::home_box_cols(regions.panel.width), wanted);
    }
    state.regions = regions;

    header(frame, app, theme, &regions);
    sidebar::render(frame, app, theme, regions.sidebar, regions.divider, state);
    tabs::render(frame, app, theme, regions.tabs, regions.rule, state);
    if home {
        super::home::logo(frame, theme, regions.panel, state);
        super::home::below(frame, app, theme, regions.below);
    } else {
        terminal::render(frame, app, theme, regions.panel, state);
    }
    context_bar::render(frame, app, theme, regions.context, state);
    chat::render(frame, app, theme, regions.input, &prompt, state);
    footer(frame, app, theme, regions.footer);

    // Com uma janela aberta, o cursor não pertence ao que está por baixo
    // dela; só um formulário volta a posicioná-lo, no campo em edição.
    if *app.overlay() != Overlay::None {
        state.cursor = None;
    }
    match app.overlay() {
        Overlay::None => {}
        Overlay::Launcher { selected } => launcher(frame, app, theme, area, *selected),
        Overlay::Themes { selected } => themes(frame, theme, area, *selected),
        Overlay::Help => help(frame, theme, area),
        Overlay::Confirm(confirm) => confirm_dialog(frame, app, theme, area, confirm),
        Overlay::Form(form) => form_dialog(frame, theme, area, form, state),
        Overlay::Commands(_) => palette(frame, app, theme, area, state),
        Overlay::Info(info) => info_dialog(frame, app, theme, area, info),
    }
}

/// Menos colunas que isto não bastam para um caminho dizer alguma coisa.
const HEADER_DIR_MIN: usize = 12;

/// A marca do programa no cabeçalho, e o nome por extenso que a segue.
const HEADER_BRAND: &str = " CLT";
const HEADER_NAME: &str = " • Command Line Team";

/// O lado esquerdo do cabeçalho em `width` colunas: o nome do programa e o
/// alerta de quem espera o usuário. Havendo quem espere, o alerta aparece
/// sempre; do mais completo ao mais curto, fica a primeira combinação que
/// cabe, e na falta de todas, só a marca e a contagem.
pub fn header_left(waiting: usize, width: u16) -> (String, String) {
    let full = format!("{HEADER_BRAND}{HEADER_NAME}");
    if waiting == 0 {
        return (full, String::new());
    }
    let long = format!("  ▲ {waiting} aguardando · a");
    let medium = format!("  ▲ {waiting} aguardando");
    let short = format!(" ▲ {waiting}");
    let options = [
        (full.as_str(), long.as_str()),
        (HEADER_BRAND, long.as_str()),
        (HEADER_BRAND, medium.as_str()),
        (HEADER_BRAND, short.as_str()),
    ];
    for (name, alert) in options {
        if name.width() + alert.width() < usize::from(width) {
            return (name.to_string(), alert.to_string());
        }
    }
    (String::new(), short)
}

fn header(frame: &mut Frame, app: &App, theme: &Theme, regions: &Regions) {
    let area = regions.header;
    let bar = theme.bar();
    frame.buffer_mut().set_style(area, bar);

    // Agentes à espera do usuário, em qualquer chat: fica à vista mesmo com
    // a barra lateral oculta ou com o chat fora da tela. É o único aviso que
    // não depende de espaço nem de prazo, e por isso tem prioridade sobre o
    // nome do programa: em uma janela estreita, é o nome que encolhe, depois
    // o alerta — que nunca some.
    let waiting = app.waiting_count();
    let (name, alert) = header_left(waiting, area.width);
    let brand = name.len().min(HEADER_BRAND.len());
    let title = Line::from(vec![
        Span::styled(
            &name[..brand],
            theme
                .style(theme::BLUE, theme::BG_ALT)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(&name[brand..], bar),
    ]);
    let mut title_width = title.width() as u16;
    frame.render_widget(Paragraph::new(title), area);
    if !alert.is_empty() {
        let width = (alert.width() as u16).min(area.width.saturating_sub(title_width));
        let style = theme
            .style(theme::ORANGE, theme::BG_ALT)
            .add_modifier(Modifier::BOLD);
        let target = Rect::new(area.x + title_width, area.y, width, 1);
        frame.render_widget(Paragraph::new(alert).style(style), target);
        title_width += width;
    }
    // Um plano de equipe que espera o usuário sem que nenhuma aba o mostre
    // (parado depois de uma falha, ou com uma tarefa sem resultado): também
    // sem prazo — o aviso do rodapé dura segundos.
    if let Some(team) = app.team_alert() {
        let room = usize::from(area.width.saturating_sub(title_width));
        let options = [format!("  ▲ {team} · /team"), "  ▲ plano".to_string()];
        if let Some(text) = options.into_iter().find(|text| text.width() < room) {
            let width = text.width() as u16;
            let style = theme
                .style(theme::ORANGE, theme::BG_ALT)
                .add_modifier(Modifier::BOLD);
            let target = Rect::new(area.x + title_width, area.y, width, 1);
            frame.render_widget(Paragraph::new(text).style(style), target);
            title_width += width;
        }
    }

    // À direita: o diretório em uso e, quando a barra lateral não está na
    // tela, o que está selecionado (que de outro modo ficaria invisível). A
    // seleção tem prioridade; de um caminho que não cabe, fica o fim.
    let room = usize::from(area.width.saturating_sub(title_width + 2));
    let dir = app.work_dir().map(display_path);
    let what = match (app.selected_chat(), app.selected_session()) {
        _ if regions.sidebar.width > 0 => String::new(),
        (Some(chat), _) => format!("chat {:02} · {}", chat.id(), chat.name()),
        (None, Some(session)) => format!("sessão {}", session.name),
        (None, None) => String::new(),
    };
    let right = if what.is_empty() {
        match dir {
            Some(dir) if room > HEADER_DIR_MIN => {
                format!("{} ", truncate_start(&dir, room - 1))
            }
            _ => return,
        }
    } else {
        let left = room.saturating_sub(what.width() + SEPARATOR.width() + 1);
        match dir {
            Some(dir) if left >= HEADER_DIR_MIN => {
                format!("{what}{SEPARATOR}{} ", truncate_start(&dir, left))
            }
            _ if what.width() < room => format!("{what} "),
            _ => return,
        }
    };
    // O corte acima mede por caractere; a largura final é limitada de novo
    // aqui, para nenhuma sequência incomum levar a uma subtração inválida.
    let width = u16::try_from(right.width())
        .unwrap_or(u16::MAX)
        .min(area.width);
    let target = Rect::new(area.x + area.width - width, area.y, width, 1);
    frame.render_widget(Paragraph::new(right.as_str()).style(bar), target);
}

fn footer(frame: &mut Frame, app: &App, theme: &Theme, area: Rect) {
    let bar = theme.bar();
    frame.buffer_mut().set_style(area, bar);

    let (badge, accent, hints): (&str, Rgb, &[(&str, &str)]) = match (app.overlay(), app.mode()) {
        (Overlay::Themes { .. }, _) => (
            " TEMA ",
            theme::PURPLE,
            &[("↑↓", "Experimentar"), ("Enter", "Usar"), ("Esc", "Manter")],
        ),
        (Overlay::Launcher { .. }, _) => (
            " NOVO ",
            theme::PURPLE,
            &[
                ("↑↓", "Escolher"),
                ("Enter", "Abrir"),
                ("Esc", "Cancelar"),
                ("r", "Continuar"),
                ("a", "Novo perfil"),
                ("e", "Editar"),
                ("d", "Remover"),
            ],
        ),
        (Overlay::Confirm(_), _) => (
            " CONFIRMAR ",
            theme::ORANGE,
            &[("s", "Sim"), ("outra tecla", "Não")],
        ),
        (Overlay::Help, _) => (" AJUDA ", theme::PURPLE, &[("Esc", "Fechar")]),
        (Overlay::Commands(_), _) => (
            " COMANDOS ",
            theme::PURPLE,
            &[
                ("↑↓", "Escolher"),
                ("Tab", "Completar"),
                ("Enter", "Executar"),
                ("Esc", "Fechar"),
            ],
        ),
        (Overlay::Info(_), _) => (
            " CONSULTA ",
            theme::PURPLE,
            &[("↑↓ PgUp PgDn", "Rolar"), ("Esc", "Fechar")],
        ),
        (Overlay::Form(form), _) if form.is_busy() => (
            " FORMULÁRIO ",
            theme::ORANGE,
            &[
                ("aguarde", "o Git está trabalhando"),
                ("Esc", "Interromper"),
            ],
        ),
        (Overlay::Form(form), _) if form.is_profile() => (
            " PERFIL ",
            theme::PURPLE,
            &[
                ("Tab ↑↓", "Campo"),
                ("←→", "Opção"),
                ("Enter", "Salvar"),
                ("Esc", "Cancelar"),
                ("Alt+Enter", "Nova linha"),
            ],
        ),
        (Overlay::Form(_), _) => (
            " FORMULÁRIO ",
            theme::PURPLE,
            &[
                ("Tab", "Campo"),
                ("↑↓", "Opção"),
                ("Enter", "Confirmar"),
                ("Esc", "Cancelar"),
            ],
        ),
        (Overlay::None, Mode::Terminal) => (
            " TERMINAL ",
            theme::GREEN,
            &[
                ("Ctrl+]", "Navegação"),
                ("demais teclas", "vão para o terminal"),
            ],
        ),
        // Numa aba de chat as teclas mudam com a conversa.
        (Overlay::None, Mode::Input) if app.approval_pending() => (
            " APROVAÇÃO ",
            theme::ORANGE,
            &[
                ("teclas do pedido", "Responder"),
                ("Esc", "Interromper"),
                ("Ctrl+]", "Navegação"),
            ],
        ),
        (Overlay::None, Mode::Input) if app.turn_running() => (
            " ENTRADA ",
            theme::PURPLE,
            &[
                ("Esc", "Interromper"),
                ("Ctrl+]", "Navegação"),
                ("PgUp PgDn", "Rolar"),
                ("/", "Comandos"),
            ],
        ),
        (Overlay::None, Mode::Input) if app.active_talk().is_some() => (
            " ENTRADA ",
            theme::PURPLE,
            &[
                ("Enter", "Enviar"),
                ("Alt+Enter", "Nova linha"),
                (
                    "Esc",
                    if app.turn_running() {
                        "Interromper"
                    } else {
                        "Navegação"
                    },
                ),
                ("PgUp PgDn", "Rolar"),
                ("Ctrl+O", "Detalhes"),
                ("Ctrl+Y", "Copiar"),
                ("Ctrl+T", "Nova aba"),
                ("/", "Comandos"),
                ("↑↓", "Histórico"),
            ],
        ),
        (Overlay::None, Mode::Input) => (
            " ENTRADA ",
            theme::PURPLE,
            &[
                ("Enter", "Enviar"),
                ("Alt+Enter", "Nova linha"),
                ("Esc", "Navegação"),
                ("Tab", "Terminal"),
                ("/", "Comandos"),
                ("↑↓", "Histórico"),
            ],
        ),
        // As dicas acompanham a seleção: sem chat, não há abas, terminal
        // nem prompt para anunciar.
        (Overlay::None, Mode::Navigation) if app.selected_session().is_none() => (
            " NAVEGAÇÃO ",
            theme::BLUE,
            &[
                ("S", "Nova sessão"),
                ("C", "Conversa"),
                ("?", "Ajuda"),
                ("/", "Comandos"),
                ("q", "Sair"),
            ],
        ),
        (Overlay::None, Mode::Navigation) if app.selected_chat().is_none() => (
            " NAVEGAÇÃO ",
            theme::BLUE,
            &[
                ("↑↓", "Sessões e chats"),
                ("Enter", "Abrir"),
                ("c", "Novo chat"),
                ("r", "Renomear"),
                ("d", "Remover"),
                ("S", "Nova sessão"),
                ("?", "Ajuda"),
                ("/", "Comandos"),
                ("q", "Sair"),
            ],
        ),
        (Overlay::None, Mode::Navigation) => (
            " NAVEGAÇÃO ",
            theme::BLUE,
            &[
                ("↑↓", "Chats"),
                ("←→", "Abas"),
                ("Enter", "Terminal"),
                ("i", "Prompt"),
                ("n", "Novo"),
                ("?", "Ajuda"),
                ("/", "Comandos"),
                ("q", "Sair"),
                ("c", "Novo chat"),
                ("x", "Fechar aba"),
                ("r", "Renomear"),
                ("d", "Remover"),
                ("S", "Nova sessão"),
                ("C", "Conversa"),
            ],
        ),
    };

    let mut spans = vec![
        Span::styled(badge, theme.badge(accent)),
        Span::styled(" ", bar),
    ];
    if let Some(notice) = app.notice() {
        let color = match notice.level {
            NoticeLevel::Info => theme::TEXT,
            NoticeLevel::Attention => theme::ORANGE,
            NoticeLevel::Error => theme::RED,
        };
        spans.push(Span::styled(
            notice.text.clone(),
            theme.style(color, theme::BG_ALT),
        ));
    } else {
        // Só entram as dicas que cabem inteiras; as últimas da lista são as
        // que também aparecem na ajuda (`?`).
        let key = theme.style(theme::TEXT, theme::BG_ALT);
        let separator = theme.style(theme::BORDER, theme::BG_ALT);
        let mut width: usize = spans.iter().map(Span::width).sum();
        for (index, (keys, label)) in hints.iter().enumerate() {
            let gap = if index > 0 {
                SEPARATOR.chars().count()
            } else {
                0
            };
            let needed = gap + keys.chars().count() + 1 + label.chars().count();
            if width + needed > usize::from(area.width) {
                break;
            }
            if index > 0 {
                spans.push(Span::styled(SEPARATOR, separator));
            }
            spans.push(Span::styled(*keys, key));
            spans.push(Span::styled(format!(" {label}"), bar));
            width += needed;
        }
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

/// Abre uma janela centralizada com borda e título, e devolve a área interna.
fn dialog(
    frame: &mut Frame,
    theme: &Theme,
    area: Rect,
    title: &str,
    width: u16,
    height: u16,
) -> Rect {
    // Uma coluna de respiro de cada lado do conteúdo, quando a janela a
    // comporta: o conteúdo continua com a largura pedida.
    let padded = width.saturating_add(2) <= area.width;
    let outer = layout::centered(area, if padded { width + 2 } else { width }, height);
    frame.render_widget(Clear, outer);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(theme.style(theme::BORDER, theme::BG_ALT))
        .style(theme.style(theme::TEXT, theme::BG_ALT))
        .title(Span::styled(
            format!(" {title} "),
            theme
                .style(theme::BLUE, theme::BG_ALT)
                .add_modifier(Modifier::BOLD),
        ));
    let inner = block.inner(outer);
    frame.render_widget(block, outer);
    if padded {
        Rect::new(
            inner.x + 1,
            inner.y,
            inner.width.saturating_sub(2),
            inner.height,
        )
    } else {
        inner
    }
}

/// Largura da janela de temas.
const THEMES_WIDTH: u16 = 46;

/// A escolha do tema: um por linha, com uma amostra das cores dele. O
/// marcado já é o que a tela inteira está usando.
fn themes(frame: &mut Frame, theme: &Theme, area: Rect, selected: usize) {
    let schemes = &theme::SCHEMES;
    let wanted = schemes.len() as u16 + 4;
    let inner = dialog(frame, theme, area, "Tema de cores", THEMES_WIDTH, wanted);
    let dim = theme.style(theme::TEXT_DIM, theme::BG_ALT);
    for (index, scheme) in schemes.iter().enumerate() {
        let y = inner.y + index as u16;
        if y >= inner.y + inner.height {
            break;
        }
        let bg = if index == selected {
            theme::SELECTED
        } else {
            theme::BG_ALT
        };
        let row = Rect::new(inner.x, y, inner.width, 1);
        let mut spans = vec![
            Span::styled(format!(" {} ", index + 1), theme.style(theme::TEXT_DIM, bg)),
            Span::styled(
                format!("{:<14}", scheme.title),
                theme.style(theme::TEXT, bg).add_modifier(Modifier::BOLD),
            ),
        ];
        // A amostra usa as cores do tema da linha, e não as do tema em uso.
        let back = theme.raw(scheme.colors[0]);
        for color in &scheme.colors[4..] {
            spans.push(Span::styled(
                "██ ",
                ratatui::style::Style::new().fg(theme.raw(*color)).bg(back),
            ));
        }
        frame
            .buffer_mut()
            .set_style(row, theme.style(theme::TEXT, bg));
        frame.render_widget(Paragraph::new(Line::from(spans)), row);
    }
    let foot = inner.y + schemes.len() as u16 + 1;
    if foot < inner.y + inner.height {
        frame.render_widget(
            Paragraph::new(Span::styled(
                " Enter usa o tema · /settings muda depois",
                dim,
            )),
            Rect::new(inner.x, foot, inner.width, 1),
        );
    }
}

/// Largura da janela do seletor de "novo terminal".
const LAUNCHER_WIDTH: u16 = 72;
/// Linhas no pé do seletor: uma em branco (ou a contagem do que ficou de
/// fora) e as teclas dos perfis.
const LAUNCHER_FOOT: u16 = 2;
/// Teclas do seletor que agem sobre o item escolhido.
const LAUNCHER_KEYS: &[(&str, &str)] = &[
    ("r", "continuar conversa"),
    ("a", "novo perfil"),
    ("e", "editar"),
    ("d", "remover"),
];

fn launcher(frame: &mut Frame, app: &App, theme: &Theme, area: Rect, selected: usize) {
    let entries = app.launcher();
    let wanted = entries.len() as u16 * 2 + LAUNCHER_FOOT + 2;
    let inner = dialog(frame, theme, area, "Novo terminal", LAUNCHER_WIDTH, wanted);
    let dim = theme.style(theme::TEXT_DIM, theme::BG_ALT);
    // Com mais perfis do que cabem, a janela acompanha o escolhido.
    let visible = usize::from(inner.height.saturating_sub(LAUNCHER_FOOT) / 2).max(1);
    let first = (selected + 1).saturating_sub(visible);
    let room = usize::from(inner.width);
    for (line, (index, entry)) in entries
        .iter()
        .enumerate()
        .skip(first)
        .take(visible)
        .enumerate()
    {
        let y = inner.y + line as u16 * 2;
        if y + 1 >= inner.y + inner.height {
            break;
        }
        let bg = if index == selected {
            theme::SELECTED
        } else {
            theme::BG_ALT
        };
        let row = Rect::new(inner.x, y, inner.width, 2);
        frame
            .buffer_mut()
            .set_style(row, theme.style(theme::TEXT, bg));

        let name_color = if entry.is_available() {
            theme::TEXT
        } else {
            theme::TEXT_DIM
        };
        // Só os nove primeiros têm atalho numérico.
        let number = if index < 9 {
            format!(" {} ", index + 1)
        } else {
            "   ".to_string()
        };
        let mut title = vec![
            Span::styled(number, theme.style(theme::TEXT_DIM, bg)),
            Span::styled(format!("{} ", entry.icon), theme.style(theme::PURPLE, bg)),
        ];
        let used: usize = title.iter().map(Span::width).sum();
        let tag = if entry.unattended.is_empty() {
            ""
        } else {
            "  confirmações reduzidas"
        };
        title.push(Span::styled(
            truncate(&entry.label, room.saturating_sub(used + tag.width() + 1)),
            theme.style(name_color, bg).add_modifier(Modifier::BOLD),
        ));
        if !tag.is_empty() {
            title.push(Span::styled(tag, theme.style(theme::RED, bg)));
        }
        let detail_color = if entry.is_available() {
            theme::TEXT_DIM
        } else {
            theme::ORANGE
        };
        let detail = Line::from(Span::styled(
            format!("     {}", truncate(&entry.detail, room.saturating_sub(6))),
            theme.style(detail_color, bg),
        ));
        frame.render_widget(Paragraph::new(vec![Line::from(title), detail]), row);
    }

    if inner.height < LAUNCHER_FOOT {
        return;
    }
    let foot = inner.y + inner.height - LAUNCHER_FOOT;
    let hidden_above = first;
    let hidden_below = entries.len().saturating_sub(first + visible);
    if hidden_above + hidden_below > 0 {
        let more = match (hidden_above, hidden_below) {
            (0, below) => format!("   ↓ +{below}"),
            (above, 0) => format!("   ↑ +{above}"),
            (above, below) => format!("   ↑ +{above} · ↓ +{below}"),
        };
        frame.render_widget(
            Paragraph::new(Span::styled(more, dim)),
            Rect::new(inner.x, foot, inner.width, 1),
        );
    }
    let mut keys = vec![Span::styled(" ", dim)];
    for (index, (key, what)) in LAUNCHER_KEYS.iter().enumerate() {
        if index > 0 {
            keys.push(Span::styled(
                " · ",
                theme.style(theme::BORDER, theme::BG_ALT),
            ));
        }
        keys.push(Span::styled(*key, theme.style(theme::GREEN, theme::BG_ALT)));
        keys.push(Span::styled(format!(" {what}"), dim));
    }
    frame.render_widget(
        Paragraph::new(Line::from(keys)),
        Rect::new(inner.x, foot + 1, inner.width, 1),
    );
}

/// Uma seção da ajuda: título e pares (teclas, descrição).
type HelpSection = (&'static str, &'static [(&'static str, &'static str)]);

const HELP_LEFT: &[HelpSection] = &[
    (
        "Navegação",
        &[
            ("↑ ↓", "sessões e chats"),
            ("← →  1–9", "trocar de aba"),
            ("Enter", "usar o terminal"),
            ("i  Tab", "escrever um prompt"),
            ("a", "agente à sua espera"),
            ("n", "novo agente ou shell"),
            ("x", "fechar a aba"),
            ("b", "barra lateral"),
            ("PgUp PgDn", "rolar o histórico"),
            ("/", "comandos (/help)"),
            ("?  q", "ajuda / sair"),
        ],
    ),
    (
        "Sessões e chats",
        &[
            ("c", "novo chat"),
            ("S", "nova sessão"),
            ("C", "conversa solta"),
            ("r", "renomear"),
            ("d", "remover"),
        ],
    ),
];

const HELP_RIGHT: &[HelpSection] = &[
    (
        "Entrada",
        &[
            ("Enter", "enviar o prompt"),
            ("Alt+Enter", "nova linha"),
            ("F2", "ditar"),
            ("↑ ↓", "linhas e histórico"),
            ("Tab", "ir para o terminal"),
            ("Esc", "voltar à navegação"),
            ("Ctrl+C", "limpar o rascunho"),
        ],
    ),
    (
        "Terminal",
        &[
            ("Ctrl+]", "voltar à navegação"),
            ("outras", "vão para o programa"),
        ],
    ),
    (
        "Mouse",
        &[
            ("clique", "selecionar e focar"),
            ("roda", "rolar o histórico"),
            ("Shift+arrastar", "seleção nativa"),
        ],
    ),
    (
        "Seletor (n)",
        &[
            ("r", "continuar a conversa"),
            ("a", "novo perfil"),
            ("e  d", "editar / remover"),
        ],
    ),
];

/// Largura de uma coluna da ajuda e da parte reservada às teclas.
const HELP_COLUMN: u16 = 39;
const HELP_KEYS: usize = 16;

fn help_lines<'a>(theme: &Theme, sections: &[HelpSection]) -> Vec<Line<'a>> {
    let heading = theme
        .style(theme::PURPLE, theme::BG_ALT)
        .add_modifier(Modifier::BOLD);
    let key = theme.style(theme::GREEN, theme::BG_ALT);
    let text = theme.style(theme::TEXT, theme::BG_ALT);
    let mut lines = Vec::new();
    for (index, (title, keys)) in sections.iter().enumerate() {
        if index > 0 {
            lines.push(Line::default());
        }
        lines.push(Line::from(Span::styled(format!(" {title}"), heading)));
        for (keys, description) in *keys {
            let pad = HELP_KEYS.saturating_sub(keys.width());
            lines.push(Line::from(vec![
                Span::styled(format!("   {keys}{}", " ".repeat(pad)), key),
                Span::styled(*description, text),
            ]));
        }
    }
    lines
}

/// A ajuda usa duas colunas quando a janela permite; em janelas estreitas as
/// seções ficam empilhadas.
fn help(frame: &mut Frame, theme: &Theme, area: Rect) {
    let left = help_lines(theme, HELP_LEFT);
    let right = help_lines(theme, HELP_RIGHT);
    if area.width >= HELP_COLUMN * 2 + 2 {
        let rows = left.len().max(right.len()) as u16;
        let inner = dialog(frame, theme, area, "Ajuda", HELP_COLUMN * 2 + 2, rows + 2);
        let half = inner.width / 2;
        frame.render_widget(
            Paragraph::new(left),
            Rect::new(inner.x, inner.y, half, inner.height),
        );
        frame.render_widget(
            Paragraph::new(right),
            Rect::new(inner.x + half, inner.y, inner.width - half, inner.height),
        );
    } else {
        let mut lines = left;
        lines.push(Line::default());
        lines.extend(right);
        let rows = lines.len() as u16;
        let inner = dialog(frame, theme, area, "Ajuda", HELP_COLUMN + 2, rows + 2);
        frame.render_widget(Paragraph::new(lines), inner);
    }
}

/// Largura da janela da biblioteca de comandos.
const PALETTE_WIDTH: u16 = 76;
/// Quantas opções a lista mostra de cada vez.
const PALETTE_LIST: u16 = 10;
/// Colunas reservadas, no máximo, ao nome de uma opção.
const PALETTE_LABEL: usize = 26;

/// A biblioteca de comandos: a linha em edição, as opções para o trecho sob
/// o cursor e, no pé, a sintaxe e a explicação do que está sendo digitado.
fn palette(frame: &mut Frame, app: &App, theme: &Theme, area: Rect, state: &mut ViewState) {
    let Some(view) = app.palette_view() else {
        return;
    };
    // Altura fixa: a janela não muda de tamanho a cada letra digitada.
    let inner = dialog(
        frame,
        theme,
        area,
        "Comandos",
        PALETTE_WIDTH,
        PALETTE_LIST + 7,
    );
    if inner.width < 4 || inner.height == 0 {
        return;
    }
    let dim = theme.style(theme::TEXT_DIM, theme::BG_ALT);
    let room = usize::from(inner.width.saturating_sub(2));
    let row = |y: u16| Rect::new(inner.x, y, inner.width, 1);

    // A linha de comando, com o cursor.
    let (shown, column) = field_window(view.line, view.cursor, room);
    frame
        .buffer_mut()
        .set_style(row(inner.y), theme.style(theme::TEXT, theme::SELECTED));
    frame.render_widget(
        Paragraph::new(Span::styled(
            format!(" {shown}"),
            theme.style(theme::TEXT, theme::SELECTED),
        )),
        row(inner.y),
    );
    let x = (usize::from(inner.x) + 1 + column).min(usize::from(inner.x + inner.width - 1));
    frame.set_cursor_position(Position::new(x as u16, inner.y));
    state.cursor = Some(CursorShape::Beam);

    // Em janelas baixas, as linhas em branco são as primeiras a sair.
    let spaced = inner.height >= 7;
    let foot = inner.height.saturating_sub(1).min(2);
    let list_top = inner.y + 1 + u16::from(spaced);
    let foot_top = inner.y + inner.height - foot;
    let visible = usize::from(foot_top.saturating_sub(list_top + u16::from(spaced)));

    let first = view
        .selected
        .map_or(0, |selected| (selected + 1).saturating_sub(visible));
    let label_width = view
        .items
        .iter()
        .skip(first)
        .take(visible)
        .map(|item| item.label.width())
        .max()
        .unwrap_or(0)
        .min(PALETTE_LABEL)
        .min(room);
    for (line, (index, item)) in view
        .items
        .iter()
        .enumerate()
        .skip(first)
        .take(visible)
        .enumerate()
    {
        let bg = if Some(index) == view.selected {
            theme::SELECTED
        } else {
            theme::BG_ALT
        };
        let target = row(list_top + line as u16);
        frame
            .buffer_mut()
            .set_style(target, theme.style(theme::TEXT, bg));
        let color = if item.muted {
            theme::TEXT_DIM
        } else {
            theme::BLUE
        };
        let label = truncate(&item.label, label_width);
        let pad = label_width.saturating_sub(label.width());
        let detail_room = room.saturating_sub(label_width + 2);
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(
                    format!(" {label}{}", " ".repeat(pad)),
                    theme.style(color, bg),
                ),
                Span::styled(
                    format!("  {}", truncate(&item.detail, detail_room)),
                    theme.style(theme::TEXT_DIM, bg),
                ),
            ])),
            target,
        );
    }
    // Sem opções a escolher, a lista diz o que fazer.
    if let Some(text) = view.empty.as_deref().filter(|_| visible > 0) {
        frame.render_widget(
            Paragraph::new(Span::styled(format!(" {}", truncate(text, room)), dim)),
            row(list_top),
        );
    }
    // O que ficou fora da lista, acima e abaixo.
    let hidden_above = first;
    let hidden_below = view.items.len().saturating_sub(first + visible);
    if spaced && hidden_above + hidden_below > 0 {
        let more = match (hidden_above, hidden_below) {
            (0, below) => format!(" ↓ +{below}"),
            (above, 0) => format!(" ↑ +{above}"),
            (above, below) => format!(" ↑ +{above} · ↓ +{below}"),
        };
        frame.render_widget(Paragraph::new(Span::styled(more, dim)), row(foot_top - 1));
    }

    // O pé: a sintaxe (ou o motivo da recusa) e a explicação.
    let headline = if view.failed {
        theme.style(theme::RED, theme::BG_ALT)
    } else {
        theme
            .style(theme::TEXT, theme::BG_ALT)
            .add_modifier(Modifier::BOLD)
    };
    let texts = [
        (view.headline.as_str(), headline),
        (view.hint.as_str(), dim),
    ];
    // Com uma linha só de pé, fica a que mais importa: a primeira.
    for (offset, (text, style)) in texts.into_iter().take(usize::from(foot)).enumerate() {
        frame.render_widget(
            Paragraph::new(Span::styled(format!(" {}", truncate(text, room)), style)),
            row(foot_top + offset as u16),
        );
    }
}

/// Largura da janela de informações e, nela, da coluna dos itens.
const INFO_WIDTH: u16 = 76;
const INFO_LABEL: usize = 28;
/// Largura da barra de um limite na janela de uso.
const INFO_BAR: usize = 14;

/// Janela de leitura: a lista dos comandos, o detalhe de um, os agentes.
fn info_dialog(frame: &mut Frame, app: &App, theme: &Theme, area: Rect, info: &Info) {
    let page = app.info_page();
    let visible = page.min(info.lines.len()).max(1);
    // Quando o texto não cabe, a última linha da janela diz quanto falta.
    let scrollable = info.lines.len() > page;
    let inner = dialog(
        frame,
        theme,
        area,
        &info.title,
        INFO_WIDTH,
        visible as u16 + 2 + u16::from(scrollable),
    );
    if inner.width < 4 || inner.height == 0 {
        return;
    }
    let room = usize::from(inner.width.saturating_sub(2));
    let text = theme.style(theme::TEXT, theme::BG_ALT);
    let dim = theme.style(theme::TEXT_DIM, theme::BG_ALT);
    let heading = theme
        .style(theme::PURPLE, theme::BG_ALT)
        .add_modifier(Modifier::BOLD);
    let label_width = info
        .lines
        .iter()
        .filter_map(|line| match line {
            InfoLine::Row { left, .. } => Some(left.width()),
            InfoLine::Meter { label, .. } => Some(label.width()),
            _ => None,
        })
        .max()
        .unwrap_or(0)
        .min(INFO_LABEL)
        .min(room / 2);
    let rows = usize::from(inner.height.saturating_sub(u16::from(scrollable))).min(visible);
    let first = info.scroll.min(info.lines.len().saturating_sub(rows));
    let lines: Vec<Line> = info
        .lines
        .iter()
        .skip(first)
        .take(rows)
        .map(|line| match line {
            InfoLine::Blank => Line::default(),
            InfoLine::Heading(title) => {
                Line::from(Span::styled(format!(" {}", truncate(title, room)), heading))
            }
            InfoLine::Text(content) => {
                Line::from(Span::styled(format!(" {}", truncate(content, room)), text))
            }
            InfoLine::Note(content) => Line::from(Span::styled(
                format!("   {}", truncate(content, room.saturating_sub(2))),
                dim,
            )),
            InfoLine::Meter {
                label,
                used_permille,
                note,
            } => {
                let shown = truncate(label, label_width);
                let pad = label_width.saturating_sub(shown.width());
                // Verde enquanto há folga, âmbar perto do fim, vermelho
                // quase esgotado.
                let tone = match Level::of(*used_permille) {
                    Level::Ok => theme::GREEN,
                    Level::Warn => theme::ORANGE,
                    Level::Critical => theme::RED,
                };
                let tone = theme.style(tone, theme::BG_ALT);
                let full = used_permille.map_or(0, |used| bar_cells(used, INFO_BAR));
                let used = used_permille.map_or_else(|| "N/D".to_string(), percent);
                let rest = room.saturating_sub(label_width + INFO_BAR + 13);
                Line::from(vec![
                    Span::styled(format!(" {shown}{}  ", " ".repeat(pad)), text),
                    Span::styled("█".repeat(full), tone),
                    Span::styled("░".repeat(INFO_BAR - full), dim),
                    Span::styled(format!(" {used:>7}"), tone),
                    Span::styled(format!("  {}", truncate(note, rest)), dim),
                ])
            }
            InfoLine::Row { left, right, muted } => {
                let label = truncate(left, label_width);
                let pad = label_width.saturating_sub(label.width());
                let (left_style, right_style) = if *muted {
                    (dim, dim)
                } else {
                    (theme.style(theme::BLUE, theme::BG_ALT), text)
                };
                Line::from(vec![
                    Span::styled(format!(" {label}{}", " ".repeat(pad)), left_style),
                    Span::styled(
                        format!(
                            "  {}",
                            truncate(right, room.saturating_sub(label_width + 2))
                        ),
                        right_style,
                    ),
                ])
            }
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), inner);

    let above = first;
    let below = info.lines.len().saturating_sub(first + rows);
    let more = match (above, below) {
        (0, 0) => String::new(),
        (0, below) => format!(" ↓ +{below}"),
        (above, 0) => format!(" ↑ +{above}"),
        (above, below) => format!(" ↑ +{above} · ↓ +{below}"),
    };
    if scrollable && !more.is_empty() && inner.height > 1 {
        frame.render_widget(
            Paragraph::new(Span::styled(more, dim)),
            Rect::new(inner.x, inner.y + inner.height - 1, inner.width, 1),
        );
    }
}

/// "N processo(s) em execução será(ão) encerrado(s)."
fn processes_line(count: usize) -> String {
    if count == 1 {
        "1 processo em execução será encerrado.".to_string()
    } else {
        format!("{count} processos em execução serão encerrados.")
    }
}

fn confirm_dialog(frame: &mut Frame, app: &App, theme: &Theme, area: Rect, confirm: &Confirm) {
    let (title, messages): (&str, Vec<String>) = match confirm {
        Confirm::CloseTab(id) => {
            let label = app.tab_label(*id).unwrap_or("esta aba");
            (
                "Fechar aba",
                vec![format!(
                    "O processo de {label} está em execução e será encerrado."
                )],
            )
        }
        Confirm::VoiceModel => ("Baixar o modelo de voz?", app.voice_download_question()),
        Confirm::Quit => {
            let mut messages = vec![processes_line(app.running_count())];
            match app.team_live_count() {
                0 => {}
                1 => messages.push(
                    "O plano de equipe em execução é interrompido: não é retomado depois."
                        .to_string(),
                ),
                count => messages.push(format!(
                    "Os {count} planos de equipe em execução são interrompidos: não são \
                     retomados depois."
                )),
            }
            ("Sair do CLT", messages)
        }
        Confirm::TeamRun(_) => {
            let mut messages = Vec::new();
            if let Some(plan) = app.team_pending() {
                let tasks = match plan.tasks {
                    1 => "1 tarefa".to_string(),
                    count => format!("{count} tarefas"),
                };
                messages.push(match plan.name {
                    Some(name) => format!("Iniciar o plano \"{name}\", com {tasks}?"),
                    None => format!("Iniciar o plano de equipe deste chat, com {tasks}?"),
                });
                messages.push(format!("Perfis: {}.", plan.profiles.join(", ")));
                // Com `team.unattended` ligado: quem vai trabalhar sem pedir
                // aprovação é dito antes do "sim", com as opções do perfil.
                for (name, options) in &plan.unattended {
                    messages.push(format!(
                        "O perfil {name} dispensa confirmações do agente ({options}): ele não \
                         vai parar para pedir aprovação."
                    ));
                }
                messages.push(format!(
                    "Cada tarefa abre um agente em uma aba deste chat, até {} de cada vez{}.",
                    plan.parallel,
                    match plan.limit {
                        Some(limit) => format!(
                            "; uma tarefa com mais de {} de trabalho tem o agente encerrado",
                            crate::team::text::duration_text(limit)
                        ),
                        None => "; sem limite de tempo por tarefa".to_string(),
                    }
                ));
                messages.push(format!(
                    "Os agentes alteram os arquivos do diretório do chat, com as permissões \
                     do perfil de cada um; os resultados ficam em {}.",
                    plan.place
                ));
                messages.push(
                    "O CLT não aprova nada por você: um agente que pedir aprovação espera a \
                     sua resposta no terminal dele."
                        .to_string(),
                );
            }
            ("Iniciar plano de equipe", messages)
        }
        Confirm::TeamCancel(chat) => {
            let mut messages = Vec::new();
            if let Some((number, open)) = app.team_cancel_view(*chat) {
                messages.push(format!("Cancelar a execução {number} do plano deste chat?"));
                messages.push(match open {
                    0 => "Nenhum agente está em andamento.".to_string(),
                    1 => "O agente da tarefa em andamento é encerrado; a aba fica.".to_string(),
                    count => format!(
                        "Os agentes das {count} tarefas em andamento são encerrados; as abas \
                         ficam."
                    ),
                });
                messages
                    .push("O que os agentes já alteraram nos arquivos fica como está.".to_string());
            }
            ("Cancelar plano de equipe", messages)
        }
        Confirm::RemoveChat(id) => {
            let mut messages = Vec::new();
            if let Some(chat) = app.chat(*id) {
                messages.push(format!(
                    "Remover o chat {:02} · {}?",
                    chat.id(),
                    chat.name()
                ));
                let running = app.running_in_chat(chat);
                if running > 0 {
                    messages.push(processes_line(running));
                }
                if app.team_is_live(chat.id()) {
                    messages.push("O plano de equipe em execução nele é cancelado.".to_string());
                }
                messages.push("O rascunho e o histórico de prompts dele são apagados.".to_string());
                // O que a remoção não faz precisa estar dito antes do "sim". A
                // branch não é citada pelo nome: a gravada na criação pode já
                // não ser a que está no diretório.
                messages.push(if chat.record().worktree {
                    format!(
                        "Ficam como estão: o worktree em {} e as branches.",
                        display_path(chat.work_dir())
                    )
                } else {
                    "Ficam como estão: os arquivos do projeto e as branches.".to_string()
                });
            }
            ("Remover chat", messages)
        }
        Confirm::RemoveSession(id) => {
            let mut messages = Vec::new();
            if let Some(session) = app.session(*id) {
                messages.push(match app.chats_of(session.id).count() {
                    0 => format!("Remover a sessão \"{}\"?", session.name),
                    1 => format!("Remover a sessão \"{}\" e o chat dela?", session.name),
                    count => format!(
                        "Remover a sessão \"{}\" e os {count} chats dela?",
                        session.name
                    ),
                });
                let running = app.running_in_session(session.id);
                if running > 0 {
                    messages.push(processes_line(running));
                }
                if app
                    .chats_of(session.id)
                    .any(|chat| app.team_is_live(chat.id()))
                {
                    messages
                        .push("Os planos de equipe em execução nela são cancelados.".to_string());
                }
                messages.push(format!(
                    "Ficam como estão: o diretório {}, as branches e os worktrees.",
                    display_path(&session.project_dir)
                ));
            }
            ("Remover sessão", messages)
        }
        Confirm::RemoveProfile(id) => {
            let mut messages = Vec::new();
            if let Some(profile) = app.profile(*id) {
                messages.push(format!("Remover o perfil \"{}\"?", profile.settings.name));
                match app.running_of_profile(*id) {
                    0 => {}
                    1 => messages.push("A aba aberta com ele continua em execução.".to_string()),
                    count => messages.push(format!(
                        "As {count} abas abertas com ele continuam em execução."
                    )),
                }
                messages.push(
                    "Nada muda no CLI: conversas e configurações dele ficam como estão."
                        .to_string(),
                );
            }
            ("Remover perfil", messages)
        }
        Confirm::StopAgent(id) => {
            let label = app.tab_label(*id).unwrap_or("esta aba");
            (
                "Encerrar agente",
                vec![
                    format!("O processo de {label} será encerrado."),
                    "A aba fica aberta, com o que já está na tela.".to_string(),
                ],
            )
        }
        Confirm::ClearAgent(id) => {
            let label = app.tab_label(*id).unwrap_or("esta aba");
            let running = app
                .terminal(*id)
                .is_some_and(|terminal| terminal.is_running());
            let messages = if running {
                vec![
                    format!("O agente de {label} será encerrado, e outro será aberto"),
                    "na mesma aba, com uma conversa nova.".to_string(),
                    "O que estiver em andamento é interrompido.".to_string(),
                    "A memória do projeto não muda.".to_string(),
                ]
            } else {
                // Aba guardada, ou processo que já terminou: nada é
                // encerrado.
                vec![
                    format!("{label} não tem um agente em execução: outro será"),
                    "aberto nela, com uma conversa nova.".to_string(),
                    "A conversa anterior continua guardada pelo CLI.".to_string(),
                    "A memória do projeto não muda.".to_string(),
                ]
            };
            ("Limpar o contexto", messages)
        }
        Confirm::SaveProfile => {
            let mut messages = Vec::new();
            if let Some((name, options)) = app.pending_profile() {
                messages.push(format!(
                    "O perfil \"{name}\" reduz as confirmações do agente:"
                ));
                messages.extend(options.iter().map(|option| format!("· {option}")));
                messages.push(
                    "Com ele, o agente pode agir sem perguntar a você. Salvar assim?".to_string(),
                );
            }
            ("Salvar perfil", messages)
        }
    };
    let longest = messages.iter().map(|m| m.width()).max().unwrap_or(0);
    let width = (longest as u16 + 6).clamp(40, 76).min(area.width);
    let room = usize::from(width.saturating_sub(4)).max(1);
    let text = theme.style(theme::TEXT, theme::BG_ALT);
    let mut lines = vec![Line::default()];
    for message in &messages {
        for piece in wrap(message, room) {
            lines.push(Line::from(Span::styled(format!(" {piece}"), text)));
        }
    }
    lines.push(Line::default());
    lines.push(Line::from(vec![
        Span::styled(" s", theme.style(theme::ORANGE, theme::BG_ALT)),
        Span::styled(" confirmar    ", text),
        Span::styled("outra tecla", theme.style(theme::GREEN, theme::BG_ALT)),
        Span::styled(" cancela", text),
    ]));
    let inner = dialog(frame, theme, area, title, width, lines.len() as u16 + 2);
    frame.render_widget(Paragraph::new(lines), inner);
}

/// Largura da janela de um formulário, e a dos que pedem mais espaço.
const FORM_WIDTH: u16 = 64;
const FORM_WIDE_WIDTH: u16 = 76;
/// Colunas à esquerda do texto de um campo: margem e marcador.
const FIELD_PREFIX: u16 = 3;
/// Colunas à esquerda do valor de um campo rotulado: margem, nome e espaço.
const ROW_PREFIX: u16 = 14;
/// Linhas reservadas, no pé do formulário, à operação em curso ou ao erro.
/// Uma mensagem de uma linha fica na de baixo, separada do conteúdo.
const FORM_STATUS_ROWS: u16 = 2;

/// Onde as linhas de um formulário são desenhadas: a janela, a parte dela
/// reservada aos campos e quanto do conteúdo rolou para cima.
struct FormArea {
    inner: Rect,
    /// Linhas da janela disponíveis para os campos.
    rows: u16,
    /// Linhas do conteúdo escondidas acima.
    offset: u16,
}

impl FormArea {
    /// Linha da tela de uma linha do conteúdo, se ela está à vista.
    fn y(&self, line: u16) -> Option<u16> {
        (line >= self.offset && line < self.offset + self.rows)
            .then(|| self.inner.y + line - self.offset)
    }
}

fn form_dialog(frame: &mut Frame, theme: &Theme, area: Rect, form: &Form, state: &mut ViewState) {
    let view = form.view();
    // O pé fixo (alerta e dica do campo) fica separado dos campos por uma
    // linha em branco.
    let footer_rows = match view.footer.len() as u16 {
        0 => 0,
        rows => rows + 1,
    };
    let chrome = footer_rows + FORM_STATUS_ROWS + 2;
    let height = |lines: &[(usize, &FormLine)]| -> u16 {
        lines.iter().map(|(_, line)| line.height() as u16).sum()
    };
    let all: Vec<(usize, &FormLine)> = view.lines.iter().enumerate().collect();
    // Em janelas baixas as linhas em branco cedem o lugar.
    let compact = height(&all) + chrome > area.height;
    let lines: Vec<(usize, &FormLine)> = all
        .into_iter()
        .filter(|(_, line)| !(compact && matches!(line, FormLine::Blank)))
        .collect();
    let content = height(&lines);
    let width = if view.wide {
        FORM_WIDE_WIDTH
    } else {
        FORM_WIDTH
    };
    let inner = dialog(frame, theme, area, view.title, width, content + chrome);
    let bg = theme::BG_ALT;
    let dim = theme.style(theme::TEXT_DIM, bg);
    let text = theme.style(theme::TEXT, bg);
    let room = usize::from(inner.width.saturating_sub(FIELD_PREFIX + 1));
    let row_room = usize::from(inner.width.saturating_sub(ROW_PREFIX + 1));

    // Se nem assim couber, o conteúdo rola o mínimo para mostrar o campo em
    // foco por inteiro.
    let rows = inner
        .height
        .saturating_sub(footer_rows + FORM_STATUS_ROWS)
        .min(content);
    let mut offset = 0;
    if content > rows
        && let Some(focus) = view.focus_line
    {
        let mut top = 0;
        let mut tall = 1;
        for (index, line) in &lines {
            if *index == focus {
                tall = line.height() as u16;
                break;
            }
            top += line.height() as u16;
        }
        offset = (top + tall).saturating_sub(rows).min(top);
    }
    let place = FormArea {
        inner,
        rows,
        offset,
    };
    let active = view.busy.is_none();
    let label_style = |focused: bool| {
        if focused && active {
            theme.style(theme::BLUE, bg).add_modifier(Modifier::BOLD)
        } else {
            dim
        }
    };
    let label_text = |label: &str| {
        let pad = usize::from(ROW_PREFIX).saturating_sub(1 + label.width());
        format!(" {label}{}", " ".repeat(pad))
    };

    let mut top = 0;
    for (_, line) in &lines {
        let line_top = top;
        top += line.height() as u16;
        if let FormLine::Area {
            label,
            editor,
            placeholder,
            focused,
            rows,
            width,
        } = line
        {
            form_area(
                frame,
                theme,
                &place,
                state,
                line_top,
                AreaView {
                    label: label_text(label),
                    label_style: label_style(*focused),
                    text: editor.text(),
                    cursor: editor.cursor(),
                    placeholder,
                    focused: *focused && active,
                    rows: *rows,
                    width: (*width).min(row_room).max(1),
                },
            );
            continue;
        }
        let Some(y) = place.y(line_top) else {
            continue;
        };
        let content = match line {
            FormLine::Blank | FormLine::Area { .. } => continue,
            FormLine::Label(label) => Line::from(Span::styled(
                format!(" {label}"),
                theme.style(theme::PURPLE, bg).add_modifier(Modifier::BOLD),
            )),
            FormLine::Field {
                editor,
                placeholder,
                focused,
            } => {
                let focused = *focused && active;
                let mark = if focused {
                    theme.style(theme::BLUE, bg).add_modifier(Modifier::BOLD)
                } else {
                    dim
                };
                let (shown, column, style) = if editor.is_empty() {
                    (truncate(placeholder, room), 0, dim)
                } else {
                    let (shown, column) = field_window(editor.text(), editor.cursor(), room);
                    (shown, column, text)
                };
                if focused {
                    let x = inner.x + FIELD_PREFIX + column as u16;
                    frame.set_cursor_position(Position::new(x, y));
                    state.cursor = Some(CursorShape::Beam);
                }
                Line::from(vec![Span::styled(" > ", mark), Span::styled(shown, style)])
            }
            FormLine::Row {
                label,
                editor,
                placeholder,
                focused,
            } => {
                let (shown, column, style) = if editor.is_empty() {
                    (truncate(placeholder, row_room), 0, dim)
                } else {
                    let (shown, column) = field_window(editor.text(), editor.cursor(), row_room);
                    (shown, column, text)
                };
                if *focused && active {
                    let x = inner.x + ROW_PREFIX + column as u16;
                    frame.set_cursor_position(Position::new(x, y));
                    state.cursor = Some(CursorShape::Beam);
                }
                Line::from(vec![
                    Span::styled(label_text(label), label_style(*focused)),
                    Span::styled(shown, style),
                ])
            }
            FormLine::Choice {
                label,
                value,
                focused,
                alert,
                unset,
            } => {
                let value_style = match (alert, unset) {
                    (true, _) => theme.style(theme::RED, bg),
                    (false, true) => dim,
                    (false, false) => text,
                };
                let arrow = theme.style(theme::BLUE, bg);
                let shown = truncate(value, row_room.saturating_sub(4));
                let mut spans = vec![Span::styled(label_text(label), label_style(*focused))];
                if *focused && active {
                    spans.push(Span::styled("‹ ", arrow));
                    spans.push(Span::styled(shown, value_style));
                    spans.push(Span::styled(" ›", arrow));
                } else {
                    spans.push(Span::styled(shown, value_style));
                }
                Line::from(spans)
            }
            FormLine::Option {
                label,
                chosen,
                focused,
                enabled,
            } => {
                let bar = if *focused && active {
                    Span::styled("▌", theme.style(theme::BLUE, bg))
                } else {
                    Span::styled(" ", text)
                };
                let (mark_color, label_style) = match (enabled, chosen) {
                    (false, _) => (theme::BORDER, dim),
                    (true, true) => (theme::BLUE, text.add_modifier(Modifier::BOLD)),
                    (true, false) => (theme::TEXT_DIM, text),
                };
                let mark = if *chosen { "(•) " } else { "( ) " };
                Line::from(vec![
                    Span::styled(" ", text),
                    bar,
                    Span::styled(mark, theme.style(mark_color, bg)),
                    Span::styled(truncate(label, room.saturating_sub(3)), label_style),
                ])
            }
            FormLine::Item { label, picked } => {
                let style = if *picked {
                    theme
                        .style(theme::TEXT, theme::SELECTED)
                        .add_modifier(Modifier::BOLD)
                } else {
                    dim
                };
                let mark = if *picked { "› " } else { "  " };
                Line::from(vec![
                    Span::styled("   ", text),
                    Span::styled(
                        format!("{mark}{} ", truncate(label, room.saturating_sub(3))),
                        style,
                    ),
                ])
            }
            FormLine::Hint(hint) => {
                Line::from(Span::styled(format!("   {}", truncate(hint, room)), dim))
            }
            FormLine::Path { label, path } => {
                let path = truncate_start(path, room.saturating_sub(label.width()));
                Line::from(Span::styled(format!("   {label}{path}"), dim))
            }
        };
        frame.render_widget(
            Paragraph::new(content),
            Rect::new(inner.x, y, inner.width, 1),
        );
    }
    if !lines
        .iter()
        .any(|(_, line)| matches!(line, FormLine::Area { .. }))
    {
        state.area_offset = 0;
    }

    // Há campos fora da janela: setas na margem direita dizem para onde.
    if inner.width > 0 && rows > 0 {
        let x = inner.x + inner.width - 1;
        if offset > 0 {
            frame.buffer_mut().set_string(x, inner.y, "↑", dim);
        }
        if offset + rows < content {
            frame
                .buffer_mut()
                .set_string(x, inner.y + rows - 1, "↓", dim);
        }
    }

    // Pé fixo: o alerta e a dica do campo em foco.
    let bottom = inner.y + inner.height;
    let footer_top = inner.y + rows + 1;
    let width = usize::from(inner.width.saturating_sub(2)).max(1);
    for (index, line) in view.footer.iter().enumerate() {
        let y = footer_top + index as u16;
        if y >= bottom {
            break;
        }
        let style = if line.alert {
            theme.style(theme::RED, bg)
        } else {
            dim
        };
        frame.render_widget(
            Paragraph::new(Span::styled(
                format!(" {}", truncate(&line.text, width)),
                style,
            )),
            Rect::new(inner.x, y, inner.width, 1),
        );
    }

    // Por último, a operação em curso, o motivo da última recusa ou um aviso.
    let (status, color) = match (view.busy, view.error, view.notice) {
        (Some(busy), _, _) => (busy, theme::ORANGE),
        (None, Some(error), _) => (error, theme::RED),
        (None, None, Some(notice)) => (notice, theme::ORANGE),
        (None, None, None) => return,
    };
    let mut pieces = wrap(status, width);
    if pieces.len() > usize::from(FORM_STATUS_ROWS) {
        // Mensagem maior que o espaço: o corte fica à vista.
        pieces.truncate(usize::from(FORM_STATUS_ROWS));
        if let Some(last) = pieces.last_mut() {
            while last.width() + 1 > width && last.pop().is_some() {}
            last.push('…');
        }
    }
    let first = inner.y + rows + footer_rows + FORM_STATUS_ROWS - pieces.len() as u16;
    for (offset, piece) in pieces.into_iter().enumerate() {
        let y = first + offset as u16;
        if y >= bottom {
            break;
        }
        frame.render_widget(
            Paragraph::new(Span::styled(format!(" {piece}"), theme.style(color, bg))),
            Rect::new(inner.x, y, inner.width, 1),
        );
    }
}

/// Um campo de várias linhas de um formulário, pronto para o desenho.
struct AreaView<'a> {
    label: String,
    label_style: ratatui::style::Style,
    text: &'a str,
    cursor: usize,
    placeholder: &'a str,
    focused: bool,
    /// Linhas que o campo ocupa no formulário.
    rows: usize,
    /// Colunas em que o texto quebra.
    width: usize,
}

/// Desenha um campo de várias linhas a partir da linha `top` do conteúdo. O
/// texto rola dentro do campo para manter o cursor à vista; sem foco, mostra
/// o começo e diz quantas linhas ficaram de fora.
fn form_area(
    frame: &mut Frame,
    theme: &Theme,
    place: &FormArea,
    state: &mut ViewState,
    top: u16,
    area: AreaView<'_>,
) {
    let bg = theme::BG_ALT;
    let dim = theme.style(theme::TEXT_DIM, bg);
    let inner = place.inner;
    let layout = prompt::layout(area.text, area.width);
    let (cursor_row, cursor_col) = prompt::cursor_position(area.text, &layout, area.cursor);
    // Em janelas baixas só parte das linhas do campo fica à vista: o texto
    // rola para o cursor cair em uma delas.
    let visible = |line: &usize| place.y(top + *line as u16).is_some();
    let lowest = (0..area.rows).find(visible).unwrap_or(0);
    let highest = (0..area.rows).rfind(visible).unwrap_or(0);
    let mut first = 0;
    if area.focused {
        first = state
            .area_offset
            .min(layout.len().saturating_sub(area.rows));
        if cursor_row < first + lowest {
            first = cursor_row.saturating_sub(lowest);
        } else if cursor_row > first + highest {
            first = cursor_row - highest;
        }
        state.area_offset = first;
    }
    let last = layout.len().saturating_sub(1);
    for line in 0..area.rows {
        let Some(y) = place.y(top + line as u16) else {
            continue;
        };
        let label = if line == 0 {
            Span::styled(area.label.clone(), area.label_style)
        } else {
            Span::styled(" ".repeat(usize::from(ROW_PREFIX)), dim)
        };
        let index = first + line;
        let shown = match layout.get(index) {
            _ if area.text.is_empty() && line == 0 => {
                Span::styled(truncate(area.placeholder, area.width), dim)
            }
            Some(row) if !area.text.is_empty() => Span::styled(
                area.text[row.start..row.end].replace('\t', &" ".repeat(TAB_WIDTH)),
                theme.style(theme::TEXT, bg),
            ),
            _ => Span::styled("", dim),
        };
        // Linhas fora da janela do campo: uma marca na margem direita. O
        // texto da linha é desenhado em um espaço menor, para que a marca
        // nunca caia sobre a metade de um caractere largo.
        let hidden_above = line == lowest && index > 0;
        let hidden_below = line == highest && index < last;
        let mark = match (hidden_above, hidden_below, area.focused) {
            (true, _, _) => Some("↑".to_string()),
            (false, true, true) => Some("↓".to_string()),
            (false, true, false) => Some(format!("+{} linhas", last - index)),
            (false, false, _) => None,
        }
        .filter(|mark| mark.width() as u16 + ROW_PREFIX + 2 < inner.width);
        let reserved = mark.as_ref().map_or(0, |mark| mark.width() as u16 + 2);
        frame.render_widget(
            Paragraph::new(Line::from(vec![label, shown])),
            Rect::new(inner.x, y, inner.width - reserved, 1),
        );
        if let Some(mark) = mark {
            let x = inner.x + inner.width - reserved + 1;
            frame.buffer_mut().set_string(x, y, mark, dim);
        }
        if area.focused && index == cursor_row {
            let x = usize::from(inner.x) + usize::from(ROW_PREFIX) + cursor_col;
            let limit = usize::from(inner.x + inner.width.saturating_sub(1));
            frame.set_cursor_position(Position::new(x.min(limit) as u16, y));
            state.cursor = Some(CursorShape::Beam);
        }
    }
}

/// Trecho de um campo de uma linha que cabe em `room` colunas, mantendo o
/// cursor à vista, e a coluna do cursor dentro desse trecho.
fn field_window(text: &str, cursor: usize, room: usize) -> (String, usize) {
    // O editor só deixa o cursor em limites de caractere; se vier outra
    // coisa, recua até um em vez de entrar em pânico.
    let mut cursor = cursor.min(text.len());
    while !text.is_char_boundary(cursor) {
        cursor -= 1;
    }
    let before = &text[..cursor];
    // Uma coluna fica livre para o cursor no fim do texto.
    if text.width() < room {
        return (text.to_string(), before.width());
    }
    // O texto não cabe: mostra o trecho que termina no cursor, com uma
    // reticência no lugar do que ficou à esquerda.
    let budget = room.saturating_sub(2);
    let mut start = cursor;
    let mut used = 0;
    for (index, grapheme) in before.grapheme_indices(true).rev() {
        let width = grapheme.width();
        if used + width > budget {
            break;
        }
        used += width;
        start = index;
    }
    let lead = if start > 0 { "…" } else { "" };
    let mut shown = format!("{lead}{}", &text[start..cursor]);
    let column = lead.width() + used;
    let mut total = column;
    for grapheme in text[cursor..].graphemes(true) {
        let width = grapheme.width();
        if total + width >= room {
            break;
        }
        shown.push_str(grapheme);
        total += width;
    }
    (shown, column)
}

/// Quebra `text` em linhas de até `width` colunas, sem partir palavras (a
/// não ser as que sozinhas não cabem em uma linha).
fn wrap(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        let gap = usize::from(!current.is_empty());
        if current.width() + gap + word.width() <= width {
            if gap == 1 {
                current.push(' ');
            }
            current.push_str(word);
            continue;
        }
        if !current.is_empty() {
            lines.push(std::mem::take(&mut current));
        }
        // Uma palavra maior que a linha (um caminho, por exemplo) é partida.
        for grapheme in word.graphemes(true) {
            if current.width() + grapheme.width() > width && !current.is_empty() {
                lines.push(std::mem::take(&mut current));
            }
            current.push_str(grapheme);
        }
    }
    if !current.is_empty() || lines.is_empty() {
        lines.push(current);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_lines_fit_in_their_column() {
        let theme = Theme::new(crate::tui::theme::ColorDepth::TrueColor);
        for sections in [HELP_LEFT, HELP_RIGHT] {
            for line in help_lines(&theme, sections) {
                let text: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
                assert!(
                    text.width() <= usize::from(HELP_COLUMN),
                    "linha da ajuda cortada: {text:?}"
                );
            }
        }
    }

    #[test]
    fn wrap_keeps_words_whole_and_splits_only_what_cannot_fit() {
        assert_eq!(wrap("um dois três", 20), ["um dois três"]);
        assert_eq!(wrap("um dois três", 7), ["um dois", "três"]);
        assert_eq!(wrap("", 10), [""]);
        assert_eq!(
            wrap("em /caminho/muito/longo aqui", 10),
            ["em", "/caminho/m", "uito/longo", "aqui"]
        );
        for line in wrap("ação é a função da programação", 9) {
            assert!(line.width() <= 9, "{line:?}");
        }
    }

    #[test]
    fn field_window_follows_the_cursor() {
        // Cabe inteiro: nada é cortado.
        assert_eq!(field_window("abc", 3, 10), ("abc".to_string(), 3));
        assert_eq!(field_window("abc", 1, 10), ("abc".to_string(), 1));
        // Não cabe: o fim (onde está o cursor) fica à vista.
        let (shown, column) = field_window("0123456789abcdef", 16, 8);
        assert_eq!(shown, "…abcdef");
        assert_eq!(column, 7);
        assert!(shown.width() < 8, "sobra a coluna do cursor");
        // Cursor no começo: mostra o início, sem reticência.
        let (shown, column) = field_window("0123456789abcdef", 0, 8);
        assert_eq!(shown, "0123456");
        assert_eq!(column, 0);
        // Acentos e caracteres largos não partem ao meio.
        let text = "ação日本語テキスト";
        let (shown, _) = field_window(text, "ação".len(), 6);
        assert!(shown.width() < 6, "{shown:?}");
        let (shown, column) = field_window(text, text.len(), 6);
        assert_eq!(shown, "…スト");
        assert_eq!(column, 5);
        // Um deslocamento no meio de um caractere não derruba o desenho.
        assert_eq!(field_window("ação", 2, 10), ("ação".to_string(), 1));
    }
}
