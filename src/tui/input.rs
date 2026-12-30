//! Tradução dos eventos do terminal hospedeiro em ações da aplicação.
//!
//! É aqui que os modos de interação ganham efeito: a mesma tecla vira uma
//! ação de navegação, um comando de janela ou bytes para o programa.

use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton as HostButton, MouseEvent,
    MouseEventKind,
};
use ratatui::layout::{Position, Rect};

use super::layout;
use super::view::ViewState;
use crate::app::prompt::EditOp;
use crate::app::{Action, App, Mode, Overlay};
use crate::terminal::{
    Key, KeyInput, KeyKind, Mods, MouseButton, MouseInput, MouseKind, ScrollTarget,
};

/// Converte um evento do hospedeiro na ação correspondente, se houver.
pub fn map_event(event: Event, app: &App, view: &ViewState) -> Option<Action> {
    match event {
        Event::Key(key) => map_key(key, app),
        Event::Mouse(mouse) => map_mouse(mouse, app, view),
        Event::Paste(text) => match (app.overlay(), app.mode()) {
            (Overlay::Side(panel), _) if panel.editor().is_some() => {
                Some(Action::Edit(EditOp::Insert(text)))
            }
            (Overlay::None, Mode::Terminal) => Some(Action::Paste(text)),
            (Overlay::None, Mode::Input) | (Overlay::Form(_) | Overlay::Commands(_), _) => {
                Some(Action::Edit(EditOp::Insert(text)))
            }
            _ => None,
        },
        Event::Resize(cols, rows) => Some(Action::PanelResized(layout::panel_size(
            cols,
            rows,
            layout::Side::of(app),
        ))),
        Event::FocusGained => Some(Action::HostFocus(true)),
        Event::FocusLost => Some(Action::HostFocus(false)),
    }
}

fn map_key(key: KeyEvent, app: &App) -> Option<Action> {
    let pressed = key.kind != KeyEventKind::Release;
    // O ditado. No modo Terminal a tecla é do programa.
    if key.code == KeyCode::F(2)
        && matches!(app.overlay(), Overlay::None)
        && app.mode() != Mode::Terminal
    {
        return (key.kind == KeyEventKind::Press).then_some(Action::ToggleDictation);
    }
    // O programa em foco encerrou enquanto o usuário digitava: o resto da
    // frase não vira comando de navegação nem resposta a uma confirmação.
    if app.mode() == Mode::Navigation && app.swallows_keys() {
        return pressed.then_some(Action::TypeAhead);
    }
    match app.overlay() {
        Overlay::None => match app.mode() {
            Mode::Terminal => terminal_key(key),
            // Com o agente respondendo, o Ctrl+C o interrompe em vez de sair.
            Mode::Navigation => pressed
                .then(|| match navigation_key(key) {
                    Some(Action::AskQuit) if app.turn_running() => Some(Action::CancelTurn),
                    other => other,
                })
                .flatten(),
            Mode::Input => pressed
                .then(|| talk_key(key, app).unwrap_or_else(|| input_key(key)))
                .flatten(),
        },
        overlay => pressed
            .then(|| overlay_key(key, overlay, app.confirm_ready()))
            .flatten(),
    }
}

/// Atalho que devolve o controle ao CLT a partir do modo Terminal.
///
/// Esc não serve para isso: Codex, Claude Code e Antigravity usam Esc para
/// interromper o agente. `Ctrl+]` não é usado por nenhum dos três. Terminais
/// sem o protocolo kitty entregam esse atalho como `Ctrl+5` (byte 0x1D).
fn is_leave_chord(key: &KeyEvent) -> bool {
    key.modifiers.contains(KeyModifiers::CONTROL)
        && matches!(key.code, KeyCode::Char(']') | KeyCode::Char('5'))
}

fn terminal_key(key: KeyEvent) -> Option<Action> {
    if is_leave_chord(&key) {
        return (key.kind != KeyEventKind::Release).then_some(Action::FocusNavigation);
    }
    to_key_input(key).map(Action::Key)
}

