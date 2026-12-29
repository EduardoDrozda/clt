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
use crate::agents::{Interface, Profile, ProfileId, ProfileSettings, Provider};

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
            dirty: false,
        }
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
        let default_cli = "padrão do CLI";
        let mut lines = vec![
            row(
                "Nome",
                Field::Name,
                &self.name,
                "ex.: Codex Backend Developer",
            ),
            FormLine::Choice {
                label: "Provedor",
                value: adapter.display_name().to_string(),
                focused: self.focus == Field::Provider,
                alert: false,
                unset: false,
            },
            FormLine::Choice {
                label: "Interface",
                value: match self.interface {
                    Interface::Chat => "chat do CLT",
                    Interface::Terminal => "terminal do CLI",
                }
                .to_string(),
                focused: self.focus == Field::Interface,
                alert: false,
                unset: false,
            },
            row("Modelo", Field::Model, &self.model, default_cli),
            row("Esforço", Field::Effort, &self.effort, default_cli),
            row("Papel", Field::Role, &self.role, "ex.: Backend Developer"),
            FormLine::Area {
                label: "Instruções",
                editor: &self.instructions,
                placeholder: "o que este agente deve saber e fazer".to_string(),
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
                label: setting.label,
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
            row("Argumentos", Field::Args, &self.args, "nenhum"),
            row("Ambiente", Field::Env, &self.env, "NOME=valor"),
            row(
                "Executável",
                Field::Executable,
                &self.executable,
                &format!("{command} (no PATH)"),
            ),
            row("Ícone", Field::Icon, &self.icon, adapter.icon()),
        ]);
        lines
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
            format!("reduz confirmações: {}", unattended.join(", "))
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
            Field::Name => "como o perfil aparece no seletor e nas abas".to_string(),
            Field::Provider => "←/→ troca de CLI (as permissões voltam ao padrão)".to_string(),
            Field::Interface => match self.interface {
                Interface::Chat => "←/→ troca · o CLT desenha a conversa com o agente".to_string(),
                Interface::Terminal => "←/→ troca · a aba mostra o terminal do CLI".to_string(),
            },
            Field::Model => "vazio: o modelo padrão do CLI · o CLT não confere o nome".to_string(),
            Field::Effort => match adapter.efforts() {
                [] => "depende do modelo (low, medium, high, xhigh…) · vazio: padrão".to_string(),
                list => format!("{} · vazio: padrão do CLI", list.join(", ")),
            },
            Field::Role => "vai ao agente como \"Papel: …\", antes das instruções".to_string(),
            Field::Instructions => format!(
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
                    None => format!("←/→ escolhe · sem escolha, {} não é passado", setting.flag),
                    Some(choice) => format!("{} · {}", setting.flag, choice.note),
                }
            }
            Field::Args => {
                "repassados ao CLI como estão · aspas agrupam · sem expansões".to_string()
            }
            Field::Env => {
                "NOME=valor, separadas por espaço · credenciais não são guardadas".to_string()
            }
            Field::Executable => "um nome de comando ou um caminho absoluto (~ aceito)".to_string(),
            Field::Icon => "um caractere · vazio: o ícone do provedor".to_string(),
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
        // O Claude Code tem um ajuste de permissão só (além do provedor e
        // da interface).
        assert_eq!(choice_values(&form).len(), 3);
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
}
