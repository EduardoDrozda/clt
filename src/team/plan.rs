//! O plano de uma equipe: as tarefas, quem faz cada uma e do que dependem.
//!
//! O plano é um arquivo TOML escrito pelo usuário ou, a pedido dele, por um
//! agente:
//!
//! ```toml
//! name = "Cadastro de clientes"
//!
//! [[task]]
//! id = "api"
//! profile = "Codex Backend"
//! prompt = """
//! Implemente o endpoint de cadastro.
//! """
//!
//! [[task]]
//! id = "revisao"
//! profile = "Claude Revisor"
//! needs = ["api"]
//! prompt = "Revise o que a tarefa api fez."
//! ```
//!
//! Com a equipe do projeto ligada, `role = "Backend"` no lugar de `profile`
//! entrega a tarefa a quem tem essa role.
//!
//! A leitura é estrita: uma chave desconhecida é um erro, e não um detalhe
//! ignorado — `need` no lugar de `needs` faria a tarefa começar antes da
//! hora. Todos os problemas encontrados são devolvidos de uma vez.

use crate::memory::invisible;

/// Quantas tarefas um plano pode ter. Cada tarefa abre um agente: o limite
/// é o teto de agentes que uma execução abre sem o usuário pedir de novo.
pub const MAX_TASKS: usize = 24;
/// Tamanho máximo do arquivo do plano.
pub const MAX_PLAN_BYTES: u64 = 128 * 1024;
/// Tamanho máximo do pedido de uma tarefa.
pub const MAX_PROMPT_BYTES: usize = 8 * 1024;
/// Tamanho máximo do nome (`id`) de uma tarefa.
pub const MAX_ID_BYTES: usize = 32;
/// Tamanho máximo do nome do plano e do nome de um perfil.
pub const MAX_NAME_CHARS: usize = 80;

/// Nomes que uma tarefa não pode ter: o arquivo de resultado dela se
/// confundiria com um arquivo do CLT em sistemas que não diferenciam
/// maiúsculas.
const RESERVED_IDS: [&str; 2] = ["plan", "report"];

/// Um plano conferido.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub name: Option<String>,
    /// As tarefas, na ordem do arquivo.
    pub tasks: Vec<TaskSpec>,
}

/// Uma tarefa do plano.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskSpec {
    pub id: String,
    /// O nome do perfil de agente, como escrito no plano. Vazio: o da role.
    pub profile: String,
    /// A role da equipe do projeto que faz a tarefa.
    pub role: Option<String>,
    /// As tarefas de que esta depende: posições em [`Plan::tasks`].
    pub needs: Vec<usize>,
    /// O pedido, sem caracteres de controle nem invisíveis.
    pub prompt: String,
}

/// `id` pode ser o nome de uma tarefa? Minúsculas sem acento, dígitos e
/// hífens, começando por letra ou dígito. O nome vira nome de arquivo e
/// aparece em pedidos entregues a agentes: nada além disso passa.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID_BYTES
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && id.as_bytes()[0] != b'-'
        && !RESERVED_IDS.contains(&id)
}

/// O texto de um pedido como vai para o agente: sem caracteres de controle
/// (menos a quebra de linha e a tabulação) nem invisíveis, e sem espaço
/// sobrando no começo e no fim. O usuário confirma o plano pelo que vê: o
/// que ele não vê não segue.
pub fn clean_prompt(text: &str) -> String {
    let kept: String = text
        .replace("\r\n", "\n")
        .chars()
        .filter(|&c| c == '\n' || c == '\t' || !(c.is_control() || invisible(c)))
        .collect();
    kept.trim().to_string()
}

/// Um nome de uma linha (do plano, de um perfil): sem controle nem
/// invisíveis. `None`: vazio, longo demais ou com esses caracteres.
pub(super) fn one_line(text: &str) -> Option<String> {
    let text = text.trim();
    let fine = !text.is_empty()
        && text.chars().count() <= MAX_NAME_CHARS
        && !text.chars().any(|c| c.is_control() || invisible(c));
    fine.then(|| text.to_string())
}