fn navigation_key(key: KeyEvent) -> Option<Action> {
    if key.modifiers.contains(KeyModifiers::CONTROL) {
        return match key.code {
            KeyCode::Char('c' | 'C') => Some(Action::AskQuit),
            _ => None,
        };
    }
    Some(match key.code {
        KeyCode::Up | KeyCode::Char('k') => Action::PrevRow,
        KeyCode::Down | KeyCode::Char('j') => Action::NextRow,
        KeyCode::Left | KeyCode::Char('h') => Action::PrevTab,
        KeyCode::Right | KeyCode::Char('l') => Action::NextTab,
        KeyCode::Enter => Action::FocusTerminal,
        KeyCode::Char('i') => Action::FocusInput,
        KeyCode::Char('a') => Action::NextAttention,
        KeyCode::Tab => Action::FocusNext,
        KeyCode::BackTab => Action::FocusPrev,
        KeyCode::Char('n') => Action::OpenLauncher,
        KeyCode::Char('c') => Action::NewChat,
        KeyCode::Char('S') => Action::NewSession,
        KeyCode::Char('C') => Action::NewTalk,
        KeyCode::Char('r') => Action::Rename,
        KeyCode::Char('d') => Action::Remove,
        // As maiúsculas são da sessão do chat selecionado.
        KeyCode::Char('R') => Action::RenameSession,
        KeyCode::Char('D') => Action::RemoveSession,
        KeyCode::Char('b') => Action::ToggleSidebar,
        KeyCode::Char('o') => Action::ToggleDetails,
        KeyCode::Char('x') => Action::CloseTab,
        KeyCode::Char('q') => Action::Quit,
        KeyCode::Char('?') => Action::ToggleHelp,
        KeyCode::Char('/') => Action::OpenCommands,
        KeyCode::PageUp => Action::Scroll(ScrollTarget::PageUp),
        KeyCode::PageDown => Action::Scroll(ScrollTarget::PageDown),
        KeyCode::Home => Action::Scroll(ScrollTarget::Top),
        KeyCode::End => Action::Scroll(ScrollTarget::Bottom),
        KeyCode::Char(c @ '1'..='9') => Action::SelectTab(c as usize - '1' as usize),
        _ => return None,
    })
}

/// O que uma tecla do modo Entrada faz numa aba de chat, quando não é
/// editar o rascunho. `None`: a tecla segue para a edição.
fn talk_key(key: KeyEvent, app: &App) -> Option<Option<Action>> {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let alt = key.modifiers.contains(KeyModifiers::ALT);
    match key.code {
        // Um pedido de aprovação à espera, com a área de entrada vazia: as
        // letras respondem a ele. Logo que o pedido aparece elas não valem
        // nada — o que se digitava não aprova coisa alguma — e nunca viram
        // texto, para não se trocar uma resposta por um rascunho.
        KeyCode::Char(c)
            if !ctrl
                && !alt
                && app.approval_pending()
                && app.draft().is_none_or(|draft| draft.is_blank()) =>
        {
            let answer = app
                .approval_keys(std::time::Instant::now())
                .and_then(|offered| {
                    crate::app::talk::choice_of(c.to_ascii_lowercase())
                        .filter(|choice| offered.contains(choice))
                })
                .map(Action::Approve);
            Some(answer)
        }
        // Como nos CLIs: Esc ou Ctrl+C interrompem o agente que está
        // respondendo. Com um rascunho, o Ctrl+C primeiro o limpa.
        KeyCode::Esc if app.turn_running() => Some(Some(Action::CancelTurn)),
        KeyCode::Char('c' | 'C')
            if ctrl
                && !alt
                && app.turn_running()
                && app.draft().is_none_or(|draft| draft.is_blank()) =>
        {
            Some(Some(Action::CancelTurn))
        }
        KeyCode::Char('y') if ctrl && !alt && app.active_talk().is_some() => {
            Some(Some(Action::CopyAnswer))
        }
        KeyCode::Char('o') if ctrl && !alt && app.active_talk().is_some() => {
            Some(Some(Action::ToggleDetails))
        }
        _ => None,
    }
}

/// Teclas do modo Entrada: edição do rascunho de prompt.
///
/// `Enter` envia. Nova linha: `Alt+Enter`, `Ctrl+J` ou — em terminais com o
/// protocolo de teclado kitty, os únicos que a distinguem — `Shift+Enter`.
fn input_key(key: KeyEvent) -> Option<Action> {
    if is_leave_chord(&key) {
        return Some(Action::FocusNavigation);
    }
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let alt = key.modifiers.contains(KeyModifiers::ALT);
    let shift = key.modifiers.contains(KeyModifiers::SHIFT);
    let word = ctrl || alt;
    let edit = |op: EditOp| Some(Action::Edit(op));

    match key.code {
        KeyCode::Esc => Some(Action::FocusNavigation),
        KeyCode::Tab => Some(Action::FocusNext),
        KeyCode::BackTab => Some(Action::FocusPrev),
        KeyCode::Enter if alt || shift || ctrl => edit(EditOp::Newline),
        KeyCode::Enter => Some(Action::SubmitPrompt),
        KeyCode::Backspace if word => edit(EditOp::DeleteWordBack),
        KeyCode::Backspace => edit(EditOp::Backspace),
        KeyCode::Delete => edit(EditOp::Delete),
        KeyCode::Left if word => edit(EditOp::WordLeft),
        KeyCode::Right if word => edit(EditOp::WordRight),
        KeyCode::Left => edit(EditOp::Left),
        KeyCode::Right => edit(EditOp::Right),
        KeyCode::Up => edit(EditOp::Up),
        KeyCode::Down => edit(EditOp::Down),
        KeyCode::Home if ctrl => edit(EditOp::Start),
        KeyCode::End if ctrl => edit(EditOp::Finish),
        KeyCode::Home => edit(EditOp::Home),
        KeyCode::End => edit(EditOp::End),
        // O histórico do terminal continua ao alcance enquanto se escreve.
        KeyCode::PageUp => Some(Action::Scroll(ScrollTarget::PageUp)),
        KeyCode::PageDown => Some(Action::Scroll(ScrollTarget::PageDown)),
        KeyCode::Char(c) if ctrl && !alt => match c.to_ascii_lowercase() {
            'j' => edit(EditOp::Newline),
            // Aba nova, sem sair da área de entrada.
            't' => Some(Action::OpenLauncher),
            'a' => edit(EditOp::Home),
            'e' => edit(EditOp::End),
            // Terminais sem o protocolo kitty enviam Ctrl+H para Ctrl+Backspace;
            // alguns, para o próprio Backspace. Apagar um caractere serve aos dois.
            'h' => edit(EditOp::Backspace),
            'w' => edit(EditOp::DeleteWordBack),
            'u' => edit(EditOp::DeleteToLineStart),
            'k' => edit(EditOp::DeleteToLineEnd),
            'c' => edit(EditOp::Clear),
            _ => None,
        },
        KeyCode::Char(c) if alt && !ctrl => match c {
            'b' => edit(EditOp::WordLeft),
            'f' => edit(EditOp::WordRight),
            _ => None,
        },
        KeyCode::Char(c) => edit(EditOp::Insert(c.to_string())),
        _ => None,
    }
}

