//! Autocompletar de uma linha de comando.
//!
//! Dada a linha e a posição do cursor, diz o que pode vir ali: nomes de
//! comandos enquanto o nome é digitado, e depois os valores que existem para
//! o argumento da vez (chats, perfis, níveis de esforço…). Também diz em que
//! ponto da linha o usuário está, para a ajuda acompanhar.

use super::parser::{Token, quote, tokenize};
use super::{ArgKind, ArgSpec, Catalog, Command, Registry};

/// Uma opção oferecida para o trecho em edição.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    /// O que é mostrado: `/create-chat`, `Codex Revisor`, `12`.
    pub label: String,
    /// O que identifica a opção: a descrição do comando, o nome do chat.
    pub detail: String,
    /// O texto que entra na linha, já com aspas se precisar.
    pub insert: String,
    /// A opção existe mas não pode ser usada agora (falta contexto, ou o
    /// comando é de uma fase futura).
    pub muted: bool,
}

/// Em que ponto da linha o cursor está.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// No nome do comando.
    Name,
    /// Em um argumento de um comando conhecido.
    Argument {
        command: &'static str,
        spec: ArgSpec,
    },
    /// Depois do último argumento, ou em um comando desconhecido.
    Beyond,
}

/// O resultado do autocompletar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Completion {
    /// Trecho da linha (em bytes) que uma opção aceita substitui.
    pub start: usize,
    pub end: usize,
    pub items: Vec<Suggestion>,
    pub stage: Stage,
    /// O que já foi digitado desse trecho, até o cursor: o nome do comando
    /// (sem a barra, em minúsculas) ou o texto do argumento.
    pub typed: String,
}

impl Completion {
    fn nothing(at: usize) -> Self {
        Self {
            start: at,
            end: at,
            items: Vec::new(),
            stage: Stage::Beyond,
            typed: String::new(),
        }
    }
}

/// O que pode ser completado em `line` com o cursor em `cursor` (em bytes).
pub fn complete<H>(
    registry: &Registry<H>,
    catalog: &dyn Catalog,
    line: &str,
    cursor: usize,
) -> Completion {
    let mut cursor = cursor.min(line.len());
    while !line.is_char_boundary(cursor) {
        cursor -= 1;
    }
    if !line.starts_with('/') {
        return Completion::nothing(cursor);
    }
    let tokens = tokenize(line);
    // A palavra sob o cursor: a que o contém, ou uma nova, vazia, se ele
    // está em um espaço.
    let position = tokens
        .iter()
        .position(|token| token.start <= cursor && cursor <= token.end);
    let index =
        position.unwrap_or_else(|| tokens.iter().take_while(|token| token.end < cursor).count());

    if index == 0 {
        let end = tokens.first().map_or(cursor, |token| token.end);
        let typed = line[1..cursor.max(1)].to_lowercase();
        let mut items = names(registry, catalog, &typed);
        // Com o nome inteiro escrito, as opções do comando já aparecem
        // abaixo dele, sem precisar do espaço.
        if cursor == end {
            add_options(registry, catalog, &typed, &mut items);
        }
        return Completion {
            start: 0,
            end,
            items,
            stage: Stage::Name,
            typed,
        };
    }

    let Some(command) = tokens
        .first()
        .and_then(|token| registry.find(&token.text[1..]))
    else {
        return Completion::nothing(cursor);
    };
    // O último argumento, quando fica com o resto da linha, recebe todas as
    // palavras a partir da posição dele.
    let specs = command.args;
    let slot = match specs.last() {
        Some(last) if last.greedy => (index - 1).min(specs.len() - 1),
        _ => index - 1,
    };
    let Some(spec) = specs.get(slot) else {
        return Completion::nothing(cursor);
    };
    let (start, end, typed) = span(line, &tokens, slot + 1, spec.greedy, cursor);
    Completion {
        start,
        end,
        items: {
            let previous: Vec<&str> = tokens[1..=slot.min(tokens.len() - 1)]
                .iter()
                .map(|token| token.text.as_str())
                .collect();
            let mut items = values(catalog, spec, &previous, &typed);
            // Com um valor inteiro escrito, o nível seguinte já aparece.
            if cursor == end
                && let Some(next) = specs.get(slot + 1)
                && matches!(next.kind, ArgKind::SettingValue | ArgKind::Effort)
                && let Some(at) = items.iter().position(|item| item.insert == typed)
            {
                let options = values(catalog, next, &[&typed], "");
                let options = options.into_iter().map(|option| {
                    let insert = format!("{typed} {}", option.insert);
                    Suggestion {
                        label: insert.clone(),
                        insert,
                        ..option
                    }
                });
                items.splice(at + 1..at + 1, options);
            }
            items
        },
        stage: Stage::Argument {
            command: command.name,
            spec: *spec,
        },
        typed,
    }
}

