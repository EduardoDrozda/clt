//! Leitura de uma linha de comando: `/nome argumento "outro argumento"`.
//!
//! As palavras são separadas por espaços; aspas simples ou duplas agrupam, e
//! `\` tira o efeito do caractere seguinte. Não há variáveis, curingas nem
//! nenhuma outra expansão: o que foi digitado é o que o comando recebe.

use super::{Availability, Catalog, Command, CommandError, Registry};

/// O que fazer com um texto vindo da área de entrada.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input<'a> {
    /// Um prompt para o agente, como está. Inclui o que começa com um
    /// caminho (`/etc/hosts …`): nomes de comando não têm barra.
    Prompt,
    /// Começa com `//`: é para o agente, sem a primeira barra. É assim que
    /// um comando do próprio agente (`//status`) passa pelo CLT.
    Passthrough(&'a str),
    /// Começa com `/`: é um comando do CLT.
    Command,
}

/// Classifica um texto. Só um texto de **uma linha** pode ser um comando: um
/// bloco colado que por acaso comece com `/` segue para o agente intacto.
pub fn classify(text: &str) -> Input<'_> {
    if text.contains('\n') || !text.starts_with('/') {
        return Input::Prompt;
    }
    if text.starts_with("//") {
        return Input::Passthrough(&text[1..]);
    }
    let first = text.split_whitespace().next().unwrap_or(text);
    if first[1..].contains('/') {
        Input::Prompt
    } else {
        Input::Command
    }
}

/// Uma palavra da linha, já sem aspas e barras de escape.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub text: String,
    /// Onde a palavra começa e termina na linha, em bytes, aspas incluídas.
    pub start: usize,
    pub end: usize,
    /// A palavra abriu aspas e a linha acabou antes de fechá-las.
    pub open: bool,
}

/// Divide a linha em palavras.
pub fn tokenize(line: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    // Palavra em construção: início, texto e a aspa aberta, se houver.
    let mut current: Option<(usize, String, Option<char>)> = None;
    let mut chars = line.char_indices().peekable();
    while let Some((index, ch)) = chars.next() {
        match &mut current {
            None if ch.is_whitespace() => {}
            None => {
                let mut word = (index, String::new(), None);
                match ch {
                    '"' | '\'' => word.2 = Some(ch),
                    '\\' => match chars.next() {
                        Some((_, escaped)) => word.1.push(escaped),
                        None => word.1.push('\\'),
                    },
                    other => word.1.push(other),
                }
                current = Some(word);
            }
            Some((start, text, quote)) => match (*quote, ch) {
                (Some(open), _) if ch == open => *quote = None,
                // Entre aspas duplas a barra só vale diante de `"` e de `\`;
                // entre aspas simples, nada é especial.
                (Some('"'), '\\') => match chars.peek() {
                    Some((_, next @ ('"' | '\\'))) => {
                        text.push(*next);
                        chars.next();
                    }
                    _ => text.push('\\'),
                },
                (Some(_), other) => text.push(other),
                (None, '"' | '\'') => *quote = Some(ch),
                (None, '\\') => match chars.next() {
                    Some((_, escaped)) => text.push(escaped),
                    None => text.push('\\'),
                },
                (None, other) if other.is_whitespace() => {
                    tokens.push(Token {
                        text: std::mem::take(text),
                        start: *start,
                        end: index,
                        open: false,
                    });
                    current = None;
                }
                (None, other) => text.push(other),
            },
        }
    }
    if let Some((start, text, quote)) = current {
        tokens.push(Token {
            text,
            start,
            end: line.len(),
            open: quote.is_some(),
        });
    }
    tokens
}

/// Escreve um valor de modo que [`tokenize`] o leia de volta como uma
/// palavra só: entre aspas duplas, se tiver espaços ou caracteres especiais.
pub fn quote(value: &str) -> String {
    let plain = !value.is_empty()
        && !value
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '"' | '\'' | '\\'));
    if plain {
        return value.to_string();
    }
    let mut quoted = String::with_capacity(value.len() + 2);
    quoted.push('"');
    for ch in value.chars() {
        if matches!(ch, '"' | '\\') {
            quoted.push('\\');
        }
        quoted.push(ch);
    }
    quoted.push('"');
    quoted
}

/// Um comando pronto para executar: quem é e com quais argumentos.
#[derive(Clone, Debug)]
pub struct Invocation<'r, H> {
    pub command: &'r Command<H>,
    /// O nome como foi digitado (pode ser um apelido), em minúsculas.
    pub typed: String,
    /// Os argumentos, na ordem declarada. Os opcionais omitidos não entram.
    pub args: Vec<String>,
}

