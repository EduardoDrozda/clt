//! Formulário de um perfil de agente.
//!
//! Só estado e regras, como os demais formulários ([`super::form`]). Os
//! campos de texto vazios significam "o padrão do CLI"; as escolhas (provedor
//! e permissões) andam com ←/→; as instruções têm várias linhas.
//!
//! O que cada provedor aceita — valores de esforço, ajustes de permissão,
//! como as instruções chegam ao agente — vem do adaptador dele: este arquivo
//! não conhece nenhum CLI.

use super::form::{FooterLine, FormLine};
use super::prompt::{EditOp, Outcome, PromptEditor};
use crate::agents::catalog::{self, ModelEntry};
use crate::agents::{Interface, Profile, ProfileId, ProfileSettings, Provider};
use crate::roles::same_name;

/// Largura de quebra das instruções. A interface usa a mesma (ou menos, em
/// janelas estreitas, onde os movimentos verticais ficam aproximados).
pub const AREA_WIDTH: usize = 52;
/// Linhas visíveis da área de instruções.
pub const AREA_ROWS: usize = 4;
/// Largura passada ao editor nos campos de uma linha só.
const FIELD_WIDTH: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    Name,
    Provider,
    Interface,
    Model,
    Effort,
    Role,
    Instructions,
    /// Ajuste de permissão do provedor, pela posição.
    Permission(usize),
    Args,
    Env,
    Executable,
    Icon,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileForm {
    /// Perfil em edição; `None` para um perfil novo.
    id: Option<ProfileId>,
    provider: Provider,
    interface: Interface,
    name: PromptEditor,
    model: PromptEditor,
    effort: PromptEditor,
    role: PromptEditor,
    instructions: PromptEditor,
    args: PromptEditor,
    env: PromptEditor,
    executable: PromptEditor,
    icon: PromptEditor,
    /// Para cada ajuste de permissão do provedor, a posição do valor
    /// escolhido; `None` é o padrão do CLI.
    permissions: Vec<Option<usize>>,
    focus: Field,
    /// Os modelos que o CLI escolhido listou.
    models: Vec<ModelEntry>,
    /// Por que não há lista (ainda não chegou, ou o CLI não respondeu).
    models_status: Option<String>,
    /// O usuário está escrevendo um nome que não está na lista.
    typed_model: bool,
    typed_effort: bool,
    /// As roles que existem, pelo nome.
    roles: Vec<String>,
    typed_role: bool,
    /// Algo foi alterado desde que o formulário abriu.
    dirty: bool,
}

fn editor(text: &str) -> PromptEditor {
    let mut editor = PromptEditor::default();
    editor.set_text(text);
    editor
}

impl ProfileForm {
    /// Perfil novo, ainda sem nome, para `provider`.
    pub fn new(provider: Provider) -> Self {
        let mut settings = ProfileSettings::default_for(provider);
        settings.name.clear();
        // Um perfil novo nasce no chat do CLT.
        settings.interface = Interface::Chat;
        Self::from_settings(None, &settings)
    }

    /// O mesmo formulário, com o nome já preenchido.
    pub fn named(mut self, name: &str) -> Self {
        self.name = editor(name);
        self
    }

    /// Edição de um perfil guardado.
    pub fn edit(profile: &Profile) -> Self {
        Self::from_settings(Some(profile.id), &profile.settings)
    }

    fn from_settings(id: Option<ProfileId>, settings: &ProfileSettings) -> Self {
        let permissions = settings
            .provider
            .adapter()
            .permission_settings()
            .iter()
            .map(|setting| {
                let chosen = settings
                    .permissions
                    .iter()
                    .find(|(key, _)| key == setting.key)
                    .map(|(_, value)| value.as_str());
                setting
                    .choices
                    .iter()
                    .position(|choice| Some(choice.value) == chosen)
            })
            .collect();
        Self {
            id,
            provider: settings.provider,
            interface: settings.interface,
            name: editor(&settings.name),
            model: editor(&settings.model),
            effort: editor(&settings.effort),
            role: editor(&settings.role),
            instructions: editor(&settings.instructions),
            args: editor(&settings.args),
            env: editor(&settings.env),
            executable: editor(&settings.executable),
            icon: editor(&settings.icon),
            permissions,
            focus: Field::Name,
            models: Vec::new(),
            models_status: None,
            typed_model: false,
            typed_effort: false,
            roles: Vec::new(),
            typed_role: false,
            dirty: false,
        }
    }

