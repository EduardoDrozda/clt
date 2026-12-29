//! O que um programa diz ao terminal sobre o próprio estado.
//!
//! O protocolo principal é o **Program Status Protocol** (OSC 7501, revisão
//! 0.4): `ESC ] 7501 ; chave=valor:chave=valor ST`. O programa informa se
//! está ocioso, trabalhando, bloqueado à espera do usuário, concluído ou com
//! erro; cada relato substitui por inteiro o registro do seu `id` (sem `id`,
//! o registro raiz).
//!
//! O emulador (`alacritty_terminal`) descarta essas sequências, por isso há
//! aqui um analisador próprio, que lê o mesmo fluxo de bytes em paralelo e só
//! se interessa por:
//!
//! - OSC 7501 — relatos e a consulta `?`;
//! - OSC 9 ; 4 — progresso (ConEmu), usado só enquanto nenhum relato OSC 7501
//!   chegou;
//! - OSC 9 ; texto — notificação;
//! - OSC 133 ; A — novo prompt do shell: o programa anterior acabou;
//! - RIS (`ESC c`) — reinício do terminal: os registros somem.
//!
//! Tudo o que vem daqui é entrada não confiável de um programa: há limite de
//! tamanho em cada passo, e nada é interpretado além do que o protocolo
//! define. Ver `docs/DECISIONS.md` (ADR-053) e `docs/AGENT_CAPABILITIES.md`.

/// Tamanho máximo de uma sequência, do `ESC ]` ao terminador. Acima disso a
/// sequência é descartada inteira.
pub const MAX_SEQUENCE_BYTES: usize = 4096;

/// Quantos registros um terminal guarda. Ao passar disso, sai o que foi
/// atualizado há mais tempo.
pub const MAX_RECORDS: usize = 64;

/// Quanto do texto de uma notificação (OSC 9) é guardado.
pub const MAX_NOTIFICATION_BYTES: usize = 512;

const MAX_KEY_BYTES: usize = 16;
const MAX_ID_BYTES: usize = 128;
const MAX_ID_SEGMENT_BYTES: usize = 32;
const MAX_ID_LEVELS: usize = 8;
const MAX_APP_BYTES: usize = 32;
const MAX_TITLE_ENCODED: usize = 256;
const MAX_TITLE_DECODED: usize = 192;
const MAX_MSG_ENCODED: usize = 2732;
const MAX_MSG_DECODED: usize = 2048;

/// Resposta à consulta de suporte: o que este terminal entende.
const QUERY_REPLY: &str =
    "7501;?:states=idle,working,done,blocked,error:kinds=permission,question,auth";

/// Estado que um programa informa.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReportedState {
    /// Em repouso, à espera da próxima instrução.
    Idle,
    /// Executando.
    Working,
    /// Terminou um trabalho cujo resultado o usuário ainda não viu.
    Done,
    /// Não continua enquanto o usuário não agir.
    Blocked,
    /// Falhou e parou.
    Error,
}

impl ReportedState {
    fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "idle" => Self::Idle,
            "working" => Self::Working,
            "done" => Self::Done,
            "blocked" => Self::Blocked,
            "error" => Self::Error,
            _ => return None,
        })
    }

    /// Precedência ao resumir vários registros em um: o que pede o usuário
    /// primeiro, depois o que falhou, o que terminou, o que trabalha.
    fn rank(self) -> u8 {
        match self {
            Self::Blocked => 4,
            Self::Error => 3,
            Self::Done => 2,
            Self::Working => 1,
            Self::Idle => 0,
        }
    }
}

/// Por que o programa está bloqueado.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BlockKind {
    /// Pede aprovação para fazer algo.
    Permission,
    /// Precisa de uma resposta digitada.
    Question,
    /// Precisa de login, token ou credencial.
    Auth,
}

impl BlockKind {
    fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "permission" => Self::Permission,
            "question" => Self::Question,
            "auth" => Self::Auth,
            _ => return None,
        })
    }
}

/// Um relato OSC 7501 já validado.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    /// Registro a que o relato se refere; vazio é o registro raiz.
    pub id: String,
    /// `None` é `state=clear`: remove o registro e os que estão abaixo dele.
    pub state: Option<ReportedState>,
    pub kind: Option<BlockKind>,
    /// Percentual de 0 a 100, quando o programa o informa.
    pub progress: Option<u8>,
    pub app: Option<String>,
    pub title: Option<String>,
    pub msg: Option<String>,
}

/// Progresso informado por OSC 9;4.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Progress {
    /// Sem progresso a mostrar (estados 0 e 4 — "pausado" não tem
    /// correspondente entre os estados do agente).
    #[default]
    None,
    /// Ocupado, com o percentual se foi informado.
    Busy(Option<u8>),
    /// Em erro.
    Error,
}

/// O que o analisador encontrou no fluxo de bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Signal {
    Report(Report),
    /// `OSC 7501 ; ?`. `bel` diz com que terminador a consulta veio: a
    /// resposta usa o mesmo.
    Query {
        bel: bool,
    },
    Progress(Progress),
    /// Texto de uma notificação (OSC 9), já sem caracteres de controle.
    Notification(String),
    /// Novo prompt do shell (OSC 133;A).
    ShellPrompt,
    /// Reinício completo do terminal (RIS).
    Reset,
}

/// Bytes da resposta à consulta de suporte.
pub fn query_reply(bel: bool) -> Vec<u8> {
    let mut reply = Vec::with_capacity(QUERY_REPLY.len() + 4);
    reply.extend_from_slice(b"\x1b]");
    reply.extend_from_slice(QUERY_REPLY.as_bytes());
    reply.extend_from_slice(if bel { b"\x07" } else { b"\x1b\\" });
    reply
}

// ---------------------------------------------------------------------------
// Analisador do fluxo
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scan {
    Ground,
    /// Depois de um `ESC`.
    Escape,
    /// Dentro de um OSC.
    Osc,
    /// `ESC` dentro de um OSC: só `\` o termina.
    OscEscape,
    /// Dentro de DCS, APC, PM ou SOS: um `ESC ]` ali não é um OSC.
    Text,
    TextEscape,
}

/// Quais OSC interessam. Decidido assim que o número termina, para não
/// guardar títulos, hiperlinks e cores que não serão lidos.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Wanted {
    Undecided,
    Yes,
    No,
}

/// Extrai do fluxo de um terminal as sequências descritas no módulo. Guarda
/// o estado entre chamadas: uma sequência pode chegar partida em leituras.
#[derive(Debug)]
pub struct Scanner {
    scan: Scan,
    body: Vec<u8>,
    wanted: Wanted,
    /// A sequência passou do limite: será descartada ao terminar.
    overflow: bool,
}

impl Default for Scanner {
    fn default() -> Self {
        Self {
            scan: Scan::Ground,
            body: Vec::new(),
            wanted: Wanted::Undecided,
            overflow: false,
        }
    }
}

