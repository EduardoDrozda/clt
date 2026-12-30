//! O que se sabe do consumo de um agente — e de onde veio cada valor.
//!
//! Regra do projeto: nada aqui é estimado pelo CLT. Um valor existe quando o
//! próprio CLI o informou (no título do terminal, em um arquivo de sessão que
//! ele grava ou na resposta de um comando dele); sem isso, o campo fica vazio
//! e a interface mostra N/D, com o motivo quando ele é conhecido.
//!
//! Todo texto que chega de um CLI é dado de um programa, e não do usuário:
//! passa por [`clean`] antes de ser guardado.

use std::path::PathBuf;

/// Tamanho máximo de um nome vindo de um CLI (modelo, esforço, rótulo).
pub const MAX_NAME: usize = 96;
/// Tamanho máximo de uma descrição vinda de um CLI.
pub const MAX_DESCRIPTION: usize = 240;

/// Como o CLT acompanha uma instância de agente.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Channel {
    /// Nada a acompanhar. O texto diz por quê, para aparecer junto do N/D.
    None(String),
    /// O CLI escreve os valores no título do terminal, a pedido do CLT.
    Title,
    /// O CLI grava um arquivo de sessão que o CLT sabe localizar.
    SessionFile,
}

/// De onde veio um valor mostrado ao usuário.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// O CLI escreveu no título do terminal.
    Title,
    /// Arquivo de sessão gravado pelo próprio CLI.
    SessionFile,
    /// O perfil pediu ao CLI; o que ele usa de fato pode ser outro.
    Profile,
}

impl Source {
    /// Como a fonte é dita ao usuário.
    pub fn label(self) -> &'static str {
        match self {
            Source::Title => crate::tr!("reported by the CLI", "informado pelo CLI"),
            Source::SessionFile => {
                crate::tr!("from the CLI's session file", "do arquivo de sessão do CLI")
            }
            Source::Profile => crate::tr!("requested by the profile", "pedido pelo perfil"),
        }
    }
}

/// O que o CLT acrescenta à abertura de um agente para poder acompanhar o
/// consumo dele, e o que passa a saber com isso.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    /// Opções de linha de comando a acrescentar.
    pub args: Vec<String>,
    pub tracking: Tracking,
}

impl Plan {
    /// Nada é acrescentado e nada será acompanhado; `why` diz por quê.
    pub fn none(why: impl Into<String>) -> Self {
        Self {
            args: Vec::new(),
            tracking: Tracking::none(why),
        }
    }
}

/// O que se sabe do consumo de uma instância de agente.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tracking {
    pub channel: Channel,
    /// Identificador da sessão nativa do provedor, quando conhecido. Pode
    /// ser só o começo dele (ver `session_whole`).
    pub session: Option<String>,
    /// O identificador está inteiro. Um começo basta para achar o arquivo
    /// da sessão, mas não é o identificador.
    pub session_whole: bool,
    /// O que o CLI escreveu por último no título do terminal.
    pub reported: Option<Reported>,
    /// O que foi lido por último do arquivo de sessão do CLI.
    pub usage: Option<SessionUsage>,
}

impl Tracking {
    pub fn none(why: impl Into<String>) -> Self {
        Self {
            channel: Channel::None(why.into()),
            session: None,
            session_whole: false,
            reported: None,
            usage: None,
        }
    }

    pub fn by(channel: Channel, session: Option<String>) -> Self {
        Self {
            channel,
            session_whole: session.is_some(),
            session,
            reported: None,
            usage: None,
        }
    }

    /// Por que não há o que mostrar, quando o motivo é conhecido.
    pub fn why_not(&self) -> Option<&str> {
        match &self.channel {
            Channel::None(why) => Some(why),
            Channel::Title | Channel::SessionFile => None,
        }
    }

