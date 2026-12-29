//! Codificação de entradas (teclado, mouse, colagem, foco) em bytes de PTY.
//!
//! Um terminal real não envia "teclas": envia sequências de bytes que dependem
//! dos modos que o programa ativou (cursor de aplicação, colagem delimitada,
//! protocolo de teclado kitty, relatório de mouse…). Este módulo faz essa
//! tradução a partir de tipos neutros, sem depender da biblioteca de TUI.
//!
//! Referências: `ctlseqs` do xterm para a codificação legada e a especificação
//! "kitty keyboard protocol" para a codificação `CSI u`.

/// Tecla lógica.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Enter,
    Tab,
    /// Shift+Tab, como entregue pela maioria dos terminais hospedeiros.
    BackTab,
    Backspace,
    Esc,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    Delete,
    /// F1–F12.
    F(u8),
}

/// Modificadores pressionados junto com a tecla.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub shift: bool,
    pub alt: bool,
    pub ctrl: bool,
}

impl Mods {
    pub const NONE: Mods = Mods {
        shift: false,
        alt: false,
        ctrl: false,
    };
    pub const SHIFT: Mods = Mods {
        shift: true,
        alt: false,
        ctrl: false,
    };
    pub const ALT: Mods = Mods {
        shift: false,
        alt: true,
        ctrl: false,
    };
    pub const CTRL: Mods = Mods {
        shift: false,
        alt: false,
        ctrl: true,
    };

    pub fn is_empty(self) -> bool {
        !(self.shift || self.alt || self.ctrl)
    }

    /// Parâmetro de modificadores do xterm/kitty: `1 + máscara`.
    fn param(self) -> u8 {
        1 + u8::from(self.shift) + 2 * u8::from(self.alt) + 4 * u8::from(self.ctrl)
    }
}

/// Tipo do evento de tecla.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KeyKind {
    #[default]
    Press,
    Repeat,
    Release,
}

/// Um evento de teclado completo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyInput {
    pub key: Key,
    pub mods: Mods,
    pub kind: KeyKind,
}

impl KeyInput {
    pub fn new(key: Key, mods: Mods) -> Self {
        Self {
            key,
            mods,
            kind: KeyKind::Press,
        }
    }

    pub fn plain(key: Key) -> Self {
        Self::new(key, Mods::NONE)
    }
}

/// Bits do protocolo de teclado kitty ("progressive enhancement").
pub mod kitty_flags {
    pub const DISAMBIGUATE: u8 = 1;
    pub const REPORT_EVENT_TYPES: u8 = 2;
    pub const REPORT_ALTERNATE_KEYS: u8 = 4;
    pub const REPORT_ALL_KEYS_AS_ESC: u8 = 8;
    pub const REPORT_ASSOCIATED_TEXT: u8 = 16;
}

/// Nível de relatório de mouse pedido pelo programa.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MouseTracking {
    /// O programa não quer eventos de mouse.
    #[default]
    Off,
    /// Apenas cliques e roda (`?1000`).
    Click,
    /// Cliques e arrasto (`?1002`).
    Drag,
    /// Todo movimento (`?1003`).
    Motion,
}

/// Modos do terminal que afetam a codificação das entradas.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InputModes {
    /// DECCKM: setas em modo aplicação (`SS3`).
    pub app_cursor: bool,
    /// Colagem delimitada (`?2004`).
    pub bracketed_paste: bool,
    /// Relatório de foco (`?1004`).
    pub focus_events: bool,
    /// Tela alternativa ativa.
    pub alt_screen: bool,
    /// Rolagem alternativa (`?1007`): a roda vira setas na tela alternativa.
    pub alternate_scroll: bool,
    pub mouse: MouseTracking,
    /// Coordenadas de mouse no formato SGR (`?1006`).
    pub sgr_mouse: bool,
    /// Bits ativos do protocolo kitty (ver [`kitty_flags`]); 0 = legado.
    pub kitty: u8,
}

impl InputModes {
    fn kitty(self, flag: u8) -> bool {
        self.kitty & flag != 0
    }
}

/// Codifica um evento de teclado. `None` significa "nada a enviar" (por
/// exemplo, soltar uma tecla quando o programa não pediu esse evento).
pub fn encode_key(input: &KeyInput, modes: &InputModes) -> Option<Vec<u8>> {
    if modes.kitty != 0 {
        encode_kitty(input, modes)
    } else {
        encode_legacy(input, modes)
    }
}

