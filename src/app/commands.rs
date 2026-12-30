//! Os comandos do CLT: o que cada `/comando` faz.
//!
//! O mecanismo — registro, leitura da linha, autocompletar — está em
//! [`crate::commands`]. Aqui ficam a lista dos comandos, as funções que os
//! executam e as respostas da aplicação às perguntas do autocompletar
//! (quais chats existem, quais perfis, o que está selecionado).
//!
//! Um comando não tem poderes próprios: faz o que a tecla ou a janela
//! correspondente faria. O que é destrutivo abre a mesma confirmação; o que
//! precisa de mais dados abre o mesmo formulário. Comandos cujo assunto
//! ainda não existe no CLT ficam registrados, com a fase em que chegam, e
//! não executam nada.

use crate::acp::chat::SettingKind;
use std::sync::LazyLock;

use super::form::{Form, RenameTarget};
use super::memory::ACTIONS as MEMORY_ACTIONS;
use super::palette::InfoLine;
use super::team::ACTIONS as TEAM_ACTIONS;
use super::{Action, App, Confirm, LaunchTarget, Lookup, NoticeLevel, Overlay, Tab, UNAVAILABLE};
use crate::agents::AgentState;
use crate::agents::catalog::{self, ModelEntry};
use crate::agents::{LaunchMode, Profile, ProfileId, Provider};
use crate::chats::{ChatId, Workplace};
use crate::commands::parser;
use crate::commands::{
    ArgKind, ArgSpec, Availability, Candidate, Catalog, Command, Context, Registry,
};
use crate::config::display_path;
use crate::config::settings::Key;
use crate::sessions::{SessionId, validate_name};
use crate::terminal::{Terminal, TerminalId};

/// O que executa um comando: recebe a aplicação e os argumentos informados,
/// na ordem declarada. O erro é mostrado a quem digitou.
pub type Handler = fn(&mut App, &[String]) -> Result<(), String>;

const READY: Availability = Availability::Ready;
// Os argumentos. Todos são opcionais: sem eles, o comando age sobre o que
// está selecionado ou abre a janela em que o resto é informado.
const ARG_COMMAND: &[ArgSpec] = &[ArgSpec::optional(
    "comando",
    ArgKind::Command,
    "comando a detalhar; sem ele, lista todos",
)];
const ARG_IMAGE: &[ArgSpec] =
    &[ArgSpec::optional("caminho", ArgKind::Text, "o arquivo da imagem").greedy()];
const ARG_SESSION_NAME: &[ArgSpec] = &[ArgSpec::optional(
    "nome",
    ArgKind::Text,
    "nome da sessão; o diretório do projeto é pedido em seguida",
)
.greedy()];
const ARG_SESSION_RENAME: &[ArgSpec] = &[ArgSpec::optional(
    "nome",
    ArgKind::Text,
    "novo nome da sessão; sem ele, abre o formulário",
)
.greedy()];
const ARG_SESSION: &[ArgSpec] = &[ArgSpec::optional(
    "sessão",
    ArgKind::Session,
    "nome da sessão; sem ele, a selecionada",
)
.greedy()];
const ARG_CHAT_NAME: &[ArgSpec] = &[ArgSpec::optional(
    "nome",
    ArgKind::Text,
    "nome do chat; sem ele, abre o formulário",
)
.greedy()];
const ARG_CHAT_RENAME: &[ArgSpec] = &[ArgSpec::optional(
    "nome",
    ArgKind::Text,
    "novo nome do chat; sem ele, abre o formulário",
)
.greedy()];
const ARG_CHAT: &[ArgSpec] = &[ArgSpec::optional(
    "número",
    ArgKind::Chat,
    "número do chat; sem ele, o selecionado",
)];
const ARG_PROFILE_NAME: &[ArgSpec] =
    &[ArgSpec::optional("nome", ArgKind::Text, "nome do perfil novo").greedy()];
const ARG_PROFILE: &[ArgSpec] = &[ArgSpec::optional(
    "perfil",
    ArgKind::Profile,
    "nome do perfil; sem ele, o do agente da aba ativa",
)
.greedy()];
const ARG_PROFILE_TO_OPEN: &[ArgSpec] = &[ArgSpec::optional(
    "perfil",
    ArgKind::Profile,
    "perfil a abrir; sem ele, mostra o seletor",
)
.greedy()];
const ARG_DEFAULT_AGENT: &[ArgSpec] = &[ArgSpec::optional(
    "perfil",
    ArgKind::Text,
    "perfil padrão; nenhum desfaz; sem ele, diz qual é",
)
.greedy()];
const ARG_TAB: &[ArgSpec] = &[ArgSpec::optional(
    "aba",
    ArgKind::Tab,
    "posição da aba; sem ela, a ativa",
)];
const ARG_MODEL: &[ArgSpec] = &[
    ArgSpec::optional(
        "modelo",
        ArgKind::Model,
        "nome, padrão ou atual (mantém o modelo); sem ele, a lista",
    ),
    ArgSpec::optional(
        "esforço",
        ArgKind::Effort,
        "nível, ou padrão; sem ele, os que o modelo aceita",
    ),
];
const ARG_COPY: &[ArgSpec] = &[ArgSpec::optional(
    "o quê",
    ArgKind::Text,
    "tudo, ou o número do bloco; sem ele, o último bloco",
)];
const ARG_DIFF: &[ArgSpec] = &[ArgSpec::optional(
    "arquivo",
    ArgKind::Text,
    "o caminho, ou parte dele; sem ele, a lista",
)
.greedy()];
const ARG_MODE: &[ArgSpec] = &[ArgSpec::optional(
    "modo",
    ArgKind::Mode,
    "modo de trabalho; sem ele, mostra os que o agente oferece",
)];

const ARG_SETTING: &[ArgSpec] = &[
    ArgSpec::optional(
        "chave",
        ArgKind::Setting,
        "configuração a ver ou mudar; sem ela, mostra todas",
    ),
    ArgSpec::optional(
        "valor",
        ArgKind::Text,
        "novo valor, ou padrão; sem ele, mostra a configuração",
    )
    .greedy(),
];

const ARG_TEAM: &[ArgSpec] = &[
    ArgSpec::optional(
        "ação",
        ArgKind::TeamAction,
        "init, plan, run, cancel, done, retry; sem ela, mostra tudo",
    ),
    ArgSpec::optional(
        "texto",
        ArgKind::Text,
        "o objetivo (plan) ou o id da tarefa (done, retry)",
    )
    .verbatim(),
];

const ARG_MEMORY: &[ArgSpec] = &[
    ArgSpec::optional(
        "ação",
        ArgKind::MemoryAction,
        "init, add, search, cite, consolidate; sem ela, mostra tudo",
    ),
    ArgSpec::optional(
        "texto",
        ArgKind::Text,
        "a nota (add), os termos (search) ou o número (cite)",
    )
    .verbatim(),
];

/// O valor que devolve a escolha ao CLI: o perfil deixa de pedir um modelo
/// ou um nível de esforço.
pub const DEFAULT_CHOICE: &str = "padrão";

