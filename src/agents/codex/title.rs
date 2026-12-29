//! O título do terminal do Codex, no formato que o CLT pede ao abri-lo.
//!
//! O Codex monta o título com os itens da chave `tui.terminal_title`,
//! separados por ` | `, e omite os que ainda não têm valor (conferido no
//! código-fonte da versão 0.180.0, `tui/src/chatwidget/status_surfaces.rs`,
//! e executando o CLI). O CLT pede sempre os mesmos itens, na mesma ordem;
//! a leitura segue essa ordem e aceita a falta de qualquer um deles depois
//! dos dois primeiros, que o Codex sempre escreve.
//!
//! Um título só é lido como este quando tem a cara dele: o segundo item é
//! um nível de esforço (uma palavra simples) e, depois dele, há ao menos um
//! item reconhecível. Um título qualquer com ` | ` — de outro programa, ou
//! de um Codex que não atendeu ao pedido — não vira modelo nem métrica.

use crate::agents::usage::{MAX_NAME, Reported, clean};
use crate::agents::{is_session_id, toml_string};

/// A chave de configuração do Codex que define o título.
pub const CONFIG_KEY: &str = "tui.terminal_title";

/// Itens pedidos, na ordem em que aparecem no título. O nome da conversa
/// vem por último: é o único texto livre além do modelo.
const ITEMS: &[&str] = &[
    "model",
    "reasoning",
    "thread-id",
    "context-used",
    "used-tokens",
    "total-input-tokens",
    "total-output-tokens",
    "five-hour-limit",
    "weekly-limit",
    "thread-title",
];

const SEPARATOR: &str = " | ";
/// Como o Codex encurta um item longo demais.
const ELLIPSIS: &str = "...";

/// A entrada `chave=valor` que pede o título, para a opção `--config`.
pub fn config_entry() -> String {
    let items: Vec<String> = ITEMS.iter().map(|item| toml_string(item)).collect();
    format!("{CONFIG_KEY}=[{}]", items.join(","))
}

/// Lê um título escrito pelo Codex com os itens de [`config_entry`].
pub fn read(title: &str) -> Option<Reported> {
    let mut parts = title.split(SEPARATOR).map(str::trim);
    let model = parts.next().filter(|part| !part.is_empty())?;
    let effort = parts.next().filter(|part| is_level(part))?;
    let rest: Vec<&str> = parts.collect();
    let mut reported = Reported {
        model: clean(model, MAX_NAME),
        effort: clean(effort, MAX_NAME),
        ..Reported::default()
    };
    // Cada item é procurado na vez dele; o que falta foi omitido pelo Codex.
    let mut at = 0;
    let mut session = take(&rest, &mut at, session_id);
    // Com uma conversa aberta, o último item é sempre o nome dela — ou o
    // identificador, enquanto ela não tem nome (`thread-title`, no código
    // do Codex 0.180.0). Ele nunca é lido como número: uma conversa
    // chamada "Budget 40% left" não é um limite da assinatura.
    let items = match session {
        Some(_) if rest.len() > at => &rest[..rest.len() - 1],
        _ => &rest[..],
    };
    let context = take(items, &mut at, |part| {
        part.strip_prefix("Context ")
            .and_then(|rest| rest.strip_suffix("% used"))
            .and_then(|number| number.parse::<u8>().ok())
            .filter(|percent| *percent <= 100)
    });
    let count = |suffix: &'static str| {
        move |part: &str| {
            part.strip_suffix(suffix)
                .filter(|number| is_count(number))
                .map(String::from)
        }
    };
    let used = take(items, &mut at, count(" used"));
    let input = take(items, &mut at, count(" in"));
    let output = take(items, &mut at, count(" out"));
    let mut limits = Vec::new();
    for _ in 0..2 {
        limits.extend(take(items, &mut at, limit));
    }
    let thread = rest.get(at..).unwrap_or_default().join(SEPARATOR);
    // Nenhum item reconhecido: não é o título pedido.
    if at == 0 && session_id(&thread).is_none() {
        return None;
    }
    reported.context_used = context;
    reported.tokens_used = used;
    reported.tokens_in = input;
    reported.tokens_out = output;
    reported.limits = limits;
    // Sem um nome, o Codex põe no lugar o identificador da conversa — e ali
    // ele cabe inteiro.
    match session_id(&thread) {
        Some((id, whole)) if whole || session.is_none() => {
            session = Some((id, whole));
        }
        Some(_) => {}
        None if thread.is_empty() => {}
        None => reported.thread = Some(clean(&thread, MAX_NAME)),
    }
    if let Some((id, whole)) = session {
        reported.session = Some(id);
        reported.session_whole = whole;
    }
    Some(reported)
}