/// Codifica texto colado, delimitando-o quando o programa pediu.
///
/// Dentro da colagem delimitada, as sequências de início/fim presentes no
/// próprio texto são removidas: sem isso, um conteúdo malicioso poderia
/// "fechar" a colagem e injetar comandos.
pub fn encode_paste(text: &str, modes: &InputModes) -> Vec<u8> {
    if modes.bracketed_paste {
        let clean = text.replace("\x1b[200~", "").replace("\x1b[201~", "");
        let mut out = Vec::with_capacity(clean.len() + 12);
        out.extend_from_slice(b"\x1b[200~");
        out.extend_from_slice(clean.as_bytes());
        out.extend_from_slice(b"\x1b[201~");
        out
    } else {
        // Sem colagem delimitada o programa espera CR como quebra de linha.
        text.replace("\r\n", "\r").replace('\n', "\r").into_bytes()
    }
}

/// Codifica a mudança de foco, se o programa pediu esse relatório.
pub fn encode_focus(focused: bool, modes: &InputModes) -> Option<&'static [u8]> {
    if !modes.focus_events {
        return None;
    }
    Some(if focused { b"\x1b[I" } else { b"\x1b[O" })
}

/// Botão (ou roda) do mouse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Middle,
    Right,
    WheelUp,
    WheelDown,
}

/// Tipo do evento de mouse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseKind {
    Press,
    Release,
    Drag,
    Move,
}

/// Evento de mouse em coordenadas de célula do terminal (base 0).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MouseInput {
    pub kind: MouseKind,
    pub button: Option<MouseButton>,
    pub col: u16,
    pub row: u16,
    pub mods: Mods,
}

/// Codifica um evento de mouse conforme o nível de relatório ativo.
pub fn encode_mouse(input: &MouseInput, modes: &InputModes) -> Option<Vec<u8>> {
    let wanted = match (modes.mouse, input.kind) {
        (MouseTracking::Off, _) => false,
        (_, MouseKind::Press | MouseKind::Release) => true,
        (MouseTracking::Drag | MouseTracking::Motion, MouseKind::Drag) => true,
        (MouseTracking::Motion, MouseKind::Move) => true,
        _ => false,
    };
    if !wanted {
        return None;
    }

    let mut code: u16 = match input.button {
        Some(MouseButton::Left) => 0,
        Some(MouseButton::Middle) => 1,
        Some(MouseButton::Right) => 2,
        Some(MouseButton::WheelUp) => 64,
        Some(MouseButton::WheelDown) => 65,
        None => 3,
    };
    if matches!(input.kind, MouseKind::Drag | MouseKind::Move) {
        code += 32;
    }
    code += 4 * u16::from(input.mods.shift)
        + 8 * u16::from(input.mods.alt)
        + 16 * u16::from(input.mods.ctrl);

    let (x, y) = (input.col + 1, input.row + 1);
    if modes.sgr_mouse {
        let end = if input.kind == MouseKind::Release {
            'm'
        } else {
            'M'
        };
        return Some(format!("\x1b[<{code};{x};{y}{end}").into_bytes());
    }

    // Codificação X10 clássica: um byte por valor, limitada a 223 colunas.
    if input.kind == MouseKind::Release {
        code = (code & !0b11) | 3;
    }
    let byte = |v: u16| u8::try_from(v + 32).ok();
    Some(vec![0x1b, b'[', b'M', byte(code)?, byte(x)?, byte(y)?])
}

// ---------------------------------------------------------------------------
// Codificação legada (xterm)
// ---------------------------------------------------------------------------

fn encode_legacy(input: &KeyInput, modes: &InputModes) -> Option<Vec<u8>> {
    if input.kind == KeyKind::Release {
        return None;
    }
    let mods = input.mods;
    let esc_prefixed = |bytes: &[u8]| {
        let mut out = Vec::with_capacity(bytes.len() + 1);
        if mods.alt {
            out.push(0x1b);
        }
        out.extend_from_slice(bytes);
        out
    };

    Some(match input.key {
        Key::Char(c) => {
            let mut buf = [0u8; 4];
            let bytes: &[u8] = match ctrl_byte(c).filter(|_| mods.ctrl) {
                Some(b) => {
                    buf[0] = b;
                    &buf[..1]
                }
                None => c.encode_utf8(&mut buf).as_bytes(),
            };
            esc_prefixed(bytes)
        }
        Key::Enter => esc_prefixed(b"\r"),
        Key::Tab if mods.shift => esc_prefixed(b"\x1b[Z"),
        Key::Tab => esc_prefixed(b"\t"),
        Key::BackTab => esc_prefixed(b"\x1b[Z"),
        Key::Backspace => esc_prefixed(if mods.ctrl { b"\x08" } else { b"\x7f" }),
        Key::Esc => esc_prefixed(b"\x1b"),
        key => functional(key, mods, None, modes.app_cursor, false)?.into_bytes(),
    })
}