/// Os comandos, na ordem em que são listados.
fn library() -> Vec<Command<Handler>> {
    vec![
        Command {
            name: "help",
            aliases: &[],
            summary: "Lista os comandos ou detalha um",
            details: &["As teclas do CLT estão em outra janela: ?"],
            args: ARG_COMMAND,
            context: Context::Any,
            availability: READY,
            handler: help,
        },
        Command {
            name: "create-session",
            aliases: &[],
            summary: "Cria uma sessão para um projeto",
            details: &[
                "Abre o formulário de nova sessão, com o nome e o diretório do projeto.",
                "Sem nome, a sessão fica com o nome da pasta.",
            ],
            args: ARG_SESSION_NAME,
            context: Context::Any,
            availability: READY,
            handler: create_session,
        },
        Command {
            name: "rename-session",
            aliases: &[],
            summary: "Renomeia a sessão selecionada",
            details: &[
                "Com o nome, renomeia na hora; sem ele, abre o formulário.",
                "Também pela tecla r, com a sessão selecionada.",
            ],
            args: ARG_SESSION_RENAME,
            context: Context::Session,
            availability: READY,
            handler: rename_session,
        },
        Command {
            name: "remove-session",
            aliases: &[],
            summary: "Remove uma sessão e os chats dela",
            details: &[
                "Pede confirmação.",
                "O diretório do projeto, as branches e os worktrees ficam como estão.",
            ],
            args: ARG_SESSION,
            context: Context::Any,
            availability: READY,
            handler: remove_session,
        },
        Command {
            name: "create-chat",
            aliases: &[],
            summary: "Cria um chat na sessão selecionada",
            details: &[
                "Com o nome, o chat é criado no diretório da sessão.",
                "Sem o nome, abre o formulário, em que se escolhe branch ou worktree.",
                "Um chat sem nome usa o título que a primeira aba dá a si mesma.",
            ],
            args: ARG_CHAT_NAME,
            context: Context::Session,
            availability: READY,
            handler: create_chat,
        },
        Command {
            name: "conversa",
            aliases: &[],
            summary: "Cria uma conversa fora das sessões",
            details: &[
                "A conversa fica no grupo Conversas, no fim da barra lateral.",
                "Não é de nenhum projeto: os agentes rodam em ~/.clt/conversas.",
                "Sem nome, ela usa o primeiro prompt como nome.",
            ],
            args: ARG_CHAT_NAME,
            context: Context::Any,
            availability: READY,
            handler: new_talk,
        },
        Command {
            name: "rename-chat",
            aliases: &[],
            summary: "Renomeia o chat selecionado",
            details: &[
                "Com o nome, renomeia na hora; sem ele, abre o formulário.",
                "O nome escolhido fica fixo: deixa de acompanhar a primeira aba.",
                "No formulário, apagar o nome devolve o chat ao nome automático.",
                "Também pela tecla r, com o chat selecionado.",
            ],
            args: ARG_CHAT_RENAME,
            context: Context::Chat,
            availability: READY,
            handler: rename_chat,
        },
        Command {
            name: "remove-chat",
            aliases: &[],
            summary: "Remove um chat",
            details: &[
                "Pede confirmação.",
                "Os arquivos do projeto, as branches e os worktrees ficam como estão.",
            ],
            args: ARG_CHAT,
            context: Context::Any,
            availability: READY,
            handler: remove_chat,
        },
        Command {
            name: "create-agent",
            aliases: &[],
            summary: "Cria um perfil de agente",
            details: &["Abre o formulário de perfil; nele se escolhem o CLI, o modelo e o resto."],
            args: ARG_PROFILE_NAME,
            context: Context::Any,
            availability: READY,
            handler: create_agent,
        },
        Command {
            name: "edit-agent",
            aliases: &[],
            summary: "Edita um perfil de agente",
            details: &["As abas já abertas com o perfil não mudam: vale para as próximas."],
            args: ARG_PROFILE,
            context: Context::Any,
            availability: READY,
            handler: edit_agent,
        },
        Command {
            name: "remove-agent",
            aliases: &[],
            summary: "Remove um perfil de agente",
            details: &[
                "Pede confirmação.",
                "As abas abertas com o perfil continuam; nada muda no CLI.",
            ],
            args: ARG_PROFILE,
            context: Context::Any,
            availability: READY,
            handler: remove_agent,
        },
        Command {
            name: "add-agent",
            aliases: &[],
            summary: "Abre um agente no chat selecionado",
            details: &["O mesmo perfil pode ser aberto mais de uma vez no chat."],
            args: ARG_PROFILE_TO_OPEN,
            context: Context::Chat,
            availability: READY,
            handler: add_agent,
        },
        Command {
            name: "stop-agent",
            aliases: &[],
            summary: "Encerra o agente de uma aba",
            details: &[
                "Pede confirmação.",
                "O processo é encerrado e a aba fica aberta, com o que já estava na tela.",
                "Para fechar a aba: /close-tab.",
            ],
            args: ARG_TAB,
            context: Context::Tab,
            availability: READY,
            handler: stop_agent,
        },
        Command {
            name: "image",
            aliases: &[],
            summary: "Anexa uma imagem ao prompt",
            details: &[
                "Põe [imagem: caminho] na área de entrada; escreva o pedido e",
                "envie. PNG, JPEG, GIF ou WebP, até 5 MB. Vale também colar ou",
                "arrastar o arquivo para o terminal, em uma aba de chat.",
            ],
            args: ARG_IMAGE,
            context: Context::Chat,
            availability: READY,
            handler: attach_image,
        },
        Command {
            name: "resume-agent",
            aliases: &[],
            summary: "Retoma uma conversa guardada pelo CLI",
            details: &[
                "Em uma aba guardada, ou de um agente que já encerrou, retoma a",
                "conversa dela no lugar, pelo identificador quando o CLT o conhece.",
                "Com um perfil, ou em uma aba em execução, abre uma aba nova e pede",
                "ao CLI a conversa mais recente que ele guardou; qual, ele decide.",
            ],
            args: ARG_PROFILE,
            context: Context::Chat,
            availability: READY,
            handler: resume_agent,
        },
        Command {
            name: "list-agents",
            aliases: &[],
            summary: "Mostra os agentes abertos e os perfis",
            details: &[],
            args: &[],
            context: Context::Any,
            availability: READY,
            handler: list_agents,
        },
        Command {
            name: "create-terminal",
            aliases: &[],
            summary: "Abre um shell no chat selecionado",
            details: &[],
            args: &[],
            context: Context::Chat,
            availability: READY,
            handler: create_terminal,
        },
        Command {
            name: "close-tab",
            aliases: &[],
            summary: "Fecha uma aba",
            details: &[
                "Vale para qualquer aba, de agente ou de shell.",
                "Com o processo em execução, pede confirmação.",
            ],
            args: ARG_TAB,
            context: Context::Tab,
            availability: READY,
            handler: close_tab_command,
        },
        Command {
            name: "model",
            aliases: &[],
            summary: "Escolhe o modelo e o esforço do agente",
            details: &[
                "Muda o modelo e o esforço de raciocínio do agente da aba ativa.",
                "Escolhido o modelo, a lista seguinte é a dos níveis de esforço",
                "que ele aceita; Esc fica só com o modelo.",
                "/model atual <nível> muda só o esforço.",
                "No chat do CLT vale na hora, e fica no perfil. No terminal, muda",
                "o perfil e vale a partir da próxima abertura: /resume-agent",
                "abre outra aba, já com a escolha nova, continuando a conversa.",
                "Sem o nome, mostra os modelos que o próprio CLI diz oferecer.",
                "/model padrão devolve a escolha ao CLI.",
                "Para trocar na conversa em andamento, use o comando do CLI:",
                "//model, no prompt, envia /model ao agente.",
            ],
            args: ARG_MODEL,
            context: Context::Agent,
            availability: READY,
            handler: model,
        },
        Command {
            name: "modo",
            aliases: &[],
            summary: "Permissões do agente",
            details: &[
                "Vale para abas de chat do CLT: troca, na conversa em andamento,",
                "o modo que o agente oferece (quanto ele pergunta antes de agir,",
                "ou só planejar). Sem o modo, mostra os que o agente oferece.",
                "A escolha vale só para esta conversa: o CLT nunca muda o modo",
                "por conta própria, nem o guarda no perfil.",
            ],
            args: ARG_MODE,
            context: Context::Agent,
            availability: READY,
            handler: mode,
        },
        Command {
            name: "copiar",
            aliases: &[],
            summary: "Copia a resposta do agente",
            details: &[
                "Copia o último bloco de código da última resposta (ou ela",
                "inteira, se não há bloco). /copiar tudo copia a resposta;",
                "/copiar 2, o segundo bloco. O mesmo que Ctrl+Y no chat.",
            ],
            args: ARG_COPY,
            context: Context::AgentTab,
            availability: READY,
            handler: copy,
        },
        Command {
            name: "diff",
            aliases: &[],
            summary: "Arquivos mudados na pasta do chat",
            details: &[
                "Os arquivos mudados desde o último commit, na pasta do chat (o",
                "worktree dele, se houver), com as linhas a mais e a menos.",
                "/diff <arquivo> mostra as mudanças de um deles. Só lê.",
            ],
            args: ARG_DIFF,
            context: Context::Chat,
            availability: READY,
            handler: diff,
        },
        Command {
            name: "usage",
            aliases: &[],
            summary: "Mostra o uso e o contexto dos agentes",
            details: &[
                "Do agente da aba ativa: modelo, tokens, contexto, limites da",
                "assinatura e o uso local de processador e memória.",
                "Dos demais agentes abertos: um resumo.",
                "Traz também o que o CLT pediu ao CLI ao abrir o agente: as",
                "instruções do perfil e o aviso da memória do projeto.",
                "Só aparece o que o próprio CLI informa; o resto fica N/D.",
            ],
            args: &[],
            context: Context::Any,
            availability: READY,
            handler: usage,
        },
        Command {
            name: "memory",
            aliases: &[],
            summary: "Memória compartilhada do projeto",
            details: &[
                "A memória são arquivos Markdown em .clt/memory, no diretório da",
                "sessão. Sem argumentos, mostra os arquivos e o que os agentes recebem.",
                "init cria os seis arquivos iniciais; nunca altera um que existe.",
                "add <texto> acrescenta uma nota datada a KNOWLEDGE.md.",
                "search <termos> procura nas seções, sem enviar nada a nenhum agente.",
                "cite <n> põe no prompt a referência ao resultado n da busca.",
                "consolidate põe no prompt o pedido para o agente registrar o que",
                "o chat produziu; quem envia é você.",
                "Ao abrir um agente, o CLT só avisa onde a memória está: o conteúdo",
                "é lido pelo agente quando ele precisa (memory.notice, em /settings).",
            ],
            args: ARG_MEMORY,
            context: Context::Session,
            availability: READY,
            handler: memory,
        },
        Command {
            name: "clear",
            aliases: &[],
            summary: "Limpa o contexto do agente",
            details: &[
                "Encerra o agente da aba ativa e abre outro na mesma aba, pelo mesmo",
                "perfil, com uma conversa nova. Pede confirmação.",
                "A conversa anterior continua onde o CLI a guarda; a memória do",
                "projeto não muda.",
                "Para o comando de limpar do próprio CLI, sem reiniciar: //clear.",
            ],
            args: &[],
            context: Context::AgentTab,
            availability: READY,
            handler: clear,
        },
        Command {
            name: "team",
            aliases: &[],
            summary: "Plano de equipe: um agente por tarefa",
            details: &[
                "O plano é o arquivo .clt/chats/<chat>/plan.toml, no diretório do chat:",
                "uma lista de tarefas, cada uma com um perfil de agente e, se for o",
                "caso, as tarefas de que depende. Sem argumentos, mostra o plano, o que",
                "há de errado nele e a execução em andamento.",
                "init cria o arquivo com um modelo; plan <objetivo> põe no prompt o",
                "pedido para um agente escrevê-lo (quem envia é você).",
                "run confere o plano e pede confirmação; depois, cada tarefa abre um",
                "agente em uma aba do chat, recebe o pedido quando o agente informa que",
                "está pronto e termina quando ele escreve o arquivo de resultado.",
                "cancel encerra a execução e os agentes dela. done <tarefa> dá uma",
                "tarefa por concluída; retry <tarefa> abre outro agente para uma que",
                "falhou.",
                "O CLT não responde a pedidos de aprovação nem acrescenta permissões:",
                "valem as do perfil de cada agente (limites em /settings: team.*).",
            ],
            args: ARG_TEAM,
            context: Context::Chat,
            availability: READY,
            handler: team,
        },
        Command {
            name: "settings",
            aliases: &[],
            summary: "Mostra ou muda as configurações do CLT",
            details: &[
                "Sem argumentos, mostra cada configuração, o valor e de onde ele vem.",
                "Com a chave e um valor, guarda a mudança; com padrão, a desfaz.",
                "O que o config.toml define só muda no arquivo: o CLT não o altera.",
            ],
            args: ARG_SETTING,
            context: Context::Any,
            availability: READY,
            handler: settings,
        },
        Command {
            name: "default-agent",
            aliases: &[],
            summary: "Define o agente padrão dos chats sem abas",
            details: &[
                "Em um chat sem abas, o prompt escrito na área de entrada abre o agente",
                "padrão e segue para ele; Tab, ali, troca o agente só daquela vez.",
                "Com o nome de um perfil, ele passa a ser o padrão; com nenhum, volta",
                "a valer o primeiro perfil cujo CLI está instalado.",
                "Sem argumentos, diz qual é o padrão.",
            ],
            args: ARG_DEFAULT_AGENT,
            context: Context::Any,
            availability: READY,
            handler: default_agent,
        },
        Command {
            name: "quit",
            aliases: &[],
            summary: "Sai do CLT",
            details: &["Com processos em execução, pede confirmação."],
            args: &[],
            context: Context::Any,
            availability: READY,
            handler: quit,
        },
    ]
}