/// Teclas do editor do painel: o que se digita é texto do arquivo.
fn editor_key(key: KeyEvent) -> Option<Action> {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let alt = key.modifiers.contains(KeyModifiers::ALT);
    let word = ctrl || alt;
    let edit = |op| Some(Action::Edit(op));
    match key.code {
        KeyCode::Enter => edit(EditOp::Newline),
        KeyCode::Tab => edit(EditOp::Insert("\t".to_string())),
        KeyCode::Backspace if word => edit(EditOp::DeleteWordBack),
        KeyCode::Backspace => edit(EditOp::Backspace),
        KeyCode::Delete => edit(EditOp::Delete),
        KeyCode::Left if word => edit(EditOp::WordLeft),
        KeyCode::Right if word => edit(EditOp::WordRight),
        KeyCode::Left => edit(EditOp::Left),
        KeyCode::Right => edit(EditOp::Right),
        KeyCode::Up => edit(EditOp::Up),
        KeyCode::Down => edit(EditOp::Down),
        KeyCode::Home if ctrl => edit(EditOp::Start),
        KeyCode::End if ctrl => edit(EditOp::Finish),
        KeyCode::Home => edit(EditOp::Home),
        KeyCode::End => edit(EditOp::End),
        KeyCode::PageUp => Some(Action::Scroll(ScrollTarget::PageUp)),
        KeyCode::PageDown => Some(Action::Scroll(ScrollTarget::PageDown)),
        KeyCode::Char(c) if ctrl && !alt => match c.to_ascii_lowercase() {
            's' => Some(Action::SaveFile),
            'z' => Some(Action::UndoEdit),
            // Ctrl+H é o que muitos terminais mandam para apagar.
            'h' => edit(EditOp::Backspace),
            'w' => edit(EditOp::DeleteWordBack),
            _ => None,
        },
        KeyCode::Char(c) => edit(EditOp::Insert(c.to_string())),
        _ => None,
    }
}

/// A tecla que confirma: `y` em inglês, `s` em português.
fn yes_key() -> char {
    crate::tr!('y', 's')
}

