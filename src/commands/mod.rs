//! Biblioteca de comandos (`/comando`).
//!
//! Aqui fica só o mecanismo: a descrição de um comando, o registro, a leitura
//! de uma linha digitada ([`parser`]) e o autocompletar ([`complete`]). O
//! módulo não conhece a aplicação nem a interface. Os comandos de fato, com o
//! que fazem, são registrados por `app::commands`; o que depende do estado —
//! quais chats existem, quais perfis, o que está selecionado — chega pelo
//! trait [`Catalog`].
//!
//! Um comando novo é uma entrada a mais no registro: nome, descrição,
//! argumentos, contexto, função que o executa e, se quiser, apelidos. A
//! sintaxe exibida, a validação de quantidade e de tipo dos argumentos, o
//! autocompletar e a ajuda saem dessa descrição.

pub mod complete;
pub mod parser;

use std::collections::HashMap;
use std::fmt;

use crate::i18n::Text;

/// O tipo de um argumento: decide como ele é conferido e completado.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ArgKind {
    /// Texto livre, como um nome.
    Text,
    /// Uma sessão, pelo nome.
    Session,
    /// Um chat, pelo número.
    Chat,
    /// Um perfil de agente, pelo nome.
    Profile,
    /// Uma role, pelo nome.
    Role,
    /// Uma role a dar a um agente, ou nenhuma.
    RoleChoice,
    /// Uma aba do chat selecionado, pela posição (1, 2, …).
    Tab,
    /// Um nome de modelo.
    Model,
    /// Um nível de esforço.
    Effort,
    /// Um modo de trabalho de uma conversa do chat.
    Mode,
    /// O nome de um comando.
    Command,
    /// Uma configuração do CLT, pelo nome (`terminal.scrollback`).
    Setting,
    /// Um valor da configuração escrita antes dele.
    SettingValue,
    /// O que fazer com a memória do projeto (`init`, `search`, …).
    MemoryAction,
    /// O que fazer com o plano de equipe do chat (`init`, `run`, …).
    TeamAction,
    /// O perfil que abre sozinho ao escrever num chat, ou nenhum.
    DefaultAgent,
    /// O que `/copy` leva: o último bloco (sem nada), tudo ou um número.
    Copy,
}

/// Um argumento de um comando.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArgSpec {
    /// Como o argumento aparece na sintaxe (`nome`, `número`).
    pub name: Text,
    pub kind: ArgKind,
    pub required: bool,
    /// Fica com tudo o que sobrar na linha: `/create-chat Melhorias no login`
    /// vale o mesmo que com aspas. Só o último argumento pode ser assim.
    pub greedy: bool,
    /// Só com `greedy`: o resto da linha vai como foi digitado, com as
    /// aspas, as barras e os apóstrofos. É para texto livre — uma nota —, em
    /// que `don't` não é uma aspa aberta.
    pub verbatim: bool,
    /// O que o argumento é e o que acontece sem ele.
    pub help: Text,
}

impl ArgSpec {
    pub const fn optional(name: Text, kind: ArgKind, help: Text) -> Self {
        Self {
            name,
            kind,
            required: false,
            greedy: false,
            verbatim: false,
            help,
        }
    }

    pub const fn required(name: Text, kind: ArgKind, help: Text) -> Self {
        Self {
            name,
            kind,
            required: true,
            greedy: false,
            verbatim: false,
            help,
        }
    }

    /// O mesmo argumento, ficando com o resto da linha.
    pub const fn greedy(mut self) -> Self {
        self.greedy = true;
        self
    }

    /// O mesmo argumento, ficando com o resto da linha como foi digitado.
    pub const fn verbatim(mut self) -> Self {
        self.greedy = true;
        self.verbatim = true;
        self
    }
}