/// Lê o item da vez, se `parts[*at]` for ele, e passa para o seguinte.
fn take<T>(parts: &[&str], at: &mut usize, read: impl Fn(&str) -> Option<T>) -> Option<T> {
    let found = parts.get(*at).and_then(|part| read(part));
    *at += usize::from(found.is_some());
    found
}

/// Um identificador de conversa, inteiro ou encurtado pelo Codex.
fn session_id(part: &str) -> Option<(String, bool)> {
    let (text, cut) = match part.strip_suffix(ELLIPSIS) {
        Some(prefix) => (prefix, true),
        None => (part, false),
    };
    let whole = !cut && text.len() == 36;
    // Um começo curto demais não distingue uma conversa de outra.
    let enough = whole || (cut && text.len() >= 20);
    (enough && is_session_id(text, whole)).then(|| (text.to_string(), whole))
}

/// Um nível de esforço como o Codex o escreve (`low`, `xhigh`, `default`):
/// uma palavra curta, em minúsculas.
fn is_level(text: &str) -> bool {
    (1..=24).contains(&text.len())
        && text
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_'))
}

/// Um número de tokens como o Codex o escreve: `0`, `950`, `12.3K`, `1.02M`.
fn is_count(text: &str) -> bool {
    let digits = text.trim_end_matches(['K', 'M', 'B', 'T']);
    let suffix = text.len() - digits.len();
    suffix <= 1
        && !digits.is_empty()
        && text.len() <= 8
        && digits.chars().filter(|c| *c == '.').count() <= 1
        && digits.chars().all(|c| c.is_ascii_digit() || c == '.')
        && digits.starts_with(|c: char| c.is_ascii_digit())
}