/// Teclas de uma janela sobreposta. `confirm_ready` diz se uma confirmação
/// já está na tela há tempo bastante para aceitar o "sim".
fn overlay_key(key: KeyEvent, overlay: &Overlay, confirm_ready: bool) -> Option<Action> {
    let cancel = matches!(key.code, KeyCode::Esc)
        || (key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c'));
    if cancel {
        return Some(Action::OverlayCancel);
    }
    match overlay {
        Overlay::None => None,
        Overlay::Help => Some(Action::OverlayCancel),
        Overlay::Themes { .. } => Some(match key.code {
            KeyCode::Up | KeyCode::Char('k') => Action::OverlayUp,
            KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab => Action::OverlayDown,
            KeyCode::Enter => Action::OverlayAccept,
            KeyCode::Char('q') => Action::OverlayCancel,
            KeyCode::Char(c @ '1'..='9') => Action::OverlayPick(c as usize - '1' as usize),
            _ => return None,
        }),
        Overlay::Launcher { .. } => Some(match key.code {
            KeyCode::Up | KeyCode::Char('k') => Action::OverlayUp,
            KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab => Action::OverlayDown,
            KeyCode::Enter => Action::OverlayAccept,
            KeyCode::Char('q') => Action::OverlayCancel,
            KeyCode::Char('r') => Action::LauncherContinue,
            KeyCode::Char('a') => Action::ProfileNew,
            KeyCode::Char('e') => Action::ProfileEdit,
            KeyCode::Char('d') => Action::ProfileRemove,
            KeyCode::Char(c @ '1'..='9') => Action::OverlayPick(c as usize - '1' as usize),
            _ => return None,
        }),
        // Com o Git trabalhando, só existe um pedido possível: parar. Ctrl+C
        // vale o mesmo que Esc, pois é o que se tenta diante de algo travado.
        Overlay::Form(form) if form.is_busy() => {
            let ctrl_c = key.modifiers.contains(KeyModifiers::CONTROL)
                && matches!(key.code, KeyCode::Char('c' | 'C'));
            (ctrl_c || key.code == KeyCode::Esc || is_leave_chord(&key))
                .then_some(Action::OverlayCancel)
        }
        Overlay::Form(_) => form_key(key),
        Overlay::Commands(_) => command_key(key),
        Overlay::Side(panel) if panel.editor().is_some() => editor_key(key),
        Overlay::Side(_) => Some(match key.code {
            KeyCode::Up | KeyCode::Char('k') => Action::OverlayUp,
            KeyCode::Down | KeyCode::Char('j') => Action::OverlayDown,
            KeyCode::PageUp => Action::Scroll(ScrollTarget::PageUp),
            KeyCode::PageDown | KeyCode::Char(' ') => Action::Scroll(ScrollTarget::PageDown),
            KeyCode::Home => Action::Scroll(ScrollTarget::Top),
            KeyCode::End => Action::Scroll(ScrollTarget::Bottom),
            KeyCode::Enter | KeyCode::Right => Action::OverlayAccept,
            KeyCode::Left | KeyCode::Backspace | KeyCode::Char('q') => Action::OverlayCancel,
            _ => return None,
        }),
        Overlay::Info(_) => Some(match key.code {
            KeyCode::Up | KeyCode::Char('k') => Action::OverlayUp,
            KeyCode::Down | KeyCode::Char('j') => Action::OverlayDown,
            KeyCode::PageUp => Action::Scroll(ScrollTarget::PageUp),
            KeyCode::PageDown | KeyCode::Char(' ') => Action::Scroll(ScrollTarget::PageDown),
            KeyCode::Home => Action::Scroll(ScrollTarget::Top),
            KeyCode::End => Action::Scroll(ScrollTarget::Bottom),
            KeyCode::Enter | KeyCode::Char('q') => Action::OverlayCancel,
            _ => return None,
        }),
        // Confirmações exigem uma resposta explícita. Só o "sim" do idioma, sem Ctrl
        // nem Alt, confirmam — e não nos primeiros instantes, quando ainda
        // podem ser o resto de uma palavra. Qualquer outra tecla (Enter
        // inclusive) cancela: quem digita sem ver a janela a desfaz, em vez
        // de chegar, letras depois, a um "s".
        Overlay::Confirm(_) => {
            let chord = key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER);
            match key.code {
                KeyCode::Modifier(_) => None,
                // Só a tecla que a janela mostra, no idioma em uso.
                KeyCode::Char(c) if !chord && c.to_ascii_lowercase() == yes_key() => {
                    confirm_ready.then_some(Action::OverlayAccept)
                }
                _ => Some(Action::OverlayCancel),
            }
        }
    }
}

/// Teclas de um formulário: as mesmas de edição da área de entrada. `Enter`
/// confirma, `Tab` troca de campo e as setas verticais percorrem os campos e
/// as opções. A nova linha (`Alt+Enter`) chega ao formulário, que só a aceita
/// em campos de várias linhas.
fn form_key(key: KeyEvent) -> Option<Action> {
    match input_key(key)? {
        Action::SubmitPrompt => Some(Action::OverlayAccept),
        Action::FocusNavigation => Some(Action::OverlayCancel),
        Action::Edit(EditOp::Up) => Some(Action::OverlayUp),
        Action::Edit(EditOp::Down) => Some(Action::OverlayDown),
        Action::Scroll(_) => None,
        other => Some(other),
    }
}

/// Teclas da biblioteca de comandos: as de edição de uma linha. `Enter`
/// executa, `Tab` completa com a opção marcada e as setas verticais
/// percorrem as opções.
fn command_key(key: KeyEvent) -> Option<Action> {
    match input_key(key)? {
        Action::SubmitPrompt => Some(Action::OverlayAccept),
        Action::FocusNavigation => Some(Action::OverlayCancel),
        Action::FocusNext => Some(Action::Complete),
        Action::FocusPrev | Action::Edit(EditOp::Up) => Some(Action::OverlayUp),
        Action::Edit(EditOp::Down) => Some(Action::OverlayDown),
        Action::Edit(EditOp::Newline) | Action::Scroll(_) => None,
        other => Some(other),
    }
}

