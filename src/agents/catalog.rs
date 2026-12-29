//! Catálogo de modelos de um provedor, como o próprio CLI o informa.
//!
//! O CLT não conhece nenhum modelo de antemão: a lista vem de um comando do
//! CLI, perguntado a pedido do usuário (ver `AgentAdapter::models_query`).
//! Um provedor cujo CLI não lista os modelos simplesmente não tem catálogo.

/// Quantos modelos de um catálogo são aproveitados.
pub const MAX_MODELS: usize = 400;
/// Quantos níveis de esforço de um modelo são aproveitados.
pub const MAX_EFFORTS: usize = 24;

/// Um modelo do catálogo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelEntry {
    /// O nome que o CLI aceita na opção de modelo.
    pub id: String,
    /// O nome com que o CLI o exibe.
    pub name: String,
    pub description: String,
    /// Níveis de esforço que o CLI lista para este modelo. Vazio: o CLI não
    /// os informa por modelo.
    pub efforts: Vec<EffortEntry>,
    pub default_effort: Option<String>,
    pub context_window: Option<u64>,
    /// O CLI não o mostra na lista dele (existe, mas não é oferecido).
    pub hidden: bool,
}

/// Um nível de esforço de um modelo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EffortEntry {
    pub level: String,
    pub description: String,
}

impl ModelEntry {
    /// O modelo aceita o nível `level`? `None`: o catálogo não diz.
    pub fn accepts(&self, level: &str) -> Option<bool> {
        if self.efforts.is_empty() {
            return None;
        }
        Some(self.efforts.iter().any(|effort| effort.level == level))
    }
}

/// O modelo de `models` que atende por `name`: pelo identificador ou pelo
/// nome de exibição, sem diferenciar maiúsculas.
pub fn find<'a>(models: &'a [ModelEntry], name: &str) -> Option<&'a ModelEntry> {
    let wanted = name.trim().to_lowercase();
    if wanted.is_empty() {
        return None;
    }
    models
        .iter()
        .find(|model| model.id.to_lowercase() == wanted)
        .or_else(|| {
            models
                .iter()
                .find(|model| model.name.to_lowercase() == wanted)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(id: &str, name: &str, efforts: &[&str]) -> ModelEntry {
        ModelEntry {
            id: id.to_string(),
            name: name.to_string(),
            description: String::new(),
            efforts: efforts
                .iter()
                .map(|level| EffortEntry {
                    level: (*level).to_string(),
                    description: String::new(),
                })
                .collect(),
            default_effort: None,
            context_window: None,
            hidden: false,
        }
    }

    #[test]
    fn a_model_is_found_by_identifier_or_by_display_name() {
        let models = [
            model("modelo-a", "Modelo A", &["low", "high"]),
            model("modelo-b", "modelo-a", &[]),
        ];
        // O identificador vale antes do nome de exibição de outro modelo.
        assert_eq!(
            find(&models, "MODELO-A").map(|m| m.id.as_str()),
            Some("modelo-a")
        );
        assert_eq!(
            find(&models, " Modelo A ").map(|m| m.id.as_str()),
            Some("modelo-a")
        );
        assert_eq!(
            find(&models, "modelo-b").map(|m| m.id.as_str()),
            Some("modelo-b")
        );
        assert!(find(&models, "").is_none());
        assert!(find(&models, "outro").is_none());
    }

    #[test]
    fn effort_levels_are_only_checked_when_the_catalog_lists_them() {
        let listed = model("a", "A", &["low", "high"]);
        assert_eq!(listed.accepts("low"), Some(true));
        assert_eq!(listed.accepts("max"), Some(false));
        assert_eq!(model("b", "B", &[]).accepts("max"), None);
    }
}