/// Lê e confere um plano. `Err`: tudo o que há de errado nele, em frases
/// para o usuário.
pub fn parse(text: &str) -> Result<Plan, Vec<String>> {
    if text.len() as u64 > MAX_PLAN_BYTES {
        return Err(vec![crate::trf!(
            "the plan is larger than {} KiB",
            "o plano tem mais de {} KiB",
            MAX_PLAN_BYTES / 1024
        )]);
    }
    let table = match text.parse::<toml::Table>() {
        Ok(table) => table,
        Err(error) => {
            // A mensagem da biblioteca aponta a linha; o texto dela é em
            // inglês, e vai como veio.
            let first = error.to_string();
            let first = first.lines().next().unwrap_or("").trim().to_string();
            return Err(vec![crate::trf!(
                "the file is not valid TOML: {first}",
                "o arquivo não é TOML válido: {first}"
            )]);
        }
    };
    let mut problems = Vec::new();
    let mut name = None;
    let mut entries: &[toml::Value] = &[];
    for (key, value) in &table {
        match (key.as_str(), value) {
            ("name", toml::Value::String(text)) => match one_line(text) {
                Some(text) => name = Some(text),
                None => problems.push(crate::trf!(
                    "name: one line of up to {MAX_NAME_CHARS} characters",
                    "name: uma linha de até {MAX_NAME_CHARS} caracteres"
                )),
            },
            ("name", _) => problems
                .push(crate::tr!("name: must be a text", "name: deve ser um texto").to_string()),
            ("task", toml::Value::Array(tasks)) => entries = tasks,
            ("task", _) => problems.push(
                crate::tr!(
                    "task: each task is a [[task]] table, with two brackets",
                    "task: cada tarefa é uma tabela [[task]], com dois colchetes"
                )
                .to_string(),
            ),
            (other, _) => problems.push(crate::trf!(
                "unknown key: {} (the plan keys are name and [[task]])",
                "chave desconhecida: {} (as chaves do plano são name e [[task]])",
                shown(other)
            )),
        }
    }
    if entries.is_empty() {
        problems.push(
            crate::tr!(
                "the plan has no task ([[task]])",
                "o plano não tem nenhuma tarefa ([[task]])"
            )
            .to_string(),
        );
        return Err(problems);
    }
    if entries.len() > MAX_TASKS {
        problems.push(crate::trf!(
            "the plan has {} tasks; the maximum is {MAX_TASKS}",
            "o plano tem {} tarefas; o máximo é {MAX_TASKS}",
            entries.len()
        ));
        return Err(problems);
    }

    // Primeiro os campos de cada tarefa; as dependências, por nome, depois
    // de todos os nomes serem conhecidos.
    let mut tasks: Vec<TaskSpec> = Vec::new();
    let mut wanted: Vec<Vec<String>> = Vec::new();
    for (position, entry) in entries.iter().enumerate() {
        let number = position + 1;
        let toml::Value::Table(fields) = entry else {
            problems.push(crate::trf!(
                "task {number}: must be a [[task]] table",
                "tarefa {number}: deve ser uma tabela [[task]]"
            ));
            continue;
        };
        let (mut id, mut profile, mut role, mut prompt) = (None, None, None, None);
        let mut needs = Vec::new();
        for (key, value) in fields {
            match (key.as_str(), value) {
                ("id", toml::Value::String(text)) => {
                    if valid_id(text) {
                        id = Some(text.clone());
                    } else {
                        problems.push(crate::trf!("task {number}: id {} is not valid — lowercase without accents, digits and hyphens, up to {MAX_ID_BYTES} characters (plan and report are reserved)", "tarefa {number}: id {} não serve — minúsculas sem acento, dígitos e \
                             hífens, até {MAX_ID_BYTES} caracteres (plan e report são reservados)",
                            shown(text)
                        ));
                    }
                }
                ("profile", toml::Value::String(text)) => match one_line(text) {
                    Some(text) => profile = Some(text),
                    None => problems.push(crate::trf!(
                        "task {number}: profile must be a profile name, on one line",
                        "tarefa {number}: profile deve ser o nome de um perfil, em uma linha"
                    )),
                },
                ("role", toml::Value::String(text)) => match one_line(text) {
                    Some(text) => role = Some(text),
                    None => problems.push(crate::trf!(
                        "task {number}: role must be the name of a team role, on one line",
                        "tarefa {number}: role deve ser o nome de uma role da equipe, em uma linha"
                    )),
                },
                ("prompt", toml::Value::String(text)) => {
                    let text = clean_prompt(text);
                    if text.is_empty() {
                        problems.push(crate::trf!(
                            "task {number}: prompt is empty",
                            "tarefa {number}: prompt está vazio"
                        ));
                    } else if text.len() > MAX_PROMPT_BYTES {
                        problems.push(crate::trf!(
                            "task {number}: prompt is larger than {} KiB",
                            "tarefa {number}: prompt tem mais de {} KiB",
                            MAX_PROMPT_BYTES / 1024
                        ));
                    } else {
                        prompt = Some(text);
                    }
                }
                ("needs", toml::Value::Array(items)) => {
                    for item in items {
                        match item {
                            toml::Value::String(need) => needs.push(need.clone()),
                            _ => problems.push(crate::trf!(
                                "task {number}: needs is a list of ids, in quotes",
                                "tarefa {number}: needs é uma lista de ids, entre aspas"
                            )),
                        }
                    }
                }
                ("id" | "profile" | "role" | "prompt", _) => {
                    problems.push(crate::trf!(
                        "task {number}: {key} must be a text",
                        "tarefa {number}: {key} deve ser um texto"
                    ));
                }
                ("needs", _) => problems.push(crate::trf!(
                    "task {number}: needs is a list — needs = [\"other\"]",
                    "tarefa {number}: needs é uma lista — needs = [\"outra\"]"
                )),
                (other, _) => problems.push(crate::trf!(
                    "task {number}: unknown key: {} (the keys are id, role, profile, needs and prompt)",
                    "tarefa {number}: chave desconhecida: {} (as chaves são id, role, profile, \
                     needs e prompt)",
                    shown(other)
                )),
            }
        }
        for (field, missing) in [
            ("id", id.is_none() && !fields.contains_key("id")),
            (
                "profile",
                profile.is_none()
                    && role.is_none()
                    && !fields.contains_key("profile")
                    && !fields.contains_key("role"),
            ),
            ("prompt", prompt.is_none() && !fields.contains_key("prompt")),
        ] {
            if missing {
                problems.push(crate::trf!(
                    "task {number}: missing {field}",
                    "tarefa {number}: falta {field}"
                ));
            }
        }
        if let Some(id) = &id
            && tasks.iter().any(|task| &task.id == id)
        {
            problems.push(crate::trf!(
                "task {number}: id {} already belongs to another task",
                "tarefa {number}: o id {} já é de outra tarefa",
                shown(id)
            ));
        }
        // A tarefa entra mesmo incompleta, para as posições baterem com as
        // do arquivo; com qualquer problema, o plano inteiro é recusado.
        tasks.push(TaskSpec {
            id: id.unwrap_or_default(),
            profile: profile.unwrap_or_default(),
            role,
            needs: Vec::new(),
            prompt: prompt.unwrap_or_default(),
        });
        wanted.push(needs);
    }

    for (position, needs) in wanted.iter().enumerate() {
        let number = position + 1;
        for need in needs {
            let found = tasks
                .iter()
                .position(|task| !task.id.is_empty() && &task.id == need);
            match found {
                Some(index) if index == position => problems.push(crate::trf!(
                    "task {number}: cannot depend on itself",
                    "tarefa {number}: não pode depender de si mesma"
                )),
                Some(index) => {
                    if !tasks[position].needs.contains(&index) {
                        tasks[position].needs.push(index);
                    }
                }
                None => problems.push(crate::trf!(
                    "task {number}: depends on {}, which is not in the plan",
                    "tarefa {number}: depende de {}, que não existe no plano",
                    shown(need)
                )),
            }
        }
    }
    if !problems.is_empty() {
        return Err(problems);
    }
    let circular = cycle(&tasks);
    if !circular.is_empty() {
        let names: Vec<&str> = circular
            .iter()
            .map(|&index| tasks[index].id.as_str())
            .collect();
        return Err(vec![crate::trf!(
            "circular dependency among tasks {}: none of them could start",
            "dependência em círculo entre as tarefas {}: nenhuma delas poderia começar",
            names.join(", ")
        )]);
    }
    Ok(Plan { name, tasks })
}