static REGISTRY: LazyLock<Registry<Handler>> = LazyLock::new(|| {
    let mut registry = Registry::new();
    for command in library() {
        let name = command.name;
        // Uma declaração recusada é um erro de programação, que os testes
        // acusam; em uso, o comando fica de fora e os demais seguem valendo.
        if let Err(error) = registry.register(command) {
            tracing::error!(command = name, %error, "comando não registrado");
        }
    }
    registry
});

/// A biblioteca de comandos do CLT.
pub fn registry() -> &'static Registry<Handler> {
    &REGISTRY
}

// -- o que os comandos fazem ---------------------------------------------------

fn help(app: &mut App, args: &[String]) -> Result<(), String> {
    let (title, lines) = match args.first() {
        None => ("Comandos".to_string(), library_lines(app)),
        Some(name) => {
            let name = name.trim_start_matches('/');
            let command = registry()
                .find(name)
                .ok_or_else(|| format!("comando desconhecido: /{name}"))?;
            (format!("/{}", command.name), command_lines(command))
        }
    };
    app.show_info(title, lines);
    Ok(())
}

fn create_session(app: &mut App, args: &[String]) -> Result<(), String> {
    let name = match args.first() {
        None => None,
        Some(name) => Some(validate_name(name).map_err(|error| error.to_string())?),
    };
    app.open_session_form(name.as_deref());
    Ok(())
}

fn rename_session(app: &mut App, args: &[String]) -> Result<(), String> {
    let session = app
        .selected_session()
        .filter(|session| !app.is_talks(session.id))
        .ok_or("selecione a sessão a renomear")?;
    let id = session.id;
    match args.first() {
        None => {
            let form = Form::rename(RenameTarget::Session(id), &session.name);
            app.set_overlay(Overlay::Form(Box::new(form)));
        }
        Some(name) => {
            let name = validate_name(name).map_err(|error| error.to_string())?;
            app.rename_session(id, &name)?;
            app.notify(format!("sessão renomeada: {name}"), NoticeLevel::Info);
        }
    }
    Ok(())
}

fn remove_session(app: &mut App, args: &[String]) -> Result<(), String> {
    let id = match args.first() {
        Some(name) => app.session_named(name)?,
        None => app
            .selected_session()
            .map(|session| session.id)
            .ok_or("nenhuma sessão selecionada: /remove-session <sessão>")?,
    };
    if app.is_talks(id) {
        return Err("selecione a sessão a remover".into());
    }
    app.set_overlay(Overlay::Confirm(Confirm::RemoveSession(id)));
    Ok(())
}

fn create_chat(app: &mut App, args: &[String]) -> Result<(), String> {
    let Some(name) = args.first() else {
        app.open_chat_form();
        return Ok(());
    };
    let session = app
        .selected_session()
        .map(|session| session.id)
        .ok_or("selecione uma sessão para criar o chat")?;
    let name = validate_name(name).map_err(|error| error.to_string())?;
    app.create_chat(session, name, false, Workplace::CurrentDir)?;
    if let Some(chat) = app.selected_chat() {
        let text = format!("chat {:02} · {} criado", chat.id(), chat.name());
        app.notify(text, NoticeLevel::Info);
    }
    Ok(())
}

fn new_talk(app: &mut App, args: &[String]) -> Result<(), String> {
    let name = args
        .first()
        .map(|name| validate_name(name))
        .transpose()
        .map_err(|error| error.to_string())?;
    app.new_talk(name)
}

fn rename_chat(app: &mut App, args: &[String]) -> Result<(), String> {
    let chat = app.selected_chat().ok_or("selecione o chat a renomear")?;
    let id = chat.id();
    match args.first() {
        None => {
            let form = Form::rename(RenameTarget::Chat(id), chat.name());
            app.set_overlay(Overlay::Form(Box::new(form)));
        }
        Some(name) => {
            let name = validate_name(name).map_err(|error| error.to_string())?;
            app.rename_chat(id, Some(&name))?;
            app.notify(format!("chat {id:02} renomeado: {name}"), NoticeLevel::Info);
        }
    }
    Ok(())
}

fn remove_chat(app: &mut App, args: &[String]) -> Result<(), String> {
    let id = match args.first() {
        Some(number) => app.chat_numbered(number)?,
        None => app
            .selected_chat()
            .map(super::Chat::id)
            .ok_or("nenhum chat selecionado: /remove-chat <número>")?,
    };
    app.set_overlay(Overlay::Confirm(Confirm::RemoveChat(id)));
    Ok(())
}

fn create_agent(app: &mut App, args: &[String]) -> Result<(), String> {
    // Um perfil novo começa no provedor do agente da aba ativa, se houver.
    let provider = app
        .active_tab()
        .and_then(|tab| tab.agent.as_ref())
        .map_or(Provider::Codex, |agent| agent.provider);
    let form = match args.first() {
        None => Form::new_profile(provider),
        Some(name) => Form::new_profile_named(provider, name.trim()),
    };
    app.begin_profile_flow();
    app.set_overlay(Overlay::Form(Box::new(form)));
    Ok(())
}

fn edit_agent(app: &mut App, args: &[String]) -> Result<(), String> {
    let id = app.profile_or_active(args, "/edit-agent <perfil>")?;
    let form = app
        .profile(id)
        .map(Form::edit_profile)
        .ok_or("o perfil não existe mais")?;
    app.begin_profile_flow();
    app.set_overlay(Overlay::Form(Box::new(form)));
    Ok(())
}