    /// O foco está em um campo que precisa da lista de modelos. Só então
    /// ela é pedida: nos demais, o que se digita muda de tecla em tecla.
    pub fn wants_models(&self) -> bool {
        matches!(self.focus, Field::Model | Field::Effort)
    }

    /// A lista de modelos do CLI escolhido, como está agora.
    pub fn set_models(&mut self, models: Vec<ModelEntry>, status: Option<String>) {
        self.models = models;
        self.models_status = status;
    }

    /// As roles que existem agora.
    pub fn set_roles(&mut self, roles: Vec<String>) {
        self.roles = roles;
    }

    /// O nome escrito no campo da role é o de uma que existe?
    fn role_known(&self) -> bool {
        let wanted = self.role.text();
        self.roles.iter().any(|role| same_name(role, wanted))
    }

    /// Os modelos a escolher: os do catálogo do CLI ou, se ele não lista,
    /// os apelidos que a ajuda dele informa.
    fn model_options(&self) -> Vec<String> {
        let listed: Vec<String> = self
            .models
            .iter()
            .filter(|model| !model.hidden)
            .map(|model| model.id.clone())
            .collect();
        if !listed.is_empty() {
            return listed;
        }
        let aliases = self.provider.adapter().model_aliases();
        aliases.iter().map(|alias| (*alias).to_string()).collect()
    }

    /// Os níveis de esforço: os do provedor ou, quando dependem do modelo,
    /// os do modelo escolhido (sem um, todos os que o catálogo cita).
    fn effort_options(&self) -> Vec<String> {
        let fixed = self.provider.adapter().efforts();
        if !fixed.is_empty() {
            return fixed.iter().map(|level| (*level).to_string()).collect();
        }
        let chosen = catalog::find(&self.models, self.model.text());
        let entries: Vec<&ModelEntry> = match chosen {
            Some(entry) => vec![entry],
            None => self.models.iter().filter(|model| !model.hidden).collect(),
        };
        let mut levels: Vec<String> = Vec::new();
        for effort in entries.iter().flat_map(|entry| &entry.efforts) {
            if !levels.contains(&effort.level) {
                levels.push(effort.level.clone());
            }
        }
        levels
    }

    /// O campo em foco é escolhido em lista (e não está sendo escrito)?
    fn options_of(&self, field: Field) -> Option<Vec<String>> {
        let (options, typed) = match field {
            Field::Model => (self.model_options(), self.typed_model),
            Field::Effort => (self.effort_options(), self.typed_effort),
            Field::Role => (self.roles.clone(), self.typed_role),
            _ => return None,
        };
        (!typed && !options.is_empty()).then_some(options)
    }

    /// Uma edição num campo de escolha em lista. `None`: não é um campo
    /// desses, e segue como texto.
    fn choose(&mut self, op: &EditOp) -> Option<bool> {
        let field = self.focus;
        let options = self.options_of(field)?;
        let text = match field {
            Field::Model => self.model.text(),
            Field::Role => self.role.text(),
            _ => self.effort.text(),
        }
        .to_string();
        let next = match op {
            EditOp::Insert(typed) if typed != " " => {
                // Um nome fora da lista: o que se escreve substitui a
                // escolha.
                let written = typed.replace(['\n', '\r', '\t'], " ");
                match field {
                    Field::Model => self.typed_model = true,
                    Field::Role => self.typed_role = true,
                    _ => self.typed_effort = true,
                }
                written
            }
            EditOp::Backspace if !text.is_empty() => String::new(),
            _ => {
                let forward = direction(op)?;
                // O ciclo passa por "padrão do CLI" (vazio) e por cada valor.
                let count = options.len() + 1;
                let at = options
                    .iter()
                    .position(|option| same_name(option, &text))
                    .map_or(0, |position| position + 1);
                let next = (at + if forward { 1 } else { count - 1 }) % count;
                next.checked_sub(1)
                    .map_or_else(String::new, |at| options[at].clone())
            }
        };
        match field {
            Field::Model => {
                self.model = editor(&next);
                // O esforço escolhido pode não existir no modelo novo.
                if !self.typed_effort
                    && !self.effort.text().is_empty()
                    && !self
                        .effort_options()
                        .iter()
                        .any(|e| e == self.effort.text())
                {
                    self.effort = editor("");
                }
            }
            Field::Role => self.role = editor(&next),
            _ => self.effort = editor(&next),
        }
        self.dirty = true;
        Some(true)
    }