    /// O contexto em poucas palavras: o percentual em uso, pela conta do
    /// próprio CLI, ou — quando ele só informa tokens — quantos estavam no
    /// contexto na última resposta.
    pub fn context_brief(&self) -> Option<String> {
        let reported = self.reported.as_ref().and_then(|r| r.context_used);
        if let Some(percent) = reported {
            return Some(format!("{percent} %"));
        }
        let usage = self.usage.as_ref()?;
        let tokens = compact(usage.context_tokens?);
        Some(match usage.context_window {
            Some(window) => crate::trf!("{tokens} of {}", "{tokens} de {}", compact(window)),
            None => format!("{tokens} tokens"),
        })
    }

    /// Os tokens da conversa em poucas palavras: entrada e saída.
    pub fn tokens_brief(&self) -> Option<String> {
        let reported = self.reported.as_ref().and_then(|reported| {
            let input = reported.tokens_in.as_ref()?;
            let output = reported.tokens_out.as_ref()?;
            Some(crate::trf!(
                "{input} in · {output} out",
                "{input} entrada · {output} saída"
            ))
        });
        reported.or_else(|| {
            let usage = self.usage.as_ref().filter(|usage| usage.counted)?;
            Some(usage.tokens.brief())
        })
    }

    /// Guarda o que o CLI escreveu no título. O identificador da sessão só
    /// é trocado por um melhor: um começo não substitui o inteiro de que
    /// ele é o começo. Quando o identificador é o de **outra** conversa (o
    /// usuário começou ou retomou uma dentro do CLI), o que foi lido do
    /// arquivo da anterior deixa de valer.
    pub fn report(&mut self, reported: Option<Reported>) {
        if let Some((session, whole)) = reported
            .as_ref()
            .and_then(|r| r.session.as_ref().map(|s| (s, r.session_whole)))
        {
            let known = self.session.as_deref();
            let same = known.is_none_or(|known| {
                known.starts_with(session.as_str()) || session.starts_with(known)
            });
            if !same {
                self.usage = None;
            }
            let keeps = same && self.session_whole && !whole;
            if !keeps {
                self.session = Some(session.clone());
                self.session_whole = whole;
            }
        }
        self.reported = reported;
    }
}

/// O que o CLI informou de si no título do terminal.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reported {
    /// Nome do modelo, como o CLI o exibe.
    pub model: String,
    pub effort: String,
    pub session: Option<String>,
    pub session_whole: bool,
    /// Percentual do contexto em uso, pela conta do próprio CLI.
    pub context_used: Option<u8>,
    /// Totais da conversa, no texto arredondado que o CLI escreve (`12.3K`).
    pub tokens_used: Option<String>,
    pub tokens_in: Option<String>,
    pub tokens_out: Option<String>,
    /// Limites da assinatura: rótulo do CLI e percentual restante.
    pub limits: Vec<(String, u8)>,
    /// Nome que o CLI deu à conversa, se ela tem um.
    pub thread: Option<String>,
}

/// Contagens de tokens de uma conversa, somadas pelo CLI ou a partir do que
/// ele gravou.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tokens {
    /// Tudo o que foi enviado ao modelo, com o que veio do cache.
    pub input: u64,
    /// A parte da entrada lida do cache.
    pub cache_read: Option<u64>,
    /// A parte da entrada gravada no cache.
    pub cache_write: Option<u64>,
    /// Tudo o que o modelo produziu, com o raciocínio.
    pub output: u64,
    /// A parte da saída que foi raciocínio.
    pub reasoning: Option<u64>,
}

impl Tokens {
    /// Os tokens em poucas palavras: entrada e saída.
    pub fn brief(&self) -> String {
        crate::trf!(
            "{} in · {} out",
            "{} entrada · {} saída",
            compact(self.input),
            compact(self.output)
        )
    }
}

/// Um limite de uso da assinatura.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Limit {
    pub label: String,
    /// Quanto resta, em milésimos (1000 = tudo).
    pub left_permille: Option<u16>,
    /// Quando o limite volta, em segundos desde 1970 (UTC).
    pub resets_at: Option<i64>,
}

/// Limites de um mesmo grupo (uma família de modelos, um plano).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LimitGroup {
    pub name: String,
    pub description: String,
    pub limits: Vec<Limit>,
}