/// O que precisa estar selecionado para um comando poder ser usado.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Context {
    /// Vale em qualquer situação.
    Any,
    /// Uma sessão (ou um chat dela).
    Session,
    /// Um chat.
    Chat,
    /// Um chat com uma aba aberta.
    Tab,
    /// Um chat cuja aba ativa é de um agente.
    AgentTab,
    /// Um projeto (ou um chat) e agentes bastantes para uma equipe.
    Team,
    /// Como [`Context::AgentTab`], ou um chat sem abas: ali o comando abre
    /// antes o agente da tela inicial.
    Agent,
}

impl Context {
    /// O que falta, em palavras, quando o contexto não está presente.
    pub fn requirement(self) -> Option<Text> {
        match self {
            Context::Any => None,
            Context::Session => Some(crate::tx!(
                "requires a selected session",
                "requer uma sessão selecionada"
            )),
            Context::Chat => Some(crate::tx!(
                "requires a selected chat",
                "requer um chat selecionado"
            )),
            Context::Team => Some(crate::tx!(
                "requires two or more agents with the CLI installed (/create-agent)",
                "requer dois ou mais agentes com o CLI instalado (/create-agent)"
            )),
            Context::Tab => Some(crate::tx!(
                "requires an open tab in the selected chat",
                "requer uma aba aberta no chat selecionado"
            )),
            Context::AgentTab | Context::Agent => Some(crate::tx!(
                "requires the active tab to be an agent's",
                "requer que a aba ativa seja de um agente"
            )),
        }
    }
}

/// Se um comando já pode ser usado.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Availability {
    Ready,
    /// O assunto do comando ainda não existe no CLT: ele é listado, com a
    /// fase em que chega, mas não executa nada.
    Planned {
        phase: u8,
        topic: Text,
    },
}

/// A descrição de um comando. `H` é o que o executa — o registro não sabe
/// nem precisa saber o que é.
#[derive(Clone, Debug)]
pub struct Command<H> {
    /// Nome canônico, sem a barra: `create-chat`.
    pub name: &'static str,
    /// Outros nomes para o mesmo comando.
    pub aliases: &'static [&'static str],
    /// Uma linha: o que o comando faz.
    pub summary: Text,
    /// O que mais vale saber, para a ajuda do comando.
    pub details: &'static [Text],
    pub args: &'static [ArgSpec],
    pub context: Context,
    pub availability: Availability,
    pub handler: H,
}

impl<H> Command<H> {
    /// A sintaxe, como é mostrada: `/remove-chat [número]`.
    pub fn syntax(&self) -> String {
        self.syntax_as(self.name)
    }

    /// A sintaxe com outro nome (um apelido).
    pub fn syntax_as(&self, name: &str) -> String {
        let mut text = format!("/{name}");
        for arg in self.args {
            if arg.required {
                text.push_str(&format!(" <{}>", arg.name));
            } else {
                text.push_str(&format!(" [{}]", arg.name));
            }
        }
        text
    }

    pub fn is_ready(&self) -> bool {
        self.availability == Availability::Ready
    }
}

/// Por que um comando não pôde ser registrado.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RegistryError {
    /// Nomes são minúsculos, começam por letra e só têm letras, dígitos e `-`.
    InvalidName(String),
    /// O nome ou apelido já pertence a outro comando.
    Duplicate(String),
    /// Argumento obrigatório depois de opcional, ou um que fica com o resto
    /// da linha sem ser o último.
    Arguments(&'static str),
}

impl fmt::Display for RegistryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidName(name) => write!(f, "nome de comando inválido: {name:?}"),
            Self::Duplicate(name) => write!(f, "nome de comando repetido: {name}"),
            Self::Arguments(name) => write!(f, "argumentos mal declarados em /{name}"),
        }
    }
}

impl std::error::Error for RegistryError {}

/// O conjunto de comandos conhecidos, na ordem em que foram registrados.
#[derive(Clone, Debug)]
pub struct Registry<H> {
    commands: Vec<Command<H>>,
    /// Nome ou apelido → posição em `commands`.
    names: HashMap<&'static str, usize>,
}