fn remove_agent(app: &mut App, args: &[String]) -> Result<(), String> {
    let id = app.profile_or_active(args, "/remove-agent <perfil>")?;
    app.begin_profile_flow();
    app.set_overlay(Overlay::Confirm(Confirm::RemoveProfile(id)));
    Ok(())
}

fn add_agent(app: &mut App, args: &[String]) -> Result<(), String> {
    match args.first() {
        Some(name) => {
            let id = app.profile_named(name)?;
            app.open(LaunchTarget::Profile(id))
        }
        None => {
            app.spawn_dir()?;
            app.show_launcher(None);
            Ok(())
        }
    }
}

fn stop_agent(app: &mut App, args: &[String]) -> Result<(), String> {
    let tab = app.tab_or_active(args)?;
    let (id, label, is_agent) = (tab.terminal, tab.label.clone(), tab.agent.is_some());
    if !is_agent {
        return Err(format!(
            "{label} não é um agente; para fechar a aba: /close-tab"
        ));
    }
    let talking = app
        .active_talk()
        .is_some_and(crate::app::talk::Talk::is_live)
        && app.active_tab().is_some_and(|tab| tab.terminal == id);
    if !talking && !app.terminal(id).is_some_and(Terminal::is_running) {
        return Err(format!("{label}: o processo já encerrou"));
    }
    app.set_overlay(Overlay::Confirm(Confirm::StopAgent(id)));
    Ok(())
}

fn attach_image(app: &mut App, args: &[String]) -> Result<(), String> {
    let written = args.join(" ");
    if written.trim().is_empty() {
        return Err("escreva /image <caminho do arquivo>".to_string());
    }
    app.attach_image(&written)
}

fn resume_agent(app: &mut App, args: &[String]) -> Result<(), String> {
    // Sem perfil, em uma aba que não tem mais processo: a conversa dela.
    if args.is_empty() && app.active_is_resumable() {
        return app.resume_in_place();
    }
    let id = app.profile_or_active(args, "/resume-agent <perfil>")?;
    // Qual conversa é "a mais recente" quem decide é o CLI; o aviso diz o
    // que foi pedido, não o que ele fez.
    let asked = app.profile(id).map(|profile| {
        format!(
            "{}: pedido ao CLI — continuar {}",
            profile.settings.name,
            profile.settings.provider.adapter().continue_scope()
        )
    });
    app.open_as(LaunchTarget::Profile(id), LaunchMode::ContinueLast)?;
    if let Some(asked) = asked {
        app.notify(asked, NoticeLevel::Info);
    }
    Ok(())
}

/// O modelo fica como está: `/model atual <nível>` muda só o esforço.
fn is_kept(wanted: &str) -> bool {
    matches!(wanted.to_lowercase().as_str(), "atual" | "-")
}

/// `/model`: o modelo e, em seguida, o esforço de raciocínio. Sem nome, a
/// biblioteca volta com a lista de modelos; com o modelo e sem o nível, ela
/// volta com os níveis que o modelo aceita.
fn model(app: &mut App, args: &[String]) -> Result<(), String> {
    if app.is_home() {
        return app.open_home_agent_then(format!("/model {}", args.join(" ")));
    }
    let chat = app.active_talk().is_some();
    let Some(wanted) = args.first().map(|name| name.trim().to_string()) else {
        if chat {
            return talk_setting(app, &[], SettingKind::Model);
        }
        app.active_profile()?;
        app.want_models(true);
        app.palette_reopen = Some("/model ".to_string());
        return Ok(());
    };
    let level = args.get(1).map(|level| level.trim().to_string());
    if !is_kept(&wanted) {
        if chat {
            talk_setting(app, std::slice::from_ref(&wanted), SettingKind::Model)?;
        } else {
            profile_model(app, &wanted)?;
        }
    } else if level.is_none() && !chat {
        app.active_profile()?;
        // Os níveis de alguns CLIs dependem do modelo, e vêm do catálogo.
        app.want_models(true);
    }
    match level {
        Some(level) if chat => talk_setting(app, &[level], SettingKind::Effort),
        Some(level) => profile_effort(app, &level),
        // Sem o nível: a lista dos que há, se há.
        None => {
            // No terminal a lista pode ainda estar a caminho do CLI.
            let listed = if chat {
                !app.candidates(ArgKind::Effort).is_empty()
            } else {
                app.want_models(true);
                app.active_profile().is_ok_and(|profile| {
                    let adapter = profile.settings.provider.adapter();
                    !adapter.efforts().is_empty() || adapter.models_query().is_some()
                })
            };
            if is_kept(&wanted) || listed {
                app.palette_reopen = Some(format!("/model {wanted} "));
            }
            Ok(())
        }
    }
}

/// O perfil do agente da aba ativa (do terminal) passa a pedir o modelo
/// `wanted`.
fn profile_model(app: &mut App, wanted: &str) -> Result<(), String> {
    let profile = app.active_profile()?;
    let mut settings = profile.settings.clone();
    let mut remark = "";
    if is_default(wanted) {
        settings.model = String::new();
    } else {
        // O nome guardado é o que o CLI entende: o identificador.
        settings.model = match app.models() {
            Some(Lookup::Ready(models)) => match catalog::find(models, wanted) {
                Some(entry) => entry.id.clone(),
                None => {
                    remark = " (fora da lista do CLI)";
                    wanted.to_string()
                }
            },
            // Sem a lista, o nome vale como foi escrito, e o aviso diz que
            // ninguém o conferiu.
            _ => {
                remark = " (não conferido com o CLI)";
                wanted.to_string()
            }
        };
    }
    let settings = settings.validated().map_err(|error| error.to_string())?;
    let shown = shown_choice(&settings.model);
    let name = settings.name.clone();
    app.store_profile(Some(profile.id), settings)?;
    app.notify(
        format!("{name}: modelo {shown}{remark} · vale ao reabrir: /resume-agent"),
        NoticeLevel::Info,
    );
    Ok(())
}

/// `/copiar`: a resposta do agente para a área de transferência.
fn copy(app: &mut App, args: &[String]) -> Result<(), String> {
    app.copy_answer(args.first().map(String::as_str))
}

/// `/diff`: o que mudou na pasta do chat.
fn diff(app: &mut App, args: &[String]) -> Result<(), String> {
    app.show_diff(args.first().map(String::as_str))
}

/// `/modo`: o modo de trabalho de uma conversa do chat.
fn mode(app: &mut App, args: &[String]) -> Result<(), String> {
    if app.is_home() {
        return app.open_home_agent_then(format!("/modo {}", args.join(" ")));
    }
    if app.active_talk().is_none() {
        return Err(
            "o modo se escolhe aqui só no chat do CLT; no terminal, use o comando do próprio CLI"
                .to_string(),
        );
    }
    talk_setting(app, args, SettingKind::Mode)
}

/// `/model` (modelo e esforço) e `/modo` em uma aba de chat: a troca vale já, na
/// conversa em andamento. O modelo e o esforço ficam também no perfil,
/// para a próxima abertura; o modo, não.
fn talk_setting(app: &mut App, args: &[String], kind: SettingKind) -> Result<(), String> {
    let (command, what) = match kind {
        SettingKind::Model => ("/model ", "modelo"),
        SettingKind::Effort => ("/model atual ", "esforço"),
        _ => ("/modo ", "modo"),
    };
    let Some(wanted) = args.first().map(|value| value.trim()) else {
        if app
            .active_talk()
            .is_some_and(|talk| talk.setting(kind).is_none())
        {
            return Err(format!(
                "este agente não oferece a escolha de {what} no chat"
            ));
        }
        app.palette_reopen = Some(command.to_string());
        return Ok(());
    };
    let label = app
        .active_tab()
        .map(|tab| tab.label.clone())
        .unwrap_or_default();
    let offered = app
        .active_talk()
        .and_then(|talk| talk.setting(kind))
        .is_some_and(|setting| {
            let wanted = wanted.to_lowercase();
            setting.choices.iter().any(|(value, name)| {
                value.to_lowercase() == wanted || name.to_lowercase() == wanted
            })
        });
    // "padrão", quando o agente não tem uma escolha com esse nome, só tira
    // a escolha do perfil: a conversa segue como está.
    let chosen = if is_default(wanted) && !offered && kind != SettingKind::Mode {
        None
    } else {
        Some(app.choose_setting(kind, wanted)?)
    };
    if kind != SettingKind::Mode
        && let Ok(profile) = app.active_profile()
    {
        let mut settings = profile.settings.clone();
        let value = chosen.clone().unwrap_or_default();
        if kind == SettingKind::Model {
            settings.model = value;
        } else {
            settings.effort = value;
        }
        let settings = settings.validated().map_err(|error| error.to_string())?;
        app.store_profile(Some(profile.id), settings)?;
    }
    let text = match (&chosen, kind) {
        (None, _) => format!("{label}: {what} sem escolha no perfil · a conversa segue como está"),
        (Some(value), SettingKind::Mode) => format!("{label}: modo {value} · só nesta conversa"),
        (Some(value), _) => format!("{label}: {what} {value} · vale já, e fica no perfil"),
    };
    app.notify(text, NoticeLevel::Info);
    Ok(())
}

