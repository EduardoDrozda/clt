//! Testes da renderização em um terminal de teste (sem TTY real).

mod common;

use clt::agents::AgentState;
use clt::app::form::FormLine;
use clt::app::prompt::EditOp;
use clt::app::{Action, App, Confirm, Mode, Overlay, Setup};
use clt::config::settings::Settings;
use clt::storage::Store;
use clt::terminal::{CursorShape, EngineConfig, ScrollTarget, TermSize};
use clt::tui::layout;
use clt::tui::map_event;
use clt::tui::theme::{self, ColorDepth, Theme};
use clt::tui::view::{self, ViewState};
use common::*;
use crossterm::event::{Event, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;

fn app(width: u16, height: u16) -> App {
    app_in(&temp_dir("view"), width, height)
}

/// Aplicação iniciada em `dir`, com banco em memória.
fn app_in(dir: &std::path::Path, width: u16, height: u16) -> App {
    let (app, _events) = App::new(Setup {
        engine: EngineConfig::default(),
        store: Store::open_in_memory().unwrap(),
        start_dir: std::fs::canonicalize(dir).unwrap(),
        worktrees_dir: temp_dir("view-worktrees"),
        agent_path: Some(no_agents_path()),
        agent_home: Some(temp_dir("view-home")),
        settings: Settings::default(),
        config_file: None,
        panel: layout::panel_size(width, height, true),
    })
    .unwrap();
    app
}

/// `c` e `Enter`: um chat com o nome padrão, no diretório da sessão.
fn new_chat(app: &mut App) {
    app.apply(Action::NewChat);
    app.apply(Action::OverlayAccept);
    assert_eq!(*app.overlay(), Overlay::None);
}

fn type_form(app: &mut App, text: &str) {
    for ch in text.chars() {
        app.apply(Action::Edit(EditOp::Insert(ch.to_string())));
    }
}

fn app_sized(width: u16, height: u16) -> App {
    app(width, height)
}

fn open_agent(app: &mut App) {
    app.open_command(&sim_command("agent")).unwrap();
    wait_for_text(app.active_terminal().unwrap(), "sim>");
}

fn render_with(app: &App, width: u16, height: u16, depth: ColorDepth) -> (Buffer, ViewState) {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    let theme = Theme::new(depth);
    let mut state = ViewState::default();
    terminal
        .draw(|frame| view::render(frame, app, &theme, &mut state))
        .unwrap();
    (terminal.backend().buffer().clone(), state)
}

fn render(app: &App, width: u16, height: u16) -> (Buffer, ViewState) {
    render_with(app, width, height, ColorDepth::TrueColor)
}

/// Texto de uma região da tela, linha a linha.
fn region_text(buffer: &Buffer, region: Rect) -> Vec<String> {
    (region.y..region.y + region.height)
        .map(|y| {
            (region.x..region.x + region.width)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
        })
        .collect()
}

/// A parte da área de entrada em que o texto é desenhado: a região sem a
/// borda da caixa e sem a folga entre a borda e o texto.
fn prompt_rect(input: Rect) -> Rect {
    Rect::new(
        input.x + 2,
        input.y + 1,
        input.width.saturating_sub(4),
        input.height.saturating_sub(2),
    )
}

/// O texto da área de entrada, linha a linha, sem a borda da caixa.
fn prompt_text(buffer: &Buffer, input: Rect) -> Vec<String> {
    region_text(buffer, prompt_rect(input))
}

fn type_prompt(app: &mut App, text: &str) {
    for ch in text.chars() {
        let op = match ch {
            '\n' => EditOp::Newline,
            ch => EditOp::Insert(ch.to_string()),
        };
        app.apply(Action::Edit(op));
    }
}

fn click(app: &App, state: &ViewState, column: u16, row: u16) -> Option<Action> {
    map_event(
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row,
            modifiers: KeyModifiers::NONE,
        }),
        app,
        state,
    )
}