/// O que foi lido do arquivo de sessão do CLI.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionUsage {
    /// Identificador do modelo, como o CLI o gravou.
    pub model: Option<String>,
    pub effort: Option<String>,
    /// `tokens` foi lido do arquivo. Sem isso, os zeros de `tokens` não
    /// são uma contagem: o arquivo ainda não tem nenhuma.
    pub counted: bool,
    pub tokens: Tokens,
    /// Respostas do modelo contadas em `tokens`, quando o arquivo permite
    /// contá-las.
    pub responses: u64,
    /// Tokens enviados ao modelo na última resposta: o tamanho do contexto
    /// naquele momento.
    pub context_tokens: Option<u64>,
    /// Tamanho da janela de contexto do modelo.
    pub context_window: Option<u64>,
    pub limits: Vec<Limit>,
    /// Plano da assinatura, como o CLI o chama.
    pub plan: Option<String>,
    /// Créditos da conta, no texto do CLI.
    pub credits: Option<String>,
}

/// Onde uma leitura de arquivo de sessão parou, para a próxima continuar.
#[derive(Clone, Debug, Default)]
pub struct Cursor {
    pub path: Option<PathBuf>,
    pub offset: u64,
    /// Está no meio de uma linha grande demais, que será ignorada.
    pub skipping: bool,
    /// A última leitura parou no limite de uma chamada, com mais por ler:
    /// o total ainda não é o do arquivo inteiro.
    pub behind: bool,
    /// Últimas respostas contadas e os números de cada uma: a mesma resposta
    /// aparece em mais de uma linha.
    pub recent: std::collections::VecDeque<(String, [u64; 4])>,
    pub total: SessionUsage,
}

/// Texto de um CLI pronto para exibir: sem caracteres de controle nem marcas
/// invisíveis, com os espaços reduzidos e no máximo `max` caracteres.
pub fn clean(text: &str, max: usize) -> String {
    let visible: String = text
        .chars()
        .take(max.saturating_mul(4))
        .map(|c| {
            if c.is_control() || is_invisible(c) {
                ' '
            } else {
                c
            }
        })
        .collect();
    let joined = visible.split_whitespace().collect::<Vec<_>>().join(" ");
    joined.chars().take(max).collect()
}

/// Marcas que não ocupam espaço e mudam a leitura de um texto: direção,
/// junção e formatação invisíveis.
fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{061C}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{FEFF}'
            | '\u{FFF9}'..='\u{FFFB}'
            | '\u{E0000}'..='\u{E007F}'
    )
}

/// Número de tokens arredondado, no formato que os CLIs usam (`950`,
/// `12.3K`, `1.02M`).
pub fn compact(value: u64) -> String {
    if value < 1_000 {
        return value.to_string();
    }
    let (scaled, suffix) = if value >= 999_500_000 {
        (value as f64 / 1e9, "B")
    } else if value >= 999_500 {
        (value as f64 / 1e6, "M")
    } else {
        (value as f64 / 1e3, "K")
    };
    let decimals = if scaled < 10.0 {
        2
    } else if scaled < 100.0 {
        1
    } else {
        0
    };
    let mut text = format!("{scaled:.decimals$}");
    if text.contains('.') {
        let trimmed = text.trim_end_matches('0').trim_end_matches('.').len();
        text.truncate(trimmed);
    }
    format!("{text}{suffix}")
}

/// Número exato com os milhares separados por espaço (`93 030`).
pub fn grouped(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(' ');
        }
        out.push(digit);
    }
    out
}

/// Milésimos como percentual (`555` → `55,5 %`, `1000` → `100 %`).
pub fn percent(permille: u16) -> String {
    let permille = permille.min(1000);
    match permille % 10 {
        0 => format!("{} %", permille / 10),
        tenth => crate::trf!("{}.{tenth} %", "{},{tenth} %", permille / 10),
    }
}