/// Byte de controle correspondente a Ctrl+`c`, quando existe.
fn ctrl_byte(c: char) -> Option<u8> {
    Some(match c {
        'a'..='z' => c as u8 - b'a' + 1,
        'A'..='Z' => c as u8 - b'A' + 1,
        '@' | ' ' | '2' => 0x00,
        '[' | '3' => 0x1b,
        '\\' | '4' => 0x1c,
        ']' | '5' => 0x1d,
        '^' | '6' => 0x1e,
        '_' | '7' | '/' => 0x1f,
        '?' | '8' => 0x7f,
        _ => return None,
    })
}

/// Sequência de uma tecla funcional (setas, navegação, F1–F12).
///
/// `event` é o sufixo de tipo de evento do protocolo kitty (`:2`, `:3`).
fn functional(
    key: Key,
    mods: Mods,
    event: Option<u8>,
    app_cursor: bool,
    kitty: bool,
) -> Option<String> {
    // (número antes do `~`) ou (letra final) conforme a família da tecla.
    enum Form {
        Letter(char),
        Tilde(u8),
    }
    let form = match key {
        Key::Up => Form::Letter('A'),
        Key::Down => Form::Letter('B'),
        Key::Right => Form::Letter('C'),
        Key::Left => Form::Letter('D'),
        Key::Home => Form::Letter('H'),
        Key::End => Form::Letter('F'),
        Key::Insert => Form::Tilde(2),
        Key::Delete => Form::Tilde(3),
        Key::PageUp => Form::Tilde(5),
        Key::PageDown => Form::Tilde(6),
        Key::F(1) => Form::Letter('P'),
        Key::F(2) => Form::Letter('Q'),
        // No protocolo kitty, F3 é `CSI 13 ~` para não colidir com a resposta
        // de posição do cursor (`CSI … R`).
        Key::F(3) if kitty => Form::Tilde(13),
        Key::F(3) => Form::Letter('R'),
        Key::F(4) => Form::Letter('S'),
        Key::F(5) => Form::Tilde(15),
        Key::F(6) => Form::Tilde(17),
        Key::F(7) => Form::Tilde(18),
        Key::F(8) => Form::Tilde(19),
        Key::F(9) => Form::Tilde(20),
        Key::F(10) => Form::Tilde(21),
        Key::F(11) => Form::Tilde(23),
        Key::F(12) => Form::Tilde(24),
        _ => return None,
    };

    let suffix = match (mods.is_empty(), event) {
        (true, None) => None,
        (_, None) => Some(mods.param().to_string()),
        (_, Some(ev)) => Some(format!("{}:{ev}", mods.param())),
    };

    Some(match (form, suffix) {
        (Form::Letter(l), None) => {
            let is_fkey = matches!(l, 'P'..='S');
            // SS3 só existe na codificação legada: F1–F4 sempre, e as teclas
            // de cursor quando o programa ativou DECCKM.
            if !kitty && (is_fkey || app_cursor) {
                format!("\x1bO{l}")
            } else {
                format!("\x1b[{l}")
            }
        }
        (Form::Letter(l), Some(s)) => format!("\x1b[1;{s}{l}"),
        (Form::Tilde(n), None) => format!("\x1b[{n}~"),
        (Form::Tilde(n), Some(s)) => format!("\x1b[{n};{s}~"),
    })
}

// ---------------------------------------------------------------------------
// Protocolo de teclado kitty (CSI u)
// ---------------------------------------------------------------------------