impl Scanner {
    /// Examina `bytes` e entrega a `emit` o que encontrar, na ordem, com a
    /// posição em `bytes` logo depois da sequência que produziu cada sinal.
    pub fn feed(&mut self, bytes: &[u8], mut emit: impl FnMut(usize, Signal)) {
        let mut rest = bytes;
        while !rest.is_empty() {
            match self.scan {
                Scan::Ground => {
                    // Caminho comum: texto sem escapes passa de uma vez.
                    let Some(at) = rest.iter().position(|&byte| byte == 0x1b) else {
                        return;
                    };
                    rest = &rest[at + 1..];
                    self.scan = Scan::Escape;
                }
                Scan::Escape | Scan::OscEscape | Scan::TextEscape => {
                    let byte = rest[0];
                    rest = &rest[1..];
                    let at = bytes.len() - rest.len();
                    self.escape(byte, &mut |signal| emit(at, signal));
                }
                Scan::Osc => {
                    let end = rest
                        .iter()
                        .position(|&byte| matches!(byte, 0x07 | 0x1b | 0x18 | 0x1a));
                    let chunk = &rest[..end.unwrap_or(rest.len())];
                    self.collect(chunk);
                    let Some(end) = end else {
                        return;
                    };
                    let byte = rest[end];
                    rest = &rest[end + 1..];
                    match byte {
                        0x07 => {
                            let at = bytes.len() - rest.len();
                            self.finish(true, &mut |signal| emit(at, signal));
                            self.scan = Scan::Ground;
                        }
                        0x1b => self.scan = Scan::OscEscape,
                        // CAN e SUB cancelam a sequência.
                        _ => {
                            self.discard();
                            self.scan = Scan::Ground;
                        }
                    }
                }
                Scan::Text => {
                    let Some(end) = rest
                        .iter()
                        .position(|&byte| matches!(byte, 0x1b | 0x18 | 0x1a))
                    else {
                        return;
                    };
                    self.scan = if rest[end] == 0x1b {
                        Scan::TextEscape
                    } else {
                        Scan::Ground
                    };
                    rest = &rest[end + 1..];
                }
            }
        }
    }

    /// O byte que vem depois de um `ESC`.
    fn escape(&mut self, byte: u8, emit: &mut impl FnMut(Signal)) {
        let from = self.scan;
        if byte == b'\\' {
            // ST: termina o que estava aberto (e não é nada, se nada estava).
            if from == Scan::OscEscape {
                self.finish(false, emit);
            }
            self.scan = Scan::Ground;
            return;
        }
        // Qualquer outro byte: um `ESC` sem `\` não termina um OSC — a
        // sequência incompleta é descartada, e o `ESC` começa outra.
        if from == Scan::OscEscape {
            self.discard();
        }
        self.scan = match byte {
            b']' => {
                self.discard();
                Scan::Osc
            }
            b'P' | b'_' | b'^' | b'X' => Scan::Text,
            0x1b => Scan::Escape,
            b'c' => {
                emit(Signal::Reset);
                Scan::Ground
            }
            _ => Scan::Ground,
        };
    }

    fn discard(&mut self) {
        self.body.clear();
        self.wanted = Wanted::Undecided;
        self.overflow = false;
    }

    /// Guarda um trecho do corpo de um OSC — se ele for de interesse.
    fn collect(&mut self, chunk: &[u8]) {
        if chunk.is_empty() || self.wanted == Wanted::No || self.overflow {
            return;
        }
        // `ESC ]` e o terminador contam no limite da sequência inteira.
        if self.body.len() + chunk.len() + 4 > MAX_SEQUENCE_BYTES {
            self.overflow = true;
            self.body.clear();
            return;
        }
        self.body.extend_from_slice(chunk);
        if self.wanted == Wanted::Undecided {
            // O número vai até o primeiro `;`. Os que interessam têm no
            // máximo quatro algarismos.
            let number = self.body.split(|&byte| byte == b';').next().unwrap_or(&[]);
            let complete = number.len() < self.body.len();
            let known = [&b"7501"[..], b"9", b"133"];
            if complete {
                self.wanted = if known.contains(&number) {
                    Wanted::Yes
                } else {
                    Wanted::No
                };
            } else if !known.iter().any(|name| name.starts_with(number)) {
                self.wanted = Wanted::No;
            }
            if self.wanted == Wanted::No {
                self.body.clear();
            }
        }
    }

    /// O OSC terminou: interpreta o corpo guardado.
    fn finish(&mut self, bel: bool, emit: &mut impl FnMut(Signal)) {
        if self.wanted == Wanted::Yes && !self.overflow {
            let body = std::mem::take(&mut self.body);
            if let Some(signal) = interpret(&body, bel) {
                emit(signal);
            }
            self.body = body;
        }
        self.discard();
    }
}

/// Interpreta o corpo de um OSC de interesse (`número;resto`).
fn interpret(body: &[u8], bel: bool) -> Option<Signal> {
    let split = body.iter().position(|&byte| byte == b';')?;
    let (number, rest) = (&body[..split], &body[split + 1..]);
    match number {
        b"7501" => match parse_report(rest)? {
            Parsed::Query => Some(Signal::Query { bel }),
            Parsed::Report(report) => Some(Signal::Report(report)),
        },
        b"9" => parse_osc9(rest),
        b"133" => {
            // `A` marca o começo de um prompt; pode trazer opções depois.
            let mark = rest.split(|&byte| byte == b';').next()?;
            (mark == b"A").then_some(Signal::ShellPrompt)
        }
        _ => None,
    }
}

/// OSC 9: `4;estado[;percentual]` é progresso; os outros números de 1 a 12
/// são comandos do ConEmu, ignorados; o resto é o texto de uma notificação.
fn parse_osc9(rest: &[u8]) -> Option<Signal> {
    let mut fields = rest.split(|&byte| byte == b';');
    let first = fields.next()?;
    let command = std::str::from_utf8(first)
        .ok()
        .filter(|text| !text.is_empty() && text.len() <= 2)
        .and_then(|text| text.parse::<u8>().ok())
        .filter(|number| (1..=12).contains(number));
    match command {
        Some(4) => {
            let number = |field: Option<&[u8]>| {
                field
                    .and_then(|bytes| std::str::from_utf8(bytes).ok())
                    .and_then(|text| text.trim().parse::<u32>().ok())
            };
            let state = number(fields.next())?;
            let percent = number(fields.next())
                .filter(|&value| value <= 100)
                .map(|value| value as u8);
            Some(Signal::Progress(match state {
                // Sem percentual válido, "ocupado" e mais nada: um número
                // que o programa não informou não é mostrado.
                1 => Progress::Busy(percent),
                3 => Progress::Busy(None),
                2 => Progress::Error,
                0 | 4 => Progress::None,
                _ => return None,
            }))
        }
        Some(_) => None,
        None => {
            let text = String::from_utf8_lossy(rest);
            let text = display_text(&text, MAX_NOTIFICATION_BYTES);
            (!text.is_empty()).then_some(Signal::Notification(text))
        }
    }
}

enum Parsed {
    Query,
    Report(Report),
}