impl<H> Default for Registry<H> {
    fn default() -> Self {
        Self {
            commands: Vec::new(),
            names: HashMap::new(),
        }
    }
}

impl<H> Registry<H> {
    pub fn new() -> Self {
        Self::default()
    }

    /// Acrescenta um comando. Recusa nomes malformados ou já usados e
    /// declarações de argumentos que a leitura da linha não saberia seguir.
    pub fn register(&mut self, command: Command<H>) -> Result<(), RegistryError> {
        let names = || std::iter::once(command.name).chain(command.aliases.iter().copied());
        for name in names() {
            if !valid_name(name) {
                return Err(RegistryError::InvalidName(name.to_string()));
            }
            if self.names.contains_key(name) || names().filter(|other| *other == name).count() > 1 {
                return Err(RegistryError::Duplicate(name.to_string()));
            }
        }
        let mut optional_seen = false;
        for (index, arg) in command.args.iter().enumerate() {
            let last = index + 1 == command.args.len();
            if (arg.required && optional_seen) || (arg.greedy && !last) {
                return Err(RegistryError::Arguments(command.name));
            }
            optional_seen |= !arg.required;
        }
        let index = self.commands.len();
        for name in names() {
            self.names.insert(name, index);
        }
        self.commands.push(command);
        Ok(())
    }

    /// O comando com este nome ou apelido, sem distinguir maiúsculas.
    pub fn find(&self, name: &str) -> Option<&Command<H>> {
        let name = name.to_lowercase();
        self.names
            .get(name.as_str())
            .map(|index| &self.commands[*index])
    }

    /// Os comandos, na ordem de registro.
    pub fn iter(&self) -> impl Iterator<Item = &Command<H>> {
        self.commands.iter()
    }

    pub fn len(&self) -> usize {
        self.commands.len()
    }

    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }

    /// Até três nomes parecidos com `name`, para sugerir diante de um erro
    /// de digitação: os que começam igual e os que diferem em até duas
    /// letras.
    pub fn nearest(&self, name: &str) -> Vec<&'static str> {
        let name = name.to_lowercase();
        if name.is_empty() {
            return Vec::new();
        }
        let mut scored: Vec<(usize, &'static str)> = self
            .names
            .keys()
            .filter_map(|known| {
                let distance = edit_distance(&name, known);
                let close = distance <= 2 && distance < known.chars().count();
                (close || known.starts_with(name.as_str())).then_some((distance, *known))
            })
            .collect();
        scored.sort();
        scored.into_iter().take(3).map(|(_, known)| known).collect()
    }
}

fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|first| first.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Distância de edição (inserir, apagar ou trocar uma letra).
fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut previous = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let substitution = previous + usize::from(ca != *cb);
            previous = row[j + 1];
            row[j + 1] = substitution.min(previous + 1).min(row[j] + 1);
        }
    }
    row[b.len()]
}

/// Um valor possível para um argumento, com o que o identifica na lista.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub value: String,
    pub detail: String,
}

impl Candidate {
    pub fn new(value: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            detail: detail.into(),
        }
    }
}

/// O que os comandos precisam saber do estado da aplicação.
pub trait Catalog {
    /// O contexto está presente agora?
    fn has(&self, context: Context) -> bool;
    /// Valores que existem agora para um tipo de argumento.
    fn candidates(&self, kind: ArgKind) -> Vec<Candidate>;
    /// Os valores que dependem dos argumentos já escritos (`previous`).
    fn candidates_after(&self, kind: ArgKind, _previous: &[&str]) -> Vec<Candidate> {
        self.candidates(kind)
    }
    /// O valor serve para este tipo de argumento? O erro diz por que não.
    fn check(&self, kind: ArgKind, value: &str) -> Result<(), String>;
}