    pub fn is_new(&self) -> bool {
        self.id.is_none()
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Os campos, na ordem em que o foco os percorre.
    fn fields(&self) -> Vec<Field> {
        let mut fields = vec![
            Field::Name,
            Field::Provider,
            Field::Interface,
            Field::Model,
            Field::Effort,
            Field::Role,
            Field::Instructions,
        ];
        fields.extend((0..self.permissions.len()).map(Field::Permission));
        fields.extend([Field::Args, Field::Env, Field::Executable, Field::Icon]);
        fields
    }

    fn text_field(&mut self, field: Field) -> Option<&mut PromptEditor> {
        Some(match field {
            Field::Name => &mut self.name,
            Field::Model => &mut self.model,
            Field::Effort => &mut self.effort,
            Field::Role => &mut self.role,
            Field::Instructions => &mut self.instructions,
            Field::Args => &mut self.args,
            Field::Env => &mut self.env,
            Field::Executable => &mut self.executable,
            Field::Icon => &mut self.icon,
            Field::Provider | Field::Interface | Field::Permission(_) => return None,
        })
    }

    /// Aplica uma edição ao campo em foco. Devolve `true` se algo mudou na
    /// tela.
    pub fn apply(&mut self, op: &EditOp) -> bool {
        if let Some(changed) = self.choose(op) {
            return changed;
        }
        let changed = self.apply_field(op);
        // Apagado o que se escrevia, a lista volta.
        self.typed_model &= !self.model.text().is_empty();
        self.typed_effort &= !self.effort.text().is_empty();
        self.typed_role &= !self.role.text().is_empty();
        changed
    }

    fn apply_field(&mut self, op: &EditOp) -> bool {
        match self.focus {
            Field::Provider => {
                let Some(forward) = direction(op) else {
                    return false;
                };
                let all = Provider::ALL;
                let at = all.iter().position(|p| *p == self.provider).unwrap_or(0);
                let step = if forward { 1 } else { all.len() - 1 };
                self.provider = all[(at + step) % all.len()];
                // As permissões são do provedor anterior: voltam ao padrão.
                self.permissions = vec![None; self.provider.adapter().permission_settings().len()];
                // O modelo e o esforço também são de um CLI.
                self.model = editor("");
                self.effort = editor("");
                (self.typed_model, self.typed_effort) = (false, false);
                self.models = Vec::new();
                self.models_status = None;
                self.dirty = true;
                true
            }
            Field::Interface => {
                if direction(op).is_none() {
                    return false;
                }
                self.interface = match self.interface {
                    Interface::Chat => Interface::Terminal,
                    Interface::Terminal => Interface::Chat,
                };
                self.dirty = true;
                true
            }
            Field::Permission(index) => {
                let Some(forward) = direction(op) else {
                    return false;
                };
                let settings = self.provider.adapter().permission_settings();
                let (Some(setting), Some(chosen)) =
                    (settings.get(index), self.permissions.get_mut(index))
                else {
                    return false;
                };
                // O ciclo passa por "padrão do CLI" e por cada valor.
                let count = setting.choices.len() + 1;
                let at = chosen.map_or(0, |position| position + 1);
                let next = (at + if forward { 1 } else { count - 1 }) % count;
                *chosen = next.checked_sub(1);
                self.dirty = true;
                true
            }
            Field::Instructions => {
                let outcome = self.instructions.apply(op, AREA_WIDTH);
                self.dirty |= outcome.edited();
                outcome != Outcome::Unchanged
            }
            field => {
                // Campos de uma linha: quebras coladas viram espaços.
                let flattened;
                let op = match op {
                    EditOp::Newline | EditOp::Up | EditOp::Down => return false,
                    EditOp::Insert(text) if text.contains(['\n', '\r', '\t']) => {
                        flattened = EditOp::Insert(text.replace(['\n', '\r', '\t'], " "));
                        &flattened
                    }
                    other => other,
                };
                let Some(editor) = self.text_field(field) else {
                    return false;
                };
                let outcome = editor.apply(op, FIELD_WIDTH);
                self.dirty |= outcome.edited();
                outcome != Outcome::Unchanged
            }
        }
    }

    /// Passa o foco ao campo seguinte (ou ao anterior), em círculo.
    pub fn cycle(&mut self, forward: bool) {
        let fields = self.fields();
        let at = fields.iter().position(|f| *f == self.focus).unwrap_or(0);
        let step = if forward { 1 } else { fields.len() - 1 };
        self.focus = fields[(at + step) % fields.len()];
    }

    /// Seta para cima: dentro das instruções, a linha de cima; na primeira
    /// linha delas, e nos demais campos, o campo anterior.
    pub fn up(&mut self) {
        if self.focus == Field::Instructions
            && self.instructions.apply(&EditOp::Up, AREA_WIDTH) != Outcome::AtTop
        {
            return;
        }
        if self.focus != Field::Name {
            self.cycle(false);
        }
    }

    /// Seta para baixo: o inverso de [`Self::up`].
    pub fn down(&mut self) {
        if self.focus == Field::Instructions
            && self.instructions.apply(&EditOp::Down, AREA_WIDTH) != Outcome::AtBottom
        {
            return;
        }
        if self.focus != Field::Icon {
            self.cycle(true);
        }
    }

    /// As configurações como estão no formulário, sem conferência.
    pub fn settings(&self) -> ProfileSettings {
        let permissions = self
            .provider
            .adapter()
            .permission_settings()
            .iter()
            .zip(&self.permissions)
            .filter_map(|(setting, chosen)| {
                let choice = setting.choices.get((*chosen)?)?;
                Some((setting.key.to_string(), choice.value.to_string()))
            })
            .collect();
        ProfileSettings {
            name: self.name.text().to_string(),
            provider: self.provider,
            interface: self.interface,
            icon: self.icon.text().to_string(),
            executable: self.executable.text().to_string(),
            model: self.model.text().to_string(),
            effort: self.effort.text().to_string(),
            role: self.role.text().to_string(),
            instructions: self.instructions.text().to_string(),
            permissions,
            args: self.args.text().to_string(),
            env: self.env.text().to_string(),
        }
    }

    /// Confere o formulário e devolve o perfil a guardar.
    pub fn submit(&self) -> Result<(Option<ProfileId>, ProfileSettings), String> {
        let settings = self
            .settings()
            .validated()
            .map_err(|error| error.to_string())?;
        Ok((self.id, settings))
    }

    pub fn lines(&self) -> Vec<FormLine<'_>> {
        let adapter = self.provider.adapter();
        let row = |label, field: Field, editor, placeholder: &str| FormLine::Row {
            label,
            editor,
            placeholder: placeholder.to_string(),
            focused: self.focus == field,
        };
        let default_cli = crate::tr!("CLI default", "padrão do CLI");
        let mut lines = vec![
            row(
                crate::tr!("Name", "Nome"),
                Field::Name,
                &self.name,
                crate::tr!(
                    "e.g. Codex Backend Developer",
                    "ex.: Codex Backend Developer"
                ),
            ),
            FormLine::Choice {
                label: crate::tr!("Provider", "Provedor"),
                value: adapter.display_name().to_string(),
                focused: self.focus == Field::Provider,
                alert: false,
                unset: false,
            },
            FormLine::Choice {
                label: "Interface",
                value: match self.interface {
                    Interface::Chat => crate::tr!("CLT chat", "chat do CLT"),
                    Interface::Terminal => crate::tr!("CLI terminal", "terminal do CLI"),
                }
                .to_string(),
                focused: self.focus == Field::Interface,
                alert: false,
                unset: false,
            },
            self.listed_row(crate::tr!("Model", "Modelo"), Field::Model, &self.model),
            self.listed_row(crate::tr!("Effort", "Esforço"), Field::Effort, &self.effort),
            self.listed_row("Role", Field::Role, &self.role),
            FormLine::Area {
                label: crate::tr!("Instructions", "Instruções"),
                editor: &self.instructions,
                placeholder: if self.role_known() {
                    crate::tr!(
                        "optional: what to add to the role's",
                        "opcional: o que somar às da role"
                    )
                } else {
                    crate::tr!(
                        "what this agent should know and do",
                        "o que este agente deve saber e fazer"
                    )
                }
                .to_string(),
                focused: self.focus == Field::Instructions,
                rows: AREA_ROWS,
                width: AREA_WIDTH,
            },
        ];
        for (index, setting) in adapter.permission_settings().iter().enumerate() {
            let choice = self
                .permissions
                .get(index)
                .copied()
                .flatten()
                .and_then(|position| setting.choices.get(position));
            lines.push(FormLine::Choice {
                label: setting.label.get(),
                value: choice
                    .map_or(default_cli, |choice| choice.value)
                    .to_string(),
                focused: self.focus == Field::Permission(index),
                alert: choice.is_some_and(|choice| choice.unattended),
                unset: choice.is_none(),
            });
        }
        let command = adapter.executables().first().copied().unwrap_or_default();
        lines.extend([
            row(
                crate::tr!("Arguments", "Argumentos"),
                Field::Args,
                &self.args,
                crate::tr!("none", "nenhum"),
            ),
            row(
                crate::tr!("Environment", "Ambiente"),
                Field::Env,
                &self.env,
                crate::tr!("NAME=value", "NOME=valor"),
            ),
            row(
                crate::tr!("Executable", "Executável"),
                Field::Executable,
                &self.executable,
                &crate::trf!("{command} (on PATH)", "{command} (no PATH)"),
            ),
            row(
                crate::tr!("Icon", "Ícone"),
                Field::Icon,
                &self.icon,
                adapter.icon(),
            ),
        ]);
        lines
    }