/// Lê uma linha: encontra o comando e confere a quantidade de argumentos.
pub fn parse<'r, H>(
    registry: &'r Registry<H>,
    line: &str,
) -> Result<Invocation<'r, H>, CommandError> {
    let line = line.trim();
    if !line.starts_with('/') {
        return Err(CommandError::NotACommand);
    }
    let mut tokens = tokenize(line).into_iter();
    let name = tokens
        .next()
        .map(|token| token.text[1..].to_lowercase())
        .filter(|name| !name.is_empty())
        .ok_or(CommandError::Empty)?;
    let Some(command) = registry.find(&name) else {
        return Err(CommandError::Unknown {
            nearest: registry.nearest(&name),
            name,
        });
    };
    if let Availability::Planned { phase, topic } = command.availability {
        return Err(CommandError::Planned {
            name: command.name,
            phase,
            topic: topic.get(),
        });
    }
    let mut tokens: Vec<Token> = tokens.collect();
    let specs = command.args;
    // Um último argumento literal fica com o resto da linha como ela foi
    // digitada: as aspas e as barras dali em diante são texto, não sintaxe.
    let literal = match specs.last() {
        Some(last) if last.verbatim && tokens.len() >= specs.len() => {
            let rest = line[tokens[specs.len() - 1].start..].trim_end().to_string();
            tokens.truncate(specs.len() - 1);
            Some(rest)
        }
        _ => None,
    };
    if tokens.iter().any(|token| token.open) {
        return Err(CommandError::UnclosedQuote);
    }
    let mut words: Vec<String> = tokens.into_iter().map(|token| token.text).collect();
    words.extend(literal);
    if words.len() > specs.len() {
        match specs.last() {
            // O último argumento fica com o resto da linha.
            Some(last) if last.greedy => {
                let rest = words.split_off(specs.len() - 1).join(" ");
                words.push(rest);
            }
            _ => {
                return Err(CommandError::TooMany {
                    syntax: command.syntax_as(&name),
                });
            }
        }
    }
    if let Some(missing) = specs.iter().skip(words.len()).find(|spec| spec.required) {
        return Err(CommandError::Missing {
            arg: missing.name.get(),
            syntax: command.syntax_as(&name),
        });
    }
    Ok(Invocation {
        command,
        typed: name,
        args: words,
    })
}

