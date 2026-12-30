//! Painel principal: a tela do terminal emulado, pintada no buffer do Ratatui.

use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use std::time::{Duration, Instant};

use unicode_width::UnicodeWidthStr;

use super::layout;
use super::sidebar::{truncate, truncate_start};
use super::theme::{self, Theme};
use super::view::ViewState;
use crate::app::{App, Mode};
use crate::config::display_path;
use crate::sessions::{Session, Timestamp};
use crate::terminal::{CellAttrs, Snapshot};

/// De quanto em quanto tempo o resumo de uma sessão é redesenhado, para os
/// tempos relativos ("há 5 min") não ficarem parados.
const SUMMARY_REFRESH: Duration = Duration::from_secs(60);

/// Desenha o terminal da aba ativa ou, sem terminal, o que há a dizer sobre
/// a seleção: o resumo da sessão ou a tela inicial de um chat sem abas.
pub fn render(frame: &mut Frame, app: &App, theme: &Theme, area: Rect, state: &mut ViewState) {
    // Uma aba de chat não tem terminal: o CLT desenha a conversa.
    if let Some(talk) = app.active_talk() {
        super::talk::render(frame, app, theme, area, talk, state);
        return;
    }
    let Some(terminal) = app.active_terminal() else {
        match (app.selected_chat(), app.selected_session()) {
            (None, Some(session)) => session_summary(frame, app, theme, area, session, state),
            (Some(_), _) if app.active_is_saved() => saved_tab(frame, app, theme, area, state),
            (chat, _) => empty_state(frame, theme, area, chat.is_some()),
        }
        return;
    };

    // Coletar o aviso antes de copiar a tela garante que qualquer saída que
    // chegue depois da cópia gere um novo evento.
    terminal.take_dirty();
    terminal.snapshot(&mut state.snapshot);
    if let Some(deadline) = terminal.sync_deadline() {
        state.wake_at = Some(state.wake_at.map_or(deadline, |t| t.min(deadline)));
    }

    let buf = frame.buffer_mut();
    paint(&state.snapshot, area, buf, theme);
    scroll_badge(&state.snapshot, area, buf, theme);

    // O cursor real do hospedeiro só é usado quando as teclas vão para o
    // terminal; assim ele também indica onde está o foco.
    if app.mode() == Mode::Terminal
        && terminal.is_running()
        && let Some(cursor) = state.snapshot.cursor
        && cursor.col < area.width
        && cursor.row < area.height
    {
        frame.set_cursor_position(Position::new(area.x + cursor.col, area.y + cursor.row));
        state.cursor = Some(cursor.shape);
    }
}

/// Uma linha de atalho: a tecla em destaque, em uma coluna de `width`
/// caracteres, e o que ela faz.
fn shortcut<'a>(theme: &Theme, key: &'a str, width: usize, action: &'a str) -> Line<'a> {
    Line::from(vec![
        Span::styled(
            format!("{key:<width$}"),
            theme.style(theme::GREEN, theme::BG),
        ),
        Span::styled(action, theme.base()),
    ])
}

