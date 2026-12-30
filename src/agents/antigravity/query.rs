//! O que o Antigravity CLI responde a `agy models` e a `agy usage --json`.
//!
//! Formatos conferidos com `agy 1.6.4`, executando os dois comandos:
//!
//! - `agy models` escreve uma linha por modelo, `identificador<TAB>nome`;
//! - `agy usage --json` escreve um objeto com `status` e, em
//!   `command.data.groups`, os grupos de limites da conta: cada grupo tem
//!   `name`, `description` e `buckets`, e cada limite tem `name`, `window`,
//!   `remaining_fraction` (de 0 a 1) e, às vezes, `reset_time` (RFC 3339).
//!
//! Os limites são da conta, e não de uma conversa: o `agy` não informa o
//! consumo de uma conversa.

use serde_json::Value;

use crate::agents::catalog::{MAX_MODELS, ModelEntry};
use crate::agents::usage::{
    Limit, LimitGroup, MAX_DESCRIPTION, MAX_NAME, clean, parse_rfc3339, permille,
};

/// Quantos grupos e quantos limites por grupo são aproveitados.
const MAX_GROUPS: usize = 16;
const MAX_LIMITS: usize = 16;

pub fn parse_models(output: &str) -> Result<Vec<ModelEntry>, String> {
    let entries: Vec<ModelEntry> = output
        .lines()
        .filter_map(|line| {
            let (id, name) = line.split_once('\t').unwrap_or((line, ""));
            let id = clean(id, MAX_NAME);
            // Um identificador não tem espaços: o que tiver é outra coisa
            // (um aviso, uma mensagem de erro).
            if id.is_empty() || id.contains(' ') {
                return None;
            }
            let name = clean(name, MAX_NAME);
            Some(ModelEntry {
                name: if name.is_empty() { id.clone() } else { name },
                id,
                description: String::new(),
                efforts: Vec::new(),
                default_effort: None,
                context_window: None,
                hidden: false,
            })
        })
        .take(MAX_MODELS)
        .collect();
    if entries.is_empty() {
        return Err(
            crate::tr!("the model list came empty", "a lista de modelos veio vazia").to_string(),
        );
    }
    Ok(entries)
}

pub fn parse_limits(output: &str) -> Result<Vec<LimitGroup>, String> {
    let value: Value = serde_json::from_str(output)
        .map_err(|_| crate::tr!("the answer is not JSON", "a resposta não é JSON").to_string())?;
    if let Some(status) = value["status"]
        .as_str()
        .filter(|status| *status != "SUCCESS")
    {
        return Err(crate::trf!(
            "the CLI answered \"{}\"",
            "o CLI respondeu \"{}\"",
            clean(status, MAX_NAME)
        ));
    }
    let groups = value["command"]["data"]["groups"]
        .as_array()
        .ok_or(crate::tr!(
            "the answer has no limit groups",
            "a resposta não tem os grupos de limites"
        ))?;
    let text = |value: &Value, max: usize| value.as_str().map(|text| clean(text, max));
    let groups: Vec<LimitGroup> = groups
        .iter()
        .filter_map(|group| {
            let limits: Vec<Limit> = group["buckets"]
                .as_array()?
                .iter()
                .filter_map(|bucket| {
                    // O nome diz o que é o limite; a janela, o período.
                    let label = text(&bucket["name"], MAX_NAME)
                        .filter(|name| !name.is_empty())
                        .or_else(|| text(&bucket["window"], MAX_NAME))
                        .filter(|name| !name.is_empty())?;
                    Some(Limit {
                        label,
                        left_permille: bucket["remaining_fraction"]
                            .as_f64()
                            .and_then(|fraction| permille(fraction, 1.0)),
                        resets_at: bucket["reset_time"].as_str().and_then(parse_rfc3339),
                    })
                })
                .take(MAX_LIMITS)
                .collect();
            Some(LimitGroup {
                name: text(&group["name"], MAX_NAME).unwrap_or_default(),
                description: text(&group["description"], MAX_DESCRIPTION).unwrap_or_default(),
                limits,
            })
        })
        .filter(|group| !group.limits.is_empty())
        .take(MAX_GROUPS)
        .collect();
    if groups.is_empty() {
        return Err(crate::tr!(
            "the answer has no limit",
            "a resposta não traz nenhum limite"
        )
        .to_string());
    }
    Ok(groups)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn models_are_read_one_per_line() {
        let output = "modelo-a-high\tModelo A (High)\nmodelo-b\n\nFetching available models...\n";
        let models = parse_models(output).expect("catálogo");
        let pairs: Vec<(&str, &str)> = models
            .iter()
            .map(|model| (model.id.as_str(), model.name.as_str()))
            .collect();
        assert_eq!(
            pairs,
            [
                ("modelo-a-high", "Modelo A (High)"),
                ("modelo-b", "modelo-b")
            ]
        );
        assert!(models.iter().all(|model| model.efforts.is_empty()));
        assert!(parse_models("").is_err());
        assert!(parse_models("erro: sem rede\n").is_err());
    }

    #[test]
    fn account_limits_are_read_by_group() {
        let output = r#"{"status":"SUCCESS","response":"texto","command":{"name":"usage","data":{
            "description":"Limites","groups":[
              {"name":"Modelos A","description":"Compartilhado.","buckets":[
                {"id":"a-weekly","name":"Weekly Limit Remaining","window":"weekly",
                 "remaining_fraction":0.5555,"reset_time":"2026-12-29T23:51:15Z"},
                {"id":"a-5h","name":"","window":"5h","remaining_fraction":1}]},
              {"name":"Vazio","buckets":[]},
              {"name":"Sem números","buckets":[{"name":"Outro"}]}
            ]}}}"#;
        let groups = parse_limits(output).expect("limites");
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].name, "Modelos A");
        assert_eq!(groups[0].description, "Compartilhado.");
        assert_eq!(
            groups[0].limits,
            [
                Limit {
                    label: "Weekly Limit Remaining".to_string(),
                    left_permille: Some(556),
                    resets_at: Some(1_798_588_275),
                },
                Limit {
                    label: "5h".to_string(),
                    left_permille: Some(1000),
                    resets_at: None,
                },
            ]
        );
        // Um limite sem número fica sem número: nada é presumido.
        assert_eq!(groups[1].limits[0].left_permille, None);
        assert_eq!(groups[1].limits[0].resets_at, None);
    }

    #[test]
    fn an_answer_without_limits_is_an_error() {
        assert!(parse_limits("").is_err());
        assert!(parse_limits("{}").is_err());
        assert!(parse_limits(r#"{"status":"SUCCESS","command":{"data":{"groups":[]}}}"#).is_err());
        let failed = parse_limits(r#"{"status":"ERROR","response":"não autenticado"}"#);
        assert_eq!(failed, Err("o CLI respondeu \"ERROR\"".to_string()));
    }
}