fn text(buffer: &Buffer) -> String {
    let area = buffer.area;
    (0..area.height)
        .map(|y| {
            (0..area.width)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Garante que nenhuma célula usa branco puro nem a cor padrão do terminal
/// hospedeiro (que pode ser branca): toda cor vem de uma paleta do CLT.
fn assert_no_white(buffer: &Buffer, context: &str) {
    use unicode_width::UnicodeWidthStr;
    let area = buffer.area;
    for y in 0..area.height {
        // A célula seguinte a um caractere largo fica escondida por ele: o
        // terminal não a desenha, e as cores dela não chegam à tela.
        let mut hidden = 0;
        for x in 0..area.width {
            let cell = &buffer[(x, y)];
            if hidden > 0 {
                hidden -= 1;
                continue;
            }
            hidden = cell.symbol().width().saturating_sub(1);
            for (role, color) in [("frente", cell.fg), ("fundo", cell.bg)] {
                match color {
                    Color::Rgb(255, 255, 255) => {
                        panic!("{context}: branco como {role} em ({x},{y})")
                    }
                    Color::Rgb(..) => {}
                    other => panic!("{context}: cor {other:?} como {role} em ({x},{y})"),
                }
            }
        }
    }
}

#[test]
fn tiny_window_shows_a_message_instead_of_a_broken_layout() {
    let app = app(20, 5);
    let (buffer, state) = render(&app, 20, 5);
    // A mensagem quebra de linha em vez de ser cortada.
    let screen = text(&buffer);
    assert!(screen.contains("Janela pequena"), "{screen}");
    assert!(screen.contains("demais para o CLT"), "{screen}");
    assert!(state.tab_hits.is_empty());
    assert!(state.cursor.is_none());
}

#[test]
fn empty_state_shows_identity_and_shortcuts() {
    let app = app(100, 30);
    let (buffer, _) = render(&app, 100, 30);
    let screen = text(&buffer);
    for expected in [
        "CLT • Command Line Team",
        "nenhum terminal aberto",
        "NAVEGAÇÃO",
        // A marca, em letras de bloco, acima da caixa do prompt.
        "█▀▀ █   ▀█▀",
        "n abrir um agente ou shell",
        "c novo chat",
        // Abaixo da caixa, o agente que o prompt abre (o primeiro perfil:
        // nenhum CLI está instalado nos testes) e as teclas.
        "⌘ Codex · indisponível: o CLI não está instalado",
        "i escrever  n escolher",
        "SESSÕES",
        "○ 01 Novo chat",
        "> Tecle i e escreva: o prompt abre o agente abaixo",
        "Chat 01 · Novo chat",
    ] {
        assert!(screen.contains(expected), "faltou {expected:?}:\n{screen}");
    }
    assert_no_white(&buffer, "estado vazio");
}

#[test]
fn interface_never_uses_white_or_host_default_colors() {
    let mut app = app(100, 30);
    open_agent(&mut app);
    open_agent(&mut app);
    assert_no_white(&render(&app, 100, 30).0, "modo terminal");

    app.apply(Action::FocusNavigation);
    assert_no_white(&render(&app, 100, 30).0, "modo navegação");
    new_chat(&mut app);
    assert_no_white(&render(&app, 100, 30).0, "chat vazio");
    app.apply(Action::PrevRow);
    app.apply(Action::FocusInput);
    assert_no_white(&render(&app, 100, 30).0, "modo entrada, vazio");
    type_prompt(&mut app, "um prompt\nde várias\nlinhas");
    assert_no_white(&render(&app, 100, 30).0, "modo entrada, com rascunho");
    app.apply(Action::FocusNavigation);
    assert_no_white(&render(&app, 100, 30).0, "rascunho sem foco");
    app.apply(Action::ToggleSidebar);
    assert_no_white(&render(&app, 100, 30).0, "sem barra lateral");
    app.apply(Action::ToggleSidebar);
    app.apply(Action::OpenLauncher);
    assert_no_white(&render(&app, 100, 30).0, "seletor");
    // As janelas da fase de agentes: formulário de perfil (com alerta e com
    // aviso de descarte), confirmação de salvar e de remover.
    app.apply(Action::ProfileNew);
    assert_no_white(&render(&app, 100, 30).0, "formulário de perfil");
    type_form(&mut app, "Solto");
    focus_field(&mut app, "Instruções");
    type_form(&mut app, "uma instrução");
    focus_field(&mut app, "Aprovação");
    app.apply(Action::Edit(EditOp::Left));
    assert_no_white(&render(&app, 100, 30).0, "perfil com alerta");
    app.apply(Action::OverlayCancel);
    assert_no_white(&render(&app, 100, 30).0, "perfil com aviso de descarte");
    app.apply(Action::OverlayAccept);
    assert_eq!(*app.overlay(), Overlay::Confirm(Confirm::SaveProfile));
    assert_no_white(&render(&app, 100, 30).0, "salvar perfil");
    app.apply(Action::OverlayAccept);
    assert_no_white(&render(&app, 100, 30).0, "seletor com perfil em alerta");
    app.apply(Action::ProfileRemove);
    assert_no_white(&render(&app, 100, 30).0, "remover perfil");
    app.apply(Action::OverlayAccept);
    app.apply(Action::OverlayCancel);
    app.apply(Action::ToggleHelp);
    assert_no_white(&render(&app, 100, 30).0, "ajuda");
    app.apply(Action::ToggleHelp);

    // As janelas da fase de sessões e chats.
    app.apply(Action::NewChat);
    assert_no_white(&render(&app, 100, 30).0, "formulário de chat");
    app.apply(Action::OverlayDown);
    app.apply(Action::OverlayDown);
    type_form(&mut app, "m");
    assert_no_white(&render(&app, 100, 30).0, "formulário com lista de branches");
    app.apply(Action::OverlayCancel);
    app.apply(Action::Rename);
    assert_no_white(&render(&app, 100, 30).0, "renomear chat");
    type_form(&mut app, &"x".repeat(70));
    app.apply(Action::OverlayAccept);
    assert!(text(&render(&app, 100, 30).0).contains("no máximo 60 caracteres"));
    assert_no_white(&render(&app, 100, 30).0, "formulário com erro");
    app.apply(Action::OverlayCancel);
    app.apply(Action::NewSession);
    assert_no_white(&render(&app, 100, 30).0, "formulário de sessão");
    app.apply(Action::OverlayCancel);
    app.apply(Action::Remove);
    assert_no_white(&render(&app, 100, 30).0, "remover chat");
    app.apply(Action::OverlayCancel);
    app.apply(Action::SelectRow(0));
    assert_no_white(&render(&app, 100, 30).0, "resumo da sessão");
    app.apply(Action::Remove);
    assert_no_white(&render(&app, 100, 30).0, "remover sessão");
    app.apply(Action::OverlayCancel);
    app.apply(Action::SelectRow(1));

    app.apply(Action::Quit);
    let (buffer, _) = render(&app, 100, 30);
    assert!(text(&buffer).contains("Sair do CLT"));
    assert_no_white(&buffer, "confirmação");
}

#[test]
fn interface_colors_belong_to_the_clt_palette() {
    let mut app = app(100, 30);
    open_agent(&mut app);
    new_chat(&mut app);
    app.apply(Action::PrevRow);
    let theme = Theme::new(ColorDepth::TrueColor);
    let allowed: Vec<Color> = theme::UI_COLORS.iter().map(|c| theme.color(*c)).collect();

    // Fora do painel do terminal, só as cores da identidade do CLT — em
    // todos os modos, com e sem rascunho.
    let check = |app: &App, context: &str| {
        let (buffer, state) = render(app, 100, 30);
        let panel = state.regions.panel;
        for y in 0..buffer.area.height {
            for x in 0..buffer.area.width {
                if panel.contains((x, y).into()) {
                    continue;
                }
                let cell = &buffer[(x, y)];
                assert!(
                    allowed.contains(&cell.fg),
                    "{context}: frente {:?} em ({x},{y})",
                    cell.fg
                );
                assert!(
                    allowed.contains(&cell.bg),
                    "{context}: fundo {:?} em ({x},{y})",
                    cell.bg
                );
            }
        }
    };
    check(&app, "navegação");
    app.apply(Action::FocusTerminal);
    check(&app, "terminal");
    app.apply(Action::FocusNavigation);
    app.apply(Action::FocusInput);
    check(&app, "entrada vazia");
    type_prompt(&mut app, "rascunho\ncom duas linhas");
    check(&app, "entrada com rascunho");
    app.apply(Action::FocusNavigation);
    check(&app, "rascunho sem foco");
}

#[test]
fn limited_terminals_get_indexed_colors_only() {
    let mut app = app(100, 30);
    open_agent(&mut app);
    let (buffer, _) = render_with(&app, 100, 30, ColorDepth::Ansi256);
    for y in 0..buffer.area.height {
        for x in 0..buffer.area.width {
            let cell = &buffer[(x, y)];
            assert!(
                matches!((cell.fg, cell.bg), (Color::Indexed(_), Color::Indexed(_))),
                "({x},{y}): {:?} / {:?}",
                cell.fg,
                cell.bg
            );
        }
    }
}

#[test]
fn tab_hitboxes_match_the_drawn_tabs() {
    let mut app = app(100, 30);
    open_agent(&mut app);
    open_agent(&mut app);
    open_agent(&mut app);
    let (buffer, state) = render(&app, 100, 30);
    assert_eq!(state.tab_hits.len(), 3);

    let row = state.regions.tabs.y;
    for (hit, tab) in state.tab_hits.iter().zip(app.tabs()) {
        let drawn: String = (hit.start..hit.end)
            .map(|x| buffer[(x, row)].symbol())
            .collect();
        assert!(
            drawn.contains(&tab.label),
            "{drawn:?} deveria conter {:?}",
            tab.label
        );
    }
    // As áreas clicáveis não se sobrepõem.
    assert!(
        state
            .tab_hits
            .windows(2)
            .all(|pair| pair[0].end <= pair[1].start)
    );
}

#[test]
fn too_many_tabs_keep_the_active_one_visible() {
    let mut app = app(40, 12);
    for _ in 0..6 {
        open_agent(&mut app);
    }
    let (buffer, state) = render(&app, 40, 12);
    let active = app.active_index();
    assert!(
        state.tab_hits.iter().any(|hit| hit.index == active),
        "a aba ativa precisa estar visível:\n{}",
        text(&buffer)
    );
    assert!(state.tab_hits.len() < 6, "nem todas cabem em 40 colunas");
    let tabs_row: String = (0..40).map(|x| buffer[(x, 1)].symbol()).collect();
    assert!(
        tabs_row.contains('‹'),
        "indicador de abas à esquerda: {tabs_row:?}"
    );
}

#[test]
fn cursor_follows_the_program_only_in_terminal_mode() {
    let mut app = app(100, 30);
    open_agent(&mut app);
    assert_eq!(app.mode(), Mode::Terminal);
    let (_, state) = render(&app, 100, 30);
    assert!(
        state.cursor.is_some(),
        "em modo Terminal o cursor é do programa"
    );

    app.apply(Action::FocusNavigation);
    let (_, state) = render(&app, 100, 30);
    assert!(state.cursor.is_none());

    app.apply(Action::FocusTerminal);
    app.apply(Action::ToggleHelp);
    let (_, state) = render(&app, 100, 30);
    assert!(
        state.cursor.is_none(),
        "janelas sobrepostas escondem o cursor"
    );
}

#[test]
fn panel_shows_the_program_screen_and_context() {
    let mut app = app(100, 30);
    open_agent(&mut app);
    let (buffer, state) = render(&app, 100, 30);
    let screen = text(&buffer);
    assert!(screen.contains("✦ agente simulado pronto"), "{screen}");
    assert!(screen.contains("Processo: em execução   PID: "), "{screen}");
    // Janela de 100×30: a barra lateral fica com 25 colunas e a moldura
    // com 8 linhas (a área de entrada é uma caixa de três).
    assert!(screen.contains("75×17"), "{screen}");
    assert!(screen.contains("TERMINAL"), "{screen}");
    // Abas de comando/shell não têm métricas de agente, nem como N/D.
    assert!(!screen.contains("Modelo:"), "{screen}");
    assert_eq!(state.snapshot.cols, 75);
    assert_eq!(state.snapshot.rows, 17);
    assert_eq!(state.regions.panel, Rect::new(25, 5, 75, 17));
    // O programa é pintado dentro do painel, à direita da barra lateral.
    let panel = region_text(&buffer, state.regions.panel);
    assert!(
        panel[0].starts_with("✦ agente simulado pronto"),
        "{panel:?}"
    );
}

#[test]
fn narrow_context_bar_keeps_the_most_important_fields() {
    let mut app = app(40, 12);
    open_agent(&mut app);
    let (buffer, state) = render(&app, 40, 12);
    let bar = region_text(&buffer, state.regions.context).remove(0);
    assert!(bar.contains("> clt"), "{bar:?}");
    assert!(bar.contains("Processo: em execução"), "{bar:?}");
    assert!(!bar.contains('×'), "o tamanho é o primeiro a sair: {bar:?}");
}

#[test]
fn scrolled_history_shows_a_position_badge() {
    let mut app = app(100, 30);
    app.open_command(&sim_command("stream --lines 300"))
        .unwrap();
    let terminal = app.active_terminal().unwrap();
    wait_for_text(terminal, "STREAM-END 300");
    let (buffer, _) = render(&app, 100, 30);
    assert!(!text(&buffer).contains('↑'));

    app.apply(Action::FocusNavigation);
    app.apply(Action::Scroll(ScrollTarget::PageUp));
    let (buffer, state) = render(&app, 100, 30);
    assert!(state.snapshot.display_offset > 0);
    let screen = text(&buffer);
    assert!(
        screen.contains(&format!("↑ {}/", state.snapshot.display_offset)),
        "{screen}"
    );
    assert!(!screen.contains("STREAM-END 300"), "{screen}");
}

#[test]
fn wake_time_is_reported_while_a_notice_is_visible() {
    let mut app = app(100, 30);
    open_agent(&mut app);
    let (_, state) = render(&app, 100, 30);
    assert!(
        state.wake_at.is_none(),
        "sem avisos, a interface não acorda sozinha"
    );

    // Tentar focar um processo encerrado gera um aviso temporário.
    for ch in "/exit 0\r".chars() {
        let key = if ch == '\r' {
            clt::terminal::Key::Enter
        } else {
            clt::terminal::Key::Char(ch)
        };
        app.apply(Action::Key(clt::terminal::KeyInput::plain(key)));
    }
    let terminal = app.active_terminal().unwrap();
    terminal.wait_exit(TIMEOUT).unwrap();
    app.apply(Action::FocusNavigation);
    app.apply(Action::FocusTerminal);
    let (buffer, state) = render(&app, 100, 30);
    assert!(text(&buffer).contains("já encerrou"), "{}", text(&buffer));
    assert!(state.wake_at.is_some());
}

#[test]
fn sidebar_lists_chats_with_status_and_terminal_count() {
    let mut app = app(100, 30);
    open_agent(&mut app);
    open_agent(&mut app);
    new_chat(&mut app);
    new_chat(&mut app);
    app.open_command("exit 3").unwrap();
    app.active_terminal().unwrap().wait_exit(TIMEOUT).unwrap();
    app.apply(Action::FocusNavigation);
    // Linhas da barra: a sessão e, abaixo dela, os três chats.
    app.apply(Action::SelectRow(2));

    let (buffer, state) = render(&app, 100, 30);
    let sidebar = region_text(&buffer, state.regions.sidebar);
    assert!(sidebar[0].starts_with(" SESSÕES"), "{sidebar:?}");
    assert!(sidebar[1].trim().starts_with("VIEW-"), "{sidebar:?}");
    // Chat 1: dois terminais comuns em execução. Chat 2: vazio e selecionado.
    // Chat 3: um terminal que saiu com erro.
    assert!(sidebar[2].starts_with(" ● 01 Novo chat"), "{sidebar:?}");
    assert!(sidebar[2].trim_end().ends_with("+2"), "{sidebar:?}");
    assert!(sidebar[3].starts_with("▌○ 02 Novo chat"), "{sidebar:?}");
    assert!(sidebar[4].starts_with(" ● 03 Novo chat"), "{sidebar:?}");
    assert!(sidebar[4].trim_end().ends_with("+1"), "{sidebar:?}");

    let theme = Theme::new(ColorDepth::TrueColor);
    let region = state.regions.sidebar;
    let cell = |row: u16, col: u16| &buffer[(region.x + col, region.y + row)];
    // A situação de cada chat vem dos processos: em execução, vazio, erro.
    assert_eq!(cell(2, 1).fg, theme.color(theme::BLUE));
    assert_eq!(cell(3, 1).fg, theme.color(theme::TEXT_DIM));
    assert_eq!(cell(4, 1).fg, theme.color(theme::RED));
    // O nome da sessão: em maiúsculas e em roxo.
    assert_eq!(cell(1, 2).fg, theme.color(theme::PURPLE));
    // Só o chat selecionado tem o fundo de seleção, em toda a largura.
    for col in 0..region.width {
        assert_eq!(cell(3, col).bg, theme.color(theme::SELECTED));
        assert_eq!(cell(2, col).bg, theme.color(theme::BG));
    }
    // A coluna divisória separa a barra do restante.
    let divider = state.regions.divider;
    assert_eq!(buffer[(divider.x, divider.y + 5)].symbol(), "│");

    // As áreas clicáveis correspondem às linhas desenhadas.
    let hits: Vec<(u16, usize)> = state.row_hits.iter().map(|h| (h.y, h.index)).collect();
    assert_eq!(
        hits,
        [
            (region.y + 1, 0),
            (region.y + 2, 1),
            (region.y + 3, 2),
            (region.y + 4, 3)
        ]
    );
}

#[test]
fn sidebar_marks_the_focus_and_unseen_activity() {
    let mut app = app(100, 30);
    open_agent(&mut app);
    let theme = Theme::new(ColorDepth::TrueColor);
    let bar_color = |app: &App| {
        let (buffer, state) = render(app, 100, 30);
        let region = state.regions.sidebar;
        buffer[(region.x, region.y + 2)].fg
    };
    // A barra de seleção só ganha a cor do modo quando a navegação tem o foco.
    assert_eq!(bar_color(&app), theme.color(theme::BORDER));
    app.apply(Action::FocusNavigation);
    assert_eq!(bar_color(&app), theme.color(theme::BLUE));
    app.apply(Action::FocusInput);
    assert_eq!(bar_color(&app), theme.color(theme::BORDER));
}

#[test]
fn sidebar_is_hidden_in_narrow_windows_and_on_request() {
    // Janela estreita: o painel fica com toda a largura e o chat
    // selecionado passa a aparecer no cabeçalho.
    let narrow = app(60, 20);
    let (buffer, state) = render(&narrow, 60, 20);
    assert_eq!(state.regions.sidebar.width, 0);
    assert!(state.row_hits.is_empty());
    let screen = text(&buffer);
    assert!(!screen.contains("SESSÕES"), "{screen}");
    assert!(screen.contains("chat 01 · Novo chat"), "{screen}");

    // A pedido do usuário, em qualquer largura.
    let mut wide = app(100, 30);
    assert_eq!(layout::panel_size(100, 30, true), TermSize::new(75, 17));
    wide.apply(Action::ToggleSidebar);
    let (buffer, state) = render(&wide, 100, 30);
    assert_eq!(state.regions.sidebar.width, 0);
    assert_eq!(state.regions.panel.width, 100);
    assert!(!text(&buffer).contains("SESSÕES"));
    assert_eq!(
        layout::panel_size(100, 30, wide.sidebar_enabled()),
        TermSize::new(100, 17)
    );
}

#[test]
fn sidebar_scrolls_to_keep_the_selected_chat_visible() {
    let mut app = app(100, 12);
    for _ in 0..29 {
        new_chat(&mut app);
    }
    assert_eq!(app.selected_chat().unwrap().id(), 30);
    let mut state = ViewState::default();
    let draw = |app: &App, state: &mut ViewState| {
        let mut terminal = Terminal::new(TestBackend::new(100, 12)).unwrap();
        let theme = Theme::new(ColorDepth::TrueColor);
        terminal
            .draw(|frame| view::render(frame, app, &theme, state))
            .unwrap();
        region_text(terminal.backend().buffer(), state.regions.sidebar)
    };

    let sidebar = draw(&app, &mut state);
    // 31 linhas: a da sessão e as dos 30 chats.
    assert!(sidebar[0].contains("31/31"), "{sidebar:?}");
    assert!(sidebar.last().unwrap().starts_with("▌○ 30"), "{sidebar:?}");
    assert!(
        !sidebar.iter().any(|row| row.contains(" 01 ")),
        "{sidebar:?}"
    );

    // Subir um chat não rola a lista; voltar ao começo, sim.
    app.apply(Action::PrevRow);
    let sidebar = draw(&app, &mut state);
    assert!(sidebar.last().unwrap().starts_with(" ○ 30"), "{sidebar:?}");
    app.apply(Action::SelectRow(1));
    let sidebar = draw(&app, &mut state);
    assert!(sidebar[1].starts_with("▌○ 01"), "{sidebar:?}");
    assert!(sidebar[0].contains("2/31"), "{sidebar:?}");
    app.apply(Action::SelectRow(0));
    let sidebar = draw(&app, &mut state);
    assert!(sidebar[1].starts_with("▌ VIEW-"), "{sidebar:?}");
    assert!(sidebar[2].starts_with(" ○ 01"), "{sidebar:?}");
    assert!(sidebar[0].contains("1/31"), "{sidebar:?}");
}

#[test]
fn long_chat_rows_are_truncated_inside_the_sidebar() {
    let mut app = app(80, 24);
    for _ in 0..3 {
        open_agent(&mut app);
    }
    let (buffer, state) = render(&app, 80, 24);
    assert_eq!(state.regions.sidebar.width, 19);
    let row = region_text(&buffer, state.regions.sidebar).remove(2);
    // "Novo chat" cabe; o contador de terminais fica no fim da linha.
    assert_eq!(row, "▌● 01 Novo chat  +3");
}

#[test]
fn input_area_shows_where_the_prompt_goes() {
    let mut app = app(100, 30);
    let input = |app: &App| {
        let (buffer, state) = render(app, 100, 30);
        prompt_text(&buffer, state.regions.input).remove(0)
    };
    // A borda da caixa diz para quem o prompt vai; dentro dela, como
    // escrever.
    let border = |app: &App| {
        let (buffer, state) = render(app, 100, 30);
        region_text(&buffer, state.regions.input).remove(0)
    };
    assert!(input(&app).starts_with("> Tecle i e escreva: o prompt abre"));
    assert!(border(&app).starts_with("╭ Prompt para ⌘ Codex ─"));
    open_agent(&mut app);
    assert!(
        border(&app).starts_with("╭ Prompt para > clt ─"),
        "{}",
        border(&app)
    );
    assert!(border(&app).ends_with("─╮"));
    app.apply(Action::FocusNavigation);
    assert!(input(&app).starts_with("> Tecle i para escrever um prompt · / abre os comandos"));
    // A cor da borda acompanha o foco: apagada na navegação, roxa enquanto
    // se escreve.
    let theme = Theme::new(ColorDepth::TrueColor);
    let frame_color = |app: &App| {
        let (buffer, state) = render(app, 100, 30);
        buffer[(state.regions.input.x, state.regions.input.y)].fg
    };
    assert_eq!(frame_color(&app), theme.color(theme::TEXT_DIM));
    app.apply(Action::FocusInput);
    assert!(input(&app).starts_with("> Digite o prompt · Enter envia · / abre os comandos"));
    assert_eq!(frame_color(&app), theme.color(theme::PURPLE));
    app.apply(Action::FocusNavigation);

    // O texto digitado substitui a dica.
    app.apply(Action::FocusInput);
    type_prompt(&mut app, "refatore o módulo");
    assert!(input(&app).starts_with("> refatore o módulo  "));
    let screen = text(&render(&app, 100, 30).0);
    assert!(screen.contains(" ENTRADA "), "{screen}");
    assert!(screen.contains("Enter Enviar"), "{screen}");
}

#[test]
fn cursor_moves_to_the_input_area_in_input_mode() {
    let mut app = app(100, 30);
    open_agent(&mut app);
    app.apply(Action::FocusInput);
    type_prompt(&mut app, "olá, mundo");

    let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
    let theme = Theme::new(ColorDepth::TrueColor);
    let mut state = ViewState::default();
    terminal
        .draw(|frame| view::render(frame, &app, &theme, &mut state))
        .unwrap();
    let input = prompt_rect(state.regions.input);
    assert_eq!(state.cursor, Some(CursorShape::Beam));
    // Depois do marcador de dois caracteres e dos dez do texto.
    assert_eq!(
        terminal.get_cursor_position().unwrap(),
        (input.x + 2 + 10, input.y).into()
    );

    // O cursor acompanha a edição.
    app.apply(Action::Edit(EditOp::Home));
    terminal
        .draw(|frame| view::render(frame, &app, &theme, &mut state))
        .unwrap();
    assert_eq!(
        terminal.get_cursor_position().unwrap(),
        (input.x + 2, input.y).into()
    );

    // Com uma janela sobreposta, nenhum cursor.
    app.apply(Action::FocusNavigation);
    app.apply(Action::ToggleHelp);
    terminal
        .draw(|frame| view::render(frame, &app, &theme, &mut state))
        .unwrap();
    assert!(state.cursor.is_none());
}

#[test]
fn input_area_grows_over_the_panel_without_resizing_the_program() {
    let mut app = app(100, 30);
    open_agent(&mut app);
    let size = app.active_terminal().unwrap().size();
    app.apply(Action::FocusInput);
    type_prompt(&mut app, "um\ndois\ntrês\nquatro");

    let (buffer, state) = render(&app, 100, 30);
    // Quatro linhas de texto, mais a borda da caixa.
    assert_eq!(state.regions.input.height, 6);
    assert_eq!(state.regions.panel.height, 16);
    assert_eq!(
        prompt_text(&buffer, state.regions.input),
        ["> um", "  dois", "  três", "  quatro"].map(|row| format!("{row:<71}"))
    );
    // A barra de contexto sobe junto; o programa continua do mesmo tamanho.
    let context = region_text(&buffer, state.regions.context).remove(0);
    assert!(context.contains("Processo: em execução"), "{context}");
    assert_eq!(app.active_terminal().unwrap().size(), size);
    assert_eq!(app.panel(), size);

    // Sem foco, volta a uma linha e avisa quanto ficou de fora.
    app.apply(Action::FocusNavigation);
    let (buffer, state) = render(&app, 100, 30);
    assert_eq!(state.regions.input.height, 5);
    assert_eq!(state.regions.panel.height, 17);
    let row = prompt_text(&buffer, state.regions.input).remove(0);
    assert!(row.starts_with("> um"), "{row:?}");
    assert!(row.trim_end().ends_with("+3 linhas"), "{row:?}");
}

#[test]
fn long_drafts_scroll_inside_the_input_area() {
    let mut app = app(100, 30);
    app.apply(Action::FocusInput);
    let draft: Vec<String> = (1..=20).map(|n| format!("linha {n}")).collect();
    type_prompt(&mut app, &draft.join("\n"));

    let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
    let theme = Theme::new(ColorDepth::TrueColor);
    let mut state = ViewState::default();
    let mut draw = |app: &App, state: &mut ViewState| {
        terminal
            .draw(|frame| view::render(frame, app, &theme, state))
            .unwrap();
        let rows = prompt_text(terminal.backend().buffer(), state.regions.input);
        let cursor = terminal.get_cursor_position().unwrap();
        (rows, cursor)
    };

    // O cursor está na última linha: a janela mostra o fim do rascunho.
    let (rows, cursor) = draw(&app, &mut state);
    assert_eq!(rows.len(), usize::from(layout::MAX_INPUT_ROWS));
    assert!(rows[0].starts_with("↑ linha 13"), "{rows:?}");
    assert!(rows[7].starts_with("  linha 20"), "{rows:?}");
    assert_eq!(cursor.y, prompt_rect(state.regions.input).y + 7);

    // Subir até o início rola a janela e troca o indicador de lado.
    app.apply(Action::Edit(EditOp::Start));
    let (rows, cursor) = draw(&app, &mut state);
    assert!(rows[0].starts_with("> linha 1 "), "{rows:?}");
    assert!(rows[7].starts_with("↓ linha 8"), "{rows:?}");
    assert_eq!(cursor.y, prompt_rect(state.regions.input).y);
}

#[test]
fn wrapped_prompt_keeps_the_cursor_inside_the_input_area() {
    let mut app = app(80, 24);
    app.apply(Action::FocusInput);
    // Painel de 60 colunas: 54 úteis, sem a borda da caixa e o marcador.
    assert_eq!(app.prompt_width(), 54);
    let words = "palavra ".repeat(20);
    type_prompt(&mut app, &words);

    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    let theme = Theme::new(ColorDepth::TrueColor);
    let mut state = ViewState::default();
    terminal
        .draw(|frame| view::render(frame, &app, &theme, &mut state))
        .unwrap();
    let input = prompt_rect(state.regions.input);
    assert_eq!(input.height, 4, "160 colunas de texto em linhas de 54");
    let rows = region_text(terminal.backend().buffer(), input);
    assert!(
        rows.iter().all(|row| row.trim_end().ends_with("palavra")),
        "{rows:?}"
    );
    let cursor = terminal.get_cursor_position().unwrap();
    assert!(
        input.contains(cursor),
        "cursor {cursor:?} fora de {input:?}"
    );
}

#[test]
fn mouse_selects_chats_and_moves_the_focus() {
    let mut app = app(100, 30);
    open_agent(&mut app);
    new_chat(&mut app);
    app.apply(Action::PrevRow);
    app.apply(Action::FocusTerminal);
    let (_, state) = render(&app, 100, 30);
    let regions = state.regions;

    // Clique em um chat: seleciona e leva o foco à navegação.
    let second = state.row_hits[2];
    let action = click(&app, &state, regions.sidebar.x + 3, second.y);
    assert_eq!(action, Some(Action::SelectRow(2)));
    // Clique na linha da sessão: seleciona a sessão.
    let session = state.row_hits[0];
    let action = click(&app, &state, regions.sidebar.x + 3, session.y);
    assert_eq!(action, Some(Action::SelectRow(0)));
    // Clique em uma área vazia da barra lateral: só o foco.
    let action = click(&app, &state, regions.sidebar.x + 3, regions.sidebar.y + 10);
    assert_eq!(action, Some(Action::FocusNavigation));
    // Clique na área de entrada.
    let action = click(&app, &state, regions.input.x + 5, regions.input.y);
    assert_eq!(action, Some(Action::FocusInput));
    // Clique no painel continua sendo do terminal.
    let action = click(&app, &state, regions.panel.x + 4, regions.panel.y + 2);
    assert!(matches!(action, Some(Action::Mouse(m)) if m.col == 4 && m.row == 2));
    // Clique na aba.
    let hit = state.tab_hits[0];
    let action = click(&app, &state, hit.start + 1, regions.tabs.y);
    assert_eq!(action, Some(Action::SelectTab(0)));

    // Com uma janela aberta o mouse não atravessa para o que está atrás.
    app.apply(Action::FocusNavigation);
    app.apply(Action::ToggleHelp);
    assert_eq!(click(&app, &state, regions.sidebar.x + 3, second.y), None);
}

#[test]
fn help_fits_in_a_standard_window() {
    let mut app = app(80, 24);
    app.apply(Action::ToggleHelp);
    let screen = text(&render(&app, 80, 24).0);
    for expected in [
        "Navegação",
        "sessões e chats",
        "trocar de aba",
        "Sessões e chats",
        "nova sessão",
        "renomear",
        "remover",
        "barra lateral",
        "comandos (/help)",
        "ajuda / sair",
        "Terminal",
        "vão para o programa",
        "Entrada",
        "enviar o prompt",
        "limpar o rascunho",
        "Mouse",
        "seleção nativa",
    ] {
        assert!(screen.contains(expected), "faltou {expected:?}:\n{screen}");
    }

    // Em janelas estreitas as seções ficam empilhadas, sem cortar texto.
    let mut narrow = app_sized(60, 40);
    narrow.apply(Action::ToggleHelp);
    let screen = text(&render(&narrow, 60, 40).0);
    assert!(screen.contains("seleção nativa"), "{screen}");
    assert!(screen.contains("vão para o programa"), "{screen}");
}

// -- sessões e chats -----------------------------------------------------------

#[test]
fn session_row_shows_a_summary_instead_of_a_terminal() {
    let mut app = app(100, 30);
    open_agent(&mut app);
    app.apply(Action::FocusNavigation);
    app.apply(Action::SelectRow(0));

    let (buffer, state) = render(&app, 100, 30);
    let panel = region_text(&buffer, state.regions.panel).join("\n");
    for expected in [
        "view-",
        "Git        branch ",
        "Chats      1 · 1 processo em execução",
        "Criada     agora há pouco",
        "Atividade  agora há pouco",
        "Enter  ir para o primeiro chat",
        "c      novo chat nesta sessão",
        "d      remover a sessão",
    ] {
        assert!(panel.contains(expected), "faltou {expected:?}:\n{panel}");
    }
    // O terminal do chat não vaza para o resumo da sessão.
    assert!(!panel.contains("agente simulado"), "{panel}");
    let screen = text(&buffer);
    assert!(screen.contains("sessão · 1 chat"), "{screen}");
    assert!(screen.contains(" Sessão view-"), "{screen}");
    assert!(
        screen.contains("> Selecione um chat para escrever um prompt"),
        "{screen}"
    );
    // A linha da sessão está selecionada na barra lateral.
    let sidebar = region_text(&buffer, state.regions.sidebar);
    assert!(sidebar[1].starts_with("▌ VIEW-"), "{sidebar:?}");
    assert!(state.cursor.is_none());
    // O rodapé só anuncia o que vale para uma sessão.
    let footer = region_text(&buffer, state.regions.footer).remove(0);
    assert!(
        footer.contains("↑↓ Sessões e chats   Enter Abrir   c Novo chat   r Renomear   d Remover"),
        "{footer}"
    );
    for absent in ["Abas", "Prompt", "Terminal", "Fechar aba"] {
        assert!(!footer.contains(absent), "{absent:?} em {footer}");
    }
    // Um caminho mais largo que o resumo mostra o fim, não o começo.
    let path = region_text(&buffer, state.regions.panel)
        .into_iter()
        .find(|line| line.contains("/view-"))
        .expect("linha do diretório");
    let path = path.trim();
    assert!(path.chars().count() <= 48, "{path:?}");
    let dir = app.selected_session().unwrap().project_dir.clone();
    let name = dir.file_name().unwrap().to_string_lossy().into_owned();
    assert!(path.ends_with(&name), "{path:?}");
    // Os tempos relativos pedem um novo quadro dentro de um minuto.
    let wake = state.wake_at.expect("novo quadro agendado");
    assert!(wake <= std::time::Instant::now() + std::time::Duration::from_secs(60));
}

#[test]
fn chat_form_shows_fields_options_and_the_cursor() {
    let repo = git_repo("view-form");
    git(&repo, &["branch", "feature/login"]);
    let mut app = app_in(&repo, 100, 30);
    app.apply(Action::NewChat);

    let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
    let theme = Theme::new(ColorDepth::TrueColor);
    let mut state = ViewState::default();
    let mut draw = |app: &App, state: &mut ViewState| {
        terminal
            .draw(|frame| view::render(frame, app, &theme, state))
            .unwrap();
        (
            text(terminal.backend().buffer()),
            terminal.get_cursor_position().unwrap(),
        )
    };

    let (screen, cursor) = draw(&app, &mut state);
    for expected in [
        " Novo chat em view-form",
        "Nome",
        "> em branco: o nome que a primeira aba der",
        "Onde trabalhar",
        "(•) Diretório da sessão · branch main",
        "( ) Usar uma branch existente",
        "( ) Criar uma nova branch",
        "( ) Criar um worktree isolado",
        "FORMULÁRIO",
        "Enter Confirmar",
    ] {
        assert!(screen.contains(expected), "faltou {expected:?}:\n{screen}");
    }
    // O cursor fica no campo em edição, logo depois do marcador.
    assert_eq!(state.cursor, Some(CursorShape::Beam));
    let row = screen.lines().nth(usize::from(cursor.y)).unwrap();
    let before: String = row.chars().take(usize::from(cursor.x)).collect();
    assert!(before.ends_with(" > "), "{row:?} / {before:?}");

    // Digitar move o cursor; o texto substitui a sugestão.
    type_form(&mut app, "Login");
    let (screen, moved) = draw(&app, &mut state);
    assert!(screen.contains("> Login"), "{screen}");
    assert_eq!((moved.x, moved.y), (cursor.x + 5, cursor.y));

    // Worktree: aparecem o campo da branch e o destino da pasta.
    for _ in 0..4 {
        app.apply(Action::OverlayDown);
    }
    type_form(&mut app, "feature/login");
    let (screen, _) = draw(&app, &mut state);
    for expected in [
        "(•) Criar um worktree isolado",
        "Branch do worktree",
        "> feature/login",
        "branch existente",
        "pasta: ",
        "feature-login",
    ] {
        assert!(screen.contains(expected), "faltou {expected:?}:\n{screen}");
    }

    // Branch existente: a lista filtrada, com a escolhida em destaque.
    app.apply(Action::OverlayUp);
    app.apply(Action::OverlayUp);
    app.apply(Action::OverlayUp);
    let (screen, _) = draw(&app, &mut state);
    assert!(screen.contains("(•) Usar uma branch existente"), "{screen}");
    assert!(screen.contains("› feature/login"), "{screen}");
    assert!(
        !screen.contains("› main"),
        "o filtro esconde as demais:\n{screen}"
    );
}

#[test]
fn forms_report_errors_and_fit_in_small_windows() {
    let mut app = app(100, 30);
    app.apply(Action::Rename);
    let (buffer, _) = render(&app, 100, 30);
    let screen = text(&buffer);
    assert!(screen.contains("Renomear o chat 01"), "{screen}");
    assert!(screen.contains("> Novo chat"), "{screen}");
    // Um chat pode ficar sem nome próprio; o formulário diz o que acontece.
    assert!(
        screen.contains("em branco, o chat volta a usar o nome da primeira aba"),
        "{screen}"
    );
    app.apply(Action::OverlayCancel);

    // Uma sessão, não: o nome vazio é recusado.
    app.apply(Action::SelectRow(0));
    app.apply(Action::Rename);
    assert!(text(&render(&app, 100, 30).0).contains("Renomear a sessão"));
    app.apply(Action::Edit(EditOp::DeleteToLineStart));
    app.apply(Action::OverlayAccept);
    let (buffer, _) = render(&app, 100, 30);
    let screen = text(&buffer);
    assert!(screen.contains("o nome não pode ficar vazio"), "{screen}");
    // O erro é pintado em vermelho.
    let theme = Theme::new(ColorDepth::TrueColor);
    let area = buffer.area;
    let red = (0..area.height)
        .flat_map(|y| (0..area.width).map(move |x| (x, y)))
        .filter(|&(x, y)| buffer[(x, y)].fg == theme.color(theme::RED))
        .count();
    assert!(red >= "o nome não pode ficar vazio".chars().count());

    // Um nome longo rola dentro do campo em vez de vazar da janela.
    type_form(&mut app, &"nome-bem-comprido-".repeat(5));
    let (buffer, _) = render(&app, 100, 30);
    let screen = text(&buffer);
    assert!(screen.contains("> …"), "{screen}");
    assert!(screen.contains("comprido-nome-bem-comprido- "), "{screen}");

    // Janela mínima: o formulário é desenhado sem estourar a tela.
    app.apply(Action::OverlayCancel);
    app.apply(Action::NewChat);
    for _ in 0..4 {
        app.apply(Action::OverlayDown);
    }
    let (buffer, _) = render(&app, layout::MIN_WIDTH, layout::MIN_HEIGHT);
    assert!(text(&buffer).contains("Novo chat"));
}

#[test]
fn removal_confirmations_say_what_is_kept() {
    let mut app = app(100, 30);
    open_agent(&mut app);
    app.apply(Action::FocusNavigation);

    app.apply(Action::Remove);
    let screen = text(&render(&app, 100, 30).0);
    for expected in [
        "Remover chat",
        "Remover o chat 01 · Novo chat?",
        "1 processo em execução será encerrado.",
        "O rascunho e o histórico de prompts dele são apagados.",
        "Ficam como estão: os arquivos do projeto e as branches.",
        "s confirmar",
        "CONFIRMAR",
    ] {
        assert!(screen.contains(expected), "faltou {expected:?}:\n{screen}");
    }
    app.apply(Action::OverlayCancel);

    app.apply(Action::SelectRow(0));
    app.apply(Action::Remove);
    let screen = text(&render(&app, 100, 30).0);
    for expected in [
        "Remover sessão",
        "e o chat dela?",
        "1 processo em execução será encerrado.",
        "Ficam como estão: o diretório",
        "as branches e os",
        "worktrees.",
    ] {
        assert!(screen.contains(expected), "faltou {expected:?}:\n{screen}");
    }
}

#[test]
fn worktree_chat_is_identified_in_the_bars_and_in_the_confirmation() {
    let repo = git_repo("view-wt");
    // O chat de worktree é criado pelo formulário; a operação do Git roda
    // em segundo plano e o resultado é entregue à aplicação aqui.
    let (mut app, mut events) = App::new(Setup {
        engine: EngineConfig::default(),
        store: Store::open_in_memory().unwrap(),
        start_dir: repo.clone(),
        worktrees_dir: temp_dir("view-wt-trees"),
        agent_path: Some(no_agents_path()),
        agent_home: Some(temp_dir("view-home")),
        settings: Settings::default(),
        config_file: None,
        panel: layout::panel_size(110, 30, true),
    })
    .unwrap();
    app.apply(Action::NewChat);
    type_form(&mut app, "Login");
    for _ in 0..4 {
        app.apply(Action::OverlayDown);
    }
    type_form(&mut app, "feature/login");
    app.apply(Action::OverlayAccept);
    // Enquanto o Git trabalha, o formulário diz o que está acontecendo.
    if matches!(app.overlay(), Overlay::Form(form) if form.is_busy()) {
        let screen = text(&render(&app, 110, 30).0);
        assert!(screen.contains("criando o worktree…"), "{screen}");
        assert!(screen.contains("aguarde"), "{screen}");
    }
    let done = events.jobs.blocking_recv().expect("resultado do Git");
    app.on_job(done);
    assert_eq!(*app.overlay(), Overlay::None);

    let (buffer, state) = render(&app, 110, 30);
    let screen = text(&buffer);
    assert!(screen.contains("Chat 02 · Login"), "{screen}");
    assert!(
        screen.contains("worktree   Branch: feature/login"),
        "{screen}"
    );
    // O cabeçalho mostra o diretório em uso: o do worktree.
    let header = region_text(&buffer, state.regions.header).remove(0);
    assert!(header.contains("feature-login"), "{header}");

    app.apply(Action::Remove);
    let screen = text(&render(&app, 110, 30).0);
    assert!(
        screen.contains("Ficam como estão: o worktree em"),
        "{screen}"
    );
    assert!(screen.contains("e as branches."), "{screen}");
}

#[test]
fn without_sessions_the_interface_invites_to_create_one() {
    let start = std::fs::canonicalize(temp_dir("view-vazia")).unwrap();
    let mut app = app_in(&start, 100, 30);
    app.apply(Action::SelectRow(0));
    app.apply(Action::Remove);
    app.apply(Action::OverlayAccept);
    assert!(app.sessions().is_empty());

    let (buffer, state) = render(&app, 100, 30);
    let screen = text(&buffer);
    for expected in [
        "nenhuma · S cria uma",
        "S  nova sessão",
        "nenhuma sessão",
        "> Selecione um chat para escrever um prompt",
    ] {
        assert!(screen.contains(expected), "faltou {expected:?}:\n{screen}");
    }
    assert!(state.row_hits.is_empty());
    // (O rodapé mostra, por alguns segundos, o aviso da remoção no lugar
    // das dicas; por isso elas não são conferidas aqui.)
    assert_no_white(&buffer, "sem sessões");

    app.apply(Action::NewSession);
    let screen = text(&render(&app, 100, 30).0);
    // Em branco, o nome é o da pasta em que o CLT foi aberto e o diretório é
    // ela: os dois campos mostram o que vai valer.
    let folder = start.file_name().unwrap().to_string_lossy().into_owned();
    let name_hint = format!("> {folder}");
    let dir_hint = "> caminho de um diretório existente".to_string();
    // O que vale em branco fica à vista; de um caminho comprido aparece o
    // fim, que é o que diz qual é a pasta.
    let default_line = screen
        .lines()
        .find(|line| line.contains("em branco: "))
        .unwrap_or_else(|| panic!("faltou o diretório padrão:\n{screen}"));
    assert!(
        default_line.contains(&format!("/{folder} ")),
        "{default_line}"
    );
    for expected in [
        "Nova sessão",
        name_hint.as_str(),
        "Diretório do projeto",
        dir_hint.as_str(),
        "~ vale como o seu diretório pessoal",
    ] {
        assert!(screen.contains(expected), "faltou {expected:?}:\n{screen}");
    }
    // O nome é o primeiro campo, e é nele que o cursor começa.
    let name = screen.find("Nome").expect("o campo do nome");
    let dir = screen.find("Diretório do projeto").unwrap();
    assert!(name < dir, "{screen}");
    let row_of = |screen: &str, what: &str| {
        screen
            .lines()
            .position(|line| line.contains(what))
            .unwrap_or_else(|| panic!("faltou {what:?}:\n{screen}")) as u16
    };
    assert_eq!(cursor_after(&app, 100, 30).1, row_of(&screen, &name_hint));

    // Enter, com o nome digitado, leva o cursor ao diretório.
    type_form(&mut app, "Loja");
    app.apply(Action::OverlayAccept);
    let screen = text(&render(&app, 100, 30).0);
    assert!(screen.contains("> Loja"), "{screen}");
    assert_eq!(cursor_after(&app, 100, 30).1, row_of(&screen, &dir_hint));
    // Outro Enter, com o diretório em branco, cria a sessão ali.
    app.apply(Action::OverlayAccept);
    assert_eq!(*app.overlay(), Overlay::None);
    let screen = text(&render(&app, 100, 30).0);
    assert!(screen.contains("Loja"), "{screen}");
    assert!(!screen.contains("nenhuma sessão"), "{screen}");
    assert_eq!(app.sessions().len(), 1);
    assert_eq!(app.sessions()[0].project_dir, start);
    assert_no_white(&render(&app, 100, 30).0, "sessão criada sem diretório");
}

// -- perfis de agentes --------------------------------------------------------

/// Nome do campo em foco no formulário de perfil aberto.
fn focused_field(app: &App) -> Option<&'static str> {
    let Overlay::Form(form) = app.overlay() else {
        return None;
    };
    form.view().lines.iter().find_map(|line| match line {
        FormLine::Row {
            label,
            focused: true,
            ..
        }
        | FormLine::Choice {
            label,
            focused: true,
            ..
        }
        | FormLine::Area {
            label,
            focused: true,
            ..
        } => Some(*label),
        _ => None,
    })
}

fn focus_field(app: &mut App, label: &str) {
    for _ in 0..20 {
        if focused_field(app) == Some(label) {
            return;
        }
        app.apply(Action::FocusNext);
    }
    panic!("o formulário não tem o campo {label}");
}

/// Cria um perfil do Codex chamado `name`, com um executável que não
/// existe (nenhum teste de desenho abre um agente de verdade).
fn add_profile(app: &mut App, name: &str, fields: &[(&str, &str)]) {
    app.apply(Action::OpenLauncher);
    app.apply(Action::ProfileNew);
    type_form(app, name);
    // Um perfil novo nasce no chat do CLT; os destes testes são do terminal.
    focus_field(app, "Interface");
    app.apply(Action::Edit(EditOp::Right));
    for (label, text) in fields {
        focus_field(app, label);
        type_form(app, text);
    }
    app.apply(Action::OverlayAccept);
    assert!(
        matches!(app.overlay(), Overlay::Launcher { .. }),
        "{:?}",
        app.overlay()
    );
}

/// Um executável que faz as vezes de CLI de agente: é o simulador.
fn sim_script() -> String {
    FakeCli::new("agente").path()
}

/// Linha da tela que contém `needle`.
fn line_with<'a>(screen: &'a str, needle: &str) -> &'a str {
    screen
        .lines()
        .find(|line| line.contains(needle))
        .unwrap_or_else(|| panic!("faltou {needle:?}:\n{screen}"))
}