/// Lê o corpo de um OSC 7501 (o que vem depois de `7501;`). `None` é um
/// relato que o protocolo manda ignorar por inteiro.
fn parse_report(body: &[u8]) -> Option<Parsed> {
    let body = std::str::from_utf8(body).ok()?;
    if body.trim() == "?" {
        return Some(Parsed::Query);
    }
    let (mut state, mut id, mut kind, mut progress) = (None, None, None, None);
    let (mut app, mut title, mut msg) = (None, None, None);
    for pair in body.split(':') {
        let Some((key, value)) = pair.split_once('=') else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        let key_ok = !key.is_empty()
            && key.len() <= MAX_KEY_BYTES
            && key.bytes().all(|byte| byte.is_ascii_lowercase());
        if !key_ok {
            continue;
        }
        let value_ok = value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_.,+/=-".contains(&byte));
        if !value_ok {
            // Um `state` ou um `id` ilegível não pode virar "sem estado" ou
            // "o registro raiz": o relato inteiro é ignorado.
            if matches!(key, "state" | "id") {
                return None;
            }
            continue;
        }
        // Chave repetida: vale a última.
        match key {
            "state" => state = Some(value),
            "id" => id = Some(value),
            "kind" => kind = Some(value),
            "progress" => progress = Some(value),
            "app" => app = Some(value),
            "title" => title = Some(value),
            "msg" => msg = Some(value),
            // Chaves desconhecidas são o mecanismo de extensão: ignoradas.
            _ => {}
        }
    }

    let state = state?;
    let state = if state == "clear" {
        None
    } else {
        Some(ReportedState::parse(state)?)
    };
    let id = match id {
        None => String::new(),
        Some(id) => valid_id(id)?.to_string(),
    };
    // Texto livre que não decodifica, ou que passa do limite, derruba o
    // relato inteiro.
    let title = match title {
        None => None,
        Some(encoded) => Some(decode_text(encoded, MAX_TITLE_ENCODED, MAX_TITLE_DECODED)?),
    };
    let msg = match msg {
        None => None,
        Some(encoded) => Some(decode_text(encoded, MAX_MSG_ENCODED, MAX_MSG_DECODED)?),
    };
    let kind = kind
        .filter(|_| state == Some(ReportedState::Blocked))
        .and_then(BlockKind::parse);
    let progress = progress
        .filter(|_| matches!(state, Some(ReportedState::Working | ReportedState::Blocked)))
        .filter(|text| !text.is_empty() && text.len() <= 3)
        .filter(|text| text.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|text| text.parse::<u8>().ok())
        .filter(|&value| value <= 100);
    let app = app
        .filter(|text| valid_segment(text, MAX_APP_BYTES))
        .map(str::to_string);
    Some(Parsed::Report(Report {
        id,
        state,
        kind,
        progress,
        app,
        title: title.filter(|text| !text.is_empty()),
        msg: msg.filter(|text| !text.is_empty()),
    }))
}

fn valid_segment(text: &str, max: usize) -> bool {
    !text.is_empty()
        && text.len() <= max
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_.+-".contains(&byte))
}

/// Um `id` é um caminho de segmentos separados por `/`.
fn valid_id(id: &str) -> Option<&str> {
    let ok = id.len() <= MAX_ID_BYTES
        && id.split('/').count() <= MAX_ID_LEVELS
        && id
            .split('/')
            .all(|segment| valid_segment(segment, MAX_ID_SEGMENT_BYTES));
    ok.then_some(id)
}

/// Texto livre do protocolo: base64 de UTF-8, sem caracteres de controle.
fn decode_text(encoded: &str, max_encoded: usize, max_decoded: usize) -> Option<String> {
    if encoded.len() > max_encoded {
        return None;
    }
    let bytes = decode_base64(encoded)?;
    if bytes.len() > max_decoded {
        return None;
    }
    let text = String::from_utf8(bytes).ok()?;
    if text.chars().any(char::is_control) {
        return None;
    }
    Some(display_text(&text, max_decoded))
}

/// Base64 padrão (`A–Z a–z 0–9 + /`), com preenchimento opcional.
fn decode_base64(encoded: &str) -> Option<Vec<u8>> {
    let data = encoded.trim_end_matches('=');
    if encoded.len() - data.len() > 2 || data.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(data.len() * 3 / 4);
    let (mut bits, mut count) = (0u32, 0u8);
    for byte in data.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        bits = (bits << 6) | u32::from(value);
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
            bits &= (1 << count) - 1;
        }
    }
    Some(out)
}

/// Caracteres que não ocupam lugar e mudam a leitura do que está em volta:
/// inversores de direção do texto e formatação invisível. (Os juntadores
/// U+200C e U+200D ficam: há escritas e emojis que dependem deles.)
fn is_invisible_format(ch: char) -> bool {
    matches!(
        u32::from(ch),
        0x00AD
            | 0x061C
            | 0x180E
            | 0x200B
            | 0x200E
            | 0x200F
            | 0x202A..=0x202E
            | 0x2060..=0x206F
            | 0xFEFF
            | 0xFFF9..=0xFFFB
            | 0x1D173..=0x1D17A
            | 0xE0000..=0xE007F
    )
}

/// Texto de um programa pronto para ser mostrado fora da grade do terminal:
/// sem controles, sem formatação invisível, em uma linha e com no máximo
/// `max` bytes.
fn display_text(text: &str, max: usize) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        let ch = if ch.is_control() { ' ' } else { ch };
        if is_invisible_format(ch) {
            continue;
        }
        if out.len() + ch.len_utf8() > max {
            break;
        }
        out.push(ch);
    }
    out.trim().to_string()
}

// ---------------------------------------------------------------------------
// Registros de um terminal
// ---------------------------------------------------------------------------

/// Um registro: o que o último relato com este `id` informou.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Record {
    id: String,
    state: ReportedState,
    /// O que o programa disse, sem o efeito de o usuário ter visto (ver
    /// [`ProgramStatus::acknowledge`]).
    said: ReportedState,
    kind: Option<BlockKind>,
    progress: Option<u8>,
    app: Option<String>,
    title: Option<String>,
    msg: Option<String>,
    /// Ordem da última atualização: o maior é o mais recente.
    order: u64,
}

/// O estado de um terminal, resumido a partir dos seus registros.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusSummary {
    pub state: ReportedState,
    /// Só com `Blocked`.
    pub kind: Option<BlockKind>,
    pub progress: Option<u8>,
    /// Nome que o programa dá a si mesmo (`codex`, `claude-code`…).
    pub app: Option<String>,
    pub title: Option<String>,
    /// Uma linha do programa sobre o que faz, espera ou terminou. É texto
    /// para ler: nada é deduzido dele.
    pub msg: Option<String>,
}

/// Os registros de estado de um terminal.
#[derive(Debug, Default)]
pub struct ProgramStatus {
    records: Vec<Record>,
    order: u64,
    /// Já chegou um relato OSC 7501 desde o último reinício: o progresso do
    /// OSC 9;4 deixa de ser usado, para não apagar o que um relato disse.
    reported: bool,
    progress: Progress,
    /// Quantas vezes o programa informou algo (ver
    /// [`ProgramStatus::changes`]).
    changes: u64,
}