/// O perfil do agente da aba ativa (do terminal) passa a pedir o esforço
/// `wanted`.
fn profile_effort(app: &mut App, wanted: &str) -> Result<(), String> {
    let profile = app.active_profile()?;
    let mut settings = profile.settings.clone();
    settings.effort = if is_default(wanted) {
        String::new()
    } else {
        wanted.to_string()
    };
    // Onde os níveis dependem do modelo, só o que o CLI listou é conferido.
    let unchecked = !settings.effort.is_empty()
        && settings.provider.adapter().efforts().is_empty()
        && app.active_model_entry().is_none();
    let remark = if unchecked {
        " (não conferido com o CLI)"
    } else {
        ""
    };
    let settings = settings.validated().map_err(|error| error.to_string())?;
    let shown = shown_choice(&settings.effort);
    let name = settings.name.clone();
    app.store_profile(Some(profile.id), settings)?;
    app.notify(
        format!("{name}: esforço {shown}{remark} · vale ao reabrir: /resume-agent"),
        NoticeLevel::Info,
    );
    Ok(())
}

/// `/settings`: sem argumentos, a janela das configurações; com a chave, o
/// valor dela; com a chave e um valor, a mudança.
fn settings(app: &mut App, args: &[String]) -> Result<(), String> {
    let Some(name) = args.first() else {
        app.show_settings();
        return Ok(());
    };
    let key = Key::named(name)
        .ok_or_else(|| format!("configuração desconhecida: {name} — /settings lista todas"))?;
    match args.get(1) {
        Some(value) => app.change_setting(key, value),
        // O tema se escolhe na janela dele, vendo cada um.
        None if key == Key::Theme => {
            app.show_themes();
            Ok(())
        }
        None => {
            let line = app.setting_line(key);
            app.notify(line, NoticeLevel::Info);
            Ok(())
        }
    }
}

fn default_agent(app: &mut App, args: &[String]) -> Result<(), String> {
    let Some(name) = args.first() else {
        let said = match (app.chosen_default_agent(), app.default_agent()) {
            (Some(profile), _) => format!("agente padrão: {}", profile.settings.name),
            (None, Some(profile)) => format!(
                "agente padrão: o primeiro instalado ({}) — /default-agent <perfil> define outro",
                profile.settings.name
            ),
            (None, None) => "agente padrão: nenhum perfil existe".to_string(),
        };
        app.notify(said, NoticeLevel::Info);
        return Ok(());
    };
    if matches!(
        name.trim().to_lowercase().as_str(),
        "nenhum" | "padrão" | "padrao"
    ) {
        return app.set_default_agent(None);
    }
    let id = app.profile_named(name)?;
    app.set_default_agent(Some(id))
}

fn usage(app: &mut App, _: &[String]) -> Result<(), String> {
    app.show_usage();
    Ok(())
}

/// `/memory [ação] [texto]`.
fn memory(app: &mut App, args: &[String]) -> Result<(), String> {
    let Some(action) = args.first() else {
        return app.show_memory();
    };
    let rest = args.get(1).map_or("", String::as_str);
    let unexpected = |action: &str| {
        if rest.trim().is_empty() {
            Ok(())
        } else {
            Err(format!("/memory {action} não recebe mais nada"))
        }
    };
    match action.trim().to_lowercase().as_str() {
        "init" => unexpected("init").and_then(|()| app.memory_init()),
        "add" => app.memory_add(rest),
        "search" => app.memory_search(rest),
        "cite" => app.memory_cite(rest),
        "consolidate" => unexpected("consolidate").and_then(|()| app.memory_consolidate()),
        other => Err(unknown_memory_action(other)),
    }
}

fn unknown_memory_action(action: &str) -> String {
    let known: Vec<&str> = MEMORY_ACTIONS.iter().map(|(name, _)| *name).collect();
    format!(
        "\"{action}\" não é uma ação da memória (ações: {})",
        known.join(", ")
    )
}

fn team(app: &mut App, args: &[String]) -> Result<(), String> {
    let Some(action) = args.first() else {
        return app.show_team();
    };
    let rest = args.get(1).map_or("", String::as_str);
    let unexpected = |action: &str| {
        if rest.trim().is_empty() {
            Ok(())
        } else {
            Err(format!("/team {action} não recebe mais nada"))
        }
    };
    match action.trim().to_lowercase().as_str() {
        "init" => unexpected("init").and_then(|()| app.team_init()),
        "plan" => app.team_plan(rest),
        "run" => unexpected("run").and_then(|()| app.team_request_run()),
        "cancel" => unexpected("cancel").and_then(|()| app.team_request_cancel()),
        "done" => app.team_done(rest.trim()),
        "retry" => app.team_retry(rest.trim()),
        other => Err(unknown_team_action(other)),
    }
}

fn unknown_team_action(action: &str) -> String {
    let known: Vec<&str> = TEAM_ACTIONS.iter().map(|(name, _)| *name).collect();
    format!(
        "\"{action}\" não é uma ação da equipe (ações: {})",
        known.join(", ")
    )
}

/// `/clear`: limpar o contexto encerra um processo, e por isso pede
/// confirmação.
fn clear(app: &mut App, _: &[String]) -> Result<(), String> {
    let tab = app
        .active_tab()
        .ok_or_else(|| "nenhuma aba aberta".to_string())?;
    let (id, label, is_agent) = (tab.terminal, tab.label.clone(), tab.agent.is_some());
    if !is_agent {
        return Err(format!("{label} não é um agente"));
    }
    // O que impediria a limpeza é dito antes de pedir a confirmação.
    if let Some(task) = app.team_task_of(id) {
        return Err(format!(
            "{label} faz a tarefa {task} do plano de equipe: limpe depois dela, ou /team cancel"
        ));
    }
    app.clear_obstacle(id)?;
    app.set_overlay(Overlay::Confirm(Confirm::ClearAgent(id)));
    Ok(())
}

/// `value` pede o padrão do CLI? Vale com ou sem o til.
fn is_default(value: &str) -> bool {
    matches!(
        value.trim().to_lowercase().as_str(),
        "padrão" | "padrao" | "default"
    )
}

/// Como um modelo ou nível escolhido é dito no aviso.
fn shown_choice(value: &str) -> String {
    if value.is_empty() {
        "padrão do CLI".to_string()
    } else {
        value.to_string()
    }
}

fn list_agents(app: &mut App, _: &[String]) -> Result<(), String> {
    let lines = agent_lines(app);
    app.show_info("Agentes".to_string(), lines);
    Ok(())
}

fn create_terminal(app: &mut App, _: &[String]) -> Result<(), String> {
    app.open(LaunchTarget::Shell)
}

fn close_tab_command(app: &mut App, args: &[String]) -> Result<(), String> {
    let id = app.tab_or_active(args)?.terminal;
    if app.terminal(id).is_some_and(Terminal::is_running) {
        app.set_overlay(Overlay::Confirm(Confirm::CloseTab(id)));
    } else {
        app.close_tab(id);
    }
    Ok(())
}

fn quit(app: &mut App, _: &[String]) -> Result<(), String> {
    app.apply(Action::Quit);
    Ok(())
}

// -- textos das janelas de informação -----------------------------------------

/// A lista de todos os comandos, para `/help`.
fn library_lines(app: &App) -> Vec<InfoLine> {
    let mut lines = Vec::new();
    for command in registry().iter() {
        let muted = match command.availability {
            Availability::Planned { .. } => true,
            Availability::Ready => !app.has(command.context),
        };
        lines.push(InfoLine::Row {
            left: command.syntax(),
            right: listed(command),
            muted,
        });
    }
    lines.push(InfoLine::Blank);
    for text in [
        "/ abre esta biblioteca: Tab completa, Enter executa.",
        "/help <comando> detalha um comando. As teclas estão em ?",
        "//texto envia /texto ao agente (os comandos do próprio CLI).",
        "Apagados: os que pedem outra seleção (um chat, uma aba de agente).",
    ] {
        lines.push(InfoLine::Text(text.to_string()));
    }
    lines
}

/// O que a lista diz de um comando, ao lado da sintaxe: a fase em que ele
/// chega (se ainda não existe), a descrição e os apelidos.
fn listed(command: &Command<Handler>) -> String {
    let mut text = match command.availability {
        Availability::Planned { phase, .. } => format!("Fase {phase} · {}", command.summary),
        Availability::Ready => command.summary.to_string(),
    };
    for alias in command.aliases {
        text.push_str(&format!(" · /{alias}"));
    }
    text
}