/// Quantas células de `buffer` estão escritas na cor `color`.
/// O laranja do colete do mascote.
const VEST: clt::terminal::Rgb = clt::terminal::Rgb::from_hex(0xF97316);

/// Células pintadas com `color`, na frente ou no fundo.
fn painted(buffer: &Buffer, color: clt::terminal::Rgb) -> usize {
    let theme = Theme::new(ColorDepth::TrueColor);
    let wanted = theme.color(color);
    let area = buffer.area;
    (0..area.height)
        .flat_map(|y| (0..area.width).map(move |x| (x, y)))
        .filter(|&(x, y)| buffer[(x, y)].fg == wanted || buffer[(x, y)].bg == wanted)
        .count()
}

#[test]
fn the_mascot_stands_above_the_brand_when_there_is_room() {
    // Janela alta: o operário de capacete aparece inteiro acima da marca.
    let tall = app(100, 40);
    let (buffer, state) = render(&tall, 100, 40);
    assert!(painted(&buffer, VEST) >= 2, "{}", text(&buffer));
    assert!(state.regions.panel.height >= 4);
    // O lema não vai para a tela inicial: só a marca.
    assert!(!text(&buffer).contains("Contrate agentes"));
    // A marca fica ao lado dele: na linha dela há desenho antes.
    let screen = text(&buffer);
    let beside = screen
        .lines()
        .find_map(|line| line.split_once("█▀▀ █   ▀█▀"))
        .expect("a marca");
    assert!(beside.0.contains('▀'), "{screen}");
    assert_no_white(&buffer, "tela inicial com o mascote");
    // Sem altura para ele inteiro, fica só a marca.
    let low = app(100, layout::MIN_HEIGHT);
    let (buffer, _) = render(&low, 100, layout::MIN_HEIGHT);
    assert_eq!(painted(&buffer, VEST), 0, "{}", text(&buffer));
}

fn cells_in(buffer: &Buffer, color: clt::terminal::Rgb) -> usize {
    let theme = Theme::new(ColorDepth::TrueColor);
    let area = buffer.area;
    (0..area.height)
        .flat_map(|y| (0..area.width).map(move |x| (x, y)))
        .filter(|&(x, y)| buffer[(x, y)].fg == theme.color(color) && buffer[(x, y)].symbol() != " ")
        .count()
}

#[test]
fn launcher_shows_what_each_profile_asks_for() {
    let mut app = app(100, 30);
    add_profile(
        &mut app,
        "Codex Backend Developer",
        &[
            ("Modelo", "gpt-5.5"),
            ("Esforço", "high"),
            ("Executável", "/nao/existe"),
        ],
    );
    let (buffer, _) = render(&app, 100, 30);
    let screen = text(&buffer);
    for expected in [
        " Novo terminal ",
        "1 ⌘ Codex",
        "2 ✳ Claude",
        "3 ✦ Antigravity",
        "4 ⌘ Codex Backend Developer",
        "indisponível: `/nao/existe` não existe ou não é executável",
        "5 > Shell",
        "r continuar conversa · a novo perfil · e editar · d remover",
        "NOVO",
        "Enter Abrir",
    ] {
        assert!(screen.contains(expected), "faltou {expected:?}:\n{screen}");
    }
    assert_no_white(&buffer, "seletor com perfis");
    // Nenhum dos perfis reduz confirmações: nada em vermelho.
    assert!(!screen.contains("confirmações reduzidas"), "{screen}");
}

#[test]
fn launcher_scrolls_when_there_are_many_profiles() {
    let mut app = app(100, 30);
    for index in 1..=12 {
        add_profile(
            &mut app,
            &format!("Perfil {index:02}"),
            &[("Executável", "/nao/existe")],
        );
        app.apply(Action::OverlayCancel);
    }
    app.apply(Action::OpenLauncher);
    // O seletor abre no primeiro item disponível — aqui, o shell, que é o
    // último. A lista dá a volta: um passo adiante é o primeiro item.
    assert!(
        matches!(app.overlay(), Overlay::Launcher { selected } if *selected + 1 == app.launcher().len())
    );
    app.apply(Action::OverlayDown);
    // 16 itens não cabem em 24 linhas: a lista mostra o começo e diz quanto
    // ficou de fora; as teclas continuam à vista.
    let (buffer, _) = render(&app, 100, 24);
    let screen = text(&buffer);
    assert!(screen.contains("1 ⌘ Codex"), "{screen}");
    assert!(!screen.contains("Shell"), "{screen}");
    assert!(screen.contains("↓ +"), "{screen}");
    assert!(screen.contains("a novo perfil"), "{screen}");
    // Descendo até o fim, a janela acompanha o item escolhido.
    for _ in 0..app.launcher().len() {
        if matches!(app.overlay(), Overlay::Launcher { selected } if *selected + 1 == app.launcher().len())
        {
            break;
        }
        app.apply(Action::OverlayDown);
    }
    let (buffer, _) = render(&app, 100, 24);
    let screen = text(&buffer);
    assert!(screen.contains("> Shell"), "{screen}");
    assert!(screen.contains("Perfil 12"), "{screen}");
    assert!(!screen.contains("1 ⌘ Codex"), "{screen}");
    assert!(screen.contains("↑ +"), "{screen}");
}

#[test]
fn profile_form_fits_a_standard_window_with_every_field() {
    let mut app = app(80, 24);
    app.apply(Action::OpenLauncher);
    app.apply(Action::ProfileNew);

    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    let theme = Theme::new(ColorDepth::TrueColor);
    let mut state = ViewState::default();
    let mut draw = |app: &App, state: &mut ViewState| {
        terminal
            .draw(|frame| view::render(frame, app, &theme, state))
            .unwrap();
        (
            text(terminal.backend().buffer()),
            terminal.get_cursor_position().unwrap(),
        )
    };

    let (screen, cursor) = draw(&app, &mut state);
    for expected in [
        " Novo perfil de agente ",
        "Nome",
        "Provedor     OpenAI Codex CLI",
        "Modelo       padrão do CLI",
        "Esforço      padrão do CLI",
        "Role         nenhuma",
        "Instruções   o que este agente deve saber e fazer",
        "Sandbox      padrão do CLI",
        "Aprovação    padrão do CLI",
        "Argumentos   nenhum",
        "Ambiente     NOME=valor",
        "Executável   codex (no PATH)",
        "Ícone        ⌘",
        "como o perfil aparece no seletor e nas abas",
        "PERFIL",
        "Enter Salvar",
    ] {
        assert!(screen.contains(expected), "faltou {expected:?}:\n{screen}");
    }
    // O cursor fica no campo em edição, logo depois do nome dele.
    assert_eq!(state.cursor, Some(CursorShape::Beam));
    let row = screen.lines().nth(usize::from(cursor.y)).unwrap();
    let before: String = row.chars().take(usize::from(cursor.x)).collect();
    assert!(before.trim_end().ends_with("Nome"), "{row:?} / {before:?}");

    // Um campo de escolha em foco mostra as setas, e a dica diz o que o
    // valor faz.
    type_form(&mut app, "Codex Backend");
    focus_field(&mut app, "Sandbox");
    app.apply(Action::Edit(EditOp::Right));
    let (screen, _) = draw(&app, &mut state);
    assert!(screen.contains("Sandbox      ‹ read-only ›"), "{screen}");
    assert!(
        screen.contains("--sandbox · lê arquivos e executa comandos sem poder escrever"),
        "{screen}"
    );
    assert_eq!(
        state.cursor, None,
        "campos de escolha não têm cursor de texto"
    );

    // As instruções têm várias linhas e o cursor as acompanha.
    focus_field(&mut app, "Instruções");
    type_form(&mut app, "primeira linha");
    app.apply(Action::Edit(EditOp::Newline));
    type_form(&mut app, "segunda");
    let (screen, cursor) = draw(&app, &mut state);
    assert!(screen.contains("Instruções   primeira linha"), "{screen}");
    let second = line_with(&screen, "segunda");
    assert!(!second.contains("Instruções"), "{second:?}");
    let row = screen.lines().nth(usize::from(cursor.y)).unwrap();
    let before: String = row.chars().take(usize::from(cursor.x)).collect();
    assert!(before.ends_with("segunda"), "{row:?} / {before:?}");
    assert!(
        screen.contains("mensagem de desenvolvedor · Alt+Enter: nova linha"),
        "{screen}"
    );
}

#[test]
fn long_instructions_scroll_inside_their_field() {
    let mut app = app(100, 30);
    app.apply(Action::OpenLauncher);
    app.apply(Action::ProfileNew);
    type_form(&mut app, "Longo");
    focus_field(&mut app, "Instruções");
    for index in 1..=9 {
        type_form(&mut app, &format!("linha {index}"));
        if index < 9 {
            app.apply(Action::Edit(EditOp::Newline));
        }
    }
    // Uma linha maior que o campo quebra dentro dele.
    app.apply(Action::Edit(EditOp::Newline));
    type_form(&mut app, &"palavra ".repeat(12));

    let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
    let theme = Theme::new(ColorDepth::TrueColor);
    let mut state = ViewState::default();
    terminal
        .draw(|frame| view::render(frame, &app, &theme, &mut state))
        .unwrap();
    let screen = text(terminal.backend().buffer());
    // Com foco, o fim (onde está o cursor) fica à vista; o começo, não.
    assert!(!screen.contains("linha 1 "), "{screen}");
    assert!(screen.contains("linha 9"), "{screen}");
    let cursor = terminal.get_cursor_position().unwrap();
    let row = screen.lines().nth(usize::from(cursor.y)).unwrap();
    assert!(row.contains("palavra"), "{row:?}");
    // Nenhuma linha do campo passa da borda da janela.
    for line in screen.lines().filter(|line| line.contains("palavra")) {
        // (À direita da janela pode aparecer a caixa do prompt, por trás.)
        let line = line.trim_end_matches([' ', '─', '╮', '╯']);
        assert!(line.ends_with('│'), "{line:?}");
    }

    // Sem foco, o campo mostra o começo e diz quanto ficou de fora.
    app.apply(Action::FocusNext);
    terminal
        .draw(|frame| view::render(frame, &app, &theme, &mut state))
        .unwrap();
    let screen = text(terminal.backend().buffer());
    assert!(screen.contains("Instruções   linha 1"), "{screen}");
    assert!(screen.contains("linhas"), "{screen}");
    assert!(!screen.contains("linha 9"), "{screen}");
}

#[test]
fn profile_form_scrolls_in_short_windows_and_keeps_its_footer() {
    let mut app = app(80, 24);
    app.apply(Action::OpenLauncher);
    app.apply(Action::ProfileNew);
    type_form(&mut app, "Baixo");
    let (width, height) = (80, layout::MIN_HEIGHT.max(12));

    let (buffer, state) = render(&app, width, height);
    let screen = text(&buffer);
    assert!(screen.contains("Nome         Baixo"), "{screen}");
    assert!(
        !screen.contains("Ícone"),
        "o fim do formulário não cabe:\n{screen}"
    );
    assert!(
        screen.contains("como o perfil aparece"),
        "a dica fica:\n{screen}"
    );
    assert_eq!(state.cursor, Some(CursorShape::Beam));

    // Levar o foco ao último campo rola o conteúdo até ele.
    focus_field(&mut app, "Ícone");
    let (buffer, state) = render(&app, width, height);
    let screen = text(&buffer);
    assert!(screen.contains("Ícone"), "{screen}");
    assert!(!screen.contains("Nome         Baixo"), "{screen}");
    assert!(screen.contains("um caractere"), "{screen}");
    assert_eq!(state.cursor, Some(CursorShape::Beam));
    assert_no_white(&buffer, "perfil em janela baixa");
}

#[test]
fn options_that_reduce_confirmations_are_shown_in_red() {
    let mut app = app(100, 30);
    app.apply(Action::OpenLauncher);
    app.apply(Action::ProfileNew);
    type_form(&mut app, "Codex Solto");
    focus_field(&mut app, "Interface");
    app.apply(Action::Edit(EditOp::Right));
    focus_field(&mut app, "Executável");
    type_form(&mut app, &sim_script());
    let (buffer, _) = render(&app, 100, 30);
    assert_eq!(cells_in(&buffer, theme::RED), 0, "nada a alertar ainda");

    focus_field(&mut app, "Aprovação");
    app.apply(Action::Edit(EditOp::Left));
    let (buffer, _) = render(&app, 100, 30);
    let screen = text(&buffer);
    assert!(screen.contains("Aprovação    ‹ never ›"), "{screen}");
    assert!(
        screen.contains("reduz confirmações: --ask-for-approval never"),
        "{screen}"
    );
    let red = |text: &str| text.chars().filter(|c| *c != ' ').count();
    assert!(
        cells_in(&buffer, theme::RED)
            >= red("never") + red("reduz confirmações: --ask-for-approval never")
    );

    // Salvar pede um "sim" que diz o que está sendo aceito.
    app.apply(Action::OverlayAccept);
    let (buffer, _) = render(&app, 100, 30);
    let screen = text(&buffer);
    for expected in [
        " Salvar perfil ",
        "O perfil \"Codex Solto\" reduz as confirmações do agente:",
        "· --ask-for-approval never",
        "Com ele, o agente pode agir sem perguntar a você. Salvar assim?",
        "s confirmar",
    ] {
        assert!(screen.contains(expected), "faltou {expected:?}:\n{screen}");
    }

    // Salvo, o seletor marca o perfil…
    app.apply(Action::OverlayAccept);
    let (buffer, _) = render(&app, 100, 30);
    let screen = text(&buffer);
    let row = line_with(&screen, "Codex Solto");
    assert!(row.contains("confirmações reduzidas"), "{row:?}");
    assert!(cells_in(&buffer, theme::RED) >= red("confirmações reduzidas"));

    // …e a barra de contexto da aba aberta com ele também.
    app.apply(Action::OverlayAccept);
    wait_for_text(app.active_terminal().unwrap(), "sim>");
    let (buffer, state) = render(&app, 160, 30);
    let context = region_text(&buffer, state.regions.context).join("");
    assert!(context.contains("⌘ Codex Solto"), "{context}");
    assert!(context.contains("Confirmações: reduzidas"), "{context}");
    assert!(cells_in(&buffer, theme::RED) >= red("reduzidas"));
}