/// Converte uma tecla do hospedeiro para o tipo neutro do motor.
pub fn to_key_input(key: KeyEvent) -> Option<KeyInput> {
    let code = match key.code {
        KeyCode::Char(c) => Key::Char(c),
        KeyCode::Enter => Key::Enter,
        KeyCode::Tab => Key::Tab,
        KeyCode::BackTab => Key::BackTab,
        KeyCode::Backspace => Key::Backspace,
        KeyCode::Esc => Key::Esc,
        KeyCode::Left => Key::Left,
        KeyCode::Right => Key::Right,
        KeyCode::Up => Key::Up,
        KeyCode::Down => Key::Down,
        KeyCode::Home => Key::Home,
        KeyCode::End => Key::End,
        KeyCode::PageUp => Key::PageUp,
        KeyCode::PageDown => Key::PageDown,
        KeyCode::Insert => Key::Insert,
        KeyCode::Delete => Key::Delete,
        KeyCode::F(n @ 1..=12) => Key::F(n),
        _ => return None,
    };
    Some(KeyInput {
        key: code,
        mods: to_mods(key.modifiers),
        kind: match key.kind {
            KeyEventKind::Press => KeyKind::Press,
            KeyEventKind::Repeat => KeyKind::Repeat,
            KeyEventKind::Release => KeyKind::Release,
        },
    })
}

fn to_mods(modifiers: KeyModifiers) -> Mods {
    Mods {
        shift: modifiers.contains(KeyModifiers::SHIFT),
        alt: modifiers.contains(KeyModifiers::ALT),
        ctrl: modifiers.contains(KeyModifiers::CONTROL),
    }
}

fn map_mouse(mouse: MouseEvent, app: &App, view: &ViewState) -> Option<Action> {
    let position = Position::new(mouse.column, mouse.row);
    // No painel à direita, a roda rola e o clique abre o arquivo.
    if matches!(app.overlay(), Overlay::Side(_)) {
        if !view.side_area.contains(position) {
            return None;
        }
        return match mouse.kind {
            MouseEventKind::ScrollUp => Some(Action::Scroll(ScrollTarget::Lines(3))),
            MouseEventKind::ScrollDown => Some(Action::Scroll(ScrollTarget::Lines(-3))),
            MouseEventKind::Down(HostButton::Left) if view.editor_hit.is_some() => {
                view.editor_hit.and_then(|hit| {
                    let line = hit.first + usize::from(mouse.row.checked_sub(hit.y)?);
                    let col = hit.shift + usize::from(mouse.column.saturating_sub(hit.x));
                    Some(Action::PlaceCursor { line, col })
                })
            }
            MouseEventKind::Down(HostButton::Left) => view
                .side_hits
                .iter()
                .find(|hit| hit.y == mouse.row)
                .map(|hit| Action::OverlayPick(hit.index)),
            _ => None,
        };
    }
    if *app.overlay() != Overlay::None {
        return None;
    }
    let regions = &view.regions;

    let left_press = matches!(mouse.kind, MouseEventKind::Down(HostButton::Left));
    if regions.sidebar.contains(position) || regions.divider.contains(position) {
        match mouse.kind {
            MouseEventKind::ScrollUp => return Some(Action::ScrollSidebar(-3)),
            MouseEventKind::ScrollDown => return Some(Action::ScrollSidebar(3)),
            _ => {}
        }
        if !left_press {
            return None;
        }
        // Clicar em uma sessão ou chat seleciona a linha; em qualquer outro
        // ponto da barra, só traz o foco para a navegação.
        return Some(
            view.row_hits
                .iter()
                .find(|hit| hit.y == mouse.row && regions.sidebar.contains(position))
                .map_or(Action::FocusNavigation, |hit| Action::SelectRow(hit.index)),
        );
    }
    if regions.input.contains(position) {
        return left_press.then_some(Action::FocusInput);
    }

    if regions.tabs.contains(position) || regions.rule.contains(position) {
        if !matches!(mouse.kind, MouseEventKind::Down(HostButton::Left)) {
            return None;
        }
        return view
            .tab_hits
            .iter()
            .find(|hit| (hit.start..hit.end).contains(&mouse.column))
            .map(|hit| Action::SelectTab(hit.index));
    }

    if !regions.panel.contains(position) {
        return None;
    }
    // Numa aba de chat a conversa é do CLT: a roda a rola, três linhas por vez.
    if app.active_talk().is_some() {
        return match mouse.kind {
            MouseEventKind::ScrollUp => Some(Action::Scroll(ScrollTarget::Lines(3))),
            MouseEventKind::ScrollDown => Some(Action::Scroll(ScrollTarget::Lines(-3))),
            _ => None,
        };
    }
    let button = |b: HostButton| match b {
        HostButton::Left => MouseButton::Left,
        HostButton::Middle => MouseButton::Middle,
        HostButton::Right => MouseButton::Right,
    };
    let (kind, button) = match mouse.kind {
        MouseEventKind::Down(b) => (MouseKind::Press, Some(button(b))),
        MouseEventKind::Up(b) => (MouseKind::Release, Some(button(b))),
        MouseEventKind::Drag(b) => (MouseKind::Drag, Some(button(b))),
        MouseEventKind::Moved => (MouseKind::Move, None),
        MouseEventKind::ScrollUp => (MouseKind::Press, Some(MouseButton::WheelUp)),
        MouseEventKind::ScrollDown => (MouseKind::Press, Some(MouseButton::WheelDown)),
        MouseEventKind::ScrollLeft | MouseEventKind::ScrollRight => return None,
    };
    Some(Action::Mouse(MouseInput {
        kind,
        button,
        col: mouse.column - panel_origin(regions.panel).0,
        row: mouse.row - panel_origin(regions.panel).1,
        mods: to_mods(mouse.modifiers),
    }))
}