/// As tarefas presas em um ciclo de dependências (ou que dependem de um).
/// Vazio: o plano tem uma ordem possível.
fn cycle(tasks: &[TaskSpec]) -> Vec<usize> {
    let mut done = vec![false; tasks.len()];
    // A cada volta, as tarefas cujas dependências já saíram também saem.
    // O que sobrar quando nenhuma sai mais está em um ciclo.
    loop {
        let mut moved = false;
        for (index, task) in tasks.iter().enumerate() {
            if !done[index] && task.needs.iter().all(|&need| done[need]) {
                done[index] = true;
                moved = true;
            }
        }
        if !moved {
            break;
        }
    }
    (0..tasks.len()).filter(|&index| !done[index]).collect()
}

/// Um texto do arquivo, para citar em uma mensagem: curto, em uma linha,
/// entre aspas.
pub(super) fn shown(text: &str) -> String {
    format!("\"{}\"", crate::memory::plain_line(text, 40))
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = r#"
name = "Cadastro"

[[task]]
id = "api"
profile = "Codex Backend"
prompt = """
Implemente o endpoint.
"""

[[task]]
id = "ui"
profile = "Codex Frontend"
needs = ["api"]
prompt = "Faça a tela."

[[task]]
id = "revisao"
profile = "Claude Revisor"
needs = ["api", "ui", "api"]
prompt = "Revise."
"#;

    #[test]
    fn a_plan_is_read_with_its_tasks_in_file_order() {
        let plan = parse(GOOD).expect("plano válido");
        assert_eq!(plan.name.as_deref(), Some("Cadastro"));
        let ids: Vec<&str> = plan.tasks.iter().map(|task| task.id.as_str()).collect();
        assert_eq!(ids, ["api", "ui", "revisao"]);
        assert_eq!(plan.tasks[0].needs, Vec::<usize>::new());
        assert_eq!(plan.tasks[1].needs, [0]);
        // A dependência repetida conta uma vez.
        assert_eq!(plan.tasks[2].needs, [0, 1]);
        assert_eq!(plan.tasks[0].prompt, "Implemente o endpoint.");
    }

    #[test]
    fn an_unknown_key_is_an_error_and_not_a_detail() {
        // `need` no lugar de `needs` faria a tarefa começar antes da hora.
        let text = GOOD.replace("needs = [\"api\"]\n", "need = [\"api\"]\n");
        let problems = parse(&text).expect_err("chave errada");
        assert!(
            problems
                .iter()
                .any(|p| p.contains("tarefa 2") && p.contains("chave desconhecida: \"need\"")),
            "{problems:?}"
        );
        let problems = parse(&format!("extra = 1\n{GOOD}")).expect_err("chave errada");
        assert!(problems[0].contains("chave desconhecida: \"extra\""));
    }

    #[test]
    fn every_problem_is_reported_at_once() {
        let text = r#"
[[task]]
id = "Com Espaço"
profile = ""
prompt = "   "

[[task]]
id = "b"
profile = "X"
needs = ["nada", "b"]
prompt = "ok"

[[task]]
profile = "X"
prompt = 3
"#;
        let problems = parse(text).expect_err("plano ruim");
        let all = problems.join("\n");
        for wanted in [
            "tarefa 1: id \"Com Espaço\" não serve",
            "tarefa 1: profile deve ser o nome de um perfil",
            "tarefa 1: prompt está vazio",
            "tarefa 2: depende de \"nada\", que não existe",
            "tarefa 2: não pode depender de si mesma",
            "tarefa 3: falta id",
            "tarefa 3: prompt deve ser um texto",
        ] {
            assert!(all.contains(wanted), "falta {wanted:?} em:\n{all}");
        }
    }

    #[test]
    fn ids_are_unique_plain_and_not_reserved() {
        for id in ["api", "a1", "tela-de-login", "0"] {
            assert!(valid_id(id), "{id}");
        }
        for id in [
            "",
            "-a",
            "A",
            "a b",
            "a_b",
            "a.b",
            "ação",
            "../x",
            "plan",
            "report",
            &"a".repeat(MAX_ID_BYTES + 1),
        ] {
            assert!(!valid_id(id), "{id}");
        }
        let twice = GOOD.replace("id = \"ui\"", "id = \"api\"");
        let problems = parse(&twice).expect_err("id repetido");
        assert!(problems.iter().any(|p| p.contains("já é de outra tarefa")));
    }

    #[test]
    fn a_circular_dependency_is_refused() {
        let text = r#"
[[task]]
id = "a"
profile = "X"
needs = ["c"]
prompt = "a"

[[task]]
id = "b"
profile = "X"
needs = ["a"]
prompt = "b"

[[task]]
id = "c"
profile = "X"
needs = ["b"]
prompt = "c"

[[task]]
id = "livre"
profile = "X"
prompt = "d"
"#;
        let problems = parse(text).expect_err("ciclo");
        assert_eq!(problems.len(), 1);
        assert!(problems[0].contains("círculo entre as tarefas a, b, c"));
        assert!(!problems[0].contains("livre"));
    }

    #[test]
    fn limits_are_enforced() {
        let task = |n: usize| format!("[[task]]\nid = \"t{n}\"\nprofile = \"X\"\nprompt = \"p\"\n");
        let many: String = (0..=MAX_TASKS).map(task).collect();
        assert!(parse(&many).expect_err("demais")[0].contains("o máximo é"));
        let exact: String = (0..MAX_TASKS).map(task).collect();
        assert_eq!(parse(&exact).expect("no limite").tasks.len(), MAX_TASKS);

        let long = format!(
            "[[task]]\nid = \"a\"\nprofile = \"X\"\nprompt = \"{}\"\n",
            "x".repeat(MAX_PROMPT_BYTES + 1)
        );
        assert!(parse(&long).expect_err("longo")[0].contains("prompt tem mais de"));
        assert!(parse("").expect_err("vazio")[0].contains("nenhuma tarefa"));
        assert!(parse("[[task]").expect_err("toml")[0].contains("não é TOML válido"));
        let huge = "#".repeat(MAX_PLAN_BYTES as usize + 1);
        assert!(parse(&huge).expect_err("enorme")[0].contains("KiB"));
    }

    #[test]
    fn what_the_user_cannot_see_does_not_reach_the_agent() {
        // Largura zero, inversão de direção, etiquetas Unicode e controle.
        let hidden = "Faça\u{200B} isso\u{202E}\u{E0041}\u{E0042}\x1b[31m\x07\r\nlinha 2\tfim";
        assert_eq!(clean_prompt(hidden), "Faça isso[31m\nlinha 2\tfim");
        let text = "[[task]]\nid = \"a\"\nprofile = \"X\u{200B}\"\nprompt = \"\u{200B}\u{200B}\"\n";
        let problems = parse(text).expect_err("invisíveis");
        let all = problems.join("\n");
        assert!(
            all.contains("profile deve ser o nome de um perfil"),
            "{all}"
        );
        assert!(all.contains("prompt está vazio"), "{all}");
    }

    #[test]
    fn a_message_quotes_file_text_in_one_short_line() {
        let text = format!("\"{}\" = 1\n", "k".repeat(200));
        let problems = parse(&text).expect_err("chave longa");
        assert!(problems[0].chars().count() < 140, "{}", problems[0]);
    }
}