#[test]
fn context_bar_shows_what_the_profile_asked_for() {
    let mut app = app(160, 30);
    add_profile(
        &mut app,
        "Claude Architect",
        &[
            ("Modelo", "modelo-x"),
            ("Role", "Arquiteto"),
            ("Executável", &sim_script()),
        ],
    );
    app.apply(Action::OverlayAccept);
    wait_for_text(app.active_terminal().unwrap(), "sim>");
    let (buffer, state) = render(&app, 200, 30);
    let context = region_text(&buffer, state.regions.context).join("");
    // O modelo é o pedido pelo perfil, e diz isso; o que não foi pedido nem
    // tem fonte continua N/D.
    assert!(
        context.contains("Modelo: modelo-x (perfil)   Esforço: N/D   Contexto: N/D   Tokens: N/D"),
        "{context}"
    );
    assert!(context.contains("Role: Arquiteto"), "{context}");
    assert!(!context.contains("Confirmações"), "{context}");
    // A aba leva o nome do perfil.
    let tabs = region_text(&buffer, state.regions.tabs).join("");
    assert!(tabs.contains("⌘ Claude Architect"), "{tabs}");

    // Em uma janela estreita, o papel sai antes do modelo.
    let (buffer, state) = render(&app, 90, 30);
    let context = region_text(&buffer, state.regions.context).join("");
    assert!(context.contains("Processo: em execução"), "{context}");
    assert!(!context.contains("Role"), "{context}");
}

#[test]
fn removing_a_profile_says_what_stays() {
    let mut app = app(100, 30);
    add_profile(&mut app, "Codex Dev", &[("Executável", &sim_script())]);
    app.apply(Action::OverlayAccept);
    wait_for_text(app.active_terminal().unwrap(), "sim>");
    app.apply(Action::FocusNavigation);
    app.apply(Action::OpenLauncher);
    for _ in 0..app.launcher().len() {
        if matches!(app.overlay(), Overlay::Launcher { selected } if app.launcher()[*selected].label == "Codex Dev")
        {
            break;
        }
        app.apply(Action::OverlayDown);
    }
    app.apply(Action::ProfileRemove);
    let (buffer, _) = render(&app, 100, 30);
    let screen = text(&buffer);
    for expected in [
        " Remover perfil ",
        "Remover o perfil \"Codex Dev\"?",
        "A aba aberta com ele continua em execução.",
        "Nada muda no CLI: conversas e configurações dele ficam como estão.",
    ] {
        assert!(screen.contains(expected), "faltou {expected:?}:\n{screen}");
    }
}

#[test]
fn a_long_profile_name_is_cut_in_the_tab_instead_of_hiding_it() {
    for name in [
        "Um perfil com um nome realmente muito comprido para a barra",
        "非常に長いプロファイル名をここに書いておきますよろしくお願いします",
    ] {
        let mut app = app(80, 24);
        add_profile(&mut app, name, &[("Executável", &sim_script())]);
        app.apply(Action::OverlayAccept);
        wait_for_text(app.active_terminal().unwrap(), "sim>");
        // Uma segunda aba, para a barra ter de escolher o que mostrar.
        open_agent(&mut app);
        app.apply(Action::FocusNavigation);
        app.apply(Action::PrevTab);

        for width in [80, 60, 40, layout::MIN_WIDTH] {
            let (buffer, state) = render(&app, width, 24);
            let tabs = region_text(&buffer, state.regions.tabs).join("");
            let active = app.active_index();
            assert!(
                state.tab_hits.iter().any(|hit| hit.index == active),
                "a aba ativa sumiu em {width} colunas: {tabs:?}"
            );
            assert!(tabs.contains('…'), "{width}: {tabs:?}");
            assert!(tabs.contains('⌘'), "{width}: {tabs:?}");
        }

        // Uma segunda instância do mesmo perfil: o número que a distingue
        // sobrevive ao corte.
        app.apply(Action::OpenLauncher);
        for _ in 0..app.launcher().len() {
            if matches!(app.overlay(), Overlay::Launcher { selected } if app.launcher()[*selected].label == name)
            {
                break;
            }
            app.apply(Action::OverlayDown);
        }
        app.apply(Action::OverlayAccept);
        let (buffer, state) = render(&app, 80, 24);
        let tabs = region_text(&buffer, state.regions.tabs).join("");
        assert!(tabs.contains("… 2"), "{tabs:?}");
    }
}

#[test]
fn the_instructions_field_keeps_its_cursor_in_tiny_windows() {
    let mut app = app(80, 24);
    app.apply(Action::OpenLauncher);
    app.apply(Action::ProfileNew);
    type_form(&mut app, "Miúdo");
    focus_field(&mut app, "Instruções");
    for index in 1..=6 {
        type_form(&mut app, &format!("linha {index}"));
        if index < 6 {
            app.apply(Action::Edit(EditOp::Newline));
        }
    }
    // Em qualquer tamanho o cursor fica à vista, na linha em edição.
    for (width, height) in [(80, 24), (40, 12), (30, 11), (24, 10)] {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        let theme = Theme::new(ColorDepth::TrueColor);
        let mut state = ViewState::default();
        terminal
            .draw(|frame| view::render(frame, &app, &theme, &mut state))
            .unwrap();
        let screen = text(terminal.backend().buffer());
        assert_eq!(
            state.cursor,
            Some(CursorShape::Beam),
            "{width}×{height}:\n{screen}"
        );
        // Nas janelas estreitas a última linha quebra ("linha" / "6"); o
        // cursor fica logo depois do fim do texto.
        let cursor = terminal.get_cursor_position().unwrap();
        let row = screen.lines().nth(usize::from(cursor.y)).unwrap();
        let before: String = row.chars().take(usize::from(cursor.x)).collect();
        assert!(before.ends_with('6'), "{width}×{height}: {row:?}\n{screen}");
    }
}

#[test]
fn the_hidden_lines_mark_never_breaks_a_wide_character() {
    let mut app = app(100, 30);
    app.apply(Action::OpenLauncher);
    app.apply(Action::ProfileNew);
    type_form(&mut app, "Largo");
    focus_field(&mut app, "Instruções");
    // Linhas cheias de caracteres de duas colunas, mais do que o campo mostra.
    for index in 0..7 {
        type_form(&mut app, &"漢".repeat(30));
        if index < 6 {
            app.apply(Action::Edit(EditOp::Newline));
        }
    }
    app.apply(Action::FocusNext);
    for (width, height) in [(100, 30), (60, 20), (40, 16)] {
        let (buffer, _) = render(&app, width, height);
        let screen = text(&buffer);
        let line = line_with(&screen, "linhas");
        // A marca aparece inteira, separada do texto.
        // (À direita da janela pode aparecer a caixa do prompt, por trás.)
        let mark = line.trim_end_matches(['│', ' ', '─', '╮', '╯']);
        let count: String = mark
            .rsplit('+')
            .next()
            .unwrap_or("")
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        assert!(mark.contains(" +"), "{width}×{height}: {line:?}");
        assert!(!count.is_empty(), "{width}×{height}: {line:?}");
        assert!(mark.ends_with("linhas"), "{width}×{height}: {line:?}");
    }
}

// -- comandos --------------------------------------------------------------------

/// Abre a biblioteca de comandos e digita `text` depois da barra.
fn open_commands(app: &mut App, text: &str) {
    app.apply(Action::FocusNavigation);
    assert!(app.apply(Action::OpenCommands));
    type_form(app, text);
}

/// Abre a biblioteca, digita o comando e confirma com Enter.
fn run_command(app: &mut App, line: &str) {
    open_commands(app, line.strip_prefix('/').expect("comandos começam com /"));
    app.apply(Action::OverlayAccept);
}

/// Onde o cursor do terminal hospedeiro ficou depois de desenhar.
fn cursor_after(app: &App, width: u16, height: u16) -> (u16, u16) {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    let theme = Theme::new(ColorDepth::TrueColor);
    let mut state = ViewState::default();
    terminal
        .draw(|frame| view::render(frame, app, &theme, &mut state))
        .unwrap();
    assert_eq!(state.cursor, Some(CursorShape::Beam));
    let position = terminal.get_cursor_position().unwrap();
    (position.x, position.y)
}

#[test]
fn command_library_fits_a_standard_window() {
    let mut app = app(80, 24);
    open_commands(&mut app, "");
    let (buffer, state) = render(&app, 80, 24);
    let screen = text(&buffer);
    for expected in [
        "╭ Comandos ",
        "│  /                ",
        "/help [comando]           Lista os comandos ou detalha um",
        "/create-session [nome]    Cria uma sessão para um projeto",
        "/rename-session [nome]    Renomeia a sessão selecionada",
        "/create-chat [nome]       Cria um chat na sessão selecionada",
        "/rename-chat [nome]       Renomeia o chat selecionado",
        "/new-conversation [nome]  Cria uma conversa fora das sessões",
        "↓ +25",
        // O pé acompanha a opção marcada: a sintaxe e o que o comando faz.
        "│  /help [comando]   ",
        "│  Lista os comandos ou detalha um.",
        " COMANDOS  ↑↓ Escolher   Tab Completar   Enter Executar   Esc Fechar",
    ] {
        assert!(screen.contains(expected), "faltou {expected:?}:\n{screen}");
    }
    // Dez opções de cada vez; as demais aparecem ao descer.
    assert!(!screen.contains("/add-agent"), "{screen}");
    assert_eq!(state.cursor, Some(CursorShape::Beam));
    assert_no_white(&buffer, "biblioteca de comandos");

    // O cursor fica logo depois da barra, na linha de comando.
    let line = screen
        .lines()
        .position(|line| line.contains("│  /   "))
        .expect("linha de comando") as u16;
    let column = line_with(&screen, "│  /   ")
        .chars()
        .position(|c| c == '/')
        .unwrap() as u16;
    assert_eq!(cursor_after(&app, 80, 24), (column + 1, line));

    // A lista acompanha a opção marcada.
    for _ in 0..21 {
        app.apply(Action::OverlayDown);
    }
    let screen = text(&render(&app, 80, 24).0);
    assert!(screen.contains("/create-terminal"), "{screen}");
    assert!(screen.contains("↑ +12 · ↓ +13"), "{screen}");
    assert!(
        screen.contains("│  Abre um shell no chat selecionado."),
        "{screen}"
    );
    assert!(!screen.contains("/help [comando]"), "{screen}");
}

#[test]
fn command_library_tells_apart_what_cannot_run_now() {
    let theme = Theme::new(ColorDepth::TrueColor);
    let mut app = app(100, 30);
    // Com a sessão selecionada, e não um chat.
    app.apply(Action::SelectRow(0));
    open_commands(&mut app, "");
    let (buffer, _) = render(&app, 100, 30);
    let screen = text(&buffer);
    let fg_of = |needle: &str| {
        let (y, line) = screen
            .lines()
            .enumerate()
            .find(|(_, line)| line.contains(needle))
            .unwrap_or_else(|| panic!("faltou {needle:?}:\n{screen}"));
        let x = line.chars().position(|c| c == '/').unwrap();
        buffer[(x as u16, y as u16)].fg
    };
    // Um comando que pode ser usado agora vem na cor de destaque; um que
    // pede outra seleção (não há chat selecionado), apagado.
    assert_eq!(fg_of("/create-chat [nome]"), theme.color(theme::BLUE));
    assert_eq!(fg_of("/rename-chat [nome]"), theme.color(theme::TEXT_DIM));
    // A opção marcada tem o fundo de seleção.
    let selected = screen
        .lines()
        .position(|line| line.contains("/help [comando]  "))
        .unwrap() as u16;
    let x = line_with(&screen, "/help [comando]  ")
        .chars()
        .position(|c| c == '/')
        .unwrap() as u16;
    assert_eq!(buffer[(x, selected)].bg, theme.color(theme::SELECTED));

    // O que se digita filtra a lista.
    type_form(&mut app, "memo");
    let (buffer, _) = render(&app, 100, 30);
    let screen = text(&buffer);
    assert!(
        screen.contains("/memory [ação] [texto]  Memória compartilhada do projeto"),
        "{screen}"
    );
    // Um comando recusado deixa a janela aberta, com o motivo em vermelho.
    type_form(&mut app, "ry cite 3");
    app.apply(Action::OverlayAccept);
    let (buffer, _) = render(&app, 100, 30);
    let screen = text(&buffer);
    let needle = "não há resultados: faça uma busca com /memory search <termos>";
    let y = screen
        .lines()
        .position(|line| line.contains(needle))
        .expect("o motivo") as u16;
    let x = line_with(&screen, needle)
        .chars()
        .position(|c| c == 'n')
        .unwrap() as u16;
    assert_eq!(buffer[(x, y)].fg, theme.color(theme::RED));
    assert_no_white(&buffer, "biblioteca com recusa");

    // Um argumento de texto livre não tem lista: a janela diz onde digitar.
    app.apply(Action::OverlayCancel);
    open_commands(&mut app, "create-session ");
    let (buffer, _) = render(&app, 100, 30);
    let screen = text(&buffer);
    assert!(
        screen.contains("│  Escreva o nome aqui, depois do comando, e tecle Enter."),
        "{screen}"
    );
    assert!(
        screen.contains("│  nome: nome da sessão; o diretório do projeto é pedido em seguida."),
        "{screen}"
    );
    type_form(&mut app, "Scalare");
    let screen = text(&render(&app, 100, 30).0);
    assert!(
        screen.contains("│  Tecle Enter para confirmar."),
        "{screen}"
    );
    assert_no_white(&buffer, "biblioteca à espera de um nome");

    // Os argumentos são completados com o que existe, e explicados no pé.
    app.apply(Action::OverlayCancel);
    app.apply(Action::SelectRow(1));
    open_commands(&mut app, "add-agent c");
    let (buffer, _) = render(&app, 100, 30);
    let screen = text(&buffer);
    assert!(screen.contains("Codex   OpenAI Codex CLI"), "{screen}");
    assert!(screen.contains("Claude  Anthropic Claude Code"), "{screen}");
    assert!(screen.contains("│  /add-agent [perfil]"), "{screen}");
    assert!(
        screen.contains("│  perfil: perfil a abrir; sem ele, mostra o seletor."),
        "{screen}"
    );
    assert_no_white(&buffer, "biblioteca com argumentos");
}

#[test]
fn command_library_keeps_its_line_and_cursor_in_small_windows() {
    for (width, height) in [(24, 10), (30, 11), (40, 10), (60, 12), (80, 14), (120, 40)] {
        let mut app = app(width, height);
        open_commands(&mut app, "create-chat ");
        // Um nome maior que qualquer janela, com caracteres largos.
        type_form(&mut app, &"Reunião 日本語 ".repeat(12));
        let (buffer, state) = render(&app, width, height);
        let screen = text(&buffer);
        let context = format!("{width}x{height}:\n{screen}");
        assert_eq!(state.cursor, Some(CursorShape::Beam), "{context}");
        // O que ficou para trás é indicado, e o cursor fica dentro da janela.
        assert!(screen.contains('…'), "{context}");
        let (x, y) = cursor_after(&app, width, height);
        assert!(x < width && y < height, "{context}");
        let row: String = (0..width).map(|x| buffer[(x, y)].symbol()).collect();
        // (Um caractere largo ocupa duas células; a segunda fica vazia.)
        assert!(
            row.replace(' ', "").contains("日本語"),
            "o fim do texto fica à vista: {row:?}"
        );
        assert_no_white(&buffer, &context);

        // O pé continua dizendo o que está sendo digitado.
        assert!(screen.contains("/create-chat"), "{context}");
        app.apply(Action::OverlayCancel);

        // A lista encolhe com a janela, sem esconder a linha de comando.
        open_commands(&mut app, "");
        let (buffer, _) = render(&app, width, height);
        let screen = text(&buffer);
        assert!(screen.contains("/help"), "{width}x{height}:\n{screen}");
        assert_no_white(&buffer, "biblioteca em janela pequena");
    }
}

#[test]
fn information_window_lists_the_commands_and_scrolls() {
    let theme = Theme::new(ColorDepth::TrueColor);
    let mut app = app(80, 24);
    run_command(&mut app, "/help");
    let (buffer, state) = render(&app, 80, 24);
    let screen = text(&buffer);
    for expected in [
        "╭ Comandos ",
        "/help [comando]            Lista os comandos ou detalha um",
        "/remove-session [sessão]   Remove uma sessão e os chats dela",
        " CONSULTA  ↑↓ PgUp PgDn Rolar   Esc Fechar",
        "↓ +",
    ] {
        assert!(screen.contains(expected), "faltou {expected:?}:\n{screen}");
    }
    assert!(state.cursor.is_none(), "não há o que editar aqui");
    assert_no_white(&buffer, "lista de comandos");
    // Os comandos que pedem outra seleção vêm apagados.
    app.apply(Action::Scroll(ScrollTarget::Bottom));
    let (buffer, _) = render(&app, 80, 24);
    let screen = text(&buffer);
    for expected in [
        "/clear                     Limpa o contexto do agente",
        "/settings [chave] [valor]  Mostra ou muda as configurações do CLT",
        "/quit                      Sai do CLT",
        "//texto envia /texto ao agente (os comandos do próprio CLI).",
        "↑ +",
    ] {
        assert!(screen.contains(expected), "faltou {expected:?}:\n{screen}");
    }
    assert!(!screen.contains("↓ +"), "chegou ao fim: {screen}");
    let y = screen
        .lines()
        .position(|line| line.contains("/clear  "))
        .unwrap() as u16;
    let x = line_with(&screen, "/clear  ")
        .chars()
        .position(|c| c == '/')
        .unwrap() as u16;
    assert_eq!(buffer[(x, y)].fg, theme.color(theme::TEXT_DIM));
    let y = screen
        .lines()
        .position(|line| line.contains("/quit  "))
        .unwrap() as u16;
    assert_eq!(buffer[(x, y)].fg, theme.color(theme::BLUE));
    app.apply(Action::OverlayCancel);

    // O detalhe de um comando cabe inteiro, sem indicação de rolagem.
    run_command(&mut app, "/help stop-agent");
    let (buffer, _) = render(&app, 80, 24);
    let screen = text(&buffer);
    for expected in [
        "╭ /stop-agent ",
        "│  /stop-agent [aba]",
        "│  Encerra o agente de uma aba.",
        "aba       posição da aba; sem ela, a ativa",
        "contexto  requer uma aba aberta no chat selecionado",
        "O processo é encerrado e a aba fica aberta, com o que já estava na tela.",
    ] {
        assert!(screen.contains(expected), "faltou {expected:?}:\n{screen}");
    }
    assert!(!screen.contains("↓ +"), "{screen}");
    assert_no_white(&buffer, "detalhe de um comando");
    app.apply(Action::OverlayCancel);

    // Em qualquer tamanho de janela, rolar até o fim mostra a última linha.
    for (width, height) in [(24, 10), (40, 10), (60, 16), (100, 30), (160, 50)] {
        let mut app = app_sized(width, height);
        run_command(&mut app, "/help");
        app.apply(Action::Scroll(ScrollTarget::Bottom));
        let (buffer, _) = render(&app, width, height);
        let screen = text(&buffer);
        assert!(screen.contains("Apagados: "), "{width}x{height}:\n{screen}");
        app.apply(Action::Scroll(ScrollTarget::Top));
        let screen = text(&render(&app, width, height).0);
        assert!(screen.contains("/help"), "{width}x{height}:\n{screen}");
        assert_no_white(&buffer, "lista de comandos em janela pequena");
    }
}

#[test]
fn stopping_an_agent_says_that_the_tab_stays() {
    let mut app = app(100, 34);
    add_profile(&mut app, "Codex Dev", &[("Executável", &sim_script())]);
    run_command(&mut app, "/add-agent Codex Dev");
    wait_for_text(app.active_terminal().unwrap(), "sim>");
    run_command(&mut app, "/stop-agent");
    let id = app.tabs()[0].terminal;
    assert_eq!(*app.overlay(), Overlay::Confirm(Confirm::StopAgent(id)));
    let (buffer, _) = render(&app, 100, 34);
    let screen = text(&buffer);
    for expected in [
        "╭ Encerrar agente ",
        "O processo de Codex Dev será encerrado.",
        "A aba fica aberta, com o que já está na tela.",
        " CONFIRMAR ",
    ] {
        assert!(screen.contains(expected), "faltou {expected:?}:\n{screen}");
    }
    assert_no_white(&buffer, "encerrar agente");

    // A lista de agentes, com o agente aberto e os perfis.
    app.apply(Action::OverlayCancel);
    run_command(&mut app, "/list-agents");
    let (buffer, _) = render(&app, 100, 34);
    let screen = text(&buffer);
    for expected in [
        "╭ Agentes ",
        "Agentes abertos",
        "chat 01 · Novo chat · em execução · estado N/D",
        "Indicadores de estado",
        "▲ laranja, piscando  aguardando aprovação",
        "O estado vem do que o agente informa; sem isso, fica N/D.",
        "Perfis",
        "indisponível: `codex` não encontrado no PATH",
    ] {
        assert!(screen.contains(expected), "faltou {expected:?}:\n{screen}");
    }
    assert_no_white(&buffer, "lista de agentes");
}