impl ProgramStatus {
    /// Aplica um sinal do analisador. Devolve se o resumo pode ter mudado.
    pub fn apply(&mut self, signal: &Signal) -> bool {
        match signal {
            Signal::Report(report) => {
                self.reported = true;
                self.progress = Progress::None;
                self.changes += 1;
                self.report(report);
                true
            }
            Signal::Progress(progress) => {
                if self.reported || self.progress == *progress {
                    return false;
                }
                self.progress = *progress;
                self.changes += 1;
                true
            }
            Signal::Reset => {
                let had = !self.records.is_empty() || self.progress != Progress::None;
                // A contagem não volta: quem a guardou compara com ela.
                *self = Self {
                    changes: self.changes + 1,
                    ..Self::default()
                };
                had
            }
            Signal::ShellPrompt => self.program_ended(),
            Signal::Query { .. } | Signal::Notification(_) => false,
        }
    }

    fn report(&mut self, report: &Report) {
        let below = format!("{}/", report.id);
        let Some(state) = report.state else {
            // `clear`: o registro e tudo o que está abaixo dele; sem `id`,
            // todos.
            self.records.retain(|record| {
                !(report.id.is_empty() || record.id == report.id || record.id.starts_with(&below))
            });
            return;
        };
        // Cada relato substitui o registro por inteiro.
        self.records.retain(|record| record.id != report.id);
        if self.records.len() >= MAX_RECORDS
            && let Some(oldest) = (0..self.records.len()).min_by_key(|&i| self.records[i].order)
        {
            self.records.remove(oldest);
        }
        self.order += 1;
        self.records.push(Record {
            id: report.id.clone(),
            state,
            said: state,
            kind: report.kind,
            progress: report.progress,
            app: report.app.clone(),
            title: report.title.clone(),
            msg: report.msg.clone(),
            order: self.order,
        });
    }

    /// O programa acabou (o processo terminou, ou o shell voltou ao prompt):
    /// ninguém mais está trabalhando, bloqueado nem ocioso ali. O que
    /// terminou ou falhou continua, até o usuário ver.
    pub fn program_ended(&mut self) -> bool {
        let before = (self.records.len(), self.progress);
        self.records
            .retain(|record| matches!(record.state, ReportedState::Done | ReportedState::Error));
        if matches!(self.progress, Progress::Busy(_)) {
            self.progress = Progress::None;
        }
        before != (self.records.len(), self.progress)
    }

    /// O usuário viu o resultado: o que estava concluído ou com erro passa a
    /// ocioso, guardando o texto. Devolve se algo mudou.
    pub fn acknowledge(&mut self) -> bool {
        let mut changed = false;
        for record in &mut self.records {
            if matches!(record.state, ReportedState::Done | ReportedState::Error) {
                record.state = ReportedState::Idle;
                record.kind = None;
                record.progress = None;
                changed = true;
            }
        }
        if self.progress == Progress::Error {
            self.progress = Progress::None;
            changed = true;
        }
        changed
    }

    /// Algum registro diz que o programa espera o usuário (`blocked`). É o
    /// que o resumo mostraria: nenhum estado tem precedência maior.
    pub fn blocked(&self) -> bool {
        self.records
            .iter()
            .any(|record| record.state == ReportedState::Blocked)
    }

    /// Algum relato OSC 7501 chegou desde o último reinício do terminal.
    pub fn reported(&self) -> bool {
        self.reported
    }

    /// Quantas vezes o programa informou algo desde que o terminal abriu:
    /// cada relato conta, mesmo repetindo o estado anterior. Só cresce.
    /// Serve para saber se o programa disse algo **depois** de um dado
    /// momento — o estado sozinho não diz: "ocioso" antes e depois de um
    /// pedido são iguais.
    pub fn changes(&self) -> u64 {
        self.changes
    }

    /// O estado para quem espera o programa **terminar um trabalho**, e não
    /// para quem mostra o que pede atenção ([`ProgramStatus::summary`]).
    /// Duas diferenças: vale o que o programa disse, tenha o usuário visto
    /// ou não (olhar um erro não o transforma em repouso); e um registro
    /// que trabalha vale mais do que um que terminou — enquanto algo
    /// trabalha, o programa não parou.
    pub fn work(&self) -> Option<(ReportedState, Option<BlockKind>)> {
        let rank = |state: ReportedState| match state {
            ReportedState::Blocked => 4,
            ReportedState::Working => 3,
            ReportedState::Error => 2,
            ReportedState::Done => 1,
            ReportedState::Idle => 0,
        };
        let chosen = self
            .records
            .iter()
            .max_by_key(|record| (rank(record.said), record.order));
        match chosen {
            Some(record) => {
                let kind = (record.said == ReportedState::Blocked)
                    .then_some(record.kind)
                    .flatten();
                Some((record.said, kind))
            }
            None => match self.progress {
                Progress::None => None,
                Progress::Busy(_) => Some((ReportedState::Working, None)),
                Progress::Error => Some((ReportedState::Error, None)),
            },
        }
    }

    /// O estado do terminal: o registro de maior precedência e, entre
    /// iguais, o mais recente. `None` se o programa não informou nada.
    pub fn summary(&self) -> Option<StatusSummary> {
        let chosen = self
            .records
            .iter()
            .max_by_key(|record| (record.state.rank(), record.order));
        let Some(record) = chosen else {
            // Sem relatos, vale o progresso do OSC 9;4, que só sabe dizer
            // "ocupado", um percentual ou "erro".
            let (state, progress) = match self.progress {
                Progress::None => return None,
                Progress::Busy(percent) => (ReportedState::Working, percent),
                Progress::Error => (ReportedState::Error, None),
            };
            return Some(StatusSummary {
                state,
                kind: None,
                progress,
                app: None,
                title: None,
                msg: None,
            });
        };
        Some(StatusSummary {
            state: record.state,
            kind: record.kind,
            progress: record.progress,
            app: self.app_of(&record.id),
            title: record.title.clone(),
            msg: record.msg.clone(),
        })
    }