/// O detalhe de um comando, para `/help <comando>`.
fn command_lines(command: &Command<Handler>) -> Vec<InfoLine> {
    let row = |left: &str, right: String| InfoLine::Row {
        left: left.to_string(),
        right,
        muted: false,
    };
    let mut lines = vec![
        InfoLine::Heading(command.syntax()),
        InfoLine::Text(format!("{}.", command.summary)),
    ];
    if let Availability::Planned { phase, topic } = command.availability {
        lines.push(InfoLine::Text(format!(
            "Ainda não existe: chega na Fase {phase} ({topic})."
        )));
    }
    lines.push(InfoLine::Blank);
    for arg in command.args {
        lines.push(row(arg.name, arg.help.to_string()));
    }
    if !command.aliases.is_empty() {
        let aliases: Vec<String> = command.aliases.iter().map(|a| format!("/{a}")).collect();
        lines.push(row("apelido", aliases.join(" ")));
    }
    if let Some(requirement) = command.context.requirement() {
        lines.push(row("contexto", requirement.to_string()));
    }
    if !command.details.is_empty() {
        if !matches!(lines.last(), Some(InfoLine::Blank)) {
            lines.push(InfoLine::Blank);
        }
        lines.extend(
            command
                .details
                .iter()
                .map(|text| InfoLine::Text((*text).to_string())),
        );
    }
    while matches!(lines.last(), Some(InfoLine::Blank)) {
        lines.pop();
    }
    lines
}

/// Os agentes abertos, em todos os chats, e os perfis, para `/list-agents`.
fn agent_lines(app: &App) -> Vec<InfoLine> {
    let mut lines = vec![InfoLine::Heading("Agentes abertos".to_string())];
    let mut open = 0;
    for chat in app.chats() {
        for tab in chat.agents() {
            open += 1;
            let status = app.state_line(tab);
            lines.push(InfoLine::Row {
                left: tab.label.clone(),
                right: format!("chat {:02} · {} · {status}", chat.id(), chat.name()),
                muted: !app.terminal(tab.terminal).is_some_and(Terminal::is_running),
            });
        }
    }
    if open == 0 {
        lines.push(InfoLine::Text(
            "Nenhum. /add-agent abre um no chat selecionado.".to_string(),
        ));
    } else {
        // A lista é montada ao abrir e não acompanha os agentes.
        lines.push(InfoLine::Text(
            "Estados de quando esta lista foi aberta; o cabeçalho e as abas acompanham."
                .to_string(),
        ));
    }
    lines.push(InfoLine::Blank);
    lines.push(InfoLine::Heading("Perfis".to_string()));
    // O mesmo que o seletor mostra de cada perfil: o que ele pede ao CLI
    // ou o motivo de não poder ser aberto.
    for entry in app.launcher_entries() {
        if !matches!(entry.target, LaunchTarget::Profile(_)) {
            continue;
        }
        let mut right = entry.detail.clone();
        if !entry.unattended.is_empty() {
            right.push_str(" · confirmações reduzidas");
        }
        lines.push(InfoLine::Row {
            left: entry.label.clone(),
            right,
            muted: !entry.is_available(),
        });
    }
    if app.profiles().is_empty() {
        lines.push(InfoLine::Text("Nenhum. /create-agent cria um.".to_string()));
    }
    lines.push(InfoLine::Blank);
    lines.push(InfoLine::Heading("Indicadores de estado".to_string()));
    for (_, mark, meaning) in STATE_LEGEND {
        lines.push(InfoLine::Row {
            left: (*mark).to_string(),
            right: (*meaning).to_string(),
            muted: false,
        });
    }
    lines.push(InfoLine::Text(
        "O estado vem do que o agente informa; sem isso, fica N/D.".to_string(),
    ));
    lines
}

/// A legenda dos indicadores de estado: o estado, a marca por extenso e o
/// que quer dizer. As marcas e as cores estão em `tui::indicator`, e um
/// teste de lá confere uma coisa com a outra.
pub const STATE_LEGEND: &[(AgentState, &str, &str)] = &[
    (AgentState::Working, "● verde, piscando", "trabalhando"),
    (
        AgentState::Completed,
        "● laranja",
        "concluído: há um resultado para ver",
    ),
    (
        AgentState::AwaitingApproval,
        "▲ laranja, piscando",
        "aguardando aprovação",
    ),
    (
        AgentState::AwaitingInput,
        "? laranja, piscando",
        "aguardando resposta ou login",
    ),
    (AgentState::Error, "● vermelho", "erro"),
    (AgentState::Stopped, "■ cinza", "encerrado"),
    (AgentState::Idle, "● cinza", "ocioso"),
    (
        AgentState::Unknown,
        "● azul",
        "em execução, estado não informado (N/D)",
    ),
    (AgentState::Starting, "○ azul", "iniciando"),
];

// -- a aplicação, vista pelos comandos -------------------------------------------

/// Escolhe pelo nome entre `items`: vale o nome exato; sem ele, o único que
/// só difere em maiúsculas. `Err(true)` quando mais de um serve.
fn pick_by_name<T: Copy>(items: impl Iterator<Item = (T, String)>, name: &str) -> Result<T, bool> {
    let wanted = name.trim();
    let lowered = wanted.to_lowercase();
    let mut loose = Vec::new();
    for (id, candidate) in items {
        if candidate == wanted {
            return Ok(id);
        }
        if candidate.to_lowercase() == lowered {
            loose.push(id);
        }
    }
    match loose.as_slice() {
        [only] => Ok(*only),
        [] => Err(false),
        _ => Err(true),
    }
}

impl App {
    /// Executa uma linha de comando (`/nome argumentos`). O erro é o texto a
    /// mostrar a quem digitou; nada foi feito quando ele é devolvido.
    pub fn run_command_line(&mut self, line: &str) -> Result<(), String> {
        let invocation = parser::parse(registry(), line).map_err(|error| error.to_string())?;
        parser::check(&invocation, self).map_err(|error| error.to_string())?;
        tracing::debug!(command = invocation.command.name, "comando");
        (invocation.command.handler)(self, &invocation.args)
    }

    fn session_named(&self, name: &str) -> Result<SessionId, String> {
        let sessions = self.projects().map(|s| (s.id, s.name.clone()));
        pick_by_name(sessions, name).map_err(|ambiguous| {
            if ambiguous {
                format!(
                    "há mais de uma sessão chamada \"{}\": selecione-a e use o comando sem o nome",
                    name.trim()
                )
            } else {
                format!("nenhuma sessão chamada \"{}\"", name.trim())
            }
        })
    }

    fn chat_numbered(&self, text: &str) -> Result<ChatId, String> {
        let number: u32 = text
            .trim()
            .parse()
            .map_err(|_| format!("\"{}\" não é o número de um chat", text.trim()))?;
        let id = ChatId(number);
        self.chat(id)
            .map(|_| id)
            .ok_or_else(|| format!("não existe o chat {number:02}"))
    }

    fn profile_named(&self, name: &str) -> Result<ProfileId, String> {
        let profiles = self
            .profiles
            .iter()
            .map(|profile| (profile.id, profile.settings.name.clone()));
        pick_by_name(profiles, name).map_err(|ambiguous| {
            if ambiguous {
                format!(
                    "há mais de um perfil chamado \"{}\": escreva o nome exato",
                    name.trim()
                )
            } else {
                format!("nenhum perfil chamado \"{}\"", name.trim())
            }
        })
    }

    /// O perfil informado ou, sem argumento, o do agente da aba ativa.
    fn profile_or_active(&self, args: &[String], syntax: &str) -> Result<ProfileId, String> {
        if let Some(name) = args.first() {
            return self.profile_named(name);
        }
        let agent = self
            .active_tab()
            .and_then(|tab| tab.agent.as_ref())
            .ok_or_else(|| format!("informe o perfil: {syntax}"))?;
        self.profile(agent.profile)
            .map(|profile| profile.id)
            .ok_or_else(|| format!("o perfil \"{}\" não existe mais", agent.profile_name))
    }

    /// O perfil do agente da aba ativa.
    fn active_profile(&self) -> Result<Profile, String> {
        let agent = self
            .active_tab()
            .and_then(|tab| tab.agent.as_ref())
            .ok_or("a aba ativa não é de um agente")?;
        self.profile(agent.profile)
            .cloned()
            .ok_or_else(|| format!("o perfil \"{}\" não existe mais", agent.profile_name))
    }

    /// O modelo do agente da aba ativa no catálogo do CLI: o que o perfil
    /// pede ou, sem pedido, o que o CLI diz estar usando.
    fn active_model_entry(&self) -> Option<&ModelEntry> {
        let Some(Lookup::Ready(models)) = self.models() else {
            return None;
        };
        let agent = self.active_tab()?.agent.as_ref()?;
        let asked = self
            .profile(agent.profile)
            .map(|profile| profile.settings.model.clone())
            .filter(|model| !model.is_empty());
        let name = asked.or_else(|| agent.model_shown().map(|(model, _)| model))?;
        catalog::find(models, &name)
    }