#[test]
fn the_slash_is_announced_where_it_works() {
    // No rodapé da navegação, quando há espaço, e na área de entrada.
    let mut app = app(140, 30);
    open_agent(&mut app);
    app.apply(Action::FocusNavigation);
    let screen = text(&render(&app, 140, 30).0);
    assert!(
        line_with(&screen, " NAVEGAÇÃO ").contains("/ Comandos"),
        "{screen}"
    );
    assert!(
        screen.contains("> Tecle i para escrever um prompt · / abre os comandos"),
        "{screen}"
    );
    app.apply(Action::FocusInput);
    let screen = text(&render(&app, 140, 30).0);
    assert!(
        line_with(&screen, " ENTRADA ").contains("/ Comandos"),
        "{screen}"
    );

    // As teclas chegam à biblioteca como texto e comandos de edição.
    use crossterm::event::{KeyCode, KeyEvent};
    let state = ViewState::default();
    let press = |app: &App, code| {
        map_event(
            Event::Key(KeyEvent::new(code, KeyModifiers::NONE)),
            app,
            &state,
        )
    };
    app.apply(Action::FocusNavigation);
    assert_eq!(press(&app, KeyCode::Char('/')), Some(Action::OpenCommands));
    app.apply(Action::OpenCommands);
    assert_eq!(
        press(&app, KeyCode::Char('q')),
        Some(Action::Edit(EditOp::Insert("q".into())))
    );
    assert_eq!(press(&app, KeyCode::Tab), Some(Action::Complete));
    assert_eq!(press(&app, KeyCode::Enter), Some(Action::OverlayAccept));
    assert_eq!(
        map_event(Event::Paste("help\nquit".into()), &app, &state),
        Some(Action::Edit(EditOp::Insert("help\nquit".into())))
    );
    // Na janela de leitura, as teclas rolam ou fecham; o resto não faz nada.
    app.apply(Action::OverlayCancel);
    run_command(&mut app, "/help");
    assert_eq!(press(&app, KeyCode::Down), Some(Action::OverlayDown));
    assert_eq!(
        press(&app, KeyCode::PageDown),
        Some(Action::Scroll(ScrollTarget::PageDown))
    );
    assert_eq!(press(&app, KeyCode::Char('q')), Some(Action::OverlayCancel));
    assert_eq!(press(&app, KeyCode::Char('x')), None);
    assert_eq!(map_event(Event::Paste("texto".into()), &app, &state), None);
}

// -- estados e notificações ------------------------------------------------------

/// Desenha com a fase do pisca-pisca fixa: `true` aceso, `false` apagado.
fn render_phase(app: &App, width: u16, height: u16, on: bool) -> (Buffer, ViewState) {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    let theme = Theme::new(ColorDepth::TrueColor);
    let mut state = ViewState::default();
    state.blink.fixed = Some(on);
    terminal
        .draw(|frame| view::render(frame, app, &theme, &mut state))
        .unwrap();
    (terminal.backend().buffer().clone(), state)
}

/// Estado da aba ativa.
fn active_state(app: &App) -> AgentState {
    app.tab_state(app.active_tab().expect("aba ativa"))
}

fn wait_state(app: &App, state: AgentState) {
    wait_until(&format!("estado {state:?}"), || active_state(app) == state);
}

/// Escreve uma linha para o programa da aba ativa.
fn tell(app: &App, line: &str) {
    app.active_terminal()
        .expect("aba ativa")
        .write_bytes(format!("{line}\r").into_bytes())
        .expect("escrever no simulador");
}

/// Abre, em uma aba comum, um programa que informa o próprio estado.
fn open_reporting(app: &mut App) {
    app.open_command(&sim_command("agent --status")).unwrap();
    wait_for_text(app.active_terminal().unwrap(), "sim>");
    wait_state(app, AgentState::Idle);
}

/// O indicador de estado do chat da linha `row` da barra lateral e o da
/// primeira aba: símbolo e cor de cada um.
fn indicators(buffer: &Buffer, state: &ViewState, row: u16) -> [(String, Color); 2] {
    let (sidebar, tabs) = (state.regions.sidebar, state.regions.tabs);
    let cell = |x: u16, y: u16| (buffer[(x, y)].symbol().to_string(), buffer[(x, y)].fg);
    [
        cell(sidebar.x + 1, sidebar.y + row),
        cell(tabs.x + 3, tabs.y),
    ]
}

#[test]
fn each_state_has_its_own_indicator_in_the_sidebar_and_in_the_tab() {
    let theme = Theme::new(ColorDepth::TrueColor);
    let mut app = app(100, 30);
    open_reporting(&mut app);
    app.apply(Action::FocusNavigation);
    // A linha 2 da barra lateral é a do chat 01 (a 1 é a da sessão).
    let both = |app: &App, on: bool, context: &str| {
        let (buffer, state) = render_phase(app, 100, 30, on);
        assert_no_white(&buffer, context);
        let [chat, tab] = indicators(&buffer, &state, 2);
        assert_eq!(chat.0, tab.0, "{context}: a marca do chat e a da aba");
        (chat.0, chat.1, tab.1)
    };
    let fixed = |app: &App, context: &str| {
        let lit = both(app, true, context);
        assert_eq!(lit, both(app, false, context), "{context} não pisca");
        (lit.0, lit.1)
    };
    let color = |rgb| theme.color(rgb);

    // Ocioso: ponto cinza, fixo.
    assert_eq!(fixed(&app, "ocioso"), ("●".into(), color(theme::TEXT_DIM)));

    // Trabalhando: ponto verde que pisca — cheio e vazado, sempre verde.
    tell(&app, "/work");
    wait_state(&app, AgentState::Working);
    let green = color(theme::GREEN);
    assert_eq!(both(&app, true, "trabalhando"), ("●".into(), green, green));
    assert_eq!(both(&app, false, "trabalhando"), ("○".into(), green, green));

    // Concluído: ponto laranja, fixo.
    tell(&app, "");
    wait_state(&app, AgentState::Completed);
    assert_eq!(fixed(&app, "concluído"), ("●".into(), color(theme::ORANGE)));

    // Aguardando aprovação: a linha do chat e a aba piscam em âmbar.
    tell(&app, "/approve");
    wait_state(&app, AgentState::AwaitingApproval);
    for (on, context) in [(true, "aprovação, aceso"), (false, "aprovação, apagado")] {
        let (buffer, state) = render_phase(&app, 100, 30, on);
        assert_no_white(&buffer, context);
        let [chat, tab] = indicators(&buffer, &state, 2);
        assert_eq!((chat.0.as_str(), tab.0.as_str()), ("▲", "▲"), "{context}");
        let sidebar = state.regions.sidebar;
        let row = sidebar.y + 2;
        let name = region_text(&buffer, sidebar)[2].clone();
        assert!(name.contains("01 Novo chat"), "{name:?}");
        if on {
            // Aceso: a linha inteira em âmbar, com o texto escuro por cima.
            for x in sidebar.x..sidebar.x + sidebar.width {
                assert_eq!(buffer[(x, row)].bg, color(theme::ORANGE), "coluna {x}");
                assert_eq!(buffer[(x, row)].fg, color(theme::BG), "coluna {x}");
            }
            assert_eq!(tab.1, color(theme::BG));
            let tabs = state.regions.tabs;
            assert_eq!(buffer[(tabs.x + 1, tabs.y)].bg, color(theme::ORANGE));
        } else {
            // Apagado: o fundo de sempre, e a marca e o nome em âmbar — a
            // linha continua dizendo o que é.
            assert_eq!(chat.1, color(theme::ORANGE));
            assert_eq!(tab.1, color(theme::ORANGE));
            assert_eq!(
                buffer[(sidebar.x + 1, row)].bg,
                color(theme::SELECTED),
                "o chat selecionado"
            );
            let at = sidebar.x + name.chars().position(|ch| ch == 'N').unwrap() as u16;
            assert_eq!(buffer[(at, row)].fg, color(theme::ORANGE));
        }
    }

    // Aguardando resposta: outra marca, o mesmo alerta.
    tell(&app, "n");
    wait_state(&app, AgentState::Completed);
    tell(&app, "/ask");
    wait_state(&app, AgentState::AwaitingInput);
    let (mark, _, _) = both(&app, false, "resposta");
    assert_eq!(mark, "?");

    // Erro informado: ponto vermelho, fixo.
    tell(&app, "main");
    wait_state(&app, AgentState::Completed);
    tell(&app, "/fail");
    wait_state(&app, AgentState::Error);
    assert_eq!(fixed(&app, "erro"), ("●".into(), color(theme::RED)));

    // Encerrado: quadrado cinza, fixo.
    tell(&app, "/exit");
    wait_state(&app, AgentState::Stopped);
    assert_eq!(
        fixed(&app, "encerrado"),
        ("■".into(), color(theme::TEXT_DIM))
    );
}

#[test]
fn a_program_that_reports_nothing_keeps_the_plain_running_mark() {
    // Em execução, com a tela mudando, sem informar estado: ponto azul fixo.
    // Nada pisca, e nenhum quadro é agendado por causa dele.
    let theme = Theme::new(ColorDepth::TrueColor);
    let mut app = app(100, 30);
    open_agent(&mut app);
    tell(&app, "um prompt");
    wait_for_text(app.active_terminal().unwrap(), "resposta: UM PROMPT");
    assert_eq!(active_state(&app), AgentState::Unknown);
    for on in [true, false] {
        let (buffer, state) = render_phase(&app, 100, 30, on);
        let [chat, tab] = indicators(&buffer, &state, 2);
        assert_eq!(chat, ("●".to_string(), theme.color(theme::BLUE)));
        assert_eq!(tab, ("●".to_string(), theme.color(theme::BLUE)));
    }
    let (_, state) = render(&app, 100, 30);
    assert!(state.wake_at.is_none());
}

#[test]
fn the_context_bar_names_the_state_and_never_guesses_it() {
    let theme = Theme::new(ColorDepth::TrueColor);
    let context = |app: &App| {
        let (buffer, state) = render(app, 160, 30);
        region_text(&buffer, state.regions.context).join("")
    };
    // Cor do primeiro caractere do valor que vem depois de `label`.
    let value_color = |app: &App, label: &str| {
        let (buffer, state) = render(app, 160, 30);
        let region = state.regions.context;
        let line = region_text(&buffer, region).join("");
        let at = line.find(label).expect("campo na barra") + label.len();
        let column = line[..at].chars().count() as u16;
        buffer[(region.x + column, region.y)].fg
    };

    // Um agente que não informa estado: N/D — e o que se sabe ao lado.
    let mut app = app(160, 30);
    add_profile(&mut app, "Codex Dev", &[("Executável", &sim_script())]);
    app.apply(Action::OverlayAccept);
    wait_for_text(app.active_terminal().unwrap(), "sim>");
    wait_state(&app, AgentState::Unknown);
    let bar = context(&app);
    assert!(bar.contains("Estado: N/D   Processo: em execução"), "{bar}");
    assert!(!bar.contains("trabalhando"), "{bar}");

    // Um shell sem informação não tem estado a mostrar: só o processo.
    open_agent(&mut app);
    let bar = context(&app);
    assert!(bar.contains("Processo: em execução"), "{bar}");
    assert!(!bar.contains("Estado:"), "{bar}");

    // Com o programa informando, o estado por extenso, na cor dele.
    open_reporting(&mut app);
    let bar = context(&app);
    assert!(bar.contains("Estado: ocioso"), "{bar}");
    assert!(!bar.contains("Processo:"), "{bar}");
    tell(&app, "/report state=working:progress=40");
    wait_state(&app, AgentState::Working);
    assert!(context(&app).contains("Estado: trabalhando 40%"));
    assert_eq!(value_color(&app, "Estado: "), theme.color(theme::GREEN));
    tell(&app, "/approve");
    wait_state(&app, AgentState::AwaitingApproval);
    assert!(context(&app).contains("Estado: aguardando aprovação"));
    assert_eq!(value_color(&app, "Estado: "), theme.color(theme::ORANGE));
    tell(&app, "n");
    wait_state(&app, AgentState::Completed);
    assert!(context(&app).contains("Estado: concluído"));
    assert_eq!(value_color(&app, "Estado: "), theme.color(theme::ORANGE));

    // O fim do processo: encerrado, ou erro, com o código de saída.
    tell(&app, "/exit 3");
    wait_state(&app, AgentState::Error);
    let bar = context(&app);
    assert!(bar.contains("Estado: erro · código 3"), "{bar}");
    assert!(!bar.contains("PID"), "{bar}");
    assert_eq!(value_color(&app, "Estado: "), theme.color(theme::RED));
    app.apply(Action::FocusNavigation);
    app.apply(Action::PrevTab);
    tell(&app, "/exit");
    wait_state(&app, AgentState::Stopped);
    assert!(context(&app).contains("Estado: encerrado · código 0"));
}

#[test]
fn an_agent_waiting_for_the_user_is_announced_outside_the_sidebar() {
    let theme = Theme::new(ColorDepth::TrueColor);
    let mut app = app(100, 30);
    open_reporting(&mut app);
    let header = |app: &App, width: u16| {
        let (buffer, state) = render_phase(app, width, 30, false);
        region_text(&buffer, state.regions.header).join("")
    };
    assert!(!header(&app, 100).contains("aguardando"));

    tell(&app, "/approve");
    wait_state(&app, AgentState::AwaitingApproval);
    app.apply(Action::FocusNavigation);
    // No cabeçalho, com a tecla que leva até lá; em âmbar.
    let (buffer, state) = render_phase(&app, 100, 30, false);
    let line = region_text(&buffer, state.regions.header).join("");
    assert!(
        line.starts_with(" CLT • Command Line Team  ▲ 1 aguardando · a"),
        "{line:?}"
    );
    let at = line.chars().position(|ch| ch == '▲').unwrap() as u16;
    assert_eq!(buffer[(at, 0)].fg, theme.color(theme::ORANGE));
    // Na área de entrada, em vez do convite para escrever um prompt.
    let input = prompt_text(&buffer, state.regions.input).join("");
    assert!(
        input.starts_with("> clt aguardando aprovação: responda no terminal dele"),
        "{input:?}"
    );
    let region = prompt_rect(state.regions.input);
    assert_eq!(
        buffer[(region.x + 2, region.y)].fg,
        theme.color(theme::ORANGE)
    );
    // A borda da caixa também: o prompt não seria aceito agora.
    let frame = state.regions.input;
    assert_eq!(buffer[(frame.x, frame.y)].symbol(), "╭");
    assert_eq!(buffer[(frame.x, frame.y)].fg, theme.color(theme::ORANGE));
    assert_no_white(&buffer, "agente aguardando");

    // Sem a barra lateral (janela estreita, ou a pedido), o cabeçalho é o
    // que resta à vista — de qualquer chat.
    new_chat(&mut app);
    let line = header(&app, 60);
    assert!(line.contains("▲ 1 aguardando · a"), "{line:?}");
    app.apply(Action::ToggleSidebar);
    let line = header(&app, 100);
    assert!(line.contains("▲ 1 aguardando · a"), "{line:?}");
    assert!(line.contains("chat 02"), "{line:?}");
    app.apply(Action::ToggleSidebar);

    // Em uma janela estreita não há barra lateral, e o alerta é o único
    // sinal de que alguém espera em outro chat: quem cede é o nome do
    // programa, depois o texto do alerta — a marca e a contagem ficam.
    for (width, expected) in [
        (45, " CLT • Command Line Team  ▲ 1 aguardando · a"),
        (44, " CLT  ▲ 1 aguardando · a"),
        (40, " CLT  ▲ 1 aguardando · a"),
        (30, " CLT  ▲ 1 aguardando · a"),
        (25, " CLT  ▲ 1 aguardando · a"),
        (24, " CLT  ▲ 1 aguardando"),
    ] {
        let (buffer, state) = render_phase(&app, width, 30, false);
        assert_eq!(state.regions.sidebar.width, 0, "{width} colunas");
        let line = region_text(&buffer, state.regions.header).join("");
        assert!(
            line.starts_with(expected),
            "{width} colunas: {line:?}, esperado {expected:?}"
        );
        let at = line.chars().position(|ch| ch == '▲').unwrap() as u16;
        assert_eq!(
            buffer[(at, 0)].fg,
            theme.color(theme::ORANGE),
            "{width} colunas"
        );
        assert_no_white(&buffer, "janela estreita com alerta");
    }
    let (buffer, _) = render_phase(&app, 30, 12, false);
    assert_no_white(&buffer, "janela mínima");

    // Abaixo do tamanho mínimo não há interface — mas há o alerta.
    for (width, height) in [(23, 30), (16, 8), (60, 5)] {
        let (buffer, _) = render_phase(&app, width, height, false);
        let text = region_text(&buffer, Rect::new(0, 0, width, height)).join("\n");
        assert!(
            text.starts_with("▲ 1 aguardando"),
            "{width}×{height}:\n{text}"
        );
        assert_eq!(buffer[(0, 0)].fg, theme.color(theme::ORANGE));
        assert_no_white(&buffer, "janela pequena demais");
    }
}

#[test]
fn the_narrow_header_keeps_the_alert_at_every_width() {
    // As combinações do lado esquerdo do cabeçalho, sem depender de agentes.
    use clt::tui::view::header_left;
    assert_eq!(
        header_left(0, 10),
        (" CLT • Command Line Team".to_string(), String::new())
    );
    for width in 0..=200u16 {
        for waiting in [1, 9, 12, 345] {
            let (name, alert) = header_left(waiting, width);
            assert!(
                alert.contains(&format!("▲ {waiting}")),
                "{width}: {alert:?}"
            );
            // Cabe na linha, a não ser na forma mínima.
            let fits = name.chars().count() + alert.chars().count() < usize::from(width);
            assert!(fits || name.is_empty(), "{width}: {name:?} {alert:?}");
        }
    }
    assert_eq!(
        header_left(1, 100),
        (
            " CLT • Command Line Team".to_string(),
            "  ▲ 1 aguardando · a".to_string()
        )
    );
}

#[test]
fn a_blinking_tab_that_does_not_fit_in_the_bar_schedules_nothing() {
    // Oito abas, a primeira trabalhando. Em 50 colunas não há barra lateral
    // e a barra de abas rola até a ativa: a que pisca fica fora da tela, e
    // um quadro novo a cada meio segundo não mostraria nada diferente.
    let mut app = app(100, 30);
    open_reporting(&mut app);
    tell(&app, "/work");
    wait_state(&app, AgentState::Working);
    for _ in 0..7 {
        open_agent(&mut app);
    }
    app.apply(Action::FocusNavigation);
    assert!(app.notice().is_none(), "{:?}", app.notice());

    // Com a barra lateral, o chat pisca: há o que animar.
    assert!(render(&app, 100, 30).1.wake_at.is_some());

    let (buffer, state) = render(&app, 50, 30);
    assert_eq!(state.regions.sidebar.width, 0);
    let tabs = region_text(&buffer, state.regions.tabs).join("");
    assert!(tabs.trim_start().starts_with('‹'), "{tabs:?}");
    assert_eq!(state.wake_at, None, "abas: {tabs:?}");

    // De volta à primeira aba, ela está na tela e pisca.
    app.apply(Action::SelectTab(0));
    let (buffer, state) = render(&app, 50, 30);
    let tabs = region_text(&buffer, state.regions.tabs).join("");
    assert!(!tabs.trim_start().starts_with('‹'), "{tabs:?}");
    assert!(state.wake_at.is_some(), "abas: {tabs:?}");
}

#[test]
fn a_new_frame_is_scheduled_only_while_something_blinks_on_screen() {
    use clt::tui::indicator::BLINK_INTERVAL;
    let mut app = app(100, 30);
    open_reporting(&mut app);
    app.apply(Action::FocusNavigation);
    // Aviso nenhum na tela, para a espera ser só a do pisca-pisca.
    assert!(app.notice().is_none(), "{:?}", app.notice());
    let wake = |app: &App, width: u16| render(app, width, 30).1.wake_at;
    let soon = |wake: Option<std::time::Instant>| {
        let at = wake.expect("novo quadro agendado");
        assert!(at <= std::time::Instant::now() + BLINK_INTERVAL);
    };

    // Ocioso: nada pisca, ninguém acorda.
    assert_eq!(wake(&app, 100), None);
    // Trabalhando: o próximo quadro vem em, no máximo, meio período.
    tell(&app, "/work");
    wait_state(&app, AgentState::Working);
    soon(wake(&app, 100));
    // Concluído é fixo: volta o repouso.
    tell(&app, "");
    wait_state(&app, AgentState::Completed);
    assert_eq!(wake(&app, 100), None);
    // Aguardando o usuário: pisca.
    tell(&app, "/ask");
    wait_state(&app, AgentState::AwaitingInput);
    soon(wake(&app, 100));

    // Com o chat que pisca fora da tela (outro chat selecionado e a barra
    // lateral oculta), não há o que animar.
    new_chat(&mut app);
    soon(wake(&app, 100));
    app.apply(Action::ToggleSidebar);
    // (Em janela baixa: na alta, a tela inicial tem o mascote, que pisca.)
    assert_eq!(render(&app, 100, layout::MIN_HEIGHT).1.wake_at, None);
    assert!(render(&app, 100, 40).1.wake_at.is_some());
}

// -- modelos e consumo -----------------------------------------------------------

/// Uma aplicação com um agente do Codex falso aberto, e os eventos dela: é
/// por eles que chegam o título do terminal e as respostas do CLI.
fn app_with_codex(fake: &FakeCli, width: u16, height: u16) -> (App, clt::app::Events) {
    let (mut app, events) = App::new(Setup {
        engine: EngineConfig::default(),
        store: Store::open_in_memory().unwrap(),
        start_dir: std::fs::canonicalize(temp_dir("view-uso")).unwrap(),
        worktrees_dir: temp_dir("view-uso-worktrees"),
        agent_path: Some(no_agents_path()),
        agent_home: Some(temp_dir("view-uso-home")),
        settings: Settings::default(),
        config_file: None,
        panel: layout::panel_size(width, height, true),
    })
    .unwrap();
    add_profile(&mut app, "Codex Dev", &[("Executável", &fake.path())]);
    app.apply(Action::OverlayAccept);
    wait_for_text(app.active_terminal().unwrap(), "sim>");
    (app, events)
}

/// Entrega à aplicação o que chegou dos terminais e dos CLIs.
fn pump(app: &mut App, events: &mut clt::app::Events) {
    while let Ok(event) = events.terminals.try_recv() {
        app.on_terminal_event(event);
    }
    while let Ok(done) = events.queries.try_recv() {
        app.on_query(done);
    }
}