fn encode_kitty(input: &KeyInput, modes: &InputModes) -> Option<Vec<u8>> {
    use kitty_flags::*;

    let mods = input.mods;
    let all_as_esc = modes.kitty(REPORT_ALL_KEYS_AS_ESC);
    let report_events = modes.kitty(REPORT_EVENT_TYPES);
    let event = match input.kind {
        KeyKind::Press => None,
        KeyKind::Repeat if report_events => Some(2),
        KeyKind::Repeat => None,
        KeyKind::Release if report_events => Some(3),
        KeyKind::Release => return None,
    };
    let is_release = input.kind == KeyKind::Release;

    // `CSI código ; modificadores[:evento] [; texto] u`
    let csi_u = |code: u32, text: Option<char>| -> Vec<u8> {
        let mut seq = format!("\x1b[{code}");
        let has_mods = !mods.is_empty() || event.is_some();
        if has_mods {
            seq.push_str(&format!(";{}", mods.param()));
            if let Some(ev) = event {
                seq.push_str(&format!(":{ev}"));
            }
        }
        if let Some(t) = text {
            if !has_mods {
                seq.push(';');
            }
            seq.push_str(&format!(";{}", t as u32));
        }
        seq.push('u');
        seq.into_bytes()
    };

    match input.key {
        Key::Char(c) => {
            let text_only = !mods.ctrl && !mods.alt;
            if text_only && !all_as_esc {
                // Teclas de texto continuam sendo texto; não há evento de soltar.
                if is_release {
                    return None;
                }
                let mut buf = [0u8; 4];
                return Some(c.encode_utf8(&mut buf).as_bytes().to_vec());
            }
            // O código da tecla é sempre o da forma sem Shift.
            let code = c.to_lowercase().next().unwrap_or(c) as u32;
            let text =
                (modes.kitty(REPORT_ASSOCIATED_TEXT) && text_only && !is_release).then_some(c);
            Some(csi_u(code, text))
        }
        Key::Enter | Key::Tab | Key::Backspace | Key::BackTab => {
            let (code, legacy): (u32, &[u8]) = match input.key {
                Key::Enter => (13, b"\r"),
                Key::Backspace => (127, b"\x7f"),
                _ => (9, b"\t"),
            };
            let mut mods = mods;
            if input.key == Key::BackTab {
                mods.shift = true;
            }
            if mods.is_empty() && !all_as_esc {
                // Sem modificadores estas três teclas mantêm o byte legado, e
                // soltar não é relatado.
                return (!is_release).then(|| legacy.to_vec());
            }
            let mut seq = format!("\x1b[{code}");
            if !mods.is_empty() || event.is_some() {
                seq.push_str(&format!(";{}", mods.param()));
                if let Some(ev) = event {
                    seq.push_str(&format!(":{ev}"));
                }
            }
            seq.push('u');
            Some(seq.into_bytes())
        }
        Key::Esc => Some(csi_u(27, None)),
        key => functional(key, mods, event, false, true).map(String::into_bytes),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn legacy(key: Key, mods: Mods) -> Option<Vec<u8>> {
        encode_key(&KeyInput::new(key, mods), &InputModes::default())
    }

    fn kitty(key: Key, mods: Mods, flags: u8) -> Option<Vec<u8>> {
        let modes = InputModes {
            kitty: flags,
            ..InputModes::default()
        };
        encode_key(&KeyInput::new(key, mods), &modes)
    }

    fn s(bytes: Option<Vec<u8>>) -> String {
        String::from_utf8(bytes.expect("sequência esperada")).expect("utf-8")
    }

    #[test]
    fn legacy_text_and_control() {
        assert_eq!(s(legacy(Key::Char('a'), Mods::NONE)), "a");
        assert_eq!(s(legacy(Key::Char('é'), Mods::NONE)), "é");
        assert_eq!(legacy(Key::Char('c'), Mods::CTRL), Some(vec![0x03]));
        assert_eq!(legacy(Key::Char('j'), Mods::CTRL), Some(vec![0x0a]));
        assert_eq!(legacy(Key::Char(']'), Mods::CTRL), Some(vec![0x1d]));
        assert_eq!(legacy(Key::Char('x'), Mods::ALT), Some(vec![0x1b, b'x']));
        assert_eq!(legacy(Key::Enter, Mods::NONE), Some(vec![b'\r']));
        assert_eq!(legacy(Key::Enter, Mods::ALT), Some(vec![0x1b, b'\r']));
        assert_eq!(legacy(Key::Backspace, Mods::NONE), Some(vec![0x7f]));
        assert_eq!(legacy(Key::Backspace, Mods::CTRL), Some(vec![0x08]));
        assert_eq!(legacy(Key::Esc, Mods::NONE), Some(vec![0x1b]));
        assert_eq!(s(legacy(Key::BackTab, Mods::SHIFT)), "\x1b[Z");
        assert_eq!(s(legacy(Key::Tab, Mods::NONE)), "\t");
    }

    #[test]
    fn legacy_shift_enter_is_plain_enter() {
        // Limitação conhecida da codificação legada: sem o protocolo kitty,
        // Shift+Enter não é distinguível de Enter.
        assert_eq!(legacy(Key::Enter, Mods::SHIFT), Some(vec![b'\r']));
    }

    #[test]
    fn legacy_cursor_keys_follow_decckm() {
        assert_eq!(s(legacy(Key::Up, Mods::NONE)), "\x1b[A");
        let app = InputModes {
            app_cursor: true,
            ..InputModes::default()
        };
        let up = encode_key(&KeyInput::plain(Key::Up), &app);
        assert_eq!(s(up), "\x1bOA");
        // Com modificadores a forma é sempre CSI, mesmo em DECCKM.
        let ctrl_up = encode_key(&KeyInput::new(Key::Up, Mods::CTRL), &app);
        assert_eq!(s(ctrl_up), "\x1b[1;5A");
    }

    #[test]
    fn legacy_functional_keys() {
        assert_eq!(s(legacy(Key::F(1), Mods::NONE)), "\x1bOP");
        assert_eq!(s(legacy(Key::F(3), Mods::NONE)), "\x1bOR");
        assert_eq!(s(legacy(Key::F(5), Mods::NONE)), "\x1b[15~");
        assert_eq!(s(legacy(Key::F(12), Mods::SHIFT)), "\x1b[24;2~");
        assert_eq!(s(legacy(Key::Delete, Mods::NONE)), "\x1b[3~");
        assert_eq!(s(legacy(Key::PageUp, Mods::ALT)), "\x1b[5;3~");
        assert_eq!(s(legacy(Key::Home, Mods::NONE)), "\x1b[H");
        assert_eq!(legacy(Key::F(13), Mods::NONE), None);
    }

    #[test]
    fn legacy_ignores_key_release() {
        let release = KeyInput {
            key: Key::Char('a'),
            mods: Mods::NONE,
            kind: KeyKind::Release,
        };
        assert_eq!(encode_key(&release, &InputModes::default()), None);
    }

    #[test]
    fn kitty_disambiguate() {
        let f = kitty_flags::DISAMBIGUATE;
        // Texto simples continua sendo texto.
        assert_eq!(s(kitty(Key::Char('a'), Mods::NONE, f)), "a");
        assert_eq!(s(kitty(Key::Char('A'), Mods::SHIFT, f)), "A");
        // Esc deixa de ser ambíguo.
        assert_eq!(s(kitty(Key::Esc, Mods::NONE, f)), "\x1b[27u");
        // Enter simples é legado; com Shift passa a ser distinguível.
        assert_eq!(s(kitty(Key::Enter, Mods::NONE, f)), "\r");
        assert_eq!(s(kitty(Key::Enter, Mods::SHIFT, f)), "\x1b[13;2u");
        assert_eq!(s(kitty(Key::BackTab, Mods::NONE, f)), "\x1b[9;2u");
        // Ctrl+letra vira CSI u com o código da tecla sem Shift.
        assert_eq!(s(kitty(Key::Char('c'), Mods::CTRL, f)), "\x1b[99;5u");
        let ctrl_shift = Mods {
            shift: true,
            ctrl: true,
            alt: false,
        };
        assert_eq!(s(kitty(Key::Char('A'), ctrl_shift, f)), "\x1b[97;6u");
        // Teclas funcionais não usam SS3 no protocolo kitty.
        assert_eq!(s(kitty(Key::Up, Mods::NONE, f)), "\x1b[A");
        assert_eq!(s(kitty(Key::F(1), Mods::NONE, f)), "\x1b[P");
        assert_eq!(s(kitty(Key::F(3), Mods::NONE, f)), "\x1b[13~");
    }

    #[test]
    fn kitty_event_types() {
        let f = kitty_flags::DISAMBIGUATE | kitty_flags::REPORT_EVENT_TYPES;
        let modes = InputModes {
            kitty: f,
            ..InputModes::default()
        };
        let release = |key| KeyInput {
            key,
            mods: Mods::NONE,
            kind: KeyKind::Release,
        };
        assert_eq!(s(encode_key(&release(Key::Esc), &modes)), "\x1b[27;1:3u");
        assert_eq!(s(encode_key(&release(Key::Up), &modes)), "\x1b[1;1:3A");
        // Texto e Enter simples não geram evento de soltar.
        assert_eq!(encode_key(&release(Key::Char('a')), &modes), None);
        assert_eq!(encode_key(&release(Key::Enter), &modes), None);
    }

    #[test]
    fn kitty_all_keys_and_associated_text() {
        let all = kitty_flags::DISAMBIGUATE | kitty_flags::REPORT_ALL_KEYS_AS_ESC;
        assert_eq!(s(kitty(Key::Char('a'), Mods::NONE, all)), "\x1b[97u");
        assert_eq!(s(kitty(Key::Enter, Mods::NONE, all)), "\x1b[13u");
        let with_text = all | kitty_flags::REPORT_ASSOCIATED_TEXT;
        assert_eq!(
            s(kitty(Key::Char('a'), Mods::NONE, with_text)),
            "\x1b[97;;97u"
        );
        assert_eq!(
            s(kitty(Key::Char('A'), Mods::SHIFT, with_text)),
            "\x1b[97;2;65u"
        );
    }

    #[test]
    fn paste_is_bracketed_only_when_requested() {
        let plain = InputModes::default();
        assert_eq!(encode_paste("a\nb", &plain), b"a\rb");
        let bracketed = InputModes {
            bracketed_paste: true,
            ..InputModes::default()
        };
        assert_eq!(encode_paste("a\nb", &bracketed), b"\x1b[200~a\nb\x1b[201~");
    }

    #[test]
    fn paste_cannot_escape_the_brackets() {
        let bracketed = InputModes {
            bracketed_paste: true,
            ..InputModes::default()
        };
        let out = encode_paste("x\x1b[201~rm -rf /", &bracketed);
        assert_eq!(out, b"\x1b[200~xrm -rf /\x1b[201~");
    }

    #[test]
    fn focus_only_when_requested() {
        assert_eq!(encode_focus(true, &InputModes::default()), None);
        let modes = InputModes {
            focus_events: true,
            ..InputModes::default()
        };
        assert_eq!(encode_focus(true, &modes), Some(&b"\x1b[I"[..]));
        assert_eq!(encode_focus(false, &modes), Some(&b"\x1b[O"[..]));
    }

    #[test]
    fn mouse_sgr_and_filters() {
        let click = MouseInput {
            kind: MouseKind::Press,
            button: Some(MouseButton::Left),
            col: 9,
            row: 4,
            mods: Mods::NONE,
        };
        assert_eq!(encode_mouse(&click, &InputModes::default()), None);

        let sgr = InputModes {
            mouse: MouseTracking::Click,
            sgr_mouse: true,
            ..InputModes::default()
        };
        assert_eq!(s(encode_mouse(&click, &sgr)), "\x1b[<0;10;5M");
        let release = MouseInput {
            kind: MouseKind::Release,
            ..click
        };
        assert_eq!(s(encode_mouse(&release, &sgr)), "\x1b[<0;10;5m");
        let wheel = MouseInput {
            button: Some(MouseButton::WheelDown),
            ..click
        };
        assert_eq!(s(encode_mouse(&wheel, &sgr)), "\x1b[<65;10;5M");
        // Arrasto só é enviado a partir do nível "Drag".
        let drag = MouseInput {
            kind: MouseKind::Drag,
            ..click
        };
        assert_eq!(encode_mouse(&drag, &sgr), None);
        let drag_mode = InputModes {
            mouse: MouseTracking::Drag,
            ..sgr
        };
        assert_eq!(s(encode_mouse(&drag, &drag_mode)), "\x1b[<32;10;5M");
    }

    #[test]
    fn mouse_x10_fallback() {
        let modes = InputModes {
            mouse: MouseTracking::Click,
            ..InputModes::default()
        };
        let click = MouseInput {
            kind: MouseKind::Press,
            button: Some(MouseButton::Left),
            col: 0,
            row: 0,
            mods: Mods::NONE,
        };
        assert_eq!(
            encode_mouse(&click, &modes),
            Some(vec![0x1b, b'[', b'M', 32, 33, 33])
        );
        // Coordenadas fora do alcance de um byte não são enviadas.
        let far = MouseInput { col: 300, ..click };
        assert_eq!(encode_mouse(&far, &modes), None);
    }
}