/// Por que uma linha não pôde virar a execução de um comando.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandError {
    /// A linha não começa com `/`.
    NotACommand,
    /// Só a barra, sem nome.
    Empty,
    Unknown {
        name: String,
        nearest: Vec<&'static str>,
    },
    Planned {
        name: &'static str,
        phase: u8,
        topic: &'static str,
    },
    UnclosedQuote,
    Missing {
        arg: &'static str,
        syntax: String,
    },
    TooMany {
        syntax: String,
    },
    Context {
        name: &'static str,
        requirement: &'static str,
    },
    Invalid {
        arg: &'static str,
        reason: String,
    },
}

impl fmt::Display for CommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotACommand => f.write_str(crate::tr!(
                "commands start with /",
                "comandos começam com /"
            )),
            Self::Empty => f.write_str(crate::tr!(
                "type a command name",
                "digite o nome de um comando"
            )),
            Self::Unknown { name, nearest } => {
                f.write_str(&crate::trf!(
                    "unknown command: /{name}",
                    "comando desconhecido: /{name}"
                ))?;
                match nearest.as_slice() {
                    [] => f.write_str(&crate::trf!(
                        " (to send it to the agent: //{name})",
                        " (para enviar ao agente: //{name})"
                    )),
                    names => {
                        let names: Vec<String> = names.iter().map(|n| format!("/{n}")).collect();
                        let names = names.join(", ");
                        f.write_str(&crate::trf!(
                            " — similar: {names} (to the agent: //{name})",
                            " — parecidos: {names} (ao agente: //{name})"
                        ))
                    }
                }
            }
            Self::Planned { name, phase, topic } => f.write_str(&crate::trf!(
                "/{name} doesn't exist yet: it arrives in Phase {phase} ({topic})",
                "/{name} ainda não existe: chega na Fase {phase} ({topic})"
            )),
            Self::UnclosedQuote => f.write_str(crate::tr!("unclosed quotes", "aspas não fechadas")),
            Self::Missing { arg, syntax } => f.write_str(&crate::trf!(
                "missing <{arg}>: {syntax}",
                "falta <{arg}>: {syntax}"
            )),
            Self::TooMany { syntax } => f.write_str(&crate::trf!(
                "too many arguments: {syntax}",
                "argumentos demais: {syntax}"
            )),
            Self::Context { name, requirement } => write!(f, "/{name} {requirement}"),
            Self::Invalid { arg, reason } => write!(f, "{arg}: {reason}"),
        }
    }
}

impl std::error::Error for CommandError {}

#[cfg(test)]
pub(crate) mod testing {
    //! Um registro e um catálogo pequenos, para os testes deste módulo.

    use super::*;
    use crate::tx;

    pub const NAME: &[ArgSpec] = &[ArgSpec::optional(
        tx!("nome", "nome"),
        ArgKind::Text,
        tx!("nome do chat", "nome do chat"),
    )
    .greedy()];
    pub const CHAT: &[ArgSpec] = &[ArgSpec::optional(
        tx!("número", "número"),
        ArgKind::Chat,
        tx!("número do chat", "número do chat"),
    )];
    pub const PROFILE: &[ArgSpec] = &[ArgSpec::required(
        tx!("perfil", "perfil"),
        ArgKind::Profile,
        tx!("nome do perfil", "nome do perfil"),
    )
    .greedy()];
    pub const TWO: &[ArgSpec] = &[
        ArgSpec::required(
            tx!("aba", "aba"),
            ArgKind::Tab,
            tx!("posição da aba", "posição da aba"),
        ),
        ArgSpec::optional(
            tx!("nível", "nível"),
            ArgKind::Effort,
            tx!("nível de esforço", "nível de esforço"),
        ),
    ];