/// Faz o agente da aba ativa dar ao terminal um título no formato que o CLT
/// pede ao Codex, e espera a aplicação lê-lo.
fn report_by_title(app: &mut App, events: &mut clt::app::Events) {
    tell(
        app,
        "/title GPT-6.3 Astra | low | 01a2be76-daf6-7cd3-8b04-b1322... | Context 12% used | \
         4.5K used | 12.3K in | 950 out | 5h 80% left | weekly 61% left | Corrigir o login",
    );
    wait_until("o título lido", || {
        pump(app, events);
        let agent = app.active_tab().and_then(|tab| tab.agent.as_ref());
        agent.is_some_and(|agent| agent.model_shown().is_some())
    });
}

#[test]
fn context_bar_shows_what_the_cli_reports_about_itself() {
    let theme = Theme::new(ColorDepth::TrueColor);
    let fake = FakeCli::new("codex");
    let (mut app, mut events) = app_with_codex(&fake, 200, 30);
    // Antes de o CLI dizer algo: N/D, apagado.
    let (buffer, state) = render(&app, 200, 30);
    let bar = state.regions.context;
    let context = region_text(&buffer, bar).join("");
    assert!(
        context.contains("Modelo: N/D   Esforço: N/D   Contexto: N/D   Tokens: N/D"),
        "{context}"
    );
    let color_at = |buffer: &Buffer, context: &str, needle: &str| {
        let at = context
            .find(needle)
            .unwrap_or_else(|| panic!("faltou {needle:?}: {context}"));
        let column = context[..at].chars().count() as u16;
        buffer[(bar.x + column, bar.y)].fg
    };
    assert_eq!(
        color_at(&buffer, &context, "N/D   Esforço"),
        theme.color(theme::TEXT_DIM)
    );

    report_by_title(&mut app, &mut events);
    let (buffer, state) = render(&app, 240, 30);
    let bar = state.regions.context;
    let context = region_text(&buffer, bar).join("");
    assert!(
        context.contains(
            "Modelo: GPT-6.3 Astra   Esforço: low   Contexto: 12 %   \
             Tokens: 12.3K entrada · 950 saída"
        ),
        "{context}"
    );
    let color_at = |buffer: &Buffer, context: &str, needle: &str| {
        let at = context
            .find(needle)
            .unwrap_or_else(|| panic!("faltou {needle:?}: {context}"));
        let column = context[..at].chars().count() as u16;
        buffer[(bar.x + column, bar.y)].fg
    };
    // O que o CLI informa vem na cor dos valores, sem a marca "(perfil)".
    assert_eq!(
        color_at(&buffer, &context, "GPT-6.3 Astra"),
        theme.color(theme::TEXT)
    );
    assert_eq!(
        color_at(&buffer, &context, "12 %"),
        theme.color(theme::TEXT)
    );
    assert!(!context.contains("(perfil)"), "{context}");
    // Do título, a barra só repete o nome da conversa: os números já estão
    // nos campos.
    assert!(context.contains("   Corrigir o login"), "{context}");
    assert!(!context.contains("Context 12% used"), "{context}");
    assert!(!context.contains("weekly"), "{context}");
    // O chat passa a ter o nome que o CLI deu à conversa.
    let sidebar = region_text(&buffer, state.regions.sidebar).join("\n");
    assert!(sidebar.contains("01 Corrigir o login"), "{sidebar}");
    assert_no_white(&buffer, "barra de contexto com métricas");

    // Com menos largura, saem primeiro os tokens, depois o contexto; o
    // modelo fica.
    let (buffer, state) = render(&app, 130, 30);
    let context = region_text(&buffer, state.regions.context).join("");
    assert!(context.contains("Modelo: GPT-6.3 Astra"), "{context}");
    assert!(!context.contains("Tokens:"), "{context}");
    let (buffer, state) = render(&app, 120, 30);
    let context = region_text(&buffer, state.regions.context).join("");
    assert!(context.contains("Modelo: GPT-6.3 Astra"), "{context}");
    assert!(!context.contains("Contexto:"), "{context}");
    // O estado e o processo ficam por último: dizem se o agente espera você.
    let (buffer, state) = render(&app, 96, 30);
    let context = region_text(&buffer, state.regions.context).join("");
    assert!(context.contains("Processo: em execução"), "{context}");
    assert!(!context.contains("Modelo:"), "{context}");
}

#[test]
fn usage_window_fits_a_standard_window_and_marks_what_is_unknown() {
    let theme = Theme::new(ColorDepth::TrueColor);
    let fake = FakeCli::new("codex");
    let (mut app, mut events) = app_with_codex(&fake, 80, 24);
    app.apply(Action::FocusNavigation);

    // Sem nada informado pelo CLI: os campos existem, apagados, com N/D.
    app.run_command_line("/usage").unwrap();
    let (buffer, state) = render(&app, 80, 24);
    let screen = text(&buffer);
    for expected in [
        "╭ Uso — Codex Dev ",
        " Agente",
        " Consumo de tokens",
        " CONSULTA  ↑↓ PgUp PgDn Rolar   Esc Fechar",
        "↓ +",
    ] {
        assert!(screen.contains(expected), "faltou {expected:?}:\n{screen}");
    }
    let row = line_with(&screen, " Entrada ");
    assert!(row.contains("N/D"), "{row}");
    let y = screen.lines().position(|line| line == row).unwrap() as u16;
    let x = row.chars().position(|c| c == 'E').unwrap() as u16;
    assert_eq!(buffer[(x, y)].fg, theme.color(theme::TEXT_DIM));
    let x = row.chars().position(|c| c == 'N').unwrap() as u16;
    assert_eq!(buffer[(x, y)].fg, theme.color(theme::TEXT_DIM));
    assert!(state.cursor.is_none(), "não há o que editar aqui");
    app.apply(Action::OverlayCancel);

    // Com o que o CLI informa: os valores, na cor dos valores.
    report_by_title(&mut app, &mut events);
    app.run_command_line("/usage").unwrap();
    let (buffer, _) = render(&app, 80, 24);
    let screen = text(&buffer);
    let row = line_with(&screen, " Modelo ");
    assert!(row.contains("GPT-6.3 Astra (informado pelo CLI)"), "{row}");
    let y = screen.lines().position(|line| line == row).unwrap() as u16;
    let x = row.chars().position(|c| c == 'G').unwrap() as u16;
    assert_eq!(buffer[(x, y)].fg, theme.color(theme::TEXT));
    let x = row.chars().position(|c| c == 'M').unwrap() as u16;
    assert_eq!(buffer[(x, y)].fg, theme.color(theme::BLUE));

    // A janela inteira, página a página: nenhuma linha cortada, nenhuma cor
    // fora da paleta, e todos os blocos presentes.
    let mut seen = String::new();
    for _ in 0..12 {
        let (buffer, _) = render(&app, 80, 24);
        let screen = text(&buffer);
        assert_no_white(&buffer, "janela de uso");
        let window: Vec<&str> = screen
            .lines()
            .filter(|line| line.contains('│') && !line.contains("CONSULTA"))
            .collect();
        for line in &window {
            // Uma linha cortada termina em reticências, junto à borda.
            let inside = line.trim_end().trim_end_matches('│').trim_end();
            assert!(!inside.ends_with('…'), "linha cortada: {line}\n{screen}");
        }
        seen.push_str(&screen);
        if !screen.contains("↓ +") {
            break;
        }
        app.apply(Action::Scroll(ScrollTarget::PageDown));
    }
    for expected in [
        "Limites da assinatura",
        "5h",
        "80 % restante",
        "Consumo faturado por API",
        "Estimativa de custo",
        "N/D: o CLT não estima custo.",
        "Uso local (medido nesta máquina)",
        "Memória residente",
        "Fontes",
        "Agentes abertos",
        "contexto 12 % · 12.3K entrada · 950 saída",
    ] {
        assert!(seen.contains(expected), "faltou {expected:?}:\n{seen}");
    }
}

#[test]
fn command_library_lists_the_models_the_cli_offers() {
    let models = r#"{"models":[
      {"slug":"gpt-a","display_name":"GPT A","description":"Rápido.",
       "supported_reasoning_levels":[{"effort":"low","description":"Menos raciocínio"}],
       "visibility":"list"},
      {"slug":"gpt-b","display_name":"GPT B","visibility":"list"}]}"#;
    let fake = FakeCli::answering("codex", &[("debug models", models, 0)]);
    let (mut app, mut events) = app_with_codex(&fake, 100, 30);
    app.apply(Action::FocusNavigation);
    app.run_command_line("/model").unwrap();
    // O comando sem o nome pede a lista: quem o executou reabre a
    // biblioteca; aqui, sem ela, a linha é digitada.
    app.apply(Action::OpenCommands);
    type_form(&mut app, "model ");
    wait_until("a lista de modelos", || {
        pump(&mut app, &mut events);
        app.palette_view().is_some_and(|view| view.items.len() == 3)
    });
    let (buffer, state) = render(&app, 100, 30);
    let screen = text(&buffer);
    for expected in [
        "╭ Comandos ",
        "/model ",
        "padrão  no perfil · deixa a escolha com o CLI",
        "gpt-a   GPT A · Rápido.",
        "gpt-b   GPT B",
        "│  /model [modelo]",
        "│  modelo: nome, padrão ou atual (mantém o modelo); sem ele, a lista.",
    ] {
        assert!(screen.contains(expected), "faltou {expected:?}:\n{screen}");
    }
    assert!(state.cursor.is_some(), "o cursor fica na linha de comando");
    assert_no_white(&buffer, "biblioteca com modelos");

    // Um nome fora da lista: a janela diz o que o Enter faz com ele.
    type_form(&mut app, "novo-modelo");
    let (buffer, _) = render(&app, 100, 30);
    let screen = text(&buffer);
    assert!(
        screen.contains("Fora da lista: Enter usa o nome como está escrito."),
        "{screen}"
    );
    assert_no_white(&buffer, "biblioteca com modelo fora da lista");
}

// -- persistência ------------------------------------------------------------------

/// Uma aplicação sobre o banco em `db`, com as configurações dadas.
fn app_on(db: &std::path::Path, home: &std::path::Path, settings: Settings) -> App {
    let (app, _events) = App::new(Setup {
        engine: EngineConfig::default(),
        store: Store::open(db).unwrap(),
        start_dir: std::fs::canonicalize(db.parent().unwrap()).unwrap(),
        worktrees_dir: temp_dir("view-guardada-worktrees"),
        agent_path: Some(no_agents_path()),
        agent_home: Some(home.to_path_buf()),
        settings,
        config_file: None,
        panel: layout::panel_size(100, 30, true),
    })
    .unwrap();
    app
}

#[test]
fn clearing_a_tab_with_nothing_running_says_that_nothing_is_stopped() {
    let fake = FakeCli::new("codex");
    let db = temp_dir("view-limpar-guardada").join("clt.db");
    let home = temp_dir("view-limpar-guardada-home");
    let mut app = app_on(&db, &home, Settings::default());
    add_profile(&mut app, "Codex Dev", &[("Executável", &fake.path())]);
    app.apply(Action::OverlayAccept);
    wait_for_text(app.active_terminal().unwrap(), "sim>");
    app.shutdown();
    drop(app);

    // Reaberto, a aba está guardada: não há processo a encerrar, e a
    // confirmação não diz que há.
    let mut app = app_on(&db, &home, Settings::default());
    run_command(&mut app, "/clear");
    let id = app.tabs()[0].terminal;
    assert_eq!(*app.overlay(), Overlay::Confirm(Confirm::ClearAgent(id)));
    let (buffer, _) = render(&app, 100, 30);
    let screen = text(&buffer);
    for expected in [
        "╭ Limpar o contexto ",
        "Codex Dev não tem um agente em execução: outro será",
        "aberto nela, com uma conversa nova.",
        "A conversa anterior continua guardada pelo CLI.",
        "A memória do projeto não muda.",
        " CONFIRMAR ",
    ] {
        assert!(screen.contains(expected), "faltou {expected:?}:\n{screen}");
    }
    assert!(!screen.contains("será encerrado"), "{screen}");
    assert!(!screen.contains("é interrompido"), "{screen}");
    assert_no_white(&buffer, "limpar o contexto de uma aba guardada");
    let (buffer, _) = render(&app, 60, 16);
    let screen = text(&buffer);
    assert!(
        screen.contains("A conversa anterior continua guardada pelo CLI."),
        "{screen}"
    );
    assert_no_white(&buffer, "limpar o contexto de uma aba guardada em 60x16");
    assert_eq!(fake.launches(), 1, "nada foi iniciado");
}

#[test]
fn a_saved_tab_is_drawn_as_a_card_that_says_what_enter_will_do() {
    let theme = Theme::new(ColorDepth::TrueColor);
    let fake = FakeCli::new("codex");
    let db = temp_dir("view-guardada").join("clt.db");
    let home = temp_dir("view-guardada-home");
    let mut app = app_on(&db, &home, Settings::default());
    add_profile(&mut app, "Codex Dev", &[("Executável", &fake.path())]);
    app.apply(Action::OverlayAccept);
    wait_for_text(app.active_terminal().unwrap(), "sim>");
    app.shutdown();
    drop(app);

    // Reaberto: a aba volta, sem processo, e a tela diz o que se sabe dela.
    let mut app = app_on(&db, &home, Settings::default());
    assert_eq!(fake.launches(), 1, "nada foi iniciado");
    let (buffer, state) = render(&app, 100, 30);
    let screen = text(&buffer);
    for expected in [
        "⌘ Codex Dev",
        "conversa guardada — o processo não está em execução",
        "Perfil     Codex Dev · OpenAI Codex CLI",
        "Modelo     N/D",
        "Tokens     N/D",
        "Conversa   N/D",
        "Aberta     agora há pouco",
        "Encerrada  agora há pouco · encerrado ao fechar a aba ou o CLT",
        "O CLI não informou qual era a conversa desta aba: Enter pede a",
        "sessão mais recente do Codex neste diretório.",
        "Enter  retomar a conversa nesta aba",
        "x      fechar a aba (o CLI continua com a conversa)",
        "n      abrir outro agente ou shell",
        // O chat aparece parado na barra lateral, e a aba, na barra de abas.
        "■ 01 Novo chat",
        "│   ■ ⌘ Codex Dev",
        "1 conversa de agente guardada da última vez: Enter na aba retoma",
    ] {
        assert!(screen.contains(expected), "faltou {expected:?}:\n{screen}");
    }
    assert_no_white(&buffer, "aba guardada");
    // Os tempos relativos pedem um quadro novo de vez em quando — e só.
    let wake = state.wake_at.expect("um novo quadro agendado");
    assert!(wake > std::time::Instant::now() + std::time::Duration::from_secs(2));
    // O título do cartão tem a cor dos agentes; os rótulos, a apagada.
    let y = screen
        .lines()
        .position(|line| line.contains("Perfil     Codex Dev"))
        .unwrap() as u16;
    let x = line_with(&screen, "Perfil     Codex Dev")
        .chars()
        .position(|c| c == 'P')
        .unwrap() as u16;
    assert_eq!(buffer[(x, y)].fg, theme.color(theme::TEXT_DIM));
    assert_eq!(buffer[(x + 11, y)].fg, theme.color(theme::TEXT));

    // A área de entrada explica por que o prompt não tem para onde ir.
    assert!(
        screen.contains("Codex Dev: conversa guardada — Esc e Enter retomam"),
        "{screen}"
    );

    // Em qualquer tamanho de janela o cartão é desenhado sem estourar.
    for (width, height) in [(20, 6), (40, 10), (62, 14), (80, 24), (200, 60)] {
        let (buffer, _) = render(&app, width, height);
        assert_no_white(&buffer, &format!("aba guardada em {width}x{height}"));
    }

    // Sem o perfil, o cartão não oferece o que não pode fazer.
    run_command(&mut app, "/remove-agent Codex Dev");
    app.apply(Action::OverlayAccept);
    app.apply(Action::OverlayCancel);
    let (buffer, _) = render(&app, 100, 30);
    let screen = text(&buffer);
    assert!(
        screen.contains("O perfil desta aba foi removido: não há como reabri-la."),
        "{screen}"
    );
    assert!(!screen.contains("retomar a conversa nesta aba"), "{screen}");
    let y = screen
        .lines()
        .position(|line| line.contains("O perfil desta aba foi removido"))
        .unwrap() as u16;
    let x = line_with(&screen, "O perfil desta aba foi removido")
        .chars()
        .position(|c| c == 'O')
        .unwrap() as u16;
    assert_eq!(buffer[(x, y)].fg, theme.color(theme::RED));
    assert_no_white(&buffer, "aba guardada sem perfil");
}

#[test]
fn the_sidebar_takes_the_width_that_was_configured() {
    let stored = |width: &str| {
        let pairs = [("interface.sidebar_width".to_string(), width.to_string())];
        Settings::load(None, &pairs, &Default::default())
    };
    let width_of = |settings: Settings, window: u16| {
        let dir = temp_dir("view-largura");
        let app = app_on(
            &dir.join("clt.db"),
            &temp_dir("view-largura-home"),
            settings,
        );
        let (buffer, state) = render(&app, window, 24);
        assert_no_white(&buffer, "barra lateral configurada");
        // A largura configurada conta a divisória; o painel dos terminais
        // fica com o resto.
        let side = layout::Side::of(&app);
        let taken = layout::sidebar_width(window, side);
        assert_eq!(layout::panel_size(window, 24, side).cols, window - taken);
        assert_eq!(state.regions.sidebar.width, taken.saturating_sub(1));
        taken
    };
    assert_eq!(width_of(Settings::default(), 100), 25);
    assert_eq!(width_of(stored("34"), 100), 34);
    // Nunca mais que metade da janela, nem menos que o mínimo.
    assert_eq!(width_of(stored("60"), 100), 50);
    assert_eq!(width_of(stored("1"), 100), layout::SIDEBAR_FLOOR);
    // Desligada nas configurações, ela não é desenhada.
    let pairs = [("interface.sidebar".to_string(), "false".to_string())];
    let hidden = Settings::load(None, &pairs, &Default::default());
    assert_eq!(width_of(hidden, 100), 0);
}

#[test]
fn with_blinking_turned_off_nothing_is_animated_and_no_frame_is_scheduled() {
    let pairs = [("interface.blink".to_string(), "false".to_string())];
    let settings = Settings::load(None, &pairs, &Default::default());
    let dir = temp_dir("view-fixo");
    let mut app = app_on(&dir.join("clt.db"), &temp_dir("view-fixo-home"), settings);
    open_reporting(&mut app);
    app.apply(Action::FocusNavigation);
    assert!(app.notice().is_none(), "{:?}", app.notice());
    tell(&app, "/ask");
    wait_state(&app, AgentState::AwaitingInput);
    // O estado que pisca fica aceso, e a interface não acorda por ele.
    let (buffer, mut state) = render(&app, 100, 30);
    assert_eq!(state.wake_at, None);
    assert!(state.blink.phase(), "aceso");
    let screen = text(&buffer);
    assert!(screen.contains("? 01 Novo chat"), "{screen}");

    // Ligar de novo vale na hora.
    run_command(&mut app, "/settings interface.blink sim");
    let (_, state) = render(&app, 100, 30);
    assert!(state.wake_at.is_some(), "volta a agendar o próximo quadro");
}

#[test]
fn the_settings_window_fits_and_has_no_white() {
    let mut app = app(100, 30);
    run_command(&mut app, "/settings");
    let (buffer, _) = render(&app, 100, 30);
    let screen = text(&buffer);
    for expected in [
        "╭ Configurações ",
        "terminal.scrollback",
        "2000 linhas · padrão",
        "interface.mouse",
        " CONSULTA  ↑↓ PgUp PgDn Rolar   Esc Fechar",
    ] {
        assert!(screen.contains(expected), "faltou {expected:?}:\n{screen}");
    }
    assert_no_white(&buffer, "configurações");
    for (width, height) in [(24, 10), (40, 10), (60, 16), (160, 50)] {
        let mut app = app_sized(width, height);
        run_command(&mut app, "/settings");
        app.apply(Action::Scroll(ScrollTarget::Bottom));
        let (buffer, _) = render(&app, width, height);
        assert_no_white(&buffer, &format!("configurações em {width}x{height}"));
    }
}

// -- memória -----------------------------------------------------------------------

/// Uma aplicação iniciada em um projeto com memória escrita.
fn app_with_memory(width: u16, height: u16) -> (App, std::path::PathBuf) {
    let dir = std::fs::canonicalize(temp_dir("view-memoria")).unwrap();
    let memory = dir.join(".clt").join("memory");
    std::fs::create_dir_all(&memory).unwrap();
    std::fs::write(
        memory.join("DECISIONS.md"),
        "# Decisões\n\n## Banco de dados\n\nUsamos SQLite com WAL.\n\n## Autenticação\n\n\
         Nenhuma própria: vale a dos CLIs.\n",
    )
    .unwrap();
    std::fs::write(
        memory.join("SUMMARY.md"),
        "# Resumos\n\n_Resumos das features concluídas, o mais recente primeiro._\n",
    )
    .unwrap();
    (app_in(&dir, width, height), dir)
}