/// O nome do comando escrito em `line`, inteiro e em minúsculas, sem a
/// barra — esteja o cursor onde estiver. `None` se a linha não é um comando.
pub fn command_word(line: &str) -> Option<String> {
    if !line.starts_with('/') {
        return None;
    }
    let first = tokenize(line).into_iter().next()?;
    Some(first.text[1..].to_lowercase())
}

/// O trecho que pertence ao argumento que começa na palavra `first`: onde
/// começa, onde termina e o que já foi digitado dele até o cursor. Um
/// argumento comum é uma palavra só; o que fica com o resto da linha
/// (`greedy`) vai até a última palavra dela, e aceitar uma opção o troca por
/// inteiro.
fn span(
    line: &str,
    tokens: &[Token],
    first: usize,
    greedy: bool,
    cursor: usize,
) -> (usize, usize, String) {
    let Some(first_token) = tokens.get(first) else {
        return (cursor, cursor, String::new());
    };
    if first_token.start > cursor {
        return (cursor, cursor, String::new());
    }
    let last = if greedy { tokens.len() - 1 } else { first };
    let end = tokens[last].end.max(cursor);
    // O texto digitado: as palavras do argumento, sem aspas, até o cursor.
    let mut typed: Vec<String> = Vec::new();
    // O cursor está em uma palavra (dentro dela ou encostado no fim).
    let mut on_word = false;
    for token in &tokens[first..=last] {
        if token.end <= cursor {
            typed.push(token.text.clone());
            on_word = token.end == cursor;
        } else if token.start < cursor {
            // O cursor está no meio desta palavra: vale o que há antes dele.
            let partial = tokenize(&line[token.start..cursor]);
            typed.push(partial.into_iter().map(|t| t.text).collect());
            on_word = true;
        }
    }
    let mut typed = typed.join(" ");
    // Um espaço digitado depois da última palavra faz parte do que se busca
    // ("Codex " não completa "Codex" de novo, e sim "Codex Backend").
    if !on_word && !typed.is_empty() {
        typed.push(' ');
    }
    (first_token.start, end, typed)
}

/// Comandos cujo nome (ou apelido) combina com o que foi digitado: primeiro
/// os que começam assim, depois os que apenas contêm o texto.
fn names<H>(registry: &Registry<H>, catalog: &dyn Catalog, typed: &str) -> Vec<Suggestion> {
    let suggestion = |command: &Command<H>, name: &str| {
        let planned = match command.availability {
            super::Availability::Planned { phase, .. } => {
                Some(crate::trf!("Phase {phase}", "Fase {phase}"))
            }
            super::Availability::Ready => None,
        };
        let mut detail = command.summary.to_string();
        if name != command.name {
            detail = format!("= /{} · {detail}", command.name);
        } else if !command.aliases.is_empty() {
            let aliases: Vec<String> = command.aliases.iter().map(|a| format!("/{a}")).collect();
            detail = format!("{detail} · {}", aliases.join(" "));
        }
        if let Some(phase) = &planned {
            detail = format!("{phase} · {detail}");
        }
        Suggestion {
            label: command.syntax_as(name),
            detail,
            insert: format!("/{name}"),
            muted: planned.is_some() || !catalog.has(command.context),
        }
    };
    let mut starting = Vec::new();
    let mut containing = Vec::new();
    for command in registry.iter() {
        if command.name.starts_with(typed) {
            starting.push(suggestion(command, command.name));
            continue;
        }
        // Um apelido só aparece quando é ele que está sendo digitado.
        if !typed.is_empty()
            && let Some(alias) = command.aliases.iter().find(|a| a.starts_with(typed))
        {
            starting.push(suggestion(command, alias));
        } else if !typed.is_empty() && command.name.contains(typed) {
            containing.push(suggestion(command, command.name));
        }
    }
    starting.extend(containing);
    starting
}