/// Tela inicial: um chat ainda sem terminais ou, sem nenhuma sessão, o
/// convite para criar a primeira.
fn empty_state(frame: &mut Frame, theme: &Theme, area: Rect, has_chat: bool) {
    let mut lines = vec![
        Line::from(Span::styled(
            "CLT — Command Line Team",
            theme
                .style(theme::BLUE, theme::BG)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(Span::styled(
            crate::tr!(
                "Hire agents, not employees.",
                "Contrate agentes, não funcionários."
            ),
            theme.dim(),
        )),
        Line::default(),
    ];
    if has_chat {
        lines.push(shortcut(
            theme,
            "n",
            3,
            crate::tr!("open an agent or shell", "abrir um agente ou shell"),
        ));
        lines.push(shortcut(theme, "c", 3, crate::tr!("new chat", "novo chat")));
    } else {
        lines.push(shortcut(
            theme,
            "S",
            3,
            crate::tr!("new session", "nova sessão"),
        ));
    }
    lines.push(shortcut(theme, "?", 3, crate::tr!("help", "ajuda")));
    lines.push(shortcut(theme, "q", 3, crate::tr!("quit", "sair")));
    let height = lines.len() as u16;
    let target = layout::centered(area, 40, height);
    frame.render_widget(Paragraph::new(lines).style(theme.base()), target);
}

/// Largura do cartão de uma aba guardada, centralizado no painel.
const SAVED_WIDTH: u16 = 62;

/// Uma aba guardada: o que ficou registrado da execução anterior e o que
/// `Enter` faz. Não há terminal — o processo terminou com o CLT, e nada é
/// reaberto sem o usuário pedir.
fn saved_tab(frame: &mut Frame, app: &App, theme: &Theme, area: Rect, state: &mut ViewState) {
    let Some((tab, record)) = app
        .active_tab()
        .and_then(|tab| Some((tab, tab.saved.as_deref()?)))
    else {
        return;
    };
    let now = Timestamp::now();
    let width = SAVED_WIDTH.min(area.width);
    let room = usize::from(width);
    let unavailable = || super::view::unavailable().to_string();
    let field = |name: &str, value: String| {
        Line::from(vec![
            Span::styled(format!("{name:<11}"), theme.dim()),
            Span::styled(truncate(&value, room.saturating_sub(11)), theme.base()),
        ])
    };
    let adapter = record.provider.adapter();
    let mut lines = vec![
        Line::from(Span::styled(
            truncate(&format!("{} {}", tab.icon(), tab.label), room),
            theme
                .style(theme::PURPLE, theme::BG)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(Span::styled(
            truncate(
                crate::tr!(
                    "saved conversation — process not running",
                    "conversa guardada — o processo não está em execução"
                ),
                room,
            ),
            theme.dim(),
        )),
        Line::default(),
        field(
            crate::tr!("Profile", "Perfil"),
            format!("{} · {}", record.profile_name, adapter.display_name()),
        ),
        field(
            crate::tr!("Model", "Modelo"),
            match record.model_shown() {
                Some((model, true)) => model.to_string(),
                Some((model, false)) => crate::trf!("{model} (profile)", "{model} (perfil)"),
                None => unavailable(),
            },
        ),
        field(
            "Tokens",
            record
                .seen
                .tokens
                .as_ref()
                .map_or_else(unavailable, |tokens| tokens.brief()),
        ),
        field(
            crate::tr!("Talk", "Conversa"),
            record.session_short().unwrap_or_else(unavailable),
        ),
        field(crate::tr!("Opened", "Aberta"), record.started_at.ago(now)),
    ];
    if let Some(ending) = record.ending.as_ref() {
        let said = match record.ended() {
            Some(ended) => format!("{} · {}", ended.ago(now), ending.describe()),
            // Sem a hora do fim, só o que se sabe dele.
            None => ending.describe(),
        };
        lines.push(field(crate::tr!("Ended", "Encerrada"), said));
    }
    lines.push(Line::default());
    // O que Enter faz é dito antes de ele ser teclado.
    let (explained, resumable) = match app.saved_hint(tab) {
        // Só o que o CLT sabe: se o CLI ainda tem a conversa, é ele quem diz.
        Some(crate::app::SavedHint::ById(_)) => (
            crate::tr!("Enter asks the CLI for this conversation by its id. If the CLI did not keep it, it opens a new one.", "Enter pede ao CLI esta conversa, pelo identificador dela. Se o CLI não a guardou, \
             abre uma conversa nova.")
                .to_string(),
            true,
        ),
        Some(crate::app::SavedHint::Partial(_)) => (
            crate::tr!("Only the start of the id was seen: Enter looks for the rest in the CLI files.", "Só o começo do identificador foi visto: Enter procura o resto nos arquivos do CLI.")
                .to_string(),
            true,
        ),
        Some(crate::app::SavedHint::Latest(scope)) => (
            crate::trf!("The CLI did not say which conversation this tab had: Enter asks for {scope}.", "O CLI não informou qual era a conversa desta aba: Enter pede {scope}."),
            true,
        ),
        Some(crate::app::SavedHint::ProfileChoice) => (
            crate::tr!("The profile arguments choose the conversation: Enter opens the CLI with them, and it may not be this tab's.", "Os argumentos do perfil escolhem a conversa: Enter abre o CLI com eles, e a \
             conversa aberta pode não ser a desta aba.")
                .to_string(),
            true,
        ),
        Some(crate::app::SavedHint::OtherCli(now)) => (
            crate::trf!("This tab's profile now uses {}: the conversation belongs to another CLI and it cannot resume it.", "O perfil desta aba agora usa o {}: a conversa é de outro CLI e não pode ser \
                 retomada por ele.",
                now.adapter().short_name()
            ),
            false,
        ),
        Some(crate::app::SavedHint::NoProfile) | None => (
            crate::tr!("This tab's profile was removed: it cannot be reopened.", "O perfil desta aba foi removido: não há como reabri-la.").to_string(),
            false,
        ),
    };
    let tone = if resumable {
        theme.dim()
    } else {
        theme.style(theme::RED, theme::BG)
    };
    for piece in wrap(&explained, room) {
        lines.push(Line::from(Span::styled(piece, tone)));
    }
    lines.push(Line::default());
    if resumable {
        lines.push(shortcut(
            theme,
            "Enter",
            7,
            crate::tr!(
                "resume the conversation in this tab",
                "retomar a conversa nesta aba"
            ),
        ));
    }
    lines.push(shortcut(
        theme,
        "x",
        7,
        crate::tr!(
            "close the tab (the CLI keeps the conversation)",
            "fechar a aba (o CLI continua com a conversa)"
        ),
    ));
    lines.push(shortcut(
        theme,
        "n",
        7,
        crate::tr!("open another agent or shell", "abrir outro agente ou shell"),
    ));

    let height = lines.len() as u16;
    let target = layout::centered(area, width, height);
    frame.render_widget(Paragraph::new(lines).style(theme.base()), target);

    // Os tempos relativos ("há 5 min") não ficam parados.
    let refresh = Instant::now() + SUMMARY_REFRESH;
    state.wake_at = Some(state.wake_at.map_or(refresh, |at| at.min(refresh)));
}

/// Quebra `text` em linhas de até `width` colunas, nas palavras.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        if !current.is_empty() && current.width() + 1 + word.width() > width {
            lines.push(std::mem::take(&mut current));
        }
        if !current.is_empty() {
            current.push(' ');
        }
        current.push_str(word);
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}

/// Resumo da sessão selecionada: o que está guardado sobre ela e o que dá
/// para fazer a partir dali.
/// Largura do resumo de uma sessão, centralizado no painel.
const SUMMARY_WIDTH: u16 = 48;

fn session_summary(
    frame: &mut Frame,
    app: &App,
    theme: &Theme,
    area: Rect,
    session: &Session,
    state: &mut ViewState,
) {
    let now = Timestamp::now();
    let field = |name: &str, value: String| {
        Line::from(vec![
            Span::styled(format!("{name:<11}"), theme.dim()),
            Span::styled(value, theme.base()),
        ])
    };
    let chats = app.chats_of(session.id).count();
    let running = app.running_in_session(session.id);
    let exists = session.project_dir.is_dir();

    let width = SUMMARY_WIDTH.min(area.width);
    let room = usize::from(width);
    let mut lines = vec![
        Line::from(Span::styled(
            truncate(app.session_title(session), room),
            theme
                .style(theme::BLUE, theme::BG)
                .add_modifier(Modifier::BOLD),
        )),
        // De um caminho que não cabe, fica o fim: é o que o distingue.
        Line::from(Span::styled(
            truncate_start(&display_path(&session.project_dir), room),
            theme.dim(),
        )),
        Line::default(),
    ];
    if !exists {
        lines.push(Line::from(Span::styled(
            crate::tr!(
                "the directory no longer exists",
                "o diretório não existe mais"
            ),
            theme.style(theme::RED, theme::BG),
        )));
    }
    lines.push(field(
        "Git",
        match app.branch() {
            Some(branch) => format!("branch {branch}"),
            None if exists => crate::tr!("not a repository", "não é um repositório").to_string(),
            None => super::view::unavailable().to_string(),
        },
    ));
    lines.push(field(
        "Chats",
        match (chats, running) {
            (0, _) => crate::tr!("none", "nenhum").to_string(),
            (count, 0) => count.to_string(),
            (count, 1) => crate::trf!(
                "{count} · 1 running process",
                "{count} · 1 processo em execução"
            ),
            (count, running) => crate::trf!(
                "{count} · {running} running processes",
                "{count} · {running} processos em execução"
            ),
        },
    ));
    lines.push(field(
        crate::tr!("Created", "Criada"),
        session.created_at.ago(now),
    ));
    lines.push(field(
        crate::tr!("Activity", "Atividade"),
        session.last_activity_at.ago(now),
    ));
    lines.push(Line::default());
    if chats > 0 {
        lines.push(shortcut(
            theme,
            "Enter",
            7,
            crate::tr!("go to the first chat", "ir para o primeiro chat"),
        ));
    }
    lines.push(shortcut(
        theme,
        "c",
        7,
        crate::tr!("new chat in this session", "novo chat nesta sessão"),
    ));
    lines.push(shortcut(
        theme,
        "r",
        7,
        crate::tr!("rename the session", "renomear a sessão"),
    ));
    lines.push(shortcut(
        theme,
        "d",
        7,
        crate::tr!("remove the session", "remover a sessão"),
    ));
    lines.push(shortcut(
        theme,
        "S",
        7,
        crate::tr!("new session", "nova sessão"),
    ));

    let height = lines.len() as u16;
    let target = layout::centered(area, width, height);
    frame.render_widget(Paragraph::new(lines).style(theme.base()), target);

    let refresh = Instant::now() + SUMMARY_REFRESH;
    state.wake_at = Some(state.wake_at.map_or(refresh, |at| at.min(refresh)));
}

/// Desenha `snapshot` em `area`.
///
/// Se os tamanhos diferirem (uma troca de tamanho ainda em curso), pinta a
/// interseção e completa o restante com o fundo.
pub fn paint(snapshot: &Snapshot, area: Rect, buf: &mut Buffer, theme: &Theme) {
    let area = area.intersection(*buf.area());
    buf.set_style(area, theme.base());

    let cols = snapshot.cols.min(area.width);
    let rows = snapshot.rows.min(area.height);
    let mut symbol = String::new();
    let mut combining = snapshot.combining.iter().peekable();

    for row in 0..rows {
        for col in 0..cols {
            let index = usize::from(row) * usize::from(snapshot.cols) + usize::from(col);
            let Some(cell) = snapshot.cells.get(index) else {
                continue;
            };
            let target = &mut buf[(area.x + col, area.y + row)];

            let mut style = Style::new()
                .fg(theme.color(cell.fg))
                .bg(theme.color(cell.bg));
            if !cell.attrs.is_empty() {
                style = style.add_modifier(modifiers(cell.attrs));
            }
            target.set_style(style);

            // Células de controle (o emulador guarda `\t` nas tabulações) e a
            // segunda metade de caracteres largos são pintadas como espaço.
            let blank = cell.ch.is_control() || cell.attrs.contains(CellAttrs::WIDE_SPACER);
            symbol.clear();
            symbol.push(if blank { ' ' } else { cell.ch });
            while let Some((_, extra)) = combining.next_if(|(i, _)| *i <= index) {
                if !blank {
                    symbol.push_str(extra);
                }
            }
            target.set_symbol(&symbol);
        }
    }
}

fn modifiers(attrs: CellAttrs) -> Modifier {
    [
        (CellAttrs::BOLD, Modifier::BOLD),
        (CellAttrs::DIM, Modifier::DIM),
        (CellAttrs::ITALIC, Modifier::ITALIC),
        (CellAttrs::UNDERLINE, Modifier::UNDERLINED),
        (CellAttrs::INVERSE, Modifier::REVERSED),
        (CellAttrs::HIDDEN, Modifier::HIDDEN),
        (CellAttrs::STRIKEOUT, Modifier::CROSSED_OUT),
    ]
    .into_iter()
    .filter(|(attr, _)| attrs.contains(*attr))
    .fold(Modifier::empty(), |acc, (_, modifier)| acc | modifier)
}

/// Selo exibido no canto do painel quando a área exibida está no scrollback.
pub fn scroll_badge(snapshot: &Snapshot, area: Rect, buf: &mut Buffer, theme: &Theme) {
    if snapshot.display_offset == 0 || area.width < 12 || area.height == 0 {
        return;
    }
    let text = format!(" ↑ {}/{} ", snapshot.display_offset, snapshot.history);
    let width = text.chars().count() as u16;
    if width > area.width {
        return;
    }
    buf.set_string(
        area.x + area.width - width,
        area.y,
        text,
        theme.badge(theme::ORANGE),
    );
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ratatui::style::Color;

    use super::*;
    use crate::terminal::{Emulator, EmulatorHost, Palette, TermSize};
    use crate::tui::theme::ColorDepth;

    struct NoHost;

    impl EmulatorHost for NoHost {
        fn pty_write(&self, _: Vec<u8>) {}
        fn title_changed(&self, _: Option<String>) {}
        fn bell(&self) {}
    }

    fn render(bytes: &[u8], cols: u16, rows: u16, area: Rect, buffer: Rect) -> Buffer {
        let mut emulator = Emulator::new(
            TermSize::new(cols, rows),
            100,
            Arc::new(Palette::default()),
            Box::new(NoHost),
        );
        emulator.advance(bytes);
        let mut snapshot = Snapshot::default();
        emulator.snapshot(&mut snapshot);
        let mut buf = Buffer::empty(buffer);
        paint(
            &snapshot,
            area,
            &mut buf,
            &Theme::new(ColorDepth::TrueColor),
        );
        buf
    }

    #[test]
    fn paints_text_colors_and_attributes_at_the_offset() {
        let area = Rect::new(2, 1, 10, 3);
        let buf = render(b"a\x1b[1;31mb\x1b[0m", 10, 3, area, Rect::new(0, 0, 14, 5));
        assert_eq!(buf[(2, 1)].symbol(), "a");
        let b = &buf[(3, 1)];
        assert_eq!(b.symbol(), "b");
        assert_eq!(b.fg, Color::Rgb(0xFF, 0x7B, 0x72));
        assert!(b.modifier.contains(Modifier::BOLD));
        // Fora da área do painel nada é tocado.
        assert_eq!(buf[(0, 0)].symbol(), " ");
        assert_eq!(buf[(0, 0)].bg, Color::Reset);
    }

    #[test]
    fn default_cells_use_the_dark_background() {
        let area = Rect::new(0, 0, 4, 2);
        let buf = render(b"", 4, 2, area, area);
        assert_eq!(buf[(3, 1)].bg, Color::Rgb(0x0D, 0x11, 0x17));
        assert_eq!(buf[(3, 1)].fg, Color::Rgb(0xB8, 0xC2, 0xCC));
    }

    #[test]
    fn tabs_are_painted_as_spaces() {
        let area = Rect::new(0, 0, 12, 1);
        let buf = render(b"a\tb", 12, 1, area, area);
        let line: String = (0..12).map(|x| buf[(x, 0)].symbol().to_string()).collect();
        assert_eq!(line, "a       b   ");
    }

    #[test]
    fn smaller_area_clips_instead_of_panicking() {
        let area = Rect::new(0, 0, 3, 1);
        let buf = render(b"abcdef\r\nsecond", 10, 4, area, Rect::new(0, 0, 3, 1));
        let line: String = (0..3).map(|x| buf[(x, 0)].symbol().to_string()).collect();
        assert_eq!(line, "abc");
    }

    #[test]
    fn wide_characters_keep_their_cell() {
        let area = Rect::new(0, 0, 6, 1);
        let buf = render("日x".as_bytes(), 6, 1, area, area);
        assert_eq!(buf[(0, 0)].symbol(), "日");
        assert_eq!(buf[(2, 0)].symbol(), "x");
    }
}
