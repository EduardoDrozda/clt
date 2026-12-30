//! Formulário de uma role: o nome e o prompt de instruções.
//!
//! Só estado e regras, como os demais formulários ([`super::form`]).

use super::form::{FooterLine, FormLine};
use super::profile_form::AREA_WIDTH;
use super::prompt::{EditOp, Outcome, PromptEditor};
use crate::roles::{Builtin, Role, RoleError, RoleId, RoleSettings, checked_text};

/// Linhas visíveis das instruções: numa role, elas são o principal.
pub const AREA_ROWS: usize = 12;
const FIELD_WIDTH: usize = 4096;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoleForm {
    /// Role em edição; `None` para uma nova.
    id: Option<RoleId>,
    builtin: Option<&'static Builtin>,
    /// O prompt de uma role só no projeto: a posição dela na janela da
    /// equipe. O nome não muda ali.
    seat: Option<usize>,
    name: PromptEditor,
    instructions: PromptEditor,
    /// O foco está nas instruções (senão, no nome).
    in_instructions: bool,
    dirty: bool,
}

impl RoleForm {
    pub fn new(name: &str) -> Self {
        let mut form = Self {
            id: None,
            builtin: None,
            seat: None,
            name: PromptEditor::default(),
            instructions: PromptEditor::default(),
            in_instructions: !name.is_empty(),
            dirty: false,
        };
        form.name.set_text(name);
        form
    }

    pub fn edit(role: &Role) -> Self {
        let mut form = Self::new(&role.name);
        form.id = Some(role.id);
        form.builtin = role.builtin;
        form.instructions.set_text(role.instructions());
        // O texto é lido do começo.
        form.instructions.apply(&EditOp::Start, AREA_WIDTH);
        form
    }

    /// O prompt da role da posição `seat` da equipe, só neste projeto.
    pub fn in_project(role: &str, text: &str, seat: usize) -> Self {
        let mut form = Self::new(role);
        form.seat = Some(seat);
        form.in_instructions = true;
        form.instructions.set_text(text);
        form.instructions.apply(&EditOp::Start, AREA_WIDTH);
        form
    }

    pub fn seat(&self) -> Option<usize> {
        self.seat
    }

    /// O prompt escrito para o projeto, conferido.
    pub fn project_text(&self) -> Result<String, String> {
        match checked_text(self.instructions.text()).map_err(|error| error.to_string())? {
            "" => Err(RoleError::Empty.to_string()),
            text => Ok(text.to_string()),
        }
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Aplica uma edição ao campo em foco. Devolve se algo mudou na tela.
    pub fn apply(&mut self, op: &EditOp) -> bool {
        let outcome = if self.in_instructions {
            self.instructions.apply(op, AREA_WIDTH)
        } else {
            // O nome tem uma linha: quebras coladas viram espaços.
            match op {
                EditOp::Newline | EditOp::Up | EditOp::Down => return false,
                EditOp::Insert(text) => self.name.apply(
                    &EditOp::Insert(text.replace(['\n', '\r', '\t'], " ")),
                    FIELD_WIDTH,
                ),
                other => self.name.apply(other, FIELD_WIDTH),
            }
        };
        self.dirty |= outcome.edited();
        outcome != Outcome::Unchanged
    }

    pub fn cycle(&mut self) {
        self.in_instructions = self.seat.is_some() || !self.in_instructions;
    }

    /// Seta para cima: a linha de cima; na primeira, o nome.
    pub fn up(&mut self) {
        if self.in_instructions
            && self.instructions.apply(&EditOp::Up, AREA_WIDTH) == Outcome::AtTop
        {
            self.in_instructions = self.seat.is_some();
        }
    }

    pub fn down(&mut self) {
        if self.in_instructions {
            self.instructions.apply(&EditOp::Down, AREA_WIDTH);
        } else {
            self.in_instructions = true;
        }
    }

    /// Confere o formulário e devolve a role a guardar.
    pub fn submit(&self) -> Result<(Option<RoleId>, RoleSettings), String> {
        RoleSettings::checked(self.name.text(), self.instructions.text(), self.builtin)
            .map(|settings| (self.id, settings))
            .map_err(|error| error.to_string())
    }

    pub fn lines(&self) -> Vec<FormLine<'_>> {
        let mut lines = vec![
            FormLine::Row {
                label: crate::tr!("Name", "Nome"),
                editor: &self.name,
                placeholder: crate::tr!("e.g. DevOps", "ex.: DevOps").to_string(),
                focused: !self.in_instructions,
            },
            FormLine::Area {
                label: crate::tr!("Instructions", "Instruções"),
                editor: &self.instructions,
                placeholder: if self.builtin.is_some() {
                    crate::tr!(
                        "empty: the text that comes with CLT",
                        "vazio: o texto que vem com o CLT"
                    )
                } else {
                    crate::tr!(
                        "what whoever has this role does, how, and what they deliver",
                        "o que quem tem esta role faz, como, e o que entrega"
                    )
                }
                .to_string(),
                focused: self.in_instructions,
                rows: AREA_ROWS,
                width: AREA_WIDTH,
            },
        ];
        if self.seat.is_some() {
            lines.remove(0);
        }
        lines
    }

    pub fn focus_line(&self) -> usize {
        usize::from(self.in_instructions && self.seat.is_none())
    }

    pub fn footer(&self) -> Vec<FooterLine> {
        let text = match (self.in_instructions, self.builtin) {
            _ if self.seat.is_some() => crate::tr!(
                "only in this project; the role in CLT does not change · Alt+Enter: new line",
                "só neste projeto; a role do CLT não muda · Alt+Enter: nova linha"
            ),
            (false, _) => crate::tr!(
                "a role is not tied to a model: any agent can have it",
                "uma role não depende de modelo: qualquer agente pode tê-la"
            ),
            (true, None) => crate::tr!(
                "goes to the agent before its own instructions · Alt+Enter: new line",
                "vai ao agente antes das instruções dele · Alt+Enter: nova linha"
            ),
            (true, Some(_)) => crate::tr!(
                "cleared, it goes back to CLT's text · Alt+Enter: new line",
                "apagado, volta ao texto do CLT · Alt+Enter: nova linha"
            ),
        };
        vec![FooterLine {
            text: text.to_string(),
            alert: false,
        }]
    }
}
