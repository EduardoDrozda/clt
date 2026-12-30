//! Conta e cota do Codex pelo servidor do próprio CLI (`codex app-server`).
//!
//! O Codex traz um servidor JSON-RPC pela entrada e saída padrão, uma
//! mensagem por linha como o ACP, mas com métodos dele. Usá-lo dispensa o
//! adaptador ACP do Codex, que depende de Node: basta o `codex` instalado.
//! Só são feitas perguntas sobre a conta; nenhuma conversa é aberta.

use std::time::Duration;

use serde_json::{Value, json};

use super::usage::{AgentUsage, Window};
use super::{Client, Launch};
use crate::agents::Provider;
use crate::agents::usage::{clean, grouped, permille, window_label};

const CALL: Duration = Duration::from_secs(45);

/// Os argumentos que abrem o servidor. O login do ChatGPT é exigido: uma
/// credencial de chave de API guardada no CLI é ignorada por ele.
pub const ARGS: [&str; 3] = ["app-server", "--forced-login-method", "chatgpt"];

/// Lê a conta e os limites do Codex.
pub fn read(launch: &Launch) -> AgentUsage {
    let mut usage = AgentUsage::missing(Provider::Codex, "");
    let fail = |mut usage: AgentUsage, why: String| {
        usage.note = AgentUsage::missing(Provider::Codex, why).note;
        usage
    };
    let mut client = match Client::start(launch) {
        Ok(client) => client,
        Err(error) => return fail(usage, error.to_string()),
    };
    let hello = json!({"clientInfo": {"name": "clt", "title": "CLT", "version": env!("CARGO_PKG_VERSION")}});
    if let Err(error) = client.call("initialize", hello, CALL) {
        return fail(usage, format!("initialize: {error}"));
    }
    if client.notify("initialized", json!({})).is_err() {
        return fail(
            usage,
            crate::tr!("codex closed the connection", "o codex encerrou a conexão").to_string(),
        );
    }
    usage.source = Some("codex app-server".to_string());
    usage.note = None;

    let account = match client.call("account/read", json!({"refreshToken": false}), CALL) {
        Ok(account) => account,
        Err(error) => return fail(usage, crate::trf!("account: {error}", "conta: {error}")),
    };
    match account["account"]["type"].as_str() {
        Some("chatgpt") => usage.plan = Some(plan_label(account["account"]["planType"].as_str())),
        // Outro tipo de conta não é a assinatura: os limites dela não são
        // lidos nem mostrados como se fossem.
        Some(other) => {
            let other = clean(other, 30);
            return fail(
                usage,
                crate::trf!(
                    "Codex is not signed in with ChatGPT ({other})",
                    "o login do Codex não é o do ChatGPT ({other})"
                ),
            );
        }
        None => {
            return fail(
                usage,
                crate::tr!(
                    "not signed in: run `codex login`",
                    "sem login: entre com `codex login`"
                )
                .to_string(),
            );
        }
    }
    match client.call("account/rateLimits/read", Value::Null, CALL) {
        Ok(limits) => read_limits(&limits, &mut usage),
        Err(error) => return fail(usage, crate::trf!("quota: {error}", "cota: {error}")),
    }
    if usage.windows.is_empty() {
        usage.note = Some(
            crate::tr!(
                "codex reported no limits",
                "o codex não informou nenhum limite"
            )
            .to_string(),
        );
    }
    usage
}

/// O plano como o usuário o conhece (`pro` → `ChatGPT Pro`).
fn plan_label(plan: Option<&str>) -> String {
    let plan = clean(plan.unwrap_or(""), 30);
    let mut letters = plan.chars();
    match letters.next() {
        Some(first) => format!("ChatGPT {}{}", first.to_uppercase(), letters.as_str()),
        None => "ChatGPT".to_string(),
    }
}

/// O nome de uma janela pela duração dela.
fn window_name(minutes: i64) -> String {
    match minutes {
        10_080 => crate::tr!("weekly limit", "limite semanal").to_string(),
        300 => crate::tr!("5 h limit", "limite de 5 h").to_string(),
        other => window_label(other),
    }
}