/// Uma fração (0 a 1) ou um percentual (0 a 100) em milésimos. `None` para
/// o que não é um número finito.
pub fn permille(value: f64, whole: f64) -> Option<u16> {
    if !value.is_finite() || whole <= 0.0 {
        return None;
    }
    let scaled = (value / whole * 1000.0).round().clamp(0.0, 1000.0);
    Some(scaled as u16)
}

/// Um intervalo em palavras curtas: `45 s`, `12 min`, `3 h 05 min`, `2 d 4 h`.
pub fn span(seconds: i64) -> String {
    let seconds = seconds.max(0);
    let (minutes, hours, days) = (seconds / 60, seconds / 3_600, seconds / 86_400);
    match () {
        () if minutes < 1 => format!("{seconds} s"),
        () if hours < 1 => format!("{minutes} min"),
        () if days < 1 => format!("{hours} h {:02} min", minutes % 60),
        () => format!("{days} d {} h", hours % 24),
    }
}

/// Janela de um limite, a partir da duração em minutos.
pub fn window_label(minutes: i64) -> String {
    let minutes = minutes.max(0);
    match () {
        () if minutes == 0 => crate::tr!("window", "janela").to_string(),
        () if minutes % 1_440 == 0 => match minutes / 1_440 {
            1 => crate::tr!("1-day window", "janela de 1 dia").to_string(),
            days => crate::trf!("{days}-day window", "janela de {days} dias"),
        },
        () if minutes % 60 == 0 => crate::trf!("{} h window", "janela de {} h", minutes / 60),
        () => crate::trf!("{minutes} min window", "janela de {minutes} min"),
    }
}