    pub fn command(
        name: &'static str,
        aliases: &'static [&'static str],
        args: &'static [ArgSpec],
        context: Context,
    ) -> Command<u8> {
        Command {
            name,
            aliases,
            summary: tx!("faz algo", "faz algo"),
            details: &[],
            args,
            context,
            availability: Availability::Ready,
            handler: 0,
        }
    }

    pub fn registry() -> Registry<u8> {
        let mut registry = Registry::new();
        let commands = [
            command("help", &[], &[], Context::Any),
            command("create-chat", &["meeting"], NAME, Context::Session),
            command("remove-chat", &[], CHAT, Context::Any),
            command("add-agent", &["hire"], PROFILE, Context::Chat),
            command("tune", &[], TWO, Context::Chat),
            Command {
                availability: Availability::Planned {
                    phase: 7,
                    topic: tx!("modelos e consumo", "modelos e consumo"),
                },
                ..command("usage", &["payroll"], &[], Context::Any)
            },
        ];
        for command in commands {
            registry.register(command).unwrap();
        }
        registry
    }

    /// Um estado fixo: uma sessão e um chat selecionados, dois chats, dois
    /// perfis.
    pub struct Fixed;

    impl Catalog for Fixed {
        fn has(&self, context: Context) -> bool {
            matches!(context, Context::Any | Context::Session | Context::Chat)
        }

        fn candidates(&self, kind: ArgKind) -> Vec<Candidate> {
            match kind {
                ArgKind::Chat => vec![
                    Candidate::new("1", "Novo chat"),
                    Candidate::new("12", "Login"),
                ],
                ArgKind::Profile => vec![
                    Candidate::new("Codex", "OpenAI Codex CLI"),
                    Candidate::new("Codex Backend Developer", "OpenAI Codex CLI"),
                    Candidate::new("Claude", "Anthropic Claude Code"),
                ],
                ArgKind::Effort => vec![Candidate::new("low", ""), Candidate::new("high", "")],
                _ => Vec::new(),
            }
        }

        fn check(&self, kind: ArgKind, value: &str) -> Result<(), String> {
            let known = self.candidates(kind);
            match kind {
                ArgKind::Chat | ArgKind::Profile
                    if !known.iter().any(|c| c.value.eq_ignore_ascii_case(value)) =>
                {
                    Err(format!("não existe: {value}"))
                }
                _ => Ok(()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::*;
    use super::*;
    use crate::tx;

    #[test]
    fn syntax_comes_from_the_declared_arguments() {
        let registry = registry();
        let syntax = |name: &str| registry.find(name).unwrap().syntax();
        assert_eq!(syntax("help"), "/help");
        assert_eq!(syntax("create-chat"), "/create-chat [nome]");
        assert_eq!(syntax("add-agent"), "/add-agent <perfil>");
        assert_eq!(syntax("tune"), "/tune <aba> [nível]");
        assert_eq!(
            registry.find("hire").unwrap().syntax_as("hire"),
            "/hire <perfil>"
        );
    }

    #[test]
    fn commands_are_found_by_name_or_alias_in_any_case() {
        let registry = registry();
        assert_eq!(registry.find("create-chat").unwrap().name, "create-chat");
        assert_eq!(registry.find("meeting").unwrap().name, "create-chat");
        assert_eq!(registry.find("HIRE").unwrap().name, "add-agent");
        assert!(registry.find("nada").is_none());
        assert!(registry.find("").is_none());
        // A ordem de registro é a ordem da listagem.
        let names: Vec<&str> = registry.iter().map(|c| c.name).collect();
        assert_eq!(
            names,
            [
                "help",
                "create-chat",
                "remove-chat",
                "add-agent",
                "tune",
                "usage"
            ]
        );
    }

    #[test]
    fn registering_refuses_what_would_be_ambiguous() {
        let mut registry = registry();
        let refused = |registry: &mut Registry<u8>, command| registry.register(command);
        assert_eq!(
            refused(&mut registry, command("help", &[], &[], Context::Any)),
            Err(RegistryError::Duplicate("help".to_string()))
        );
        // Um apelido não pode tomar o nome de outro comando, nem repetir o
        // do próprio.
        assert_eq!(
            refused(&mut registry, command("novo", &["hire"], &[], Context::Any)),
            Err(RegistryError::Duplicate("hire".to_string()))
        );
        assert_eq!(
            refused(&mut registry, command("novo", &["novo"], &[], Context::Any)),
            Err(RegistryError::Duplicate("novo".to_string()))
        );
        for name in ["", "Novo", "2x", "com espaço", "/barra", "acentuação"] {
            assert_eq!(
                refused(&mut registry, command(name, &[], &[], Context::Any)),
                Err(RegistryError::InvalidName(name.to_string())),
                "{name:?}"
            );
        }
        // Obrigatório depois de opcional, e "resto da linha" que não é o
        // último: a leitura não saberia a quem dar cada palavra.
        const REQUIRED_LATE: &[ArgSpec] = &[
            ArgSpec::optional(tx!("a", "a"), ArgKind::Text, tx!("", "")),
            ArgSpec::required(tx!("b", "b"), ArgKind::Text, tx!("", "")),
        ];
        const GREEDY_EARLY: &[ArgSpec] = &[
            ArgSpec::optional(tx!("a", "a"), ArgKind::Text, tx!("", "")).greedy(),
            ArgSpec::optional(tx!("b", "b"), ArgKind::Text, tx!("", "")),
        ];
        for args in [REQUIRED_LATE, GREEDY_EARLY] {
            assert_eq!(
                refused(&mut registry, command("novo", &[], args, Context::Any)),
                Err(RegistryError::Arguments("novo"))
            );
        }
        // Nada do que foi recusado ficou no registro.
        assert_eq!(registry.len(), 6);
        assert!(registry.find("novo").is_none());
    }

    #[test]
    fn a_mistyped_name_gets_suggestions() {
        let registry = registry();
        assert_eq!(registry.nearest("hlep"), ["help"]);
        assert_eq!(registry.nearest("create"), ["create-chat"]);
        assert_eq!(registry.nearest("remove-chta"), ["remove-chat"]);
        assert_eq!(registry.nearest("hir"), ["hire"]);
        assert!(registry.nearest("xyzzy").is_empty());
        assert!(registry.nearest("").is_empty());
        // Um nome curto não é "parecido" com tudo o que é curto.
        assert!(registry.nearest("zz").is_empty());
    }

    #[test]
    fn edit_distance_counts_single_letter_changes() {
        assert_eq!(edit_distance("", ""), 0);
        assert_eq!(edit_distance("help", "help"), 0);
        assert_eq!(edit_distance("hlep", "help"), 2);
        assert_eq!(edit_distance("hel", "help"), 1);
        assert_eq!(edit_distance("helpp", "help"), 1);
        assert_eq!(edit_distance("abc", "xyz"), 3);
        assert_eq!(edit_distance("", "abc"), 3);
    }

    #[test]
    fn errors_say_what_to_do() {
        let text = |error: CommandError| error.to_string();
        assert_eq!(
            text(CommandError::Unknown {
                name: "status".to_string(),
                nearest: Vec::new()
            }),
            "comando desconhecido: /status (para enviar ao agente: //status)"
        );
        assert_eq!(
            text(CommandError::Unknown {
                name: "hlep".to_string(),
                nearest: vec!["help"]
            }),
            "comando desconhecido: /hlep — parecidos: /help (ao agente: //hlep)"
        );
        assert_eq!(
            text(CommandError::Planned {
                name: "usage",
                phase: 7,
                topic: "modelos e consumo"
            }),
            "/usage ainda não existe: chega na Fase 7 (modelos e consumo)"
        );
        assert_eq!(
            text(CommandError::Missing {
                arg: "perfil",
                syntax: "/add-agent <perfil>".to_string()
            }),
            "falta <perfil>: /add-agent <perfil>"
        );
        assert_eq!(
            text(CommandError::Context {
                name: "add-agent",
                requirement: "requer um chat selecionado"
            }),
            "/add-agent requer um chat selecionado"
        );
    }
}