    /// Uma linha de modelo, esforço ou role: escolha em lista quando há uma,
    /// campo de texto quando não.
    fn listed_row<'a>(
        &'a self,
        label: &'static str,
        field: Field,
        text: &'a PromptEditor,
    ) -> FormLine<'a> {
        let focused = self.focus == field;
        let nothing = match field {
            Field::Role => crate::tr!("none", "nenhuma"),
            _ => crate::tr!("CLI default", "padrão do CLI"),
        };
        if self.options_of(field).is_none() {
            return FormLine::Row {
                label,
                editor: text,
                placeholder: nothing.to_string(),
                focused,
            };
        }
        let unset = text.text().is_empty();
        FormLine::Choice {
            label,
            value: if unset { nothing } else { text.text() }.to_string(),
            focused,
            alert: false,
            unset,
        }
    }

    /// Linha, em [`Self::lines`], do campo em foco.
    pub fn focus_line(&self) -> usize {
        self.fields()
            .iter()
            .position(|field| *field == self.focus)
            .unwrap_or(0)
    }

    /// Linhas fixas abaixo dos campos: o alerta de confirmações reduzidas
    /// (em branco quando não há) e a dica do campo em foco.
    pub fn footer(&self) -> Vec<FooterLine> {
        let unattended = self.settings().unattended();
        let alert = if unattended.is_empty() {
            String::new()
        } else {
            crate::trf!(
                "fewer confirmations: {}",
                "reduz confirmações: {}",
                unattended.join(", ")
            )
        };
        vec![
            FooterLine {
                text: alert,
                alert: true,
            },
            FooterLine {
                text: self.hint(),
                alert: false,
            },
        ]
    }

    /// O que o campo em foco aceita e o que o CLT faz com ele.
    fn hint(&self) -> String {
        let adapter = self.provider.adapter();
        match self.focus {
            Field::Name => crate::tr!(
                "how the profile shows in the picker and tabs",
                "como o perfil aparece no seletor e nas abas"
            )
            .to_string(),
            Field::Provider => crate::tr!(
                "←/→ switches CLI (permissions reset to default)",
                "←/→ troca de CLI (as permissões voltam ao padrão)"
            )
            .to_string(),
            Field::Interface => match self.interface {
                Interface::Chat => crate::tr!(
                    "←/→ switches · CLT draws the conversation with the agent",
                    "←/→ troca · o CLT desenha a conversa com o agente"
                )
                .to_string(),
                Interface::Terminal => crate::tr!(
                    "←/→ switches · the tab shows the CLI terminal",
                    "←/→ troca · a aba mostra o terminal do CLI"
                )
                .to_string(),
            },
            Field::Model if self.options_of(Field::Model).is_some() => crate::tr!(
                "←/→ picks · or type another name",
                "←/→ escolhe · ou escreva outro nome"
            )
            .to_string(),
            Field::Model => match &self.models_status {
                Some(status) => crate::trf!(
                    "{status} · empty: CLI default",
                    "{status} · vazio: padrão do CLI"
                ),
                None => crate::tr!(
                    "empty: the CLI's default model · CLT does not check the name",
                    "vazio: o modelo padrão do CLI · o CLT não confere o nome"
                )
                .to_string(),
            },
            Field::Effort if self.options_of(Field::Effort).is_some() => crate::tr!(
                "←/→ picks among the CLI and model levels",
                "←/→ escolhe entre os níveis do CLI e do modelo"
            )
            .to_string(),
            Field::Effort => crate::tr!(
                "depends on the model (low, medium, high…) · empty: default",
                "depende do modelo (low, medium, high…) · vazio: padrão"
            )
            .to_string(),
            Field::Role if self.role_known() => crate::tr!(
                "←/→ picks · its instructions go to the agent · /edit-role",
                "←/→ escolhe · as instruções dela vão ao agente · /edit-role"
            )
            .to_string(),
            Field::Role if self.role.text().trim().is_empty() => crate::tr!(
                "←/→ picks what this agent does · /create-role creates another",
                "←/→ escolhe o que este agente faz · /create-role cria outra"
            )
            .to_string(),
            Field::Role => crate::tr!(
                "no role has this name: only the name goes to the agent",
                "nenhuma role tem este nome: só o nome vai ao agente"
            )
            .to_string(),
            Field::Instructions => crate::trf!(
                "{} · Alt+Enter: new line",
                "{} · Alt+Enter: nova linha",
                adapter.instructions_via().describe()
            ),
            Field::Permission(index) => {
                let Some(setting) = adapter.permission_settings().get(index) else {
                    return String::new();
                };
                let choice = self
                    .permissions
                    .get(index)
                    .copied()
                    .flatten()
                    .and_then(|position| setting.choices.get(position));
                match choice {
                    None => crate::trf!(
                        "←/→ picks · if unset, {} is not passed",
                        "←/→ escolhe · sem escolha, {} não é passado",
                        setting.flag
                    ),
                    Some(choice) => format!("{} · {}", setting.flag, choice.note),
                }
            }
            Field::Args => crate::tr!(
                "passed to the CLI as is · quotes group · no expansion",
                "repassados ao CLI como estão · aspas agrupam · sem expansões"
            )
            .to_string(),
            Field::Env => crate::tr!(
                "NAME=value, space-separated · credentials are not stored",
                "NOME=valor, separadas por espaço · credenciais não são guardadas"
            )
            .to_string(),
            Field::Executable => crate::tr!(
                "a command name or an absolute path (~ accepted)",
                "um nome de comando ou um caminho absoluto (~ aceito)"
            )
            .to_string(),
            Field::Icon => crate::tr!(
                "one character · empty: the provider's icon",
                "um caractere · vazio: o ícone do provedor"
            )
            .to_string(),
        }
    }
}