/// Segundos desde 1970 de uma data no formato RFC 3339
/// (`2026-12-29T23:51:15Z`, `2026-12-29T20:51:15.250-03:00`).
pub fn parse_rfc3339(text: &str) -> Option<i64> {
    // Cada campo é só algarismos: um sinal ou um número enorme não passam
    // daqui para as contas.
    fn field(part: &str) -> Option<i64> {
        let digits = (1..=4).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit());
        digits.then(|| part.parse().ok()).flatten()
    }
    let text = text.trim();
    let (date, rest) = text.split_once(['T', 't', ' '])?;
    let mut parts = date.splitn(3, '-').map(field);
    let (year, month, day) = (parts.next()??, parts.next()??, parts.next()??);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || !(1970..=9999).contains(&year) {
        return None;
    }
    // O fuso vem no fim: `Z` ou `±HH:MM`.
    let (clock, offset) = if let Some(clock) = rest.strip_suffix(['Z', 'z']) {
        (clock, 0)
    } else {
        let at = rest.rfind(['+', '-'])?;
        let (clock, zone) = rest.split_at(at);
        let sign = if zone.starts_with('-') { -1 } else { 1 };
        let (hours, minutes) = zone[1..].split_once(':')?;
        let (hours, minutes) = (field(hours)?, field(minutes)?);
        if hours > 23 || minutes > 59 {
            return None;
        }
        (clock, sign * (hours * 3_600 + minutes * 60))
    };
    let clock = clock.split_once('.').map_or(clock, |(whole, _)| whole);
    let mut parts = clock.splitn(3, ':').map(field);
    let (hour, minute, second) = (parts.next()??, parts.next()??, parts.next()??);
    if hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    // Dias desde 1970 pelo calendário gregoriano (algoritmo de Hinnant).
    let shifted = if month <= 2 { year - 1 } else { year };
    let era = shifted.div_euclid(400);
    let year_of_era = shifted.rem_euclid(400);
    let month_index = (month + 9) % 12;
    let day_of_year = (153 * month_index + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    let days = era * 146_097 + day_of_era - 719_468;
    Some(days * 86_400 + hour * 3_600 + minute * 60 + second - offset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_numbers_follow_the_clis_format() {
        let cases = [
            (0, "0"),
            (950, "950"),
            (1_000, "1K"),
            (1_024, "1.02K"),
            (12_345, "12.3K"),
            (93_030, "93K"),
            (123_456, "123K"),
            (999_499, "999K"),
            (999_500, "1M"),
            (1_020_000, "1.02M"),
            (2_500_000_000, "2.5B"),
        ];
        for (value, text) in cases {
            assert_eq!(compact(value), text, "{value}");
        }
    }

    #[test]
    fn exact_numbers_are_grouped_by_thousands() {
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(1_000), "1 000");
        assert_eq!(grouped(93_030), "93 030");
        assert_eq!(grouped(1_234_567), "1 234 567");
    }

    #[test]
    fn permille_is_shown_as_percent_without_inventing_digits() {
        assert_eq!(percent(1000), "100 %");
        assert_eq!(percent(555), "55,5 %");
        assert_eq!(percent(0), "0 %");
        assert_eq!(percent(2000), "100 %");
        assert_eq!(permille(0.5555, 1.0), Some(556));
        assert_eq!(permille(12.5, 100.0), Some(125));
        assert_eq!(permille(250.0, 100.0), Some(1000));
        assert_eq!(permille(-3.0, 100.0), Some(0));
        assert_eq!(permille(f64::NAN, 1.0), None);
        assert_eq!(permille(f64::INFINITY, 1.0), None);
    }

    #[test]
    fn spans_and_windows_are_said_in_short_words() {
        assert_eq!(span(-5), "0 s");
        assert_eq!(span(45), "45 s");
        assert_eq!(span(12 * 60), "12 min");
        assert_eq!(span(3 * 3_600 + 5 * 60), "3 h 05 min");
        assert_eq!(span(2 * 86_400 + 4 * 3_600), "2 d 4 h");
        assert_eq!(window_label(300), "janela de 5 h");
        assert_eq!(window_label(10_080), "janela de 7 dias");
        assert_eq!(window_label(1_440), "janela de 1 dia");
        assert_eq!(window_label(90), "janela de 90 min");
        assert_eq!(window_label(0), "janela");
    }

    #[test]
    fn rfc3339_dates_become_seconds_since_1970() {
        assert_eq!(parse_rfc3339("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_rfc3339("2000-03-01T00:00:00Z"), Some(951_868_800));
        assert_eq!(parse_rfc3339("2026-12-29T23:51:15Z"), Some(1_798_588_275));
        assert_eq!(
            parse_rfc3339("2026-12-29T20:51:15.250-03:00"),
            Some(1_798_588_275)
        );
        assert_eq!(
            parse_rfc3339("2026-12-30T01:51:15+02:00"),
            Some(1_798_588_275)
        );
        for bad in [
            "",
            "amanhã",
            "2026-13-01T00:00:00Z",
            "2026-12-29",
            "2026-12-29T25:00:00Z",
            "2026-12-29T23:51:15",
            "1960-01-01T00:00:00Z",
            // Sinais e números enormes não chegam às contas: uma data
            // assim derrubaria quem a lê.
            "2026-01-01T-9223372036854775808:00:00Z",
            "2026-01-01T00:-1:00Z",
            "2026-01-01T00:00:00+-5:00",
            "2026-01-01T00:00:00+99999999999999999999:00",
            "+2026-01-01T00:00:00Z",
            "2026-01-01T00:00:+5Z",
        ] {
            assert_eq!(parse_rfc3339(bad), None, "{bad}");
        }
    }

    #[test]
    fn text_from_a_cli_is_cleaned_before_it_is_kept() {
        assert_eq!(clean("  GPT\t6.3\n Astra ", 96), "GPT 6.3 Astra");
        assert_eq!(clean("a\u{1b}[31mb", 96), "a [31mb");
        assert_eq!(clean("a\u{202e}b\u{200b}c", 96), "a b c");
        assert_eq!(clean("abcdef", 3), "abc");
    }

    #[test]
    fn the_brief_figures_come_from_the_cli_or_stay_unknown() {
        let mut tracking = Tracking::by(Channel::Title, None);
        assert_eq!(tracking.context_brief(), None);
        assert_eq!(tracking.tokens_brief(), None);

        // Do arquivo de sessão: tokens no contexto, com ou sem a janela.
        tracking.usage = Some(SessionUsage {
            context_tokens: Some(22_459),
            ..SessionUsage::default()
        });
        assert_eq!(tracking.context_brief().as_deref(), Some("22.5K tokens"));
        // Zeros que não foram contados não são mostrados como contagem.
        assert_eq!(tracking.tokens_brief(), None);
        tracking.usage = Some(SessionUsage {
            counted: true,
            tokens: Tokens {
                input: 93_030,
                output: 3_322,
                ..Tokens::default()
            },
            context_tokens: Some(22_459),
            context_window: Some(258_400),
            ..SessionUsage::default()
        });
        assert_eq!(tracking.context_brief().as_deref(), Some("22.5K de 258K"));
        assert_eq!(
            tracking.tokens_brief().as_deref(),
            Some("93K entrada · 3.32K saída")
        );

        // O que o CLI escreve no título vale antes: é o mais recente.
        tracking.report(Some(Reported {
            context_used: Some(37),
            tokens_in: Some("1.02M".to_string()),
            tokens_out: Some("12.3K".to_string()),
            ..Reported::default()
        }));
        assert_eq!(tracking.context_brief().as_deref(), Some("37 %"));
        assert_eq!(
            tracking.tokens_brief().as_deref(),
            Some("1.02M entrada · 12.3K saída")
        );
    }

    #[test]
    fn a_session_prefix_does_not_replace_the_whole_identifier() {
        let whole = "01a2be76-daf6-7cd3-8b04-b1322a445aac";
        let mut tracking = Tracking::by(Channel::Title, None);
        tracking.report(Some(Reported {
            session: Some(whole.to_string()),
            session_whole: true,
            ..Reported::default()
        }));
        assert_eq!(tracking.session.as_deref(), Some(whole));
        // O título passa a trazer só o começo: o inteiro continua valendo.
        tracking.report(Some(Reported {
            session: Some("01a2be76-daf6-7cd3-8b04-b1322".to_string()),
            session_whole: false,
            ..Reported::default()
        }));
        assert_eq!(tracking.session.as_deref(), Some(whole));
        assert!(tracking.session_whole);
        // Outra conversa: o começo novo é o que se sabe.
        tracking.report(Some(Reported {
            session: Some("0f00aaaa-daf6-7cd3-8b04-b1322".to_string()),
            session_whole: false,
            ..Reported::default()
        }));
        assert_eq!(
            tracking.session.as_deref(),
            Some("0f00aaaa-daf6-7cd3-8b04-b1322")
        );
        assert!(!tracking.session_whole);
    }

    #[test]
    fn what_was_read_of_one_conversation_does_not_follow_to_another() {
        let first = "01a2be76-daf6-7cd3-8b04-b1322a445aac";
        let titled = |session: &str, whole: bool| {
            Some(Reported {
                session: Some(session.to_string()),
                session_whole: whole,
                ..Reported::default()
            })
        };
        let read = SessionUsage {
            counted: true,
            responses: 3,
            ..SessionUsage::default()
        };
        let mut tracking = Tracking::by(Channel::Title, None);
        tracking.report(titled(&first[..29], false));
        tracking.usage = Some(read.clone());

        // A mesma conversa, com o identificador agora inteiro, ou de novo
        // só o começo: o que foi lido continua valendo.
        tracking.report(titled(first, true));
        assert_eq!(tracking.usage.as_ref(), Some(&read));
        tracking.report(titled(&first[..29], false));
        assert_eq!(tracking.usage.as_ref(), Some(&read));
        // Um título sem identificador não diz que a conversa mudou.
        tracking.report(Some(Reported::default()));
        tracking.report(None);
        assert_eq!(tracking.usage.as_ref(), Some(&read));
        assert_eq!(tracking.session.as_deref(), Some(first));

        // Outra conversa: os números da anterior não são os dela.
        tracking.report(titled("0f00aaaa-daf6-7cd3-8b04-b1322a445aac", true));
        assert_eq!(tracking.usage, None);
        assert_eq!(
            tracking.session.as_deref(),
            Some("0f00aaaa-daf6-7cd3-8b04-b1322a445aac")
        );
    }
}