#[test]
fn the_memory_window_fits_a_standard_window_and_marks_what_is_blank() {
    let theme = Theme::new(ColorDepth::TrueColor);
    let (mut app, _dir) = app_with_memory(80, 24);
    run_command(&mut app, "/memory");
    let (buffer, state) = render(&app, 80, 24);
    let screen = text(&buffer);
    for expected in [
        "╭ Memória do projeto ",
        "/.clt/memory",
        "DECISIONS.md",
        "2 seções · agora há pouco",
        " CONSULTA  ↑↓ PgUp PgDn Rolar   Esc Fechar",
        "↓ +",
    ] {
        assert!(screen.contains(expected), "faltou {expected:?}:\n{screen}");
    }
    assert!(state.cursor.is_none(), "não há o que editar aqui");
    // O arquivo que só tem o texto inicial vem apagado.
    let row = line_with(&screen, "SUMMARY.md");
    assert!(row.contains("em branco"), "{row}");
    let y = screen.lines().position(|line| line == row).unwrap() as u16;
    let x = row.chars().position(|c| c == 'S').unwrap() as u16;
    assert_eq!(buffer[(x, y)].fg, theme.color(theme::TEXT_DIM));
    // O que tem conteúdo, na cor dos valores.
    let row = line_with(&screen, "DECISIONS.md");
    let y = screen.lines().position(|line| line == row).unwrap() as u16;
    let x = row.chars().position(|c| c == 'D').unwrap() as u16;
    assert_eq!(buffer[(x, y)].fg, theme.color(theme::BLUE));
    assert_no_white(&buffer, "memória");

    // O resto da janela, rolando até o fim.
    app.apply(Action::Scroll(ScrollTarget::Bottom));
    let screen = text(&render(&app, 80, 24).0);
    for expected in [
        "/memory search <termos>  procura nas seções; nada vai ao agente",
        "/memory consolidate      prepara o pedido de registro deste chat",
        "pasta.",
    ] {
        assert!(screen.contains(expected), "faltou {expected:?}:\n{screen}");
    }
    // Nenhuma linha da janela é cortada na largura padrão.
    for line in screen.lines().filter(|line| line.contains("│  /memory ")) {
        assert!(!line.contains('…'), "linha cortada: {line}");
    }

    for (width, height) in [(24, 10), (40, 10), (60, 16), (160, 50)] {
        let (mut app, _dir) = app_with_memory(width, height);
        run_command(&mut app, "/memory");
        app.apply(Action::Scroll(ScrollTarget::Bottom));
        let (buffer, _) = render(&app, width, height);
        assert_no_white(&buffer, &format!("memória em {width}x{height}"));
    }
}

#[test]
fn a_memory_search_lists_what_was_found_without_control_characters() {
    let (mut app, dir) = app_with_memory(100, 30);
    std::fs::write(
        dir.join(".clt/memory/notas.md"),
        "# Notas\n\n## Banco \u{1b}[31mvermelho\u{7}\n\nO banco\u{1b}]0;título\u{7} fica em disco.\n",
    )
    .unwrap();
    run_command(&mut app, "/memory search banco");
    let (buffer, _) = render(&app, 100, 30);
    let screen = text(&buffer);
    for expected in [
        "╭ Memória — busca ",
        "Busca: banco",
        " · DECISIONS.md",
        "linhas 3–5 · ≈ 7 tokens",
        "Decisões › Banco de dados",
        "Usamos SQLite com WAL.",
        " · notas.md",
        "Notas › Banco [31mvermelho",
        "Nada foi enviado a nenhum agente.",
        "/memory cite <n> põe no prompt a referência ao resultado n",
    ] {
        assert!(screen.contains(expected), "faltou {expected:?}:\n{screen}");
    }
    for (x, y) in (0..buffer.area.height).flat_map(|y| (0..buffer.area.width).map(move |x| (x, y)))
    {
        let symbol = buffer[(x, y)].symbol();
        assert!(
            !symbol.chars().any(char::is_control),
            "caractere de controle em ({x}, {y}): {symbol:?}"
        );
    }
    assert_no_white(&buffer, "busca na memória");
}

#[test]
fn the_context_window_and_the_clear_confirmation_fit_and_have_no_white() {
    let theme = Theme::new(ColorDepth::TrueColor);
    let (mut app, _dir) = app_with_memory(100, 30);
    add_profile(&mut app, "Codex Dev", &[("Executável", &sim_script())]);
    run_command(&mut app, "/add-agent Codex Dev");
    wait_for_text(app.active_terminal().unwrap(), "sim>");
    app.apply(Action::FocusNavigation);

    run_command(&mut app, "/usage");
    let (first, _) = render(&app, 100, 30);
    let opening = text(&first);
    assert!(opening.contains("╭ Uso — "), "{opening}");
    assert!(
        opening.contains("Codex Dev · OpenAI Codex CLI"),
        "{opening}"
    );
    // O que o CLT pediu ao CLI vem depois do uso: rola-se até lá.
    for _ in 0..60 {
        if text(&render(&app, 100, 30).0).contains("Para liberar contexto") {
            break;
        }
        app.apply(Action::OverlayDown);
    }
    for _ in 0..4 {
        app.apply(Action::OverlayDown);
    }
    let (buffer, _) = render(&app, 100, 30);
    let screen = text(&buffer);
    for expected in [
        "O que o CLT pediu ao CLI ao abrir",
        "Como vão: acrescentadas como mensagem de desenvolvedor.",
        "Para liberar contexto",
        "//compact envia /compact ao agente",
    ] {
        assert!(screen.contains(expected), "faltou {expected:?}:\n{screen}");
    }
    // O que o CLI não informa fica N/D, apagado.
    let row = line_with(&opening, "│  Contexto  ");
    assert!(row.contains("N/D"), "{row}");
    let y = opening.lines().position(|line| line == row).unwrap() as u16;
    let x = row.chars().position(|c| c == 'N').unwrap() as u16;
    assert_eq!(first[(x, y)].fg, theme.color(theme::TEXT_DIM));
    // O aviso entregue tem tamanho e estimativa.
    let row = line_with(&screen, "Aviso da memória");
    assert!(row.contains(" tokens · fala de 1 arquivo"), "{row}");
    assert!(!row.contains("N/D"), "{row}");
    assert_no_white(&buffer, "contexto");
    app.apply(Action::OverlayCancel);

    run_command(&mut app, "/clear");
    let id = app.tabs()[0].terminal;
    assert_eq!(*app.overlay(), Overlay::Confirm(Confirm::ClearAgent(id)));
    let (buffer, _) = render(&app, 100, 30);
    let screen = text(&buffer);
    for expected in [
        "╭ Limpar o contexto ",
        "O agente de Codex Dev será encerrado, e outro será aberto",
        "na mesma aba, com uma conversa nova.",
        "O que estiver em andamento é interrompido.",
        "A memória do projeto não muda.",
        " CONFIRMAR ",
    ] {
        assert!(screen.contains(expected), "faltou {expected:?}:\n{screen}");
    }
    assert_no_white(&buffer, "limpar o contexto");
    // Em uma janela estreita a confirmação continua inteira.
    let (buffer, _) = render(&app, 60, 16);
    let screen = text(&buffer);
    assert!(
        screen.contains("A memória do projeto não muda."),
        "{screen}"
    );
    assert_no_white(&buffer, "limpar o contexto em 60x16");
}

// -- equipe ------------------------------------------------------------------------

#[test]
fn the_team_dialogs_and_window_say_what_will_happen() {
    let dir = std::fs::canonicalize(temp_dir("view-equipe")).unwrap();
    let mut app = app_in(&dir, 100, 34);
    let fake = FakeCli::worker("codex");
    add_profile(&mut app, "Dev", &[("Executável", &fake.path())]);
    add_profile(&mut app, "Outro", &[("Executável", &fake.path())]);
    app.apply(Action::OverlayCancel);
    assert_eq!(*app.overlay(), Overlay::None);
    let team = dir.join(".clt").join("chats").join("01");
    std::fs::create_dir_all(&team).unwrap();
    std::fs::write(
        team.join("plan.toml"),
        "name = \"Cadastro\"\n\n\
         [[task]]\nid = \"api\"\nprofile = \"Dev\"\nprompt = \"\"\"\nImplemente.\nsim: demorar\n\"\"\"\n\n\
         [[task]]\nid = \"revisao\"\nprofile = \"Dev\"\nneeds = [\"api\"]\nprompt = \"Revise.\"\n",
    )
    .unwrap();

    // A janela mostra o plano conferido, os limites e os comandos.
    run_command(&mut app, "/team");
    let (buffer, _) = render(&app, 100, 40);
    let screen = text(&buffer);
    for expected in [
        "Equipe — chat 01",
        "Plano",
        ".clt/chats/01/plan.toml",
        "pronto: 2 tarefas",
        "Dev · depois de api",
        "Limites",
        "team.parallel",
        "2 agentes · padrão",
    ] {
        assert!(screen.contains(expected), "faltou {expected:?}:\n{screen}");
    }
    assert_no_white(&buffer, "janela da equipe");
    app.apply(Action::OverlayCancel);

    // Iniciar pede confirmação, e ela diz o que vai acontecer.
    run_command(&mut app, "/team run");
    let (buffer, _) = render(&app, 100, 40);
    let screen = text(&buffer);
    for expected in [
        "Iniciar plano de equipe",
        "Iniciar o plano \"Cadastro\", com 2 tarefas?",
        "Perfis: Dev.",
        "até 2 de cada vez",
        "mais de 1 h 00 min de trabalho tem o agente encerrado",
        "os resultados ficam em .clt/chats/01.",
        "O CLT não aprova nada por você",
        "s confirmar",
        "CONFIRMAR",
    ] {
        assert!(screen.contains(expected), "faltou {expected:?}:\n{screen}");
    }
    assert_no_white(&buffer, "confirmação de iniciar o plano");
    // Em uma janela pequena a confirmação continua inteira o bastante
    // para ser respondida.
    let small = text(&render(&app, 60, 20).0);
    assert!(small.contains("Iniciar plano de equipe"), "{small}");
    assert!(small.contains("s confirmar"), "{small}");
    app.apply(Action::OverlayAccept);
    assert_eq!(*app.overlay(), Overlay::None);

    // Com a execução em andamento: a janela a mostra, e cancelar e sair
    // dizem o que acontece com ela.
    run_command(&mut app, "/team");
    let screen = text(&render(&app, 100, 34).0);
    for expected in [
        "Execução 1 — Cadastro",
        "em andamento — 0 de 2 tarefas concluídas",
        "abrindo: espera o agente ficar pronto",
        "espera as dependências",
        ".clt/chats/01/run-1",
    ] {
        assert!(screen.contains(expected), "faltou {expected:?}:\n{screen}");
    }
    app.apply(Action::OverlayCancel);
    app.apply(Action::Quit);
    let screen = text(&render(&app, 100, 34).0);
    assert!(screen.contains("Sair do CLT"), "{screen}");
    assert!(
        screen.contains("O plano de equipe em execução é interrompido: não é retomado depois."),
        "{screen}"
    );
    app.apply(Action::OverlayCancel);
    app.apply(Action::Remove);
    let screen = text(&render(&app, 100, 34).0);
    assert!(
        screen.contains("O plano de equipe em execução nele é cancelado."),
        "{screen}"
    );
    app.apply(Action::OverlayCancel);
    run_command(&mut app, "/team cancel");
    let (buffer, _) = render(&app, 100, 40);
    let screen = text(&buffer);
    for expected in [
        "Cancelar plano de equipe",
        "Cancelar a execução 1 do plano deste chat?",
        "O agente da tarefa em andamento é encerrado; a aba fica.",
        "O que os agentes já alteraram nos arquivos fica como está.",
    ] {
        assert!(screen.contains(expected), "faltou {expected:?}:\n{screen}");
    }
    assert_no_white(&buffer, "confirmação de cancelar o plano");
    app.apply(Action::OverlayAccept);
    run_command(&mut app, "/team");
    let screen = text(&render(&app, 100, 34).0);
    assert!(
        screen.contains("cancelada — 0 de 2 tarefas concluídas"),
        "{screen}"
    );
    assert!(screen.contains(".clt/chats/01/run-1/REPORT.md"), "{screen}");
    app.shutdown();
}

#[test]
fn a_plan_that_waits_for_the_user_stays_in_the_header() {
    let dir = std::fs::canonicalize(temp_dir("view-equipe-parada")).unwrap();
    let mut app = app_in(&dir, 100, 34);
    let fake = FakeCli::worker("codex");
    add_profile(&mut app, "Dev", &[("Executável", &fake.path())]);
    add_profile(&mut app, "Outro", &[("Executável", &fake.path())]);
    app.apply(Action::OverlayCancel);
    let team = dir.join(".clt").join("chats").join("01");
    std::fs::create_dir_all(&team).unwrap();
    std::fs::write(
        team.join("plan.toml"),
        "[[task]]\nid = \"a\"\nprofile = \"Dev\"\nprompt = \"\"\"\nFaça.\nsim: falhar\n\"\"\"\n",
    )
    .unwrap();
    let header = |app: &App, width: u16| {
        let screen = text(&render(app, width, 34).0);
        screen.lines().next().unwrap_or_default().to_string()
    };
    assert!(!header(&app, 100).contains("plano"));

    run_command(&mut app, "/team run");
    app.apply(Action::OverlayAccept);
    assert_eq!(*app.overlay(), Overlay::None);
    // O agente da tarefa sai sem entregar nada: a execução para, à espera
    // do usuário, sem nenhuma aba pedindo coisa alguma.
    let deadline = std::time::Instant::now() + TIMEOUT;
    while app.team_alert() != Some("plano parado") {
        assert!(
            std::time::Instant::now() < deadline,
            "a execução não parou: {:?}",
            app.team_status(app.selected_chat().expect("o chat").id())
        );
        app.team_tick();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(app.waiting_count(), 0);

    // O aviso do rodapé dura segundos; o do cabeçalho fica.
    let (buffer, _) = render(&app, 100, 40);
    let screen = text(&buffer);
    let first = screen.lines().next().unwrap_or_default();
    assert!(first.contains("▲ plano parado · /team"), "{first}");
    assert_no_white(&buffer, "cabeçalho com o plano parado");
    // Em uma janela estreita, a forma curta; pequena demais para a
    // interface, a frase ainda aparece.
    let narrow = header(&app, 40);
    assert!(narrow.contains("▲ plano"), "{narrow}");
    let tiny = text(&render(&app, 30, 4).0);
    assert!(tiny.contains("▲ plano parado"), "{tiny}");

    // Cancelada a execução, o alerta some.
    run_command(&mut app, "/team cancel");
    app.apply(Action::OverlayAccept);
    assert!(!header(&app, 100).contains("plano"));
    app.shutdown();
}

// -- tela inicial, temas e lado da barra lateral ------------------------------

fn render_themed(app: &App, width: u16, height: u16) -> (Buffer, ViewState) {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    let theme = Theme::named(ColorDepth::TrueColor, app.theme_name());
    let mut state = ViewState::default();
    terminal
        .draw(|frame| view::render(frame, app, &theme, &mut state))
        .unwrap();
    (terminal.backend().buffer().clone(), state)
}

fn command(app: &mut App, line: &str) {
    open_commands(app, line);
    app.apply(Action::OverlayAccept);
}

#[test]
fn the_home_screen_has_the_prompt_in_the_middle_and_the_agent_below_it() {
    let mut app = app(120, 32);
    let (buffer, state) = render(&app, 120, 32);
    let regions = state.regions;
    // A caixa do prompt: mais estreita que o painel, centralizada nele e
    // longe do pé; a barra de contexto fica na última linha antes do rodapé.
    assert_eq!(regions.input.width, 78);
    let panel_end = regions.panel.x + regions.panel.width;
    assert_eq!(
        regions.input.x - regions.panel.x,
        panel_end - (regions.input.x + regions.input.width)
    );
    assert_eq!(regions.below.y, regions.input.y + regions.input.height);
    assert_eq!(regions.context.y + 1, regions.footer.y);
    assert!(regions.below.y + regions.below.height < regions.context.y);
    // A marca termina logo acima da caixa.
    let above = region_text(&buffer, regions.panel);
    assert!(above[above.len() - 4].contains("█▀▀ █   ▀█▀"), "{above:?}");
    let below = region_text(&buffer, regions.below);
    assert!(below[0].starts_with(" ⌘ Codex · "), "{below:?}");
    assert!(
        below[0].trim_end().ends_with("i escrever  n escolher"),
        "{below:?}"
    );

    // Escrevendo: as teclas mudam, e o cursor fica dentro da caixa.
    app.apply(Action::FocusInput);
    type_prompt(&mut app, "olá");
    let (buffer, state) = render(&app, 120, 32);
    let below = region_text(&buffer, state.regions.below);
    assert!(
        below[0].trim_end().ends_with("tab agentes  / comandos"),
        "{below:?}"
    );
    let input = region_text(&buffer, state.regions.input);
    assert!(input[0].starts_with("╭ Prompt para ⌘ Codex ─"), "{input:?}");
    assert!(input[1].starts_with("│ > olá"), "{input:?}");
    let (x, y) = cursor_after(&app, 120, 32);
    assert_eq!(y, state.regions.input.y + 1);
    assert_eq!(x, state.regions.input.x + 4 + 3);
    // Tab troca o agente mostrado.
    app.apply(Action::FocusNext);
    let (buffer, state) = render(&app, 120, 32);
    let below = region_text(&buffer, state.regions.below);
    assert!(below[0].starts_with(" ✳ Claude · "), "{below:?}");
    assert_no_white(&buffer, "tela inicial");

    // Com uma aba aberta, a caixa volta para o pé, na largura do painel.
    open_agent(&mut app);
    let (_, state) = render(&app, 120, 32);
    assert_eq!(state.regions.input.width, state.regions.panel.width);
    assert_eq!(state.regions.below.height, 0);
    assert_eq!(
        state.regions.input.y + state.regions.input.height,
        state.regions.footer.y
    );
}

#[test]
fn the_home_screen_shrinks_with_the_window() {
    // Do mais alto ao mínimo: a caixa e o agente ficam, a marca encolhe.
    for height in (layout::MIN_HEIGHT..=30).rev() {
        let app = app(80, height);
        let (buffer, state) = render(&app, 80, height);
        let regions = state.regions;
        assert_eq!(regions.input.height, 3, "{height}");
        assert!(regions.input.y >= regions.panel.y, "{height}");
        assert!(
            regions.below.y + regions.below.height <= regions.context.y,
            "{height}: {regions:?}"
        );
        assert_eq!(regions.context.y + 1, regions.footer.y, "{height}");
        if regions.below.height > 0 {
            let below = region_text(&buffer, regions.below);
            assert!(below[0].contains("⌘ Codex"), "{height}: {below:?}");
        }
        assert_no_white(&buffer, "tela inicial pequena");
    }
}

#[test]
fn the_sidebar_can_stay_on_the_right() {
    let mut app = app(100, 30);
    open_agent(&mut app);
    let (_, left) = render(&app, 100, 30);
    command(&mut app, "settings interface.sidebar_side direita");
    let (buffer, state) = render(&app, 100, 30);
    let regions = state.regions;
    // O mesmo tamanho de painel: o programa não é redimensionado.
    assert_eq!(regions.panel.width, left.regions.panel.width);
    assert_eq!(regions.panel.x, 0);
    assert_eq!(regions.divider.x, regions.panel.width);
    assert_eq!(regions.sidebar.x, regions.divider.x + 1);
    assert_eq!(regions.sidebar.x + regions.sidebar.width, 100);
    let sidebar = region_text(&buffer, regions.sidebar);
    assert!(sidebar[0].starts_with(" SESSÕES"), "{sidebar:?}");
    assert!(sidebar[2].starts_with("▌● 01 Novo chat"), "{sidebar:?}");
    assert_eq!(
        buffer[(regions.divider.x, regions.divider.y + 5)].symbol(),
        "│"
    );
    let panel = region_text(&buffer, regions.panel);
    assert!(
        panel[0].starts_with("✦ agente simulado pronto"),
        "{panel:?}"
    );
    // Os cliques seguem as linhas desenhadas.
    // A largura escolhida vale dos dois lados.
    command(&mut app, "settings interface.sidebar_width 30");
    let (_, state) = render(&app, 100, 30);
    assert_eq!(state.regions.sidebar.width, 29);
    assert_eq!(state.regions.sidebar.x, 71);
}

#[test]
fn a_theme_changes_every_color_of_the_interface() {
    let mut app = app(100, 30);
    open_agent(&mut app);
    for name in ["roxo", "verde", "azul", "dracula"] {
        command(&mut app, &format!("settings theme {name}"));
        assert_eq!(app.theme_name(), name);
        let (buffer, state) = render_themed(&app, 100, 30);
        assert_no_white(&buffer, name);
        let scheme = theme::scheme_named(name);
        let rgb = |index: usize| {
            let color = scheme.colors[index];
            Color::Rgb(color.r, color.g, color.b)
        };
        // O fundo, a faixa do cabeçalho e o nome da sessão são os do tema…
        let header = state.regions.header;
        assert_eq!(buffer[(header.x, header.y)].bg, rgb(1), "{name}");
        let sidebar = state.regions.sidebar;
        assert_eq!(buffer[(sidebar.x, sidebar.y + 5)].bg, rgb(0), "{name}");
        assert_eq!(buffer[(sidebar.x + 2, sidebar.y + 1)].fg, rgb(10), "{name}");
        // …e nenhuma cor de fábrica sobra na tela.
        let factory: Vec<Color> = theme::UI_COLORS
            .iter()
            .map(|color| Color::Rgb(color.r, color.g, color.b))
            .collect();
        for cell in buffer.content() {
            assert!(!factory.contains(&cell.fg), "{name}: {:?}", cell.fg);
            assert!(!factory.contains(&cell.bg), "{name}: {:?}", cell.bg);
        }
    }
}

#[test]
fn the_theme_window_lists_the_themes_with_a_sample_of_each() {
    let mut app = app(100, 30);
    assert!(app.offer_theme());
    app.apply(Action::OverlayDown);
    let (buffer, _) = render_themed(&app, 100, 30);
    let screen = text(&buffer);
    for expected in [
        "Tema de cores",
        "1 CLT (padrão)",
        "2 Roxo",
        "3 Verde",
        "4 Azul",
        "5 Drácula",
        "Enter usa o tema · /settings muda depois",
        " TEMA  ↑↓ Experimentar",
    ] {
        assert!(screen.contains(expected), "faltou {expected:?}:\n{screen}");
    }
    assert_no_white(&buffer, "janela de temas");
    // A amostra de cada linha é do tema da linha, mesmo com outro em uso.
    let row = screen
        .lines()
        .position(|line| line.contains("1 CLT (padrão)"))
        .unwrap() as u16;
    let column = line_with(&screen, "1 CLT (padrão)")
        .chars()
        .position(|c| c == '█')
        .unwrap() as u16;
    let text_color = theme::TEXT;
    assert_eq!(
        buffer[(column, row)].fg,
        Color::Rgb(text_color.r, text_color.g, text_color.b)
    );
}

// -- assinaturas na janela de uso ---------------------------------------------

#[test]
fn usage_window_draws_a_bar_per_subscription_limit() {
    let path = fake_codex_path("view-acp", "--plan pro --used 85");
    let (mut app, mut events) = App::new(Setup {
        engine: EngineConfig::default(),
        store: Store::open_in_memory().unwrap(),
        start_dir: std::fs::canonicalize(temp_dir("view")).unwrap(),
        worktrees_dir: temp_dir("view-clt").join("worktrees"),
        agent_path: Some(path.into_os_string()),
        agent_home: Some(temp_dir("view-home")),
        settings: Settings::default(),
        config_file: None,
        panel: layout::panel_size(100, 30, true),
    })
    .unwrap();
    run_command(&mut app, "/usage");
    let (buffer, _) = render(&app, 100, 30);
    assert!(text(&buffer).contains("lendo o uso das assinaturas…"));

    let deadline = std::time::Instant::now() + TIMEOUT;
    let done = loop {
        match events.queries.try_recv() {
            Ok(done) => break done,
            Err(_) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Err(_) => panic!("a leitura das assinaturas não chegou"),
        }
    };
    assert!(app.on_query(done));

    let (buffer, _) = render(&app, 100, 30);
    let screen = text(&buffer);
    assert!(screen.contains(" Assinaturas"), "{screen}");
    assert!(screen.contains(" Codex "), "{screen}");
    assert!(screen.contains("ChatGPT Pro"), "{screen}");
    // 85 % de catorze células: onze cheias.
    let bar = format!(
        "{}{}    85 %  perto do limite · ",
        "█".repeat(11),
        "░".repeat(3)
    );
    assert!(screen.contains(&bar), "{screen}");
    assert!(screen.contains("créditos"), "{screen}");
    assert_no_white(&buffer, "assinaturas na janela de uso");

    // Perto do limite, a barra e o percentual saem na cor de atenção.
    let theme = Theme::new(ColorDepth::TrueColor);
    let warn = theme.color(theme::ORANGE);
    let area = buffer.area;
    let full: Vec<Color> = (0..area.height)
        .flat_map(|y| (0..area.width).map(move |x| (x, y)))
        .filter(|at| buffer[*at].symbol() == "█")
        .map(|at| buffer[at].fg)
        .collect();
    assert_eq!(full.len(), 11);
    assert!(full.iter().all(|color| *color == warn), "{full:?}");
}

// -- a aba de chat (V2.3) -------------------------------------------------------

/// Aplicação com os agentes fictícios que conversam, e um perfil de chat
/// do Codex chamado "Tech Lead" já aberto e pronto.
fn chat_app(width: u16, height: u16) -> (App, clt::app::Events) {
    let (mut app, mut events) = App::new(Setup {
        engine: EngineConfig::default(),
        store: Store::open_in_memory().unwrap(),
        start_dir: std::fs::canonicalize(temp_dir("view-chat")).unwrap(),
        worktrees_dir: temp_dir("view-chat-worktrees"),
        agent_path: Some(common::fake_chat_path("view-chat-bin").into_os_string()),
        agent_home: Some(temp_dir("view-chat-home")),
        settings: Settings::default(),
        config_file: None,
        panel: layout::panel_size(width, height, true),
    })
    .unwrap();
    app.apply(Action::OpenLauncher);
    app.apply(Action::ProfileNew);
    type_form(&mut app, "Tech Lead");
    app.apply(Action::OverlayAccept);
    assert!(
        matches!(app.overlay(), Overlay::Launcher { .. }),
        "{:?}",
        app.overlay()
    );
    app.apply(Action::OverlayAccept);
    assert!(app.active_talk().is_some(), "{:?}", app.notice());
    talk_until(&mut app, &mut events, "a conversa abrir", |app| {
        active_state(app) == AgentState::Idle
    });
    (app, events)
}

/// Entrega os acontecimentos das conversas até `done`.
fn talk_until(
    app: &mut App,
    events: &mut clt::app::Events,
    what: &str,
    done: impl Fn(&App) -> bool,
) {
    let deadline = std::time::Instant::now() + common::TIMEOUT;
    while !done(app) {
        assert!(
            std::time::Instant::now() < deadline,
            "tempo esgotado esperando {what}"
        );
        match events.talks.try_recv() {
            Ok(event) => {
                app.on_talk_event(event);
            }
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(5)),
        }
    }
}