/// `rótulo N% left`: um limite da assinatura.
fn limit(part: &str) -> Option<(String, u8)> {
    let (label, number) = part.strip_suffix("% left")?.rsplit_once(' ')?;
    let left = number.parse::<u8>().ok().filter(|left| *left <= 100)?;
    let label = clean(label, MAX_NAME);
    (!label.is_empty()).then_some((label, left))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "01a2be76-daf6-7cd3-8b04-b1322a445aac";

    #[test]
    fn the_config_entry_asks_for_the_items_in_order() {
        assert_eq!(
            config_entry(),
            "tui.terminal_title=[\"model\",\"reasoning\",\"thread-id\",\"context-used\",\
             \"used-tokens\",\"total-input-tokens\",\"total-output-tokens\",\
             \"five-hour-limit\",\"weekly-limit\",\"thread-title\"]"
        );
    }

    #[test]
    fn the_title_of_a_fresh_conversation_is_read() {
        // O título que o Codex 0.180.0 escreveu, sem nenhum prompt enviado.
        let title = format!(
            "GPT-6.3 Astra | low | 01a2be76-daf6-7cd3-8b04-b1322... | Context 0% used | \
             0 in | 0 out | weekly 100% left | {ID}"
        );
        let reported = read(&title).expect("título no formato pedido");
        assert_eq!(reported.model, "GPT-6.3 Astra");
        assert_eq!(reported.effort, "low");
        assert_eq!(reported.session.as_deref(), Some(ID));
        assert!(reported.session_whole);
        assert_eq!(reported.context_used, Some(0));
        assert_eq!(reported.tokens_used, None);
        assert_eq!(reported.tokens_in.as_deref(), Some("0"));
        assert_eq!(reported.tokens_out.as_deref(), Some("0"));
        assert_eq!(reported.limits, [("weekly".to_string(), 100)]);
        assert_eq!(reported.thread, None);
    }

    #[test]
    fn a_named_conversation_keeps_only_the_start_of_the_identifier() {
        let title = "GPT-6.3 Astra | high | 01a2be76-daf6-7cd3-8b04-b1322... | Context 37% used | \
                     93K used | 1.02M in | 12.3K out | 5h 80% left | weekly 64% left | \
                     Corrigir o login | parte 2";
        let reported = read(title).expect("título no formato pedido");
        assert_eq!(
            reported.session.as_deref(),
            Some("01a2be76-daf6-7cd3-8b04-b1322")
        );
        assert!(!reported.session_whole);
        assert_eq!(reported.context_used, Some(37));
        assert_eq!(reported.tokens_used.as_deref(), Some("93K"));
        assert_eq!(reported.tokens_in.as_deref(), Some("1.02M"));
        assert_eq!(reported.tokens_out.as_deref(), Some("12.3K"));
        assert_eq!(
            reported.limits,
            [("5h".to_string(), 80), ("weekly".to_string(), 64)]
        );
        // O nome pode conter o separador: tudo o que sobra é o nome.
        assert_eq!(
            reported.thread.as_deref(),
            Some("Corrigir o login | parte 2")
        );
    }

    #[test]
    fn items_the_cli_left_out_stay_unknown() {
        // Só o modelo, o esforço e um limite.
        let reported = read("GPT-6.3 Astra | default | weekly 100% left").expect("título mínimo");
        assert_eq!(reported.model, "GPT-6.3 Astra");
        assert_eq!(reported.effort, "default");
        assert_eq!(reported.session, None);
        assert_eq!(reported.context_used, None);
        assert_eq!(reported.tokens_in, None);
        assert_eq!(reported.limits, [("weekly".to_string(), 100)]);
        assert_eq!(reported.thread, None);

        // Sem o contexto e sem os limites, o resto continua no lugar.
        let reported = read("m | low | 12 in | 3 out | Nome").expect("título");
        assert_eq!(reported.tokens_in.as_deref(), Some("12"));
        assert_eq!(reported.tokens_out.as_deref(), Some("3"));
        assert_eq!(reported.thread.as_deref(), Some("Nome"));
    }

    #[test]
    fn what_is_not_in_the_asked_format_is_not_read_as_a_number() {
        // Um título de outro programa não vira métrica.
        assert_eq!(read(""), None);
        assert_eq!(read("vim"), None);
        assert_eq!(read(" | low"), None);
        // Nem um título qualquer com o mesmo separador: o segundo item tem
        // de ser um nível, e depois dele tem de haver um item reconhecível.
        assert_eq!(read("outra coisa | 99% | 1K in"), None);
        assert_eq!(read("projeto | main"), None);
        assert_eq!(read("codex | clt | Corrigir o login"), None);
        assert_eq!(read("GPT-6.3 Astra | default"), None);
        assert_eq!(read("m | Low | 12 in"), None);
        assert_eq!(read("m | lo\u{7}w | 12 in"), None);
        // Valores fora da faixa ou malformados ficam como parte do nome.
        let reported = read("m | low | 7 used | Context 250% used | 1e9 in").expect("título");
        assert_eq!(reported.context_used, None);
        assert_eq!(reported.tokens_used.as_deref(), Some("7"));
        assert_eq!(reported.tokens_in, None);
        assert_eq!(
            reported.thread.as_deref(),
            Some("Context 250% used | 1e9 in")
        );
        assert_eq!(read("m | low | Context 250% used | 1e9 in"), None);
        for bad in ["", "K", ".5K", "1.2.3K", "12KK", "123456789", "12 K", "-3"] {
            assert!(!is_count(bad), "{bad}");
        }
        for good in ["0", "950", "12.3K", "1.02M", "2B", "7T"] {
            assert!(is_count(good), "{good}");
        }
    }

    #[test]
    fn a_conversation_name_that_looks_like_a_number_is_still_the_name() {
        // Sem os itens de limite (uma conta sem limites de assinatura), o
        // nome da conversa vem logo depois dos tokens.
        for name in [
            "Budget 40% left",
            "weekly 10% left",
            "12 in",
            "7 used",
            "3 out",
        ] {
            let title = format!(
                "GPT-6.3 Astra | low | {}... | Context 3% used | 1K in | 20 out | {name}",
                &ID[..29]
            );
            let reported = read(&title).expect("título pedido");
            assert_eq!(reported.thread.as_deref(), Some(name), "{title}");
            assert!(reported.limits.is_empty(), "{title}: {reported:?}");
            assert_eq!(reported.tokens_in.as_deref(), Some("1K"), "{title}");
            assert_eq!(reported.tokens_out.as_deref(), Some("20"), "{title}");
            assert_eq!(reported.tokens_used, None, "{title}");
            assert_eq!(reported.context_used, Some(3), "{title}");
        }
        // Com os limites presentes, eles continuam sendo lidos, e o nome é
        // o que vem depois deles.
        let title = format!(
            "GPT-6.3 Astra | low | {}... | Context 3% used | 1K in | 20 out | 5h 80% left |              weekly 64% left | Budget 40% left",
            &ID[..29]
        );
        let reported = read(&title).expect("título pedido");
        assert_eq!(
            reported.limits,
            [("5h".to_string(), 80), ("weekly".to_string(), 64)]
        );
        assert_eq!(reported.thread.as_deref(), Some("Budget 40% left"));
    }

    #[test]
    fn text_from_the_title_is_cleaned() {
        let reported = read("GPT\u{202e}X | low | 3 in | Nome\u{200b}oculto\u{7}").expect("título");
        assert_eq!(reported.model, "GPT X");
        assert_eq!(reported.effort, "low");
        assert_eq!(reported.thread.as_deref(), Some("Nome oculto"));
    }
}