    /// O `app` de um registro: o dele ou o do ancestral mais próximo.
    fn app_of(&self, id: &str) -> Option<String> {
        let mut id = id;
        loop {
            if let Some(app) = self
                .records
                .iter()
                .find(|record| record.id == id)
                .and_then(|record| record.app.as_ref())
            {
                return Some(app.clone());
            }
            if id.is_empty() {
                return None;
            }
            id = id.rsplit_once('/').map_or("", |(parent, _)| parent);
        }
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.records.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scan(chunks: &[&[u8]]) -> Vec<Signal> {
        let mut scanner = Scanner::default();
        let mut out = Vec::new();
        for chunk in chunks {
            scanner.feed(chunk, |_, signal| out.push(signal));
        }
        out
    }

    #[test]
    fn each_signal_comes_with_the_position_right_after_its_sequence() {
        // Quem hospeda o terminal usa a posição para responder à consulta
        // antes de tratar o que vem depois dela (ver `read_loop`).
        let bytes = b"ab\x1b]7501;?\x07\x1b[c\x1b]7501;state=idle\x1b\\fim\x1bc";
        let mut scanner = Scanner::default();
        let mut seen = Vec::new();
        scanner.feed(bytes, |at, signal| seen.push((at, signal)));
        let ends = |needle: &[u8]| {
            let start = bytes
                .windows(needle.len())
                .position(|window| window == needle)
                .expect("trecho presente");
            start + needle.len()
        };
        assert_eq!(
            seen,
            [
                (ends(b"7501;?\x07"), Signal::Query { bel: true }),
                (
                    ends(b"state=idle\x1b\\"),
                    Signal::Report(report(ReportedState::Idle))
                ),
                (bytes.len(), Signal::Reset),
            ]
        );
        // A posição é relativa ao trecho entregue, mesmo com a sequência
        // começada em uma leitura anterior.
        let mut scanner = Scanner::default();
        let mut seen = Vec::new();
        scanner.feed(b"\x1b]7501;", |at, signal| seen.push((at, signal)));
        scanner.feed(b"?\x1b", |at, signal| seen.push((at, signal)));
        scanner.feed(b"\\resto", |at, signal| seen.push((at, signal)));
        assert_eq!(seen, [(1, Signal::Query { bel: false })]);
    }

    fn report(state: ReportedState) -> Report {
        Report {
            id: String::new(),
            state: Some(state),
            kind: None,
            progress: None,
            app: None,
            title: None,
            msg: None,
        }
    }

    fn base64(text: &str) -> String {
        const ALPHABET: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in text.as_bytes().chunks(3) {
            let n = chunk
                .iter()
                .chain(std::iter::repeat(&0))
                .take(3)
                .fold(0u32, |acc, &byte| (acc << 8) | u32::from(byte));
            for i in 0..=chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * i)) as usize & 63] as char);
            }
            out.push_str(&"=".repeat(3 - chunk.len()));
        }
        out
    }

    #[test]
    fn reports_seen_in_the_recordings_of_the_real_codex_are_read() {
        // Bytes como os gravados na Fase 1, no meio de outras sequências.
        let stream = b"\x1b[?2004h\x1b]0;work\x07texto\x1b]7501;state=idle:app=codex\x1b\\\
            \x1b[1mmais\x1b]7501;state=working:app=codex\x1b\\\x1b]7501;state=done:app=codex\x1b\\";
        let app = Some("codex".to_string());
        assert_eq!(
            scan(&[stream]),
            [
                ReportedState::Idle,
                ReportedState::Working,
                ReportedState::Done
            ]
            .map(|state| Signal::Report(Report {
                app: app.clone(),
                ..report(state)
            }))
        );
    }

    #[test]
    fn what_the_real_claude_code_and_antigravity_sent_is_read() {
        // Bytes gravados em 2026-12-28 com os CLIs reais dentro do CLT, no
        // diálogo de confiança de cada um (a consulta, o que veio junto dela
        // e os relatos que se seguiram à resposta).
        let blocked = |kind, app: &str, msg: &str| {
            Signal::Report(Report {
                kind: Some(kind),
                app: Some(app.to_string()),
                msg: Some(msg.to_string()),
                ..report(ReportedState::Blocked)
            })
        };

        // Claude Code 2.1.358: a consulta e, logo depois, o pedido de
        // atributos (DA1), que serve de sentinela.
        let claude: &[&[u8]] = &[
            b"\x1b[>0q\x1b[?u\x1b]7501;?\x07\x1b[c\x1b[<u\x1b[>5u\x1b[>4;2m",
            b"\x1b]7501;state=blocked:app=claude-code:kind=permission:\
              msg=dHJ1c3QgdGhpcyBmb2xkZXI=\x07",
            b"\x1b]7501;state=clear\x07",
        ];
        assert_eq!(
            scan(claude),
            [
                Signal::Query { bel: true },
                blocked(BlockKind::Permission, "claude-code", "trust this folder"),
                Signal::Report(Report {
                    state: None,
                    ..report(ReportedState::Idle)
                }),
            ]
        );
        // A resposta leva o terminador da consulta.
        assert!(query_reply(true).ends_with(b"\x07"));

        // Antigravity 1.6.4: a consulta e uma consulta de cor em seguida; um
        // pedido de login por um instante, depois o de confiança.
        let antigravity: &[&[u8]] = &[
            b"\x1b[?2026$p\x1b[?2027$p\x1b]7501;?\x07\x1b]11;?\x07\x1b[>4m\x1b[?1049h",
            b"\x1b]7501;state=blocked:kind=auth:app=antigravity:\
              msg=U2lnbiBpbiByZXF1aXJlZA==\x07",
            b"\x1b]7501;state=blocked:kind=permission:app=antigravity:\
              msg=VHJ1c3QgdGhpcyBmb2xkZXI/\x07",
            b"\x1b]7501;state=idle:app=antigravity\x07",
        ];
        let signals = scan(antigravity);
        assert_eq!(
            signals,
            [
                Signal::Query { bel: true },
                blocked(BlockKind::Auth, "antigravity", "Sign in required"),
                blocked(BlockKind::Permission, "antigravity", "Trust this folder?"),
                Signal::Report(Report {
                    app: Some("antigravity".to_string()),
                    ..report(ReportedState::Idle)
                }),
            ]
        );

        // No terminal: bloqueado por permissão enquanto o diálogo está
        // aberto; ocioso depois de recusado.
        let mut status = ProgramStatus::default();
        for signal in &signals[..3] {
            status.apply(signal);
        }
        let summary = status.summary().expect("um relato");
        assert_eq!(
            (summary.state, summary.kind, summary.msg.as_deref()),
            (
                ReportedState::Blocked,
                Some(BlockKind::Permission),
                Some("Trust this folder?")
            )
        );
        status.apply(&signals[3]);
        assert_eq!(status.summary().map(|s| s.state), Some(ReportedState::Idle));
    }

    #[test]
    fn a_sequence_split_across_reads_is_the_same_sequence() {
        let whole = b"a\x1b]7501;state=blocked:kind=permission:id=startup/trust:app=codex\x1b\\b";
        let expected = scan(&[whole]);
        assert_eq!(
            expected,
            [Signal::Report(Report {
                id: "startup/trust".to_string(),
                kind: Some(BlockKind::Permission),
                app: Some("codex".to_string()),
                ..report(ReportedState::Blocked)
            })]
        );
        // Partida em qualquer ponto, inclusive no meio do terminador.
        for at in 1..whole.len() {
            let (a, b) = whole.split_at(at);
            assert_eq!(scan(&[a, b]), expected, "corte em {at}");
        }
        // Byte a byte.
        let bytes: Vec<&[u8]> = whole.chunks(1).collect();
        assert_eq!(scan(&bytes), expected);
    }

    #[test]
    fn the_query_is_recognised_with_either_terminator_and_answered_in_kind() {
        assert_eq!(scan(&[b"\x1b]7501;?\x07"]), [Signal::Query { bel: true }]);
        assert_eq!(
            scan(&[b"\x1b]7501;?\x1b\\"]),
            [Signal::Query { bel: false }]
        );
        assert_eq!(
            query_reply(true),
            b"\x1b]7501;?:states=idle,working,done,blocked,error:kinds=permission,question,auth\x07"
        );
        assert!(query_reply(false).ends_with(b"auth\x1b\\"));
        // A resposta de um terminal, se voltar por engano, não é uma
        // consulta nem um relato: nada de responder em círculo.
        assert_eq!(scan(&[&query_reply(true)]), []);
        assert_eq!(scan(&[&query_reply(false)]), []);
    }

    #[test]
    fn what_the_protocol_says_to_ignore_is_ignored() {
        let ignored: [&[u8]; 13] = [
            // Sem estado; estado desconhecido; estado ilegível.
            b"\x1b]7501;app=codex\x07",
            b"\x1b]7501;state=thinking\x07",
            b"\x1b]7501;state=id le\x07",
            // `id` malformado não vira o registro raiz.
            b"\x1b]7501;state=working:id=a//b\x07",
            b"\x1b]7501;state=working:id=a b\x07",
            b"\x1b]7501;state=working:id=/a\x07",
            b"\x1b]7501;state=working:id=1/2/3/4/5/6/7/8/9\x07",
            // Texto livre que não decodifica, ou com controle dentro.
            b"\x1b]7501;state=working:msg=a.b\x07",
            b"\x1b]7501;state=working:msg=YQpi\x07",
            b"\x1b]7501;state=working:title=A\x07",
            // Sem `;` depois do número; outro número; ESC sem `\`.
            b"\x1b]7501\x07",
            b"\x1b]75010;state=working\x07",
            b"\x1b]7501;state=working\x1bX",
        ];
        for bytes in ignored {
            assert_eq!(scan(&[bytes]), [], "{:?}", String::from_utf8_lossy(bytes));
        }
        // Uma sequência cancelada não contamina a seguinte.
        assert_eq!(
            scan(&[b"\x1b]7501;state=working\x18\x1b]7501;state=idle\x07"]),
            [Signal::Report(report(ReportedState::Idle))]
        );
        // Um `ESC` que não termina o OSC começa outra sequência.
        assert_eq!(
            scan(&[b"\x1b]7501;state=working\x1b]7501;state=done\x1b\\"]),
            [Signal::Report(report(ReportedState::Done))]
        );
    }

    #[test]
    fn pairs_follow_the_rules_of_the_protocol() {
        let one = |body: &str| {
            let signals = scan(&[format!("\x1b]7501;{body}\x07").as_bytes()]);
            match signals.as_slice() {
                [Signal::Report(report)] => report.clone(),
                other => panic!("{body}: {other:?}"),
            }
        };
        // Espaços em volta de chaves e valores somem; chave repetida: a
        // última; chave desconhecida e par malformado: ignorados.
        let read = one(" state = idle : state = working : futuro=1 : solto : =x : app = codex ");
        assert_eq!(
            read,
            Report {
                app: Some("codex".to_string()),
                ..report(ReportedState::Working)
            }
        );
        // `kind` só vale com `blocked`; um `kind` desconhecido é ausência.
        assert_eq!(one("state=working:kind=permission").kind, None);
        assert_eq!(
            one("state=blocked:kind=question").kind,
            Some(BlockKind::Question)
        );
        assert_eq!(one("state=blocked:kind=auth").kind, Some(BlockKind::Auth));
        assert_eq!(one("state=blocked:kind=mood").kind, None);
        assert_eq!(
            one("state=blocked:kind=mood").state,
            Some(ReportedState::Blocked)
        );
        // `progress` só com `working` ou `blocked`, de 0 a 100.
        assert_eq!(one("state=working:progress=42").progress, Some(42));
        assert_eq!(one("state=blocked:progress=100").progress, Some(100));
        assert_eq!(one("state=working:progress=101").progress, None);
        assert_eq!(one("state=working:progress=+5").progress, None);
        assert_eq!(one("state=working:progress=").progress, None);
        assert_eq!(one("state=done:progress=42").progress, None);
        // `app` fora do conjunto é ausência, não erro.
        assert_eq!(one("state=idle:app=a/b").app, None);
        assert_eq!(one(&format!("state=idle:app={}", "x".repeat(33))).app, None);
        // `clear` não é um estado.
        assert_eq!(one("state=clear:id=build").state, None);
        assert_eq!(one("state=clear:id=build").id, "build");
        // Um par com um byte fora do conjunto dos valores é pulado, e o
        // resto do relato vale.
        assert_eq!(one("state=working:msg=***:app=codex").msg, None);
        assert_eq!(
            one("state=working:msg=***:app=codex").app.as_deref(),
            Some("codex")
        );
        // Texto livre: base64, com ou sem preenchimento.
        for msg in ["a", "ab", "abc", "Aguardando aprovação — rm -rf build"] {
            let encoded = base64(msg);
            for value in [encoded.as_str(), encoded.trim_end_matches('=')] {
                let read = one(&format!("state=blocked:kind=permission:msg={value}"));
                assert_eq!(read.msg.as_deref(), Some(msg), "{value}");
            }
        }
        assert_eq!(base64("a"), "YQ==");
        assert_eq!(base64("ab"), "YWI=");
        assert_eq!(
            one(&format!("state=idle:title={}", base64("Compilação"))).title,
            Some("Compilação".to_string())
        );
    }

    #[test]
    fn free_text_is_bounded_and_disarmed() {
        let body =
            |key: &str, text: &str| format!("\x1b]7501;state=working:{key}={}\x07", base64(text));
        // No limite passa; um byte acima derruba o relato inteiro.
        assert_eq!(scan(&[body("msg", &"a".repeat(2048)).as_bytes()]).len(), 1);
        assert_eq!(scan(&[body("msg", &"a".repeat(2049)).as_bytes()]), []);
        assert_eq!(scan(&[body("title", &"a".repeat(192)).as_bytes()]).len(), 1);
        assert_eq!(scan(&[body("title", &"a".repeat(193)).as_bytes()]), []);
        // Controles (inclusive os de 8 bits) derrubam o relato.
        for bad in ["a\tb", "a\u{7f}b", "a\u{9b}b", "a\u{0}b"] {
            assert_eq!(scan(&[body("msg", bad).as_bytes()]), [], "{bad:?}");
        }
        // Inversores de direção e formatação invisível não são mostrados.
        let signals = scan(&[body("msg", "abc\u{202e}fed\u{200b}\u{2066}!\u{feff}").as_bytes()]);
        let [Signal::Report(read)] = signals.as_slice() else {
            panic!("{signals:?}");
        };
        assert_eq!(read.msg.as_deref(), Some("abcfed!"));
        // A sequência inteira tem limite: acima dele, nada — e a seguinte
        // é lida normalmente.
        let mut long = format!("\x1b]7501;state=working:x={}", "a".repeat(5000)).into_bytes();
        long.extend_from_slice(b"\x07\x1b]7501;state=idle\x07");
        assert_eq!(
            scan(&[&long]),
            [Signal::Report(report(ReportedState::Idle))]
        );
    }

    #[test]
    fn other_sequences_do_not_cost_memory_and_are_not_confused() {
        // Um título enorme não é guardado pelo analisador.
        let mut scanner = Scanner::default();
        let mut seen = Vec::new();
        scanner.feed(b"\x1b]0;", |_, signal| seen.push(signal));
        scanner.feed(&vec![b'a'; 1 << 20], |_, signal| seen.push(signal));
        assert!(scanner.body.capacity() < 64, "{}", scanner.body.capacity());
        scanner.feed(b"\x07\x1b]7501;state=idle\x07", |_, signal| {
            seen.push(signal)
        });
        assert_eq!(seen, [Signal::Report(report(ReportedState::Idle))]);

        // Um `ESC ]` dentro de DCS, APC, PM ou SOS não é um OSC.
        for open in *b"P_^X" {
            let mut bytes = vec![0x1b, open];
            bytes.extend_from_slice(b"\x1b]7501;state=working\x07");
            bytes.extend_from_slice(b"\x1b\\");
            // (o `ESC ]` interrompe a cadeia, como no emulador: o que vem
            // depois é um OSC de verdade)
            let signals = scan(&[&bytes]);
            assert_eq!(
                signals,
                [Signal::Report(report(ReportedState::Working))],
                "{}",
                open as char
            );
            let mut inside = vec![0x1b, open];
            inside.extend_from_slice(b"]7501;state=working\x07 texto \x1b\\");
            assert_eq!(scan(&[&inside]), [], "{}", open as char);
        }
        // RIS é `ESC c`; um `c` depois de outra sequência não é.
        assert_eq!(scan(&[b"\x1bc"]), [Signal::Reset]);
        assert_eq!(scan(&[b"\x1b[c\x1b[0c\x1b(c abc"]), []);
    }

    #[test]
    fn progress_notifications_and_prompts_are_read() {
        assert_eq!(
            scan(&[b"\x1b]9;4;1;37\x07\x1b]9;4;3\x07\x1b]9;4;2;10\x1b\\\x1b]9;4;0\x07\x1b]9;4;4;50\x07"]),
            [
                Signal::Progress(Progress::Busy(Some(37))),
                Signal::Progress(Progress::Busy(None)),
                Signal::Progress(Progress::Error),
                Signal::Progress(Progress::None),
                Signal::Progress(Progress::None),
            ]
        );
        // Sem percentual, ou com um fora da faixa: ocupado, sem número —
        // nunca um "0%" que o programa não informou.
        for body in ["9;4;1", "9;4;1;", "9;4;1;250", "9;4;1;abc", "9;4;1;-3"] {
            assert_eq!(
                scan(&[format!("\x1b]{body}\x07").as_bytes()]),
                [Signal::Progress(Progress::Busy(None))],
                "{body}"
            );
        }
        assert_eq!(
            scan(&[b"\x1b]9;4;1;0\x07"]),
            [Signal::Progress(Progress::Busy(Some(0)))]
        );
        assert_eq!(scan(&[b"\x1b]9;4;9\x07\x1b]9;4\x07"]), []);
        // Os outros comandos numerados do ConEmu não são notificações.
        assert_eq!(
            scan(&[b"\x1b]9;1;500\x07\x1b]9;9;/tmp\x07\x1b]9;12\x07"]),
            []
        );
        // Texto: notificação, em uma linha, sem controles, com limite.
        assert_eq!(
            scan(&["\x1b]9;Aprovação pedida:\tls -la\x07".as_bytes()]),
            [Signal::Notification("Aprovação pedida: ls -la".to_string())]
        );
        assert_eq!(
            scan(&[b"\x1b]9;2026 foi um ano\x07"]),
            [Signal::Notification("2026 foi um ano".to_string())]
        );
        let long = format!("\x1b]9;{}\x07", "é".repeat(1000));
        let [Signal::Notification(text)] = &scan(&[long.as_bytes()])[..] else {
            panic!("sem notificação");
        };
        assert!(text.len() <= MAX_NOTIFICATION_BYTES);
        assert!(text.chars().all(|ch| ch == 'é'));
        assert_eq!(scan(&[b"\x1b]9;\x07\x1b]9;   \x07"]), []);
        // Prompt do shell.
        assert_eq!(
            scan(&[b"\x1b]133;A\x07\x1b]133;A;cl=m\x1b\\\x1b]133;B\x07\x1b]133;C\x07"]),
            [Signal::ShellPrompt, Signal::ShellPrompt]
        );
    }

    fn status(reports: &[&str]) -> ProgramStatus {
        let mut status = ProgramStatus::default();
        for body in reports {
            for signal in scan(&[format!("\x1b]{body}\x07").as_bytes()]) {
                status.apply(&signal);
            }
        }
        status
    }

    fn state_of(status: &ProgramStatus) -> Option<(ReportedState, Option<BlockKind>)> {
        status
            .summary()
            .map(|summary| (summary.state, summary.kind))
    }

    #[test]
    fn each_report_replaces_its_record_and_the_summary_follows() {
        let mut status = ProgramStatus::default();
        assert_eq!(status.summary(), None);
        assert!(!status.reported());
        status = self::status(&["7501;state=idle:app=codex"]);
        assert!(status.reported());
        assert_eq!(state_of(&status), Some((ReportedState::Idle, None)));
        assert_eq!(status.summary().unwrap().app.as_deref(), Some("codex"));

        // O relato novo substitui o registro inteiro: o texto antigo some.
        let msg = base64("compilando");
        let status = self::status(&[
            &format!("7501;state=working:progress=10:msg={msg}"),
            "7501;state=working",
        ]);
        let summary = status.summary().unwrap();
        assert_eq!((summary.progress, summary.msg), (None, None));
        assert_eq!(status.len(), 1);
    }

    #[test]
    fn a_blocked_dialog_wins_over_the_root_and_inherits_its_app() {
        // A raiz diz "ocioso" e um diálogo, ao lado, pede permissão: o
        // terminal mostra o que pede o usuário.
        let mut status = status(&[
            "7501;state=idle:app=codex",
            "7501;state=blocked:kind=permission:id=startup/trust",
        ]);
        let summary = status.summary().unwrap();
        assert_eq!(
            (summary.state, summary.kind, summary.app.as_deref()),
            (
                ReportedState::Blocked,
                Some(BlockKind::Permission),
                Some("codex")
            )
        );
        // O diálogo fecha: volta a valer a raiz.
        for signal in scan(&[b"\x1b]7501;state=clear:id=startup/trust\x1b\\"]) {
            assert!(status.apply(&signal));
        }
        assert_eq!(state_of(&status), Some((ReportedState::Idle, None)));
        // Precedência: bloqueado, erro, concluído, trabalhando, ocioso.
        let ranked = self::status(&[
            "7501;state=idle:id=a",
            "7501;state=working:id=b",
            "7501;state=done:id=c",
        ]);
        assert_eq!(state_of(&ranked), Some((ReportedState::Done, None)));
        let ranked = self::status(&["7501;state=error:id=a", "7501;state=done:id=b"]);
        assert_eq!(state_of(&ranked), Some((ReportedState::Error, None)));
        // Entre iguais, o mais recente.
        let ranked = self::status(&[
            "7501;state=blocked:kind=question:id=a",
            "7501;state=blocked:kind=permission:id=b",
            "7501;state=blocked:kind=auth:id=a",
        ]);
        assert_eq!(
            state_of(&ranked),
            Some((ReportedState::Blocked, Some(BlockKind::Auth)))
        );
    }

    #[test]
    fn the_work_view_ignores_what_the_user_saw_and_puts_working_first() {
        // Quem espera um trabalho terminar não pode tomar por repouso um
        // erro (ou um "concluído") só porque o usuário olhou a aba.
        let mut seen = status(&["7501;state=error"]);
        assert!(seen.acknowledge());
        assert_eq!(state_of(&seen), Some((ReportedState::Idle, None)));
        assert_eq!(seen.work(), Some((ReportedState::Error, None)));
        let mut seen = status(&["7501;state=done"]);
        assert!(seen.acknowledge());
        assert_eq!(seen.work(), Some((ReportedState::Done, None)));
        // Um relato novo vale como foi dito.
        for signal in scan(&[b"\x1b]7501;state=idle\x07"]) {
            seen.apply(&signal);
        }
        assert_eq!(seen.work(), Some((ReportedState::Idle, None)));
        // Com mais de um registro, a escolha também é pelo que foi dito:
        // um erro já visto continua à frente de um registro ocioso.
        let mut two = status(&["7501;state=error:id=a", "7501;state=idle:id=b"]);
        assert!(two.acknowledge());
        assert_eq!(two.work(), Some((ReportedState::Error, None)));
        // Enquanto um registro trabalha, o programa não parou — ao
        // contrário do resumo que chama a atenção do usuário.
        let mixed = status(&["7501;state=done:id=a", "7501;state=working:id=b"]);
        assert_eq!(state_of(&mixed), Some((ReportedState::Done, None)));
        assert_eq!(mixed.work(), Some((ReportedState::Working, None)));
        let mixed = status(&["7501;state=error:id=a", "7501;state=working:id=b"]);
        assert_eq!(mixed.work(), Some((ReportedState::Working, None)));
        // Quem espera o usuário continua à frente de tudo, com o motivo.
        let blocked = status(&[
            "7501;state=working:id=a",
            "7501;state=blocked:kind=permission:id=b",
        ]);
        assert_eq!(
            blocked.work(),
            Some((ReportedState::Blocked, Some(BlockKind::Permission)))
        );
        // Sem relato nenhum, nada se sabe.
        assert_eq!(ProgramStatus::default().work(), None);
    }

    #[test]
    fn every_report_counts_even_one_that_repeats_the_state() {
        let mut one = ProgramStatus::default();
        assert_eq!(one.changes(), 0);
        for signal in scan(&[b"\x1b]7501;state=idle\x07\x1b]7501;state=idle\x07"]) {
            one.apply(&signal);
        }
        assert_eq!(one.changes(), 2, "o mesmo estado, dito duas vezes");
        // Ver o resultado não é um relato do programa.
        one.acknowledge();
        assert_eq!(one.changes(), 2);
        // Um reinício do terminal não faz a contagem voltar.
        one.apply(&Signal::Reset);
        assert_eq!(one.summary(), None);
        assert!(one.changes() > 2);
    }

    #[test]
    fn clear_removes_a_record_with_what_is_below_it() {
        let reports = [
            "7501;state=working",
            "7501;state=working:id=build",
            "7501;state=working:id=build/test",
            "7501;state=working:id=builder",
        ];
        let mut one = status(&reports);
        assert_eq!(one.len(), 4);
        for signal in scan(&[b"\x1b]7501;state=clear:id=build\x07"]) {
            one.apply(&signal);
        }
        // `builder` não está abaixo de `build`.
        assert_eq!(one.len(), 2);
        for signal in scan(&[b"\x1b]7501;state=clear:id=nada\x07"]) {
            one.apply(&signal);
        }
        assert_eq!(one.len(), 2);
        // Sem `id`: todos.
        for signal in scan(&[b"\x1b]7501;state=clear\x07"]) {
            one.apply(&signal);
        }
        assert_eq!(one.summary(), None);
        // Mas o protocolo continua conhecido.
        assert!(one.reported());
    }

    #[test]
    fn the_number_of_records_is_bounded_by_dropping_the_stalest() {
        let mut status = ProgramStatus::default();
        let apply = |status: &mut ProgramStatus, body: String| {
            for signal in scan(&[format!("\x1b]7501;{body}\x07").as_bytes()]) {
                status.apply(&signal);
            }
        };
        for n in 0..MAX_RECORDS {
            apply(&mut status, format!("state=idle:id=r{n}"));
        }
        // O primeiro é atualizado: deixa de ser o mais antigo.
        apply(&mut status, "state=idle:id=r0".to_string());
        for n in 0..1000 {
            apply(&mut status, format!("state=idle:id=novo{n}"));
        }
        assert_eq!(status.len(), MAX_RECORDS);
        apply(&mut status, "state=clear:id=r1".to_string());
        assert_eq!(status.len(), MAX_RECORDS, "r1 já tinha saído");
    }

    #[test]
    fn when_the_program_ends_only_results_remain() {
        let reports = [
            "7501;state=idle",
            "7501;state=working:id=a",
            "7501;state=blocked:kind=permission:id=b",
            "7501;state=done:id=c",
            "7501;state=error:id=d",
        ];
        let mut ended = status(&reports);
        assert!(ended.program_ended());
        assert_eq!(ended.len(), 2);
        assert_eq!(state_of(&ended), Some((ReportedState::Error, None)));
        assert!(!ended.program_ended(), "nada mais a tirar");
        // O prompt do shell diz o mesmo.
        let mut prompt = status(&reports);
        assert!(prompt.apply(&Signal::ShellPrompt));
        assert_eq!(prompt.len(), 2);
        // Ver o resultado: concluído e erro passam a ocioso.
        assert!(ended.acknowledge());
        assert_eq!(state_of(&ended), Some((ReportedState::Idle, None)));
        assert!(!ended.acknowledge());
        // Reinício do terminal: tudo some, e o protocolo deixa de ser
        // conhecido.
        let mut reset = status(&reports);
        assert!(reset.apply(&Signal::Reset));
        assert_eq!(reset.summary(), None);
        assert!(!reset.reported());
        assert!(!reset.apply(&Signal::Reset));
    }

    #[test]
    fn progress_counts_only_until_a_real_report_arrives() {
        let mut status = status(&["9;4;3"]);
        assert_eq!(state_of(&status), Some((ReportedState::Working, None)));
        assert!(!status.reported());
        status.apply(&Signal::Progress(Progress::Busy(Some(60))));
        assert_eq!(status.summary().unwrap().progress, Some(60));
        status.apply(&Signal::Progress(Progress::Error));
        assert_eq!(state_of(&status), Some((ReportedState::Error, None)));
        assert!(status.acknowledge());
        assert_eq!(status.summary(), None);
        // O mesmo progresso de novo não é mudança.
        assert!(status.apply(&Signal::Progress(Progress::Busy(None))));
        assert!(!status.apply(&Signal::Progress(Progress::Busy(None))));
        // Quando o programa acaba, "ocupado" some.
        assert!(status.program_ended());
        assert_eq!(status.summary(), None);

        // Depois de um relato de verdade, o progresso não o apaga.
        let msg = base64("esperando");
        let mut status = self::status(&[&format!("7501;state=blocked:kind=permission:msg={msg}")]);
        assert!(!status.apply(&Signal::Progress(Progress::Busy(Some(5)))));
        let summary = status.summary().unwrap();
        assert_eq!(summary.state, ReportedState::Blocked);
        assert_eq!(summary.msg.as_deref(), Some("esperando"));
        // Nem depois de `clear`: só um reinício devolve a vez ao OSC 9;4.
        for signal in scan(&[b"\x1b]7501;state=clear\x07"]) {
            status.apply(&signal);
        }
        assert!(!status.apply(&Signal::Progress(Progress::Busy(None))));
        assert_eq!(status.summary(), None);
        status.apply(&Signal::Reset);
        assert!(status.apply(&Signal::Progress(Progress::Busy(None))));
    }
}