fn send_prompt(app: &mut App, text: &str) {
    app.apply(Action::FocusInput);
    type_prompt(app, text);
    assert!(app.apply(Action::SubmitPrompt));
}

#[test]
fn a_chat_tab_draws_the_conversation_instead_of_a_terminal() {
    let (mut app, mut events) = chat_app(100, 30);
    let (buffer, state) = render(&app, 100, 30);
    // Aberta e sem nada dito ainda: o painel está vazio, e escreve-se
    // embaixo.
    let panel = region_text(&buffer, state.regions.panel).join("\n");
    assert_eq!(panel.trim(), "", "{panel}");
    assert_eq!(app.mode(), Mode::Input);

    send_prompt(&mut app, "oi");
    talk_until(&mut app, &mut events, "a resposta", |app| {
        active_state(app) == AgentState::Idle
    });
    let (buffer, state) = render(&app, 100, 30);
    let panel: Vec<String> = region_text(&buffer, state.regions.panel)
        .into_iter()
        .map(|line| line.trim_end().to_string())
        .collect();
    assert_eq!(
        panel[..6],
        [" você", "  oi", "", " Tech Lead", " pensando", " pong"],
        "{panel:#?}"
    );
    // Quem fala tem a sua cor; nada em branco.
    assert_eq!(
        cells_in(&buffer, theme::BLUE),
        "você".chars().count() + cells_outside(&buffer, &state, theme::BLUE)
    );
    assert_no_white(&buffer, "aba de chat");
    // A aba mostra o agente em repouso, como a de um terminal.
    let tabs = region_text(&buffer, state.regions.tabs).join("");
    assert!(tabs.contains("Tech Lead"), "{tabs}");
}

/// Células na cor `color` fora do painel (o resto da interface também usa
/// as cores do tema).
fn cells_outside(buffer: &Buffer, state: &ViewState, color: clt::terminal::Rgb) -> usize {
    let theme = Theme::new(ColorDepth::TrueColor);
    let panel = state.regions.panel;
    let area = buffer.area;
    (0..area.height)
        .flat_map(|y| (0..area.width).map(move |x| (x, y)))
        .filter(|&(x, y)| {
            let inside = x >= panel.x
                && x < panel.x + panel.width
                && y >= panel.y
                && y < panel.y + panel.height;
            !inside && buffer[(x, y)].fg == theme.color(color) && buffer[(x, y)].symbol() != " "
        })
        .count()
}

#[test]
fn an_approval_is_drawn_with_the_keys_that_answer_it() {
    let (mut app, mut events) = chat_app(100, 30);
    send_prompt(&mut app, "aprovar");
    talk_until(&mut app, &mut events, "o pedido", |app| {
        active_state(app) == AgentState::AwaitingApproval
    });
    let (buffer, state) = render(&app, 100, 30);
    let panel = region_text(&buffer, state.regions.panel).join("\n");
    for expected in [
        "▸ echo ok",
        "em execução",
        "▌ Aprovação",
        "▌ echo ok",
        "▌ [p] permitir  [s] sempre  [r] recusar",
    ] {
        assert!(panel.contains(expected), "faltou {expected:?}:\n{panel}");
    }
    // O pedido chama a atenção na cor de alerta.
    assert!(cells_in(&buffer, theme::ORANGE) >= "▌Aprovação▌echook".chars().count());

    // Com um rascunho na área de entrada, as teclas são dele: o pedido diz
    // como responder.
    type_prompt(&mut app, "x");
    let (buffer, state) = render(&app, 100, 30);
    let panel = region_text(&buffer, state.regions.panel).join("\n");
    assert!(
        panel.contains("▌ apague o rascunho para responder (Ctrl+C)"),
        "{panel}"
    );
    app.apply(Action::Edit(EditOp::Clear));

    app.apply(Action::Approve(clt::acp::chat::Choice::Deny));
    talk_until(&mut app, &mut events, "o fim do turno", |app| {
        active_state(app) == AgentState::Idle
    });
    let (buffer, state) = render(&app, 100, 30);
    let panel = region_text(&buffer, state.regions.panel).join("\n");
    assert!(
        panel.contains("▌ Aprovação · echo ok · recusado"),
        "{panel}"
    );
    assert!(panel.contains("falhou"), "{panel}");
    assert!(panel.contains("recusado"), "{panel}");
    assert_no_white(&buffer, "aprovação respondida");
}

#[test]
fn a_long_conversation_scrolls_and_says_how_far() {
    let (mut app, mut events) = chat_app(80, 14);
    for _ in 0..4 {
        send_prompt(&mut app, "oi");
        talk_until(&mut app, &mut events, "a resposta", |app| {
            active_state(app) == AgentState::Idle
        });
    }
    let (buffer, state) = render(&app, 80, 14);
    let height = usize::from(state.regions.panel.height);
    let panel = region_text(&buffer, state.regions.panel);
    // O fim da conversa fica embaixo.
    assert_eq!(panel[height - 1].trim(), "pong", "{panel:#?}");

    app.apply(Action::Scroll(ScrollTarget::Top));
    let (buffer, state) = render(&app, 80, 14);
    let panel = region_text(&buffer, state.regions.panel);
    assert!(panel[0].contains("você"), "{panel:#?}");
    assert!(
        panel[0].contains(" ↑ "),
        "a marca de rolagem: {:?}",
        panel[0]
    );
    // No começo não há mais para onde subir.
    assert!(!app.apply(Action::Scroll(ScrollTarget::PageUp)));
    assert!(app.apply(Action::Scroll(ScrollTarget::Bottom)));
}

#[test]
fn the_bars_around_a_chat_tab_follow_the_conversation() {
    let (mut app, mut events) = chat_app(120, 30);
    let around = |app: &App| {
        let (buffer, state) = render(app, 120, 30);
        assert_no_white(&buffer, "aba de chat");
        (
            region_text(&buffer, state.regions.context).join(""),
            region_text(&buffer, state.regions.input).join("\n"),
            region_text(&buffer, state.regions.footer).join(""),
        )
    };
    // Em repouso: o contexto ainda não é conhecido — N/D, nunca um palpite.
    let (context, input, footer) = around(&app);
    assert!(context.contains("⌘ Tech Lead"), "{context}");
    assert!(context.contains("Contexto: N/D"), "{context}");
    assert!(input.contains("Digite o prompt · Enter envia"), "{input}");
    assert!(
        footer.contains("Enter Enviar") && !footer.contains("Terminal"),
        "{footer}"
    );

    send_prompt(&mut app, "demorar");
    talk_until(&mut app, &mut events, "o começo da resposta", |app| {
        app.active_talk()
            .is_some_and(|talk| talk.entries.len() == 2)
    });
    let (context, input, footer) = around(&app);
    assert!(context.contains("Estado: trabalhando"), "{context}");
    assert!(
        input.contains("Tech Lead está respondendo · Esc interrompe"),
        "{input}"
    );
    assert!(footer.contains("Esc Interromper"), "{footer}");
    // No pé da conversa, o que o agente faz e há quanto tempo.
    let (buffer, _) = render(&app, 120, 30);
    let screen = text(&buffer);
    assert!(screen.contains(" Respondendo… ("), "{screen}");
    assert_no_white(&buffer, "agente trabalhando");
    app.apply(Action::CancelTurn);
    talk_until(&mut app, &mut events, "o fim do turno", |app| {
        app.active_talk()
            .is_some_and(|talk| talk.activity().is_none())
    });
    let (buffer, _) = render(&app, 120, 30);
    assert!(
        !text(&buffer).contains("Respondendo…"),
        "parado, a linha some"
    );
    app.apply(Action::CancelTurn);
    talk_until(&mut app, &mut events, "a interrupção", |app| {
        active_state(app) == AgentState::Idle
    });

    send_prompt(&mut app, "aprovar");
    talk_until(&mut app, &mut events, "o pedido", |app| {
        active_state(app) == AgentState::AwaitingApproval
    });
    let (context, input, footer) = around(&app);
    assert!(
        context.contains("Estado: aguardando aprovação"),
        "{context}"
    );
    assert!(
        input.contains("Tech Lead pede aprovação: responda com as teclas do pedido"),
        "{input}"
    );
    assert!(footer.contains("APROVAÇÃO"), "{footer}");
    app.apply(Action::Approve(clt::acp::chat::Choice::AllowOnce));
    talk_until(&mut app, &mut events, "o fim do turno", |app| {
        active_state(app) == AgentState::Idle
    });

    // Depois de um turno que informa o uso, a barra mostra o contexto.
    send_prompt(&mut app, "oi");
    talk_until(&mut app, &mut events, "a resposta", |app| {
        active_state(app) == AgentState::Idle
    });
    let (context, _, _) = around(&app);
    assert!(context.contains("Contexto: 0% de 200 mil"), "{context}");
}

#[test]
fn an_edit_is_drawn_closed_then_open_with_its_colours() {
    let (mut app, mut events) = chat_app(100, 30);
    send_prompt(&mut app, "editar");
    talk_until(&mut app, &mut events, "o fim do turno", |app| {
        active_state(app) == AgentState::Idle
    });
    let (buffer, state) = render(&app, 100, 30);
    let panel = region_text(&buffer, state.regions.panel).join("\n");
    assert!(panel.contains("▸ alterar nota.txt"), "{panel}");
    assert!(panel.contains("+1 −1 · "), "{panel}");
    assert!(!panel.contains("- dois"), "recolhido: {panel}");
    let footer = region_text(&buffer, state.regions.footer).join("");
    assert!(footer.contains("Ctrl+O Detalhes"), "{footer}");
    let (green, red) = (
        cells_in(&buffer, theme::GREEN),
        cells_in(&buffer, theme::RED),
    );

    assert!(app.apply(Action::ToggleDetails));
    let (buffer, state) = render(&app, 100, 30);
    let panel = region_text(&buffer, state.regions.panel).join("\n");
    for expected in ["▾ alterar nota.txt", "    um", "  - dois", "  + três"] {
        assert!(panel.contains(expected), "faltou {expected:?}:\n{panel}");
    }
    // O que entrou em verde, o que saiu em vermelho.
    assert_eq!(
        cells_in(&buffer, theme::GREEN),
        green + "+três".chars().count()
    );
    assert_eq!(cells_in(&buffer, theme::RED), red + "-dois".chars().count());
    assert_no_white(&buffer, "diff aberto");
}

#[test]
fn the_chat_context_bar_says_the_model_the_effort_and_the_mode() {
    let (mut app, mut events) = chat_app(140, 30);
    talk_until(&mut app, &mut events, "a conversa aberta", |app| {
        active_state(app) == AgentState::Idle
    });
    let (buffer, state) = render(&app, 140, 30);
    let bar = region_text(&buffer, state.regions.context).join("");
    // Como o agente os chama.
    assert!(bar.contains("Modelo: Modelo Fictício · medium"), "{bar}");
    assert!(bar.contains("Modo: Somente leitura"), "{bar}");
    assert_no_white(&buffer, "barra do chat");
}

#[test]
fn the_bar_of_a_chat_tab_shows_the_limits_of_the_subscription() {
    let (mut app, mut events) = chat_app(160, 30);
    // A conversa abriu: a leitura das assinaturas foi pedida, em segundo
    // plano, e a barra ainda não tem o que mostrar.
    let bar = |app: &App| {
        let (buffer, state) = render(app, 160, 30);
        assert_no_white(&buffer, "barra com limites");
        region_text(&buffer, state.regions.context).join("")
    };
    assert!(!bar(&app).contains("Uso:"));
    let deadline = std::time::Instant::now() + common::TIMEOUT;
    while app.plan_limits(clt::agents::Provider::Codex).is_empty() {
        assert!(
            std::time::Instant::now() < deadline,
            "leitura das assinaturas"
        );
        match events.queries.try_recv() {
            Ok(done) => {
                app.on_query(done);
            }
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(5)),
        }
    }
    // O agente fictício informa um limite semanal.
    let text = bar(&app);
    assert!(text.contains("Uso: sem "), "{text}");
    assert!(text.contains('%'), "{text}");
}

#[test]
fn ctrl_c_interrupts_the_agent_that_is_answering() {
    use crossterm::event::{KeyCode, KeyEvent};
    let (mut app, mut events) = chat_app(100, 30);
    let (_, state) = render(&app, 100, 30);
    let ctrl_c = || Event::Key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
    let ctrl_t = Event::Key(KeyEvent::new(KeyCode::Char('t'), KeyModifiers::CONTROL));
    assert_eq!(map_event(ctrl_t, &app, &state), Some(Action::OpenLauncher));
    // Em repouso, na entrada ele só limpa o rascunho.
    assert_ne!(map_event(ctrl_c(), &app, &state), Some(Action::CancelTurn));
    // "demorar" deixa o agente fictício respondendo.
    send_prompt(&mut app, "demorar");
    talk_until(&mut app, &mut events, "o turno começar", |app| {
        app.turn_running()
    });
    assert_eq!(map_event(ctrl_c(), &app, &state), Some(Action::CancelTurn));
    app.apply(Action::FocusNavigation);
    assert_eq!(map_event(ctrl_c(), &app, &state), Some(Action::CancelTurn));
    app.apply(Action::CancelTurn);
    talk_until(&mut app, &mut events, "a interrupção", |app| {
        active_state(app) == AgentState::Idle
    });
    assert_eq!(map_event(ctrl_c(), &app, &state), Some(Action::AskQuit));
    // A pergunta conta o agente do chat, que não é um terminal.
    app.apply(Action::AskQuit);
    let screen = text(&render(&app, 100, 30).0);
    assert!(
        screen.contains("1 processo em execução será encerrado."),
        "{screen}"
    );
    // Um segundo Ctrl+C desfaz a janela, em vez de sair.
    assert_eq!(
        map_event(ctrl_c(), &app, &state),
        Some(Action::OverlayCancel)
    );
}

#[test]
fn the_wheel_scrolls_the_sidebar_without_changing_the_selection() {
    let mut app = app(100, 30);
    for _ in 0..19 {
        new_chat(&mut app);
    }
    app.apply(Action::SelectRow(1));
    let mut state = ViewState::default();
    let draw = |app: &App, state: &mut ViewState| {
        let mut terminal = Terminal::new(TestBackend::new(100, 14)).unwrap();
        let theme = Theme::new(ColorDepth::TrueColor);
        terminal
            .draw(|frame| view::render(frame, app, &theme, state))
            .unwrap();
        region_text(terminal.backend().buffer(), state.regions.sidebar)
    };
    let first = draw(&app, &mut state);
    assert!(first[2].starts_with("▌○ 01"), "{first:?}");

    // A roda desce a lista sem trocar a seleção, até o último chat.
    let over = Event::Mouse(MouseEvent {
        kind: MouseEventKind::ScrollDown,
        column: state.regions.sidebar.x + 2,
        row: state.regions.sidebar.y + 3,
        modifiers: KeyModifiers::NONE,
    });
    let turn = map_event(over, &app, &state).expect("a roda rola a barra");
    assert_eq!(turn, Action::ScrollSidebar(3));
    for _ in 0..20 {
        app.apply(Action::ScrollSidebar(3));
        draw(&app, &mut state);
    }
    let last = draw(&app, &mut state);
    assert!(last.last().unwrap().contains(" 20 "), "{last:?}");
    assert!(!last.iter().any(|row| row.contains(" 01 ")), "{last:?}");
    // Voltar a subir responde na hora.
    app.apply(Action::ScrollSidebar(-3));
    assert_ne!(draw(&app, &mut state), last);
    // Mudar a seleção traz a lista até ela.
    app.apply(Action::NextRow);
    let back = draw(&app, &mut state);
    assert!(back.iter().any(|row| row.starts_with("▌○ 02")), "{back:?}");
}

#[test]
fn interrupting_brings_the_last_prompt_back_to_an_empty_input() {
    let (mut app, mut events) = chat_app(100, 30);
    let interrupt = |app: &mut App, events: &mut clt::app::Events| {
        assert!(app.apply(Action::CancelTurn));
        talk_until(app, events, "a interrupção", |app| {
            active_state(app) == AgentState::Idle
        });
    };
    let draft = |app: &App| app.draft().expect("chat").text().to_string();
    send_prompt(&mut app, "demorar muito");
    assert_eq!(draft(&app), "");
    interrupt(&mut app, &mut events);
    assert_eq!(draft(&app), "demorar muito");

    // Com algo já escrito, o rascunho é do usuário.
    app.apply(Action::Edit(EditOp::Clear));
    send_prompt(&mut app, "demorar outra vez");
    type_prompt(&mut app, "novo texto");
    interrupt(&mut app, &mut events);
    assert_eq!(draft(&app), "novo texto");
}

#[test]
fn the_team_window_fits_and_says_who_is_in() {
    let dir = std::fs::canonicalize(temp_dir("view-time")).unwrap();
    let mut app = app_in(&dir, 80, 24);
    let fake = FakeCli::worker("codex");
    for name in ["Um", "Um agente de nome bem comprido"] {
        add_profile(&mut app, name, &[("Executável", &fake.path())]);
    }
    app.apply(Action::OverlayCancel);
    assert!(app.offer_team());
    let screen = text(&render(&app, 80, 24).0);
    assert!(screen.contains("Trabalhar em equipe em"), "{screen}");
    app.apply(Action::OverlayAccept);
    app.apply(Action::Edit(EditOp::Right));
    let screen = text(&render(&app, 80, 24).0);
    let lead = line_with(&screen, "TechLead");
    for expected in ["[x] TechLead", "‹ Um agente", "› ", "lidera"] {
        assert!(lead.contains(expected), "faltou {expected:?}: {lead}");
    }
    assert!(line_with(&screen, "Backend").contains("[ ] Backend"));
    for expected in [" EQUIPE ", "O que faz", ".clt/roles/TechLead.md"] {
        assert!(screen.contains(expected), "faltou {expected:?}:\n{screen}");
    }
}