    /// O que dizer, na biblioteca de comandos, da lista que o CLI fornece
    /// para um argumento. `None`: a lista está completa, ou não depende do
    /// CLI.
    pub(super) fn list_status(&self, kind: ArgKind) -> Option<String> {
        let agent = self.active_tab()?.agent.as_ref()?;
        let adapter = agent.provider.adapter();
        let cli = adapter.display_name();
        // Níveis fixos, listados na ajuda do CLI, não dependem de pergunta.
        match kind {
            ArgKind::Model => {}
            ArgKind::Effort if adapter.efforts().is_empty() => {}
            _ => return None,
        }
        if adapter.models_query().is_none() {
            return Some(match kind {
                ArgKind::Model => format!("o {cli} não lista os modelos; escreva o nome"),
                _ => format!("o {cli} não lista os níveis; escreva o nível"),
            });
        }
        match self.models() {
            Some(Lookup::Loading) => Some(format!("perguntando ao {cli} o que ele oferece")),
            // O que fazer vem antes do motivo, que pode ser longo.
            Some(Lookup::Failed(error)) => Some(match kind {
                ArgKind::Model => format!("escreva o nome — sem lista: {error}"),
                _ => format!("escreva o nível — sem lista: {error}"),
            }),
            Some(Lookup::Ready(_)) if kind == ArgKind::Effort => match self.active_model_entry() {
                Some(entry) => Some(format!("níveis que o modelo {} aceita", entry.id)),
                None => Some("níveis de todos os modelos; cada modelo aceita os seus".to_string()),
            },
            Some(Lookup::Ready(_)) | None => None,
        }
    }

    /// As opções de modelo para o agente da aba ativa: o padrão do CLI e o
    /// que o CLI lista.
    /// As escolhas que a conversa da aba ativa oferece em `kind`. `None`:
    /// a aba não é de chat.
    fn talk_candidates(&self, kind: SettingKind) -> Option<Vec<Candidate>> {
        let talk = self.active_talk()?;
        let Some(setting) = talk.setting(kind) else {
            return Some(Vec::new());
        };
        Some(
            setting
                .choices
                .iter()
                .map(|(value, name)| {
                    let name = if name == value { "" } else { name.as_str() };
                    let detail = match (*value == setting.current, name.is_empty()) {
                        (true, true) => "em uso".to_string(),
                        (true, false) => format!("em uso · {name}"),
                        (false, _) => name.to_string(),
                    };
                    Candidate::new(value.as_str(), detail)
                })
                .collect(),
        )
    }

    fn model_candidates(&self) -> Vec<Candidate> {
        if let Some(candidates) = self.talk_candidates(SettingKind::Model) {
            return candidates;
        }
        let current = self
            .active_profile()
            .map(|profile| profile.settings.model)
            .unwrap_or_default();
        let mark = |chosen: bool, detail: String| match (chosen, detail.is_empty()) {
            (false, _) => detail,
            (true, true) => "no perfil".to_string(),
            (true, false) => format!("no perfil · {detail}"),
        };
        let mut options = vec![Candidate::new(
            DEFAULT_CHOICE,
            mark(current.is_empty(), "deixa a escolha com o CLI".to_string()),
        )];
        let models = match self.models() {
            Some(Lookup::Ready(models)) => models.as_slice(),
            _ => &[],
        };
        let mut listed = false;
        for entry in models
            .iter()
            .filter(|entry| !entry.hidden || entry.id == current)
        {
            let chosen = entry.id == current;
            listed |= chosen;
            let detail = if entry.description.is_empty() {
                entry.name.clone()
            } else if entry.name.is_empty() || entry.name == entry.id {
                entry.description.clone()
            } else {
                format!("{} · {}", entry.name, entry.description)
            };
            options.push(Candidate::new(&entry.id, mark(chosen, detail)));
        }
        // O modelo do perfil aparece mesmo que o CLI não o liste.
        if !current.is_empty() && !listed {
            options.insert(1, Candidate::new(&current, mark(true, String::new())));
        }
        options
    }

    /// As opções de esforço para o agente da aba ativa.
    fn effort_candidates(&self) -> Vec<Candidate> {
        if let Some(candidates) = self.talk_candidates(SettingKind::Effort) {
            return candidates;
        }
        let Ok(profile) = self.active_profile() else {
            return Vec::new();
        };
        let current = profile.settings.effort;
        let mark = |chosen: bool, detail: &str| match (chosen, detail.is_empty()) {
            (false, _) => detail.to_string(),
            (true, true) => "no perfil".to_string(),
            (true, false) => format!("no perfil · {detail}"),
        };
        let mut options = vec![Candidate::new(
            DEFAULT_CHOICE,
            mark(current.is_empty(), "deixa a escolha com o CLI"),
        )];
        let fixed = profile.settings.provider.adapter().efforts();
        let mut levels: Vec<(String, String)> = Vec::new();
        if !fixed.is_empty() {
            levels.extend(
                fixed
                    .iter()
                    .map(|level| ((*level).to_string(), String::new())),
            );
        } else if let Some(entry) = self.active_model_entry() {
            for effort in &entry.efforts {
                let default = entry.default_effort.as_deref() == Some(effort.level.as_str());
                let detail = match (default, effort.description.is_empty()) {
                    (true, true) => "padrão do modelo".to_string(),
                    (true, false) => format!("padrão do modelo · {}", effort.description),
                    (false, _) => effort.description.clone(),
                };
                levels.push((effort.level.clone(), detail));
            }
        } else if let Some(Lookup::Ready(models)) = self.models() {
            // Sem saber o modelo: os níveis de todos, sem repetir.
            for effort in models
                .iter()
                .filter(|entry| !entry.hidden)
                .flat_map(|entry| &entry.efforts)
            {
                if !levels.iter().any(|(level, _)| *level == effort.level) {
                    levels.push((effort.level.clone(), "depende do modelo".to_string()));
                }
            }
        }
        let mut listed = false;
        for (level, detail) in levels {
            let chosen = level == current;
            listed |= chosen;
            options.push(Candidate::new(level, mark(chosen, &detail)));
        }
        if !current.is_empty() && !listed {
            options.insert(1, Candidate::new(&current, mark(true, "")));
        }
        options
    }

    /// Por que `value` não serve de nível de esforço para o agente da aba
    /// ativa. `None`: serve, ou não há como conferir.
    fn effort_problem(&self, value: &str) -> Option<String> {
        let value = value.trim();
        if is_default(value) {
            return None;
        }
        let agent = self.active_tab()?.agent.as_ref()?;
        let fixed = agent.provider.adapter().efforts();
        if !fixed.is_empty() {
            return (!fixed.contains(&value)).then(|| {
                format!(
                    "{value} não é um nível deste CLI (valem: {})",
                    fixed.join(", ")
                )
            });
        }
        // Os níveis dependem do modelo: só são conferidos quando o CLI já
        // disse quais o modelo do perfil aceita.
        let entry = self.active_model_entry()?;
        (entry.accepts(value) == Some(false)).then(|| {
            let accepted: Vec<&str> = entry.efforts.iter().map(|e| e.level.as_str()).collect();
            format!(
                "o modelo {} não aceita {value} (valem: {})",
                entry.id,
                accepted.join(", ")
            )
        })
    }

    /// A aba do chat selecionado na posição informada (1, 2, …).
    fn tab_at(&self, text: &str) -> Result<&Tab, String> {
        let tabs = self.tabs();
        let position: usize = text
            .trim()
            .parse()
            .map_err(|_| format!("\"{}\" não é a posição de uma aba", text.trim()))?;
        position
            .checked_sub(1)
            .and_then(|index| tabs.get(index))
            .ok_or_else(|| match tabs.len() {
                0 => "o chat selecionado não tem abas".to_string(),
                1 => "o chat selecionado só tem a aba 1".to_string(),
                count => format!("o chat selecionado tem as abas 1 a {count}"),
            })
    }

    /// O estado de uma aba em uma lista: por extenso, ou o que se sabe do
    /// processo quando o programa não informa nada.
    fn state_line(&self, tab: &Tab) -> String {
        match self.tab_state(tab) {
            AgentState::Unknown => format!("em execução · estado {UNAVAILABLE}"),
            _ => self.state_text(tab),
        }
    }

    /// A aba informada ou, sem argumento, a ativa.
    fn tab_or_active(&self, args: &[String]) -> Result<&Tab, String> {
        match args.first() {
            Some(position) => self.tab_at(position),
            None => self
                .active_tab()
                .ok_or_else(|| "o chat selecionado não tem abas".to_string()),
        }
    }