/// Valores que existem para o argumento e combinam com o que foi digitado,
/// sem distinguir maiúsculas.
fn values(
    catalog: &dyn Catalog,
    spec: &ArgSpec,
    previous: &[&str],
    typed: &str,
) -> Vec<Suggestion> {
    let typed = typed.to_lowercase();
    let mut starting = Vec::new();
    let mut containing = Vec::new();
    for candidate in catalog.candidates_after(spec.kind, previous) {
        let value = candidate.value.to_lowercase();
        let item = Suggestion {
            label: candidate.value.clone(),
            detail: candidate.detail,
            insert: quote(&candidate.value),
            muted: false,
        };
        if value.starts_with(&typed) {
            starting.push(item);
        } else if value.contains(&typed) {
            containing.push(item);
        }
    }
    starting.extend(containing);
    starting
}

/// Põe, logo depois do comando `name`, uma linha para cada valor do
/// primeiro argumento dele. Um argumento de texto livre não tem o que listar,
/// e listar os comandos dentro de `/help` só repetiria a biblioteca.
fn add_options<H>(
    registry: &Registry<H>,
    catalog: &dyn Catalog,
    name: &str,
    items: &mut Vec<Suggestion>,
) {
    let Some(command) = registry.find(name).filter(|command| command.name == name) else {
        return;
    };
    let Some(spec) = command
        .args
        .first()
        .filter(|spec| !matches!(spec.kind, ArgKind::Text | ArgKind::Command))
    else {
        return;
    };
    let line = format!("/{name}");
    let Some(at) = items.iter().position(|item| item.insert == line) else {
        return;
    };
    let muted = items[at].muted;
    let options: Vec<Suggestion> = values(catalog, spec, &[], "")
        .into_iter()
        .map(|option| {
            let text = format!("{line} {}", option.insert);
            Suggestion {
                label: text.clone(),
                detail: option.detail,
                insert: text,
                muted,
            }
        })
        .collect();
    items.splice(at + 1..at + 1, options);
}