fn panel_origin(panel: Rect) -> (u16, u16) {
    (panel.x, panel.y)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
        KeyEvent::new(code, modifiers)
    }

    #[test]
    fn leave_chord_in_both_host_encodings() {
        // Com protocolo kitty no hospedeiro.
        assert!(is_leave_chord(&key(
            KeyCode::Char(']'),
            KeyModifiers::CONTROL
        )));
        // Codificação legada: 0x1D chega como Ctrl+5.
        assert!(is_leave_chord(&key(
            KeyCode::Char('5'),
            KeyModifiers::CONTROL
        )));
        assert!(!is_leave_chord(&key(
            KeyCode::Char(']'),
            KeyModifiers::NONE
        )));
        assert!(!is_leave_chord(&key(KeyCode::Esc, KeyModifiers::NONE)));
    }

    #[test]
    fn terminal_mode_forwards_everything_else() {
        // Esc precisa chegar ao agente: é como ele é interrompido.
        let esc = terminal_key(key(KeyCode::Esc, KeyModifiers::NONE));
        assert_eq!(esc, Some(Action::Key(KeyInput::plain(Key::Esc))));
        let tab = terminal_key(key(KeyCode::Tab, KeyModifiers::NONE));
        assert_eq!(tab, Some(Action::Key(KeyInput::plain(Key::Tab))));
        let q = terminal_key(key(KeyCode::Char('q'), KeyModifiers::NONE));
        assert_eq!(q, Some(Action::Key(KeyInput::plain(Key::Char('q')))));
        let leave = terminal_key(key(KeyCode::Char(']'), KeyModifiers::CONTROL));
        assert_eq!(leave, Some(Action::FocusNavigation));
    }

    #[test]
    fn navigation_keys() {
        let nav = |code| navigation_key(key(code, KeyModifiers::NONE));
        assert_eq!(nav(KeyCode::Left), Some(Action::PrevTab));
        assert_eq!(nav(KeyCode::Right), Some(Action::NextTab));
        assert_eq!(nav(KeyCode::Up), Some(Action::PrevRow));
        assert_eq!(nav(KeyCode::Down), Some(Action::NextRow));
        assert_eq!(nav(KeyCode::Enter), Some(Action::FocusTerminal));
        assert_eq!(nav(KeyCode::Char('i')), Some(Action::FocusInput));
        assert_eq!(nav(KeyCode::Tab), Some(Action::FocusNext));
        assert_eq!(nav(KeyCode::BackTab), Some(Action::FocusPrev));
        assert_eq!(nav(KeyCode::Char('c')), Some(Action::NewChat));
        assert_eq!(nav(KeyCode::Char('r')), Some(Action::Rename));
        assert_eq!(nav(KeyCode::Char('d')), Some(Action::Remove));
        for (letter, action) in [('R', Action::RenameSession), ('D', Action::RemoveSession)] {
            assert_eq!(
                navigation_key(key(KeyCode::Char(letter), KeyModifiers::SHIFT)),
                Some(action)
            );
        }
        assert_eq!(
            navigation_key(key(KeyCode::Char('S'), KeyModifiers::SHIFT)),
            Some(Action::NewSession)
        );
        // Minúsculo não cria sessão: `s` fica livre.
        assert_eq!(nav(KeyCode::Char('s')), None);
        assert_eq!(nav(KeyCode::Char('b')), Some(Action::ToggleSidebar));
        assert_eq!(nav(KeyCode::Char('n')), Some(Action::OpenLauncher));
        assert_eq!(nav(KeyCode::Char('t')), None);
        assert_eq!(nav(KeyCode::Char('3')), Some(Action::SelectTab(2)));
        assert_eq!(nav(KeyCode::Char('z')), None);
        assert_eq!(
            navigation_key(key(KeyCode::Char('c'), KeyModifiers::CONTROL)),
            Some(Action::AskQuit)
        );
    }

    #[test]
    fn input_mode_edits_sends_and_leaves() {
        let press = |code, modifiers| input_key(key(code, modifiers));
        let edit = |op| Some(Action::Edit(op));
        let none = KeyModifiers::NONE;

        assert_eq!(
            press(KeyCode::Char('a'), none),
            edit(EditOp::Insert("a".into()))
        );
        // Maiúsculas e símbolos chegam com Shift: continuam sendo texto.
        assert_eq!(
            press(KeyCode::Char('?'), KeyModifiers::SHIFT),
            edit(EditOp::Insert("?".into()))
        );
        assert_eq!(press(KeyCode::Enter, none), Some(Action::SubmitPrompt));
        for modifiers in [
            KeyModifiers::ALT,
            KeyModifiers::SHIFT,
            KeyModifiers::CONTROL,
        ] {
            assert_eq!(press(KeyCode::Enter, modifiers), edit(EditOp::Newline));
        }
        assert_eq!(
            press(KeyCode::Char('j'), KeyModifiers::CONTROL),
            edit(EditOp::Newline)
        );

        // Esc volta à navegação (a tecla só é repassada no modo Terminal).
        assert_eq!(press(KeyCode::Esc, none), Some(Action::FocusNavigation));
        assert_eq!(
            press(KeyCode::Char(']'), KeyModifiers::CONTROL),
            Some(Action::FocusNavigation)
        );
        assert_eq!(press(KeyCode::Tab, none), Some(Action::FocusNext));
        assert_eq!(press(KeyCode::BackTab, none), Some(Action::FocusPrev));

        assert_eq!(press(KeyCode::Up, none), edit(EditOp::Up));
        assert_eq!(
            press(KeyCode::Left, KeyModifiers::CONTROL),
            edit(EditOp::WordLeft)
        );
        assert_eq!(
            press(KeyCode::Backspace, KeyModifiers::ALT),
            edit(EditOp::DeleteWordBack)
        );
        assert_eq!(
            press(KeyCode::Char('c'), KeyModifiers::CONTROL),
            edit(EditOp::Clear)
        );
        assert_eq!(
            press(KeyCode::PageUp, none),
            Some(Action::Scroll(ScrollTarget::PageUp))
        );
        // Atalhos desconhecidos não viram texto.
        assert_eq!(press(KeyCode::Char('z'), KeyModifiers::CONTROL), None);
        assert_eq!(press(KeyCode::Char('z'), KeyModifiers::ALT), None);
        assert_eq!(press(KeyCode::F(5), none), None);
    }

    #[test]
    fn confirmation_needs_an_explicit_answer() {
        let overlay = Overlay::Confirm(crate::app::Confirm::Quit);
        let press = |code| overlay_key(key(code, KeyModifiers::NONE), &overlay, true);
        assert_eq!(press(KeyCode::Char('s')), Some(Action::OverlayAccept));
        // Os testes rodam em português: o "y" do inglês não vale.
        assert_eq!(press(KeyCode::Char('y')), Some(Action::OverlayCancel));
        assert_eq!(press(KeyCode::Char('n')), Some(Action::OverlayCancel));
        assert_eq!(press(KeyCode::Esc), Some(Action::OverlayCancel));
        // Enter nunca confirma, e qualquer outra tecla desfaz a janela: quem
        // digita "question" no modo errado não chega ao "s" com ela aberta.
        assert_eq!(press(KeyCode::Enter), Some(Action::OverlayCancel));
        assert_eq!(press(KeyCode::Char('u')), Some(Action::OverlayCancel));
        assert_eq!(press(KeyCode::Char(' ')), Some(Action::OverlayCancel));
        // Atalhos com a letra do "sim" não são um "sim".
        for modifiers in [KeyModifiers::CONTROL, KeyModifiers::ALT] {
            assert_eq!(
                overlay_key(key(KeyCode::Char('s'), modifiers), &overlay, true),
                Some(Action::OverlayCancel)
            );
        }
        // Uma tecla só de modificador (protocolo kitty) não é resposta.
        let shift = KeyCode::Modifier(crossterm::event::ModifierKeyCode::LeftShift);
        assert_eq!(press(shift), None);
    }

    #[test]
    fn confirmation_ignores_a_yes_that_comes_too_soon() {
        // "words": o `d` abre a remoção e o `s` vem logo atrás. Cedo demais,
        // o "sim" é ignorado; a tecla seguinte desfaz a janela.
        let overlay = Overlay::Confirm(crate::app::Confirm::Quit);
        let early = |code| overlay_key(key(code, KeyModifiers::NONE), &overlay, false);
        assert_eq!(early(KeyCode::Char('s')), None);
        assert_eq!(early(KeyCode::Char('y')), Some(Action::OverlayCancel));
        assert_eq!(early(KeyCode::Char(' ')), Some(Action::OverlayCancel));
        assert_eq!(early(KeyCode::Esc), Some(Action::OverlayCancel));
    }

    #[test]
    fn launcher_keys_open_and_manage_profiles() {
        let overlay = Overlay::Launcher { selected: 0 };
        let press = |code| overlay_key(key(code, KeyModifiers::NONE), &overlay, true);
        assert_eq!(press(KeyCode::Enter), Some(Action::OverlayAccept));
        assert_eq!(press(KeyCode::Down), Some(Action::OverlayDown));
        assert_eq!(press(KeyCode::Char('2')), Some(Action::OverlayPick(1)));
        assert_eq!(press(KeyCode::Char('r')), Some(Action::LauncherContinue));
        assert_eq!(press(KeyCode::Char('a')), Some(Action::ProfileNew));
        assert_eq!(press(KeyCode::Char('e')), Some(Action::ProfileEdit));
        assert_eq!(press(KeyCode::Char('d')), Some(Action::ProfileRemove));
        assert_eq!(press(KeyCode::Esc), Some(Action::OverlayCancel));
        // Letras sem função no seletor não fazem nada.
        assert_eq!(press(KeyCode::Char('z')), None);
    }

    #[test]
    fn form_keys_edit_one_line_fields() {
        let overlay = Overlay::Form(Box::new(crate::app::form::Form::new_session(
            std::path::Path::new("/tmp"),
        )));
        let press = |code, modifiers| overlay_key(key(code, modifiers), &overlay, true);
        let none = KeyModifiers::NONE;
        assert_eq!(
            press(KeyCode::Char('q'), none),
            Some(Action::Edit(EditOp::Insert("q".into()))),
            "letras são texto, não atalhos"
        );
        assert_eq!(press(KeyCode::Enter, none), Some(Action::OverlayAccept));
        assert_eq!(press(KeyCode::Tab, none), Some(Action::FocusNext));
        assert_eq!(press(KeyCode::BackTab, none), Some(Action::FocusPrev));
        assert_eq!(press(KeyCode::Up, none), Some(Action::OverlayUp));
        assert_eq!(press(KeyCode::Down, none), Some(Action::OverlayDown));
        assert_eq!(press(KeyCode::Esc, none), Some(Action::OverlayCancel));
        assert_eq!(
            press(KeyCode::Char('c'), KeyModifiers::CONTROL),
            Some(Action::OverlayCancel)
        );
        // A nova linha chega ao formulário, que só a aceita nos campos de
        // várias linhas (as instruções de um perfil).
        let newline = Some(Action::Edit(EditOp::Newline));
        assert_eq!(press(KeyCode::Enter, KeyModifiers::ALT), newline);
        assert_eq!(press(KeyCode::Char('j'), KeyModifiers::CONTROL), newline);
        assert_eq!(press(KeyCode::PageUp, none), None);
        assert_eq!(
            press(KeyCode::Backspace, KeyModifiers::CONTROL),
            Some(Action::Edit(EditOp::DeleteWordBack))
        );
    }

    #[test]
    fn the_slash_opens_the_command_library_only_in_navigation() {
        let slash = key(KeyCode::Char('/'), KeyModifiers::NONE);
        assert_eq!(navigation_key(slash), Some(Action::OpenCommands));
        // Na área de entrada é texto (a aplicação decide se abre a
        // biblioteca); no terminal, é do programa.
        assert_eq!(
            input_key(slash),
            Some(Action::Edit(EditOp::Insert("/".into())))
        );
        assert_eq!(
            terminal_key(slash),
            Some(Action::Key(KeyInput::plain(Key::Char('/'))))
        );
    }

    #[test]
    fn command_library_keys_edit_complete_and_run() {
        let press = |code, modifiers| command_key(key(code, modifiers));
        let none = KeyModifiers::NONE;
        assert_eq!(
            press(KeyCode::Char('h'), none),
            Some(Action::Edit(EditOp::Insert("h".into())))
        );
        // Letras que são atalhos em outras janelas aqui são só texto.
        for letter in ['q', 'j', 'k', 's', 'y', '?', '/'] {
            assert_eq!(
                press(KeyCode::Char(letter), none),
                Some(Action::Edit(EditOp::Insert(letter.to_string())))
            );
        }
        assert_eq!(press(KeyCode::Tab, none), Some(Action::Complete));
        assert_eq!(press(KeyCode::Enter, none), Some(Action::OverlayAccept));
        assert_eq!(press(KeyCode::Up, none), Some(Action::OverlayUp));
        assert_eq!(press(KeyCode::BackTab, none), Some(Action::OverlayUp));
        assert_eq!(press(KeyCode::Down, none), Some(Action::OverlayDown));
        assert_eq!(press(KeyCode::Esc, none), Some(Action::OverlayCancel));
        assert_eq!(
            press(KeyCode::Backspace, none),
            Some(Action::Edit(EditOp::Backspace))
        );
        assert_eq!(press(KeyCode::Left, none), Some(Action::Edit(EditOp::Left)));
        assert_eq!(
            press(KeyCode::Char('w'), KeyModifiers::CONTROL),
            Some(Action::Edit(EditOp::DeleteWordBack))
        );
        // A linha é uma só, e a rolagem do terminal fica de fora.
        assert_eq!(press(KeyCode::Enter, KeyModifiers::ALT), None);
        assert_eq!(press(KeyCode::Char('j'), KeyModifiers::CONTROL), None);
        assert_eq!(press(KeyCode::PageUp, none), None);
    }

    #[test]
    fn key_conversion_keeps_modifiers_and_kind() {
        let mut event = key(KeyCode::Up, KeyModifiers::SHIFT | KeyModifiers::ALT);
        event.kind = KeyEventKind::Release;
        let input = to_key_input(event).unwrap();
        assert_eq!(input.key, Key::Up);
        assert!(input.mods.shift && input.mods.alt && !input.mods.ctrl);
        assert_eq!(input.kind, KeyKind::Release);
        assert_eq!(to_key_input(key(KeyCode::F(13), KeyModifiers::NONE)), None);
    }
}