    /// O usuário confirmou encerrar o agente: o processo termina e a aba
    /// fica, com o que já estava na tela.
    pub(super) fn stop_agent(&mut self, id: TerminalId) {
        if self.stop_talk(id) {
            return;
        }
        // O processo pode ter terminado sozinho enquanto a confirmação estava
        // aberta: aí não foi a pedido, e o código de saída dele continua
        // contando como o que é (uma falha, se for o caso).
        if !self.manager.get(id).is_some_and(Terminal::is_running) {
            return;
        }
        self.mark_tab(id, |tab| {
            tab.stopped = true;
            true
        });
        if let Some(terminal) = self.manager.get(id) {
            terminal.stop();
        }
    }
}

impl Catalog for App {
    fn has(&self, context: Context) -> bool {
        match context {
            Context::Any => true,
            Context::Session => self.selected_session().is_some(),
            Context::Chat => self.selected_chat().is_some(),
            Context::Tab => self.active_tab().is_some(),
            Context::AgentTab => self.active_tab().is_some_and(|tab| tab.agent.is_some()),
            Context::Agent => {
                self.active_tab().is_some_and(|tab| tab.agent.is_some())
                    || (self.is_home() && self.home_agent().is_some())
            }
        }
    }

    fn candidates(&self, kind: ArgKind) -> Vec<Candidate> {
        match kind {
            ArgKind::Session => self
                .sessions
                .iter()
                .map(|session| Candidate::new(&session.name, display_path(&session.project_dir)))
                .collect(),
            ArgKind::Chat => {
                // Os chats da sessão selecionada vêm primeiro.
                let here = self.selected_session().map(|session| session.id);
                let entry = |chat: &super::Chat| {
                    let session = self
                        .session(chat.session())
                        .map_or("", |session| session.name.as_str());
                    Candidate::new(
                        chat.id().0.to_string(),
                        format!("{} · {session}", chat.name()),
                    )
                };
                let (mut near, far): (Vec<_>, Vec<_>) = self
                    .chats
                    .iter()
                    .partition(|chat| Some(chat.session()) == here);
                near.extend(far);
                near.into_iter().map(entry).collect()
            }
            ArgKind::Profile => self
                .profiles
                .iter()
                .map(|profile| {
                    Candidate::new(
                        &profile.settings.name,
                        profile.settings.provider.adapter().display_name(),
                    )
                })
                .collect(),
            ArgKind::Tab => self
                .tabs()
                .iter()
                .enumerate()
                .map(|(index, tab)| {
                    let status = self.state_line(tab);
                    Candidate::new((index + 1).to_string(), format!("{} · {status}", tab.label))
                })
                .collect(),
            ArgKind::Command => registry()
                .iter()
                .map(|command| Candidate::new(command.name, command.summary))
                .collect(),
            // Nomes de modelos e níveis de esforço não são inventados aqui:
            // vêm do que cada CLI lista.
            ArgKind::Model => self.model_candidates(),
            ArgKind::Effort => self.effort_candidates(),
            ArgKind::Mode => self.talk_candidates(SettingKind::Mode).unwrap_or_default(),
            ArgKind::Setting => Key::all()
                .map(|key| {
                    let spec = key.spec();
                    let (value, source) = self.settings().value(key);
                    Candidate::new(
                        spec.name,
                        format!("{} · {}", spec.shown(value), source.label()),
                    )
                })
                .collect(),
            ArgKind::MemoryAction => MEMORY_ACTIONS
                .iter()
                .map(|(name, what)| Candidate::new(*name, *what))
                .collect(),
            ArgKind::TeamAction => TEAM_ACTIONS
                .iter()
                .map(|(name, what)| Candidate::new(*name, *what))
                .collect(),
            ArgKind::Text => Vec::new(),
        }
    }

    fn check(&self, kind: ArgKind, value: &str) -> Result<(), String> {
        match kind {
            ArgKind::Session => self.session_named(value).map(drop),
            ArgKind::Chat => self.chat_numbered(value).map(drop),
            ArgKind::Profile => self.profile_named(value).map(drop),
            ArgKind::Tab => self.tab_at(value).map(drop),
            ArgKind::Command => {
                let name = value.trim().trim_start_matches('/');
                match registry().find(name) {
                    Some(_) => Ok(()),
                    None => Err(format!("comando desconhecido: /{name}")),
                }
            }
            // Um modelo fora da lista é aceito: o CLT não conhece todos.
            ArgKind::Text | ArgKind::Model | ArgKind::Mode => Ok(()),
            // No chat, quem confere é a conversa, ao trocar.
            // No chat, quem confere é a conversa, ao trocar.
            ArgKind::Effort if self.active_talk().is_some() => Ok(()),
            ArgKind::Effort => self.effort_problem(value).map_or(Ok(()), Err),
            ArgKind::Setting => match Key::named(value) {
                Some(_) => Ok(()),
                None => Err(format!("configuração desconhecida: {}", value.trim())),
            },
            ArgKind::MemoryAction => {
                let wanted = value.trim().to_lowercase();
                if MEMORY_ACTIONS.iter().any(|(name, _)| *name == wanted) {
                    Ok(())
                } else {
                    Err(unknown_memory_action(value.trim()))
                }
            }
            ArgKind::TeamAction => {
                let wanted = value.trim().to_lowercase();
                if TEAM_ACTIONS.iter().any(|(name, _)| *name == wanted) {
                    Ok(())
                } else {
                    Err(unknown_team_action(value.trim()))
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_of_the_library_is_registered() {
        let declared = library();
        let registry = registry();
        assert_eq!(registry.len(), declared.len());
        let names: Vec<&str> = registry.iter().map(|command| command.name).collect();
        // A ordem da especificação é a ordem da listagem.
        assert_eq!(
            names,
            [
                "help",
                "create-session",
                "rename-session",
                "remove-session",
                "create-chat",
                "conversa",
                "rename-chat",
                "remove-chat",
                "create-agent",
                "edit-agent",
                "remove-agent",
                "add-agent",
                "stop-agent",
                "image",
                "resume-agent",
                "list-agents",
                "create-terminal",
                "close-tab",
                "model",
                "modo",
                "copiar",
                "diff",
                "usage",
                "memory",
                "clear",
                "team",
                "settings",
                "default-agent",
                "quit",
            ]
        );
        for command in &declared {
            for alias in command.aliases {
                assert_eq!(registry.find(alias).map(|c| c.name), Some(command.name));
            }
        }
    }

    #[test]
    fn the_humorous_aliases_point_to_the_conventional_commands() {
        // Um comando, um nome: nenhum tem apelido.
        for command in registry().iter() {
            assert!(command.aliases.is_empty(), "/{}", command.name);
        }
    }

    #[test]
    fn what_depends_on_a_later_phase_is_marked_and_says_which() {
        let planned: Vec<(&str, u8)> = registry()
            .iter()
            .filter_map(|command| match command.availability {
                Availability::Planned { phase, .. } => Some((command.name, phase)),
                Availability::Ready => None,
            })
            .collect();
        // Todos os comandos da especificação existem: nenhum espera uma fase.
        assert_eq!(planned, []);
    }

    #[test]
    fn descriptions_fit_the_list() {
        // A lista tem 72 colunas úteis: a sintaxe (a coluna tem a largura da
        // maior), dois espaços e o resto — a fase, a descrição e os
        // apelidos. Nada pode ser cortado.
        let label = registry()
            .iter()
            .map(|command| command.syntax().chars().count())
            .max()
            .unwrap();
        assert!(label <= 26, "sintaxe longa demais: {label}");
        for command in registry().iter() {
            let text = listed(command);
            assert!(
                label + 2 + text.chars().count() <= 72,
                "/{}: não cabe na lista ({}): {text}",
                command.name,
                text.chars().count()
            );
            assert!(!command.summary.ends_with('.'), "/{}", command.name);
            // As linhas de detalhe do /help também não.
            for detail in command.details {
                assert!(detail.chars().count() <= 72, "/{}: {detail}", command.name);
            }
            for arg in command.args {
                let width = arg.name.chars().count().max(8) + 2 + arg.help.chars().count();
                assert!(width <= 72, "/{} {}: {}", command.name, arg.name, arg.help);
            }
        }
    }

    #[test]
    fn names_are_picked_exactly_or_by_the_only_loose_match() {
        let items = || {
            [(1, "Codex"), (2, "codex"), (3, "Claude")]
                .into_iter()
                .map(|(id, name)| (id, name.to_string()))
        };
        assert_eq!(pick_by_name(items(), "Codex"), Ok(1));
        assert_eq!(pick_by_name(items(), "codex"), Ok(2));
        assert_eq!(pick_by_name(items(), "CODEX"), Err(true));
        assert_eq!(pick_by_name(items(), " claude "), Ok(3));
        assert_eq!(pick_by_name(items(), "Gemini"), Err(false));
    }
}