/// Confere o que depende do estado: o contexto exigido pelo comando e cada
/// argumento informado, conforme o seu tipo.
pub fn check<H>(invocation: &Invocation<'_, H>, catalog: &dyn Catalog) -> Result<(), CommandError> {
    let command = invocation.command;
    if !catalog.has(command.context)
        && let Some(requirement) = command.context.requirement()
    {
        return Err(CommandError::Context {
            name: command.name,
            requirement: requirement.get(),
        });
    }
    for (spec, value) in command.args.iter().zip(&invocation.args) {
        catalog
            .check(spec.kind, value)
            .map_err(|reason| CommandError::Invalid {
                arg: spec.name.get(),
                reason,
            })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::super::{ArgKind, ArgSpec, Context};
    use super::*;
    use crate::tx;

    fn words(line: &str) -> Vec<String> {
        tokenize(line).into_iter().map(|token| token.text).collect()
    }

    #[test]
    fn only_a_single_line_starting_with_a_slash_is_a_command() {
        assert_eq!(classify("/help"), Input::Command);
        assert_eq!(classify("/"), Input::Command);
        assert_eq!(classify("/create-chat a/b"), Input::Command);
        assert_eq!(classify("/usr"), Input::Command);
        assert_eq!(classify("//status"), Input::Passthrough("/status"));
        assert_eq!(classify("//"), Input::Passthrough("/"));
        assert_eq!(classify("///x"), Input::Passthrough("//x"));
        for prompt in [
            "",
            "olá",
            " /help",
            "veja /etc/hosts",
            "/etc/hosts tem um erro",
            "/home/",
            "/help\nsegunda linha",
            "// comentário\ncódigo colado",
        ] {
            assert_eq!(classify(prompt), Input::Prompt, "{prompt:?}");
        }
    }

    #[test]
    fn a_verbatim_argument_keeps_the_rest_of_the_line_as_typed() {
        const NOTE: &[ArgSpec] = &[
            ArgSpec::optional(tx!("ação", "ação"), ArgKind::Text, tx!("", "")),
            ArgSpec::optional(tx!("texto", "texto"), ArgKind::Text, tx!("", "")).verbatim(),
        ];
        let mut registry = Registry::new();
        registry
            .register(command("note", &[], NOTE, Context::Any))
            .unwrap();
        let args = |line: &str| parse(&registry, line).map(|invocation| invocation.args);
        // Aspas, barras e apóstrofos são do texto, não da linha de comando.
        for (line, text) in [
            (
                r#"/note add disse "nao use" o endpoint"#,
                r#"disse "nao use" o endpoint"#,
            ),
            (
                r"/note add \d{3}\.\d{3} em C:\temp\build",
                r"\d{3}\.\d{3} em C:\temp\build",
            ),
            (
                "/note add don't deploy on fridays",
                "don't deploy on fridays",
            ),
            ("/note add it's Bob's rule  ", "it's Bob's rule"),
            (r#"/note add "entre aspas""#, r#""entre aspas""#),
            ("/note add   dois   espaços", "dois   espaços"),
        ] {
            assert_eq!(args(line).unwrap(), ["add", text], "{line}");
        }
        // Os argumentos antes dele seguem a regra de sempre.
        assert_eq!(args(r#"/note "add" x"#).unwrap(), ["add", "x"]);
        assert!(matches!(
            args(r#"/note "add x"#),
            Err(CommandError::UnclosedQuote)
        ));
        assert_eq!(args("/note add").unwrap(), ["add"]);
        assert!(args("/note").unwrap().is_empty());
    }

    #[test]
    fn words_are_split_like_a_shell_would_without_expansions() {
        assert_eq!(words("/create-chat Login"), ["/create-chat", "Login"]);
        assert_eq!(words("  /a   b\tc  "), ["/a", "b", "c"]);
        assert_eq!(
            words(r#"/create-chat "Melhorias no engagement""#),
            ["/create-chat", "Melhorias no engagement"]
        );
        assert_eq!(
            words("/x 'aspas simples' fim"),
            ["/x", "aspas simples", "fim"]
        );
        // Aspas coladas a texto fazem parte da mesma palavra.
        assert_eq!(words(r#"/x ab"c d"e"#), ["/x", "abc de"]);
        // Barras de escape.
        assert_eq!(
            words(r"/x Melhorias\ no\ login"),
            ["/x", "Melhorias no login"]
        );
        assert_eq!(
            words(r#"/x "diz \"oi\" e \\ fim""#),
            ["/x", r#"diz "oi" e \ fim"#]
        );
        assert_eq!(words(r"/x 'sem \escape'"), ["/x", r"sem \escape"]);
        assert_eq!(words(r#"/x "barra \n fica""#), ["/x", r"barra \n fica"]);
        assert_eq!(words(r"/x fim\"), ["/x", r"fim\"]);
        // Uma palavra vazia entre aspas é uma palavra.
        assert_eq!(words(r#"/model """#), ["/model", ""]);
        // Nada é expandido.
        assert_eq!(
            words("/x $HOME ~ * `ls`"),
            ["/x", "$HOME", "~", "*", "`ls`"]
        );
        assert!(tokenize("").is_empty());
        assert!(tokenize("   ").is_empty());
    }

    #[test]
    fn tokens_know_where_they_are_and_whether_a_quote_is_open() {
        let line = r#"/add-agent "Codex Ba"#;
        let tokens = tokenize(line);
        assert_eq!(tokens.len(), 2);
        assert_eq!(&line[tokens[0].start..tokens[0].end], "/add-agent");
        assert_eq!(&line[tokens[1].start..tokens[1].end], "\"Codex Ba");
        assert_eq!(tokens[1].text, "Codex Ba");
        assert!(tokens[1].open && !tokens[0].open);

        let line = "/x 'fechada' é";
        let tokens = tokenize(line);
        assert!(tokens.iter().all(|token| !token.open));
        assert_eq!(&line[tokens[1].start..tokens[1].end], "'fechada'");
        assert_eq!(&line[tokens[2].start..tokens[2].end], "é");
        assert_eq!(tokens[2].end, line.len());
    }

    #[test]
    fn quoting_round_trips_through_the_tokenizer() {
        for value in [
            "Codex",
            "Codex Backend Developer",
            "",
            "com \"aspas\"",
            "barra\\invertida",
            "apóstrofo d'água",
            "  espaços  nas  pontas  ",
            "ação-única",
        ] {
            let line = format!("/x {}", quote(value));
            assert_eq!(words(&line), ["/x", value], "{line}");
        }
        assert_eq!(quote("Codex"), "Codex");
        assert_eq!(quote("Codex Backend"), "\"Codex Backend\"");
        assert_eq!(quote(""), "\"\"");
    }

    #[test]
    fn a_line_becomes_a_command_and_its_arguments() {
        let registry = registry();
        let parsed = |line: &str| {
            parse(&registry, line).map(|invocation| (invocation.command.name, invocation.args))
        };
        assert_eq!(parsed("/help"), Ok(("help", vec![])));
        assert_eq!(parsed("  /HELP  "), Ok(("help", vec![])));
        assert_eq!(
            parsed("/remove-chat 3"),
            Ok(("remove-chat", vec!["3".to_string()]))
        );
        assert_eq!(parsed("/remove-chat"), Ok(("remove-chat", vec![])));
        // Com ou sem aspas, o último argumento fica com o resto da linha.
        for line in [
            r#"/create-chat "Melhorias no engagement""#,
            "/create-chat Melhorias no engagement",
            "/create-chat   Melhorias   no   engagement  ",
            "/meeting Melhorias no engagement",
        ] {
            assert_eq!(
                parsed(line),
                Ok(("create-chat", vec!["Melhorias no engagement".to_string()])),
                "{line}"
            );
        }
        assert_eq!(
            parsed("/tune 2 high"),
            Ok(("tune", vec!["2".to_string(), "high".to_string()]))
        );
        assert_eq!(parsed("/tune 2"), Ok(("tune", vec!["2".to_string()])));
        // O apelido digitado é lembrado, para as mensagens.
        assert_eq!(parse(&registry, "/Hire Codex").unwrap().typed, "hire");
    }

    #[test]
    fn a_line_that_cannot_run_says_why() {
        let registry = registry();
        let error = |line: &str| parse(&registry, line).map(|_| ()).unwrap_err();
        assert_eq!(error("help"), CommandError::NotACommand);
        assert_eq!(error(""), CommandError::NotACommand);
        assert_eq!(error("/"), CommandError::Empty);
        assert_eq!(error("/ help"), CommandError::Empty);
        assert_eq!(
            error("/hlep"),
            CommandError::Unknown {
                name: "hlep".to_string(),
                nearest: vec!["help"]
            }
        );
        assert_eq!(
            error("/etc/hosts tem um erro"),
            CommandError::Unknown {
                name: "etc/hosts".to_string(),
                nearest: Vec::new()
            }
        );
        assert_eq!(
            error("/payroll"),
            CommandError::Planned {
                name: "usage",
                phase: 7,
                topic: "modelos e consumo"
            }
        );
        assert_eq!(error("/create-chat \"sem fim"), CommandError::UnclosedQuote);
        assert_eq!(
            error("/hire"),
            CommandError::Missing {
                arg: "perfil",
                syntax: "/hire <perfil>".to_string()
            }
        );
        assert_eq!(
            error("/help agora"),
            CommandError::TooMany {
                syntax: "/help".to_string()
            }
        );
        assert_eq!(
            error("/tune 1 high demais"),
            CommandError::TooMany {
                syntax: "/tune <aba> [nível]".to_string()
            }
        );
    }

    #[test]
    fn context_and_argument_values_are_checked_against_the_state() {
        let registry = registry();
        let checked = |line: &str| {
            let invocation = parse(&registry, line).expect("linha válida");
            check(&invocation, &Fixed)
        };
        assert_eq!(checked("/remove-chat 12"), Ok(()));
        assert_eq!(checked("/remove-chat"), Ok(()));
        assert_eq!(checked("/add-agent codex backend developer"), Ok(()));
        assert_eq!(
            checked("/remove-chat 7"),
            Err(CommandError::Invalid {
                arg: "número",
                reason: "não existe: 7".to_string()
            })
        );
        assert_eq!(
            checked("/add-agent Gemini"),
            Err(CommandError::Invalid {
                arg: "perfil",
                reason: "não existe: Gemini".to_string()
            })
        );

        // Sem o contexto, o comando não chega a conferir os argumentos.
        struct Nothing;
        impl Catalog for Nothing {
            fn has(&self, context: Context) -> bool {
                context == Context::Any
            }
            fn candidates(&self, _: ArgKind) -> Vec<Candidate> {
                Vec::new()
            }
            fn check(&self, _: ArgKind, _: &str) -> Result<(), String> {
                Ok(())
            }
        }
        use super::super::{ArgKind, Candidate, Context};
        let invocation = parse(&registry, "/add-agent Codex").unwrap();
        assert_eq!(
            check(&invocation, &Nothing),
            Err(CommandError::Context {
                name: "add-agent",
                requirement: "requer um chat selecionado"
            })
        );
        let invocation = parse(&registry, "/help").unwrap();
        assert_eq!(check(&invocation, &Nothing), Ok(()));
    }
}