/// ←/→ (ou espaço) em um campo de escolha: `Some(true)` avança.
fn direction(op: &EditOp) -> Option<bool> {
    match op {
        EditOp::Right => Some(true),
        EditOp::Left => Some(false),
        EditOp::Insert(text) if text == " " => Some(true),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn type_text(form: &mut ProfileForm, text: &str) {
        for ch in text.chars() {
            form.apply(&EditOp::Insert(ch.to_string()));
        }
    }

    fn focus(form: &mut ProfileForm, field: Field) {
        for _ in 0..form.fields().len() {
            if form.focus == field {
                return;
            }
            form.cycle(true);
        }
        panic!("campo inexistente: {field:?}");
    }

    fn choice_values(form: &ProfileForm) -> Vec<(String, bool)> {
        form.lines()
            .iter()
            .filter_map(|line| match line {
                FormLine::Choice { value, alert, .. } => Some((value.clone(), *alert)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_new_profile_needs_only_a_name() {
        let mut form = ProfileForm::new(Provider::Codex);
        assert!(form.is_new());
        assert!(form.submit().is_err(), "sem nome não há perfil");
        assert!(!form.is_dirty());
        type_text(&mut form, "Codex Backend");
        assert!(form.is_dirty());
        let (id, settings) = form.submit().expect("válido");
        assert_eq!(id, None);
        let mut expected = ProfileSettings::default_for(Provider::Codex);
        expected.name = "Codex Backend".to_string();
        // Um perfil novo nasce no chat do CLT.
        expected.interface = Interface::Chat;
        assert_eq!(settings, expected);
    }

    #[test]
    fn every_field_reaches_the_profile() {
        let mut form = ProfileForm::new(Provider::Codex);
        let fill = [
            (Field::Name, "Codex Backend"),
            (Field::Model, "gpt-5.5"),
            (Field::Effort, "high"),
            (Field::Role, "Backend Developer"),
            (Field::Args, "--search"),
            (Field::Env, "RUST_LOG=debug"),
            (Field::Executable, "/opt/codex"),
            (Field::Icon, "◆"),
        ];
        for (field, text) in fill {
            focus(&mut form, field);
            type_text(&mut form, text);
        }
        focus(&mut form, Field::Instructions);
        type_text(&mut form, "Escreva testes.");
        form.apply(&EditOp::Newline);
        type_text(&mut form, "Não mexa no front.");
        focus(&mut form, Field::Permission(0));
        form.apply(&EditOp::Right);
        focus(&mut form, Field::Permission(1));
        form.apply(&EditOp::Right);

        let (_, settings) = form.submit().expect("válido");
        assert_eq!(settings.model, "gpt-5.5");
        assert_eq!(settings.effort, "high");
        assert_eq!(settings.role, "Backend Developer");
        assert_eq!(settings.instructions, "Escreva testes.\nNão mexa no front.");
        assert_eq!(
            settings.permissions,
            [
                ("sandbox".to_string(), "read-only".to_string()),
                ("approval".to_string(), "on-request".to_string()),
            ]
        );
        assert_eq!(settings.args, "--search");
        assert_eq!(settings.env, "RUST_LOG=debug");
        assert_eq!(settings.executable, "/opt/codex");
        assert_eq!(settings.icon, "◆");

        // Editar o perfil guardado mostra o que foi salvo e nada "sujo".
        let profile = Profile {
            id: ProfileId(7),
            settings: settings.clone(),
        };
        let again = ProfileForm::edit(&profile);
        assert!(!again.is_dirty() && !again.is_new());
        assert_eq!(again.submit(), Ok((Some(ProfileId(7)), settings)));
    }

    #[test]
    fn choices_cycle_through_the_cli_default_and_every_value() {
        let mut form = ProfileForm::new(Provider::Codex);
        focus(&mut form, Field::Permission(1));
        let mut seen = Vec::new();
        for _ in 0..3 {
            seen.push(choice_values(&form)[3].clone());
            form.apply(&EditOp::Right);
        }
        assert_eq!(
            seen,
            [
                ("padrão do CLI".to_string(), false),
                ("on-request".to_string(), false),
                ("never".to_string(), true),
            ]
        );
        assert_eq!(choice_values(&form)[3].0, "padrão do CLI");
        // Para trás, do padrão vai-se ao último valor.
        form.apply(&EditOp::Left);
        assert_eq!(choice_values(&form)[3].0, "never");
        // Digitar em um campo de escolha não escreve nada.
        assert!(!form.apply(&EditOp::Insert("x".to_string())));
    }

    #[test]
    fn options_that_reduce_confirmations_are_announced() {
        let mut form = ProfileForm::new(Provider::Codex);
        assert_eq!(form.footer()[0].text, "");
        focus(&mut form, Field::Permission(1));
        form.apply(&EditOp::Left);
        let footer = form.footer();
        assert!(footer[0].alert);
        assert_eq!(
            footer[0].text,
            "reduz confirmações: --ask-for-approval never"
        );
        assert!(
            footer[1].text.contains("nunca pede aprovação"),
            "{footer:?}"
        );
        // Também quando a opção vem escrita nos argumentos.
        let mut form = ProfileForm::new(Provider::Claude);
        focus(&mut form, Field::Args);
        type_text(&mut form, "--dangerously-skip-permissions");
        assert_eq!(
            form.footer()[0].text,
            "reduz confirmações: --dangerously-skip-permissions"
        );
    }

    #[test]
    fn changing_the_provider_resets_what_belongs_to_the_old_one() {
        let mut form = ProfileForm::new(Provider::Codex);
        type_text(&mut form, "Agente");
        focus(&mut form, Field::Permission(0));
        form.apply(&EditOp::Right);
        focus(&mut form, Field::Provider);
        form.apply(&EditOp::Right);
        let (_, settings) = form.submit().expect("válido");
        assert_eq!(settings.provider, Provider::Claude);
        assert!(settings.permissions.is_empty());
        // O Claude Code tem um ajuste de permissão só (além do provedor, da
        // interface, do modelo e do esforço, escolhidos em lista).
        assert_eq!(choice_values(&form).len(), 5);
        // A dica das instruções diz como elas chegam a este CLI.
        focus(&mut form, Field::Instructions);
        assert!(form.footer()[1].text.contains("prompt de sistema"));
        focus(&mut form, Field::Provider);
        form.apply(&EditOp::Right);
        focus(&mut form, Field::Instructions);
        assert!(form.footer()[1].text.contains("1ª mensagem"));
    }

    #[test]
    fn the_interface_toggles_between_chat_and_terminal() {
        let mut form = ProfileForm::new(Provider::Claude);
        type_text(&mut form, "Agente");
        focus(&mut form, Field::Interface);
        assert_eq!(choice_values(&form)[1].0, "chat do CLT");
        form.apply(&EditOp::Right);
        assert_eq!(choice_values(&form)[1].0, "terminal do CLI");
        assert_eq!(
            form.submit().expect("válido").1.interface,
            Interface::Terminal
        );
        form.apply(&EditOp::Left);
        assert_eq!(form.submit().expect("válido").1.interface, Interface::Chat);
    }

    #[test]
    fn arrows_walk_the_fields_and_the_lines_of_the_instructions() {
        let mut form = ProfileForm::new(Provider::Claude);
        form.up();
        assert_eq!(form.focus, Field::Name, "no primeiro campo, ↑ não sai dele");
        for _ in 0..6 {
            form.down();
        }
        assert_eq!(form.focus, Field::Instructions);
        type_text(&mut form, "um");
        form.apply(&EditOp::Newline);
        type_text(&mut form, "dois");
        // Dentro do texto as setas andam pelas linhas…
        form.up();
        assert_eq!(form.focus, Field::Instructions);
        form.down();
        assert_eq!(form.focus, Field::Instructions);
        // …e só nas bordas dele passam ao campo vizinho.
        form.down();
        assert_eq!(form.focus, Field::Permission(0));
        form.up();
        form.up();
        form.up();
        assert_eq!(form.focus, Field::Role);
        assert_eq!(form.focus_line(), 5);
        // Campos de uma linha não aceitam quebras.
        assert!(!form.apply(&EditOp::Newline));
        form.apply(&EditOp::Insert("a\nb".to_string()));
        assert_eq!(form.settings().role, "a b");
    }

    #[test]
    fn every_hint_fits_the_window() {
        // A janela do formulário tem 76 colunas; sobram 72 para o texto.
        use unicode_width::UnicodeWidthStr;
        for provider in Provider::ALL {
            let mut form = ProfileForm::new(provider);
            for field in form.fields() {
                focus(&mut form, field);
                // Nos campos de escolha, cada valor tem a sua dica.
                let values = match field {
                    Field::Permission(index) => {
                        provider.adapter().permission_settings()[index]
                            .choices
                            .len()
                            + 1
                    }
                    _ => 1,
                };
                for _ in 0..values {
                    let hint = &form.footer()[1].text;
                    assert!(!hint.is_empty(), "{provider:?} {field:?}");
                    assert!(hint.width() <= 72, "{provider:?} {field:?}: {hint:?}");
                    if matches!(field, Field::Permission(_)) {
                        form.apply(&EditOp::Right);
                    }
                }
            }
        }
    }

    #[test]
    fn invalid_profiles_say_why() {
        let mut form = ProfileForm::new(Provider::Claude);
        type_text(&mut form, "Claude");
        focus(&mut form, Field::Effort);
        type_text(&mut form, "altíssimo");
        let error = form.submit().expect_err("deveria recusar");
        assert!(error.contains("low, medium, high, xhigh, max"), "{error}");
        focus(&mut form, Field::Effort);
        form.apply(&EditOp::Clear);
        focus(&mut form, Field::Env);
        type_text(&mut form, "ANTHROPIC_API_KEY=abc");
        let error = form.submit().expect_err("deveria recusar");
        assert!(error.contains("credencial"), "{error}");
    }

    #[test]
    fn model_and_effort_are_picked_from_the_lists_of_the_cli() {
        use crate::agents::catalog::EffortEntry;
        let entry = |id: &str, levels: &[&str]| ModelEntry {
            id: id.to_string(),
            name: id.to_string(),
            description: String::new(),
            efforts: levels
                .iter()
                .map(|level| EffortEntry {
                    level: (*level).to_string(),
                    description: String::new(),
                })
                .collect(),
            default_effort: None,
            context_window: None,
            hidden: false,
        };
        let mut form = ProfileForm::new(Provider::Codex);
        form.set_models(
            vec![
                entry("grande", &["low", "xhigh"]),
                entry("pequeno", &["low"]),
            ],
            None,
        );
        focus(&mut form, Field::Model);
        form.apply(&EditOp::Right);
        assert_eq!(form.settings().model, "grande");
        focus(&mut form, Field::Effort);
        form.apply(&EditOp::Left);
        assert_eq!(form.settings().effort, "xhigh");
        // O modelo novo não tem esse nível: o esforço volta ao padrão.
        focus(&mut form, Field::Model);
        form.apply(&EditOp::Right);
        assert_eq!(form.settings().model, "pequeno");
        assert_eq!(form.settings().effort, "");
        // Um nome fora da lista ainda pode ser escrito, e apagado.
        type_text(&mut form, "outro-9");
        assert_eq!(form.settings().model, "outro-9");
        for _ in 0.."outro-9".len() {
            form.apply(&EditOp::Backspace);
        }
        form.apply(&EditOp::Right);
        assert_eq!(form.settings().model, "grande");
        // Trocar de CLI troca as listas e zera a escolha.
        focus(&mut form, Field::Provider);
        form.apply(&EditOp::Right);
        assert_eq!(form.settings().model, "");
        focus(&mut form, Field::Model);
        form.apply(&EditOp::Right);
        assert_eq!(form.settings().model, "opus");
    }
}
