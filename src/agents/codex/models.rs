//! O catálogo de modelos do Codex, lido de `codex debug models`.
//!
//! Formato conferido com `codex-cli 0.180.0`: um objeto JSON com a lista
//! `models`; de cada modelo interessam `slug`, `display_name`,
//! `description`, `default_reasoning_level`, `supported_reasoning_levels`
//! (`effort` e `description`), `context_window` e `visibility` (`list` para
//! os que o próprio Codex oferece).

use serde_json::Value;

use crate::agents::catalog::{EffortEntry, MAX_EFFORTS, MAX_MODELS, ModelEntry};
use crate::agents::usage::{MAX_DESCRIPTION, MAX_NAME, clean};

pub fn parse(output: &str) -> Result<Vec<ModelEntry>, String> {
    let value: Value = serde_json::from_str(output)
        .map_err(|_| crate::tr!("the answer is not JSON", "a resposta não é JSON").to_string())?;
    let models = value
        .get("models")
        .and_then(Value::as_array)
        .ok_or(crate::tr!(
            "the answer has no model list",
            "a resposta não tem a lista de modelos"
        ))?;
    let text = |value: &Value, key: &str, max: usize| {
        value
            .get(key)
            .and_then(Value::as_str)
            .map(|text| clean(text, max))
            .filter(|text| !text.is_empty())
    };
    let entries: Vec<ModelEntry> = models
        .iter()
        .filter_map(|model| {
            let id = text(model, "slug", MAX_NAME)?;
            let efforts = model
                .get("supported_reasoning_levels")
                .and_then(Value::as_array)
                .map(|levels| {
                    levels
                        .iter()
                        .filter_map(|level| {
                            Some(EffortEntry {
                                level: text(level, "effort", MAX_NAME)?,
                                description: text(level, "description", MAX_DESCRIPTION)
                                    .unwrap_or_default(),
                            })
                        })
                        .take(MAX_EFFORTS)
                        .collect()
                })
                .unwrap_or_default();
            Some(ModelEntry {
                name: text(model, "display_name", MAX_NAME).unwrap_or_else(|| id.clone()),
                description: text(model, "description", MAX_DESCRIPTION).unwrap_or_default(),
                efforts,
                default_effort: text(model, "default_reasoning_level", MAX_NAME),
                context_window: model.get("context_window").and_then(Value::as_u64),
                hidden: model.get("visibility").and_then(Value::as_str) != Some("list"),
                id,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_catalog_is_read_from_the_clis_answer() {
        let output = r#"{"models":[
            {"slug":"modelo-a","display_name":"Modelo A","description":"Rápido.",
             "default_reasoning_level":"medium",
             "supported_reasoning_levels":[
                {"effort":"low","description":"Menos raciocínio"},
                {"effort":"medium","description":"Equilíbrio"}],
             "visibility":"list","context_window":272000,"priority":1},
            {"slug":"modelo-b","visibility":"hide"},
            {"display_name":"sem identificador"}
        ]}"#;
        let models = parse(output).expect("catálogo");
        assert_eq!(models.len(), 2);
        let first = &models[0];
        assert_eq!(first.id, "modelo-a");
        assert_eq!(first.name, "Modelo A");
        assert_eq!(first.description, "Rápido.");
        assert_eq!(first.default_effort.as_deref(), Some("medium"));
        assert_eq!(first.context_window, Some(272_000));
        assert!(!first.hidden);
        let levels: Vec<&str> = first.efforts.iter().map(|e| e.level.as_str()).collect();
        assert_eq!(levels, ["low", "medium"]);
        assert_eq!(first.efforts[0].description, "Menos raciocínio");
        // Sem nome de exibição, vale o identificador; fora da lista do CLI.
        assert_eq!(models[1].name, "modelo-b");
        assert!(models[1].hidden);
        assert!(models[1].efforts.is_empty());
    }

    #[test]
    fn an_answer_without_models_is_an_error_and_not_an_empty_catalog() {
        assert!(parse("").is_err());
        assert!(parse("erro: sem rede").is_err());
        assert!(parse("{}").is_err());
        assert!(parse(r#"{"models":[]}"#).is_err());
        assert!(parse(r#"{"models":"nenhum"}"#).is_err());
    }

    #[test]
    fn text_from_the_catalog_is_cleaned() {
        let output = "{\"models\":[{\"slug\":\"a\\u001b[2Jb\",\"display_name\":\"N\\u202eome\"}]}";
        let models = parse(output).expect("catálogo");
        assert_eq!(models[0].id, "a [2Jb");
        assert_eq!(models[0].name, "N ome");
    }
}