/// Preenche `usage` com os limites e os créditos de `account/rateLimits/read`.
fn read_limits(limits: &Value, usage: &mut AgentUsage) {
    // Um grupo por limite, quando o CLI os separa; senão, o geral.
    let groups: Vec<&Value> = match limits["rateLimitsByLimitId"].as_object() {
        Some(by_id) if !by_id.is_empty() => by_id.values().collect(),
        _ => vec![&limits["rateLimits"]],
    };
    for group in groups {
        let name = [&group["limitName"], &group["limitId"]]
            .into_iter()
            .find_map(Value::as_str)
            .map(|name| clean(name, 40))
            .unwrap_or_default();
        for window in [&group["primary"], &group["secondary"]] {
            let Some(used) = window["usedPercent"].as_f64() else {
                continue;
            };
            usage.windows.push(Window {
                group: name.clone(),
                label: window_name(window["windowDurationMins"].as_i64().unwrap_or(0)),
                used_permille: permille(used, 100.0),
                resets_at: window["resetsAt"].as_i64(),
            });
        }
        let credits = &group["credits"];
        if usage.credits.is_none() && credits["hasCredits"] == true {
            usage.credits = if credits["unlimited"] == true {
                Some(crate::tr!("unlimited", "ilimitados").to_string())
            } else {
                let balance = credits["balance"]
                    .as_str()
                    .and_then(|text| text.parse::<f64>().ok());
                balance
                    .filter(|balance| balance.is_finite())
                    .map(|balance| grouped(balance.max(0.0).round() as u64))
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plans_and_windows_get_the_names_people_know() {
        assert_eq!(plan_label(Some("pro")), "ChatGPT Pro");
        assert_eq!(plan_label(Some("plus")), "ChatGPT Plus");
        assert_eq!(plan_label(None), "ChatGPT");
        assert_eq!(window_name(10_080), "limite semanal");
        assert_eq!(window_name(300), "limite de 5 h");
        assert_eq!(window_name(60), "janela de 1 h");
    }

    #[test]
    fn limits_and_credits_are_read_per_group() {
        let limits = json!({
            "rateLimits": {"limitId": "codex", "primary": {"usedPercent": 1, "windowDurationMins": 10080, "resetsAt": 5}},
            "rateLimitsByLimitId": {"codex": {
                "limitId": "codex", "limitName": null,
                "primary": {"usedPercent": 87.5, "windowDurationMins": 300, "resetsAt": 1_799_112_509},
                "secondary": {"usedPercent": 12, "windowDurationMins": 10080, "resetsAt": null},
                "credits": {"hasCredits": true, "unlimited": false, "balance": "98765.6000"},
            }},
        });
        let mut usage = AgentUsage::missing(Provider::Codex, "");
        read_limits(&limits, &mut usage);
        assert_eq!(usage.windows.len(), 2);
        assert_eq!(usage.windows[0].name(), "codex · limite de 5 h");
        assert_eq!(usage.windows[0].used_permille, Some(875));
        assert_eq!(usage.windows[0].resets_at, Some(1_799_112_509));
        assert_eq!(usage.windows[1].name(), "codex · limite semanal");
        assert_eq!(usage.windows[1].resets_at, None);
        assert_eq!(usage.credits.as_deref(), Some("98 766"));
    }

    #[test]
    fn the_general_limit_is_used_when_there_are_no_groups() {
        let limits = json!({"rateLimits": {
            "limitId": "codex",
            "primary": {"usedPercent": 40, "windowDurationMins": 10080},
            "credits": {"hasCredits": true, "unlimited": true},
        }});
        let mut usage = AgentUsage::missing(Provider::Codex, "");
        read_limits(&limits, &mut usage);
        assert_eq!(usage.windows.len(), 1);
        assert_eq!(usage.credits.as_deref(), Some("ilimitados"));

        let mut none = AgentUsage::missing(Provider::Codex, "");
        read_limits(
            &json!({"rateLimits": {"credits": {"hasCredits": false}}}),
            &mut none,
        );
        assert!(none.windows.is_empty());
        assert_eq!(none.credits, None);
    }
}