/// A linha depois de aceitar uma opção, e onde o cursor fica. Um espaço
/// segue a opção, para o próximo argumento.
pub fn apply(line: &str, completion: &Completion, item: &Suggestion) -> (String, usize) {
    let (start, end) = (
        completion.start.min(line.len()),
        completion.end.min(line.len()),
    );
    let rest = line[end..].trim_start();
    let mut text = String::with_capacity(line.len() + item.insert.len() + 1);
    text.push_str(&line[..start]);
    text.push_str(&item.insert);
    text.push(' ');
    let cursor = text.len();
    text.push_str(rest);
    (text, cursor)
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::super::{Candidate, Context};
    use super::*;

    fn at_end(line: &str) -> Completion {
        complete(&registry(), &Fixed, line, line.len())
    }

    fn labels(completion: &Completion) -> Vec<&str> {
        completion
            .items
            .iter()
            .map(|item| item.label.as_str())
            .collect()
    }

    #[test]
    fn a_bare_slash_lists_the_whole_library_in_order() {
        let completion = at_end("/");
        assert_eq!(completion.stage, Stage::Name);
        assert_eq!(
            labels(&completion),
            [
                "/help",
                "/create-chat [nome]",
                "/remove-chat [número]",
                "/add-agent <perfil>",
                "/tune <aba> [nível]",
                "/usage"
            ]
        );
        // Os apelidos aparecem ao lado do comando, não como itens à parte.
        assert_eq!(completion.items[1].detail, "faz algo · /meeting");
        // O que é de uma fase futura vem marcado e apagado.
        let usage = completion.items.last().unwrap();
        assert_eq!(usage.detail, "Fase 7 · faz algo · /payroll");
        assert!(usage.muted);
        assert!(completion.items[..5].iter().all(|item| !item.muted));
    }

    #[test]
    fn typing_narrows_the_names_prefix_first() {
        assert_eq!(
            labels(&at_end("/re")),
            ["/remove-chat [número]", "/create-chat [nome]"]
        );
        assert_eq!(
            labels(&at_end("/CH")),
            ["/create-chat [nome]", "/remove-chat [número]"]
        );
        assert_eq!(
            labels(&at_end("/chat")),
            ["/create-chat [nome]", "/remove-chat [número]"]
        );
        assert!(at_end("/xyz").items.is_empty());
        // Um apelido digitado aparece como ele mesmo, dizendo de quem é.
        let completion = at_end("/hi");
        assert_eq!(labels(&completion), ["/hire <perfil>"]);
        assert_eq!(completion.items[0].detail, "= /add-agent · faz algo");
        assert_eq!(completion.items[0].insert, "/hire");
        // O trecho substituído é o nome inteiro, mesmo com o cursor no meio.
        let line = "/remove-chat 3";
        let completion = complete(&registry(), &Fixed, line, 3);
        assert_eq!((completion.start, completion.end), (0, 12));
        assert_eq!(completion.stage, Stage::Name);
    }

    #[test]
    fn commands_out_of_context_are_muted_not_hidden() {
        struct OnlySession;
        impl Catalog for OnlySession {
            fn has(&self, context: Context) -> bool {
                matches!(context, Context::Any | Context::Session)
            }
            fn candidates(&self, _: ArgKind) -> Vec<Candidate> {
                Vec::new()
            }
            fn check(&self, _: ArgKind, _: &str) -> Result<(), String> {
                Ok(())
            }
        }
        let completion = complete(&registry(), &OnlySession, "/", 1);
        let muted: Vec<&str> = completion
            .items
            .iter()
            .filter(|item| item.muted)
            .map(|item| item.label.as_str())
            .collect();
        assert_eq!(
            muted,
            ["/add-agent <perfil>", "/tune <aba> [nível]", "/usage"]
        );
    }

    #[test]
    fn arguments_complete_with_what_exists() {
        let completion = at_end("/remove-chat ");
        assert!(matches!(
            completion.stage,
            Stage::Argument {
                command: "remove-chat",
                ..
            }
        ));
        assert_eq!(labels(&completion), ["1", "12"]);
        assert_eq!(completion.items[1].detail, "Login");
        assert_eq!((completion.start, completion.end), (13, 13));

        let completion = at_end("/remove-chat 12");
        assert_eq!(labels(&completion), ["12"]);
        assert_eq!((completion.start, completion.end), (13, 15));

        // Perfis: sem distinguir maiúsculas, e com aspas ao inserir.
        let completion = at_end("/add-agent co");
        assert_eq!(labels(&completion), ["Codex", "Codex Backend Developer"]);
        assert_eq!(completion.items[0].insert, "Codex");
        assert_eq!(completion.items[1].insert, "\"Codex Backend Developer\"");
        // O que contém o texto, sem começar por ele, também serve.
        assert_eq!(
            labels(&at_end("/add-agent back")),
            ["Codex Backend Developer"]
        );
        assert_eq!(labels(&at_end("/remove-chat 2")), ["12"]);
        // Pelo apelido do comando, igual.
        assert_eq!(labels(&at_end("/hire cl")), ["Claude"]);
    }

    #[test]
    fn a_greedy_argument_completes_across_words_and_quotes() {
        // Várias palavras sem aspas pertencem ao mesmo argumento.
        let line = "/add-agent Codex Ba";
        let completion = at_end(line);
        assert_eq!(labels(&completion), ["Codex Backend Developer"]);
        assert_eq!(&line[completion.start..completion.end], "Codex Ba");
        // Um espaço depois de "Codex" já descarta o perfil "Codex".
        assert_eq!(
            labels(&at_end("/add-agent Codex ")),
            ["Codex Backend Developer"]
        );
        // Com aspas abertas.
        let line = "/add-agent \"Codex Ba";
        let completion = at_end(line);
        assert_eq!(labels(&completion), ["Codex Backend Developer"]);
        assert_eq!(&line[completion.start..completion.end], "\"Codex Ba");
        // Aceitar substitui o trecho inteiro e deixa um espaço depois.
        let (text, cursor) = apply(line, &completion, &completion.items[0]);
        assert_eq!(text, "/add-agent \"Codex Backend Developer\" ");
        assert_eq!(cursor, text.len());
    }

    #[test]
    fn a_greedy_argument_is_one_piece_wherever_the_cursor_is() {
        // Duas palavras e um espaço: o que se busca são as duas, não só a
        // primeira.
        let line = "/add-agent Codex Backend ";
        let completion = at_end(line);
        assert_eq!(completion.typed, "Codex Backend ");
        assert_eq!(labels(&completion), ["Codex Backend Developer"]);
        assert_eq!(&line[completion.start..completion.end], "Codex Backend ");
        // Três palavras, com o cursor no fim da segunda.
        let line = "/add-agent Codex Backend Developer";
        let cursor = "/add-agent Codex Backend".len();
        let completion = complete(&registry(), &Fixed, line, cursor);
        assert_eq!(completion.typed, "Codex Backend");
        assert_eq!(
            &line[completion.start..completion.end],
            "Codex Backend Developer"
        );
        // Com o cursor no meio da primeira palavra, o que há depois continua
        // sendo do mesmo argumento: aceitar troca tudo, sem deixar sobras.
        let line = "/add-agent Codex Backend";
        let completion = complete(&registry(), &Fixed, line, "/add-agent Cod".len());
        assert_eq!(completion.typed, "Cod");
        assert_eq!(&line[completion.start..completion.end], "Codex Backend");
        let backend = &completion.items[1];
        assert_eq!(backend.label, "Codex Backend Developer");
        let (text, _) = apply(line, &completion, backend);
        assert_eq!(text, "/add-agent \"Codex Backend Developer\" ");
        // Em um espaço entre duas palavras: vale o que há antes dele.
        let completion = complete(&registry(), &Fixed, "/add-agent Codex  Backend", 17);
        assert_eq!(completion.typed, "Codex ");
        assert_eq!(completion.end, "/add-agent Codex  Backend".len());
        // Um argumento comum continua sendo uma palavra só.
        let line = "/tune 1 high";
        let completion = complete(&registry(), &Fixed, line, 6);
        assert_eq!(&line[completion.start..completion.end], "1");
        assert_eq!(completion.typed, "");
    }

    #[test]
    fn the_command_word_is_the_whole_name_whatever_the_cursor() {
        assert_eq!(
            command_word("/Remove-Chat 3").as_deref(),
            Some("remove-chat")
        );
        assert_eq!(command_word("/").as_deref(), Some(""));
        assert_eq!(command_word("/he").as_deref(), Some("he"));
        assert_eq!(command_word("olá"), None);
        assert_eq!(command_word(""), None);
    }

    #[test]
    fn each_position_gets_its_own_kind_of_value() {
        let completion = at_end("/tune 1 ");
        let Stage::Argument { command, spec } = completion.stage else {
            panic!("esperava um argumento: {completion:?}");
        };
        assert_eq!((command, spec.name.get()), ("tune", "nível"));
        assert_eq!(labels(&completion), ["low", "high"]);
        assert_eq!(labels(&at_end("/tune 1 h")), ["high"]);
        // Além do último argumento não há o que completar.
        let beyond = at_end("/tune 1 high ");
        assert_eq!(beyond.stage, Stage::Beyond);
        assert!(beyond.items.is_empty());
        // Nem em um comando sem argumentos, ou desconhecido.
        assert_eq!(at_end("/help ").stage, Stage::Beyond);
        assert_eq!(at_end("/nada x").stage, Stage::Beyond);
        // Um texto que não é comando não completa nada.
        assert!(at_end("olá").items.is_empty());
        assert!(at_end("").items.is_empty());
    }

    #[test]
    fn the_cursor_position_decides_what_is_completed() {
        let line = "/tune 1 high";
        // No primeiro argumento, mesmo havendo outro depois.
        let completion = complete(&registry(), &Fixed, line, 7);
        let Stage::Argument { spec, .. } = completion.stage else {
            panic!("esperava um argumento");
        };
        assert_eq!(spec.name.get(), "aba");
        assert_eq!(&line[completion.start..completion.end], "1");
        // Um cursor além do fim é tratado como no fim.
        let completion = complete(&registry(), &Fixed, line, 999);
        assert_eq!(&line[completion.start..completion.end], "high");
        assert_eq!(completion.typed, "high");
        // E um que caia no meio de um caractere recua para o início dele.
        let line = "/create-chat ação";
        let middle = line.find('ç').unwrap() + 1;
        assert_eq!(complete(&registry(), &Fixed, line, middle).typed, "a");
        assert_eq!(complete(&registry(), &Fixed, "/RE", 3).typed, "re");
    }

    #[test]
    fn accepting_a_name_keeps_the_arguments_already_typed() {
        let line = "/rem 12";
        let completion = complete(&registry(), &Fixed, line, 4);
        let (text, cursor) = apply(line, &completion, &completion.items[0]);
        assert_eq!(text, "/remove-chat 12");
        assert_eq!(cursor, "/remove-chat ".len());
        // Sem nada depois, sobra o espaço para o argumento.
        let completion = at_end("/he");
        let (text, cursor) = apply("/he", &completion, &completion.items[0]);
        assert_eq!((text.as_str(), cursor), ("/help ", 6));
    }
}
