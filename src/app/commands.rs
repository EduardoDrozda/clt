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
use super::roles;
use super::team::ACTIONS as TEAM_ACTIONS;
use super::{Action, App, Confirm, LaunchTarget, Lookup, NoticeLevel, Overlay, Tab, unavailable};
use crate::agents::AgentState;
use crate::agents::catalog::{self, ModelEntry};
use crate::agents::{LaunchMode, Profile, ProfileId, Provider};
use crate::chats::{ChatId, Workplace};
use crate::commands::parser;
use crate::commands::{
    ArgKind, ArgSpec, Availability, Candidate, Catalog, Command, Context, Registry,
};
use crate::config::display_path;
use crate::config::settings::{Key, Value};
use crate::i18n::Text;
use crate::sessions::{SessionId, validate_name};
use crate::terminal::{Terminal, TerminalId};
use crate::{tr, trf, tx};

/// O que executa um comando: recebe a aplicação e os argumentos informados,
/// na ordem declarada. O erro é mostrado a quem digitou.
pub type Handler = fn(&mut App, &[String]) -> Result<(), String>;

const READY: Availability = Availability::Ready;
// Os argumentos. Todos são opcionais: sem eles, o comando age sobre o que
// está selecionado ou abre a janela em que o resto é informado.
const ARG_COMMAND: &[ArgSpec] = &[ArgSpec::optional(
    tx!("command", "comando"),
    ArgKind::Command,
    tx!(
        "command to detail; without it, lists all",
        "comando a detalhar; sem ele, lista todos"
    ),
)];
const ARG_IMAGE: &[ArgSpec] = &[ArgSpec::optional(
    tx!("path", "caminho"),
    ArgKind::Text,
    tx!("the image file", "o arquivo da imagem"),
)
.greedy()];
const ARG_SESSION_NAME: &[ArgSpec] = &[ArgSpec::optional(
    tx!("name", "nome"),
    ArgKind::Text,
    tx!(
        "session name; the project directory is asked next",
        "nome da sessão; o diretório do projeto é pedido em seguida"
    ),
)
.greedy()];
const ARG_SESSION_RENAME: &[ArgSpec] = &[ArgSpec::optional(
    tx!("name", "nome"),
    ArgKind::Text,
    tx!(
        "new session name; without it, opens the form",
        "novo nome da sessão; sem ele, abre o formulário"
    ),
)
.greedy()];
const ARG_SESSION: &[ArgSpec] = &[ArgSpec::optional(
    tx!("session", "sessão"),
    ArgKind::Session,
    tx!(
        "session name; without it, the selected one",
        "nome da sessão; sem ele, a selecionada"
    ),
)
.greedy()];
const ARG_CHAT_NAME: &[ArgSpec] = &[ArgSpec::optional(
    tx!("name", "nome"),
    ArgKind::Text,
    tx!(
        "chat name; without it, opens the form",
        "nome do chat; sem ele, abre o formulário"
    ),
)
.greedy()];
const ARG_CHAT_RENAME: &[ArgSpec] = &[ArgSpec::optional(
    tx!("name", "nome"),
    ArgKind::Text,
    tx!(
        "new chat name; without it, opens the form",
        "novo nome do chat; sem ele, abre o formulário"
    ),
)
.greedy()];
const ARG_CHAT: &[ArgSpec] = &[ArgSpec::optional(
    tx!("number", "número"),
    ArgKind::Chat,
    tx!(
        "chat number; without it, the selected one",
        "número do chat; sem ele, o selecionado"
    ),
)];
const ARG_PROFILE_NAME: &[ArgSpec] = &[ArgSpec::optional(
    tx!("name", "nome"),
    ArgKind::Text,
    tx!("name of the new profile", "nome do perfil novo"),
)
.greedy()];
const ARG_PROFILE: &[ArgSpec] = &[ArgSpec::optional(
    tx!("profile", "perfil"),
    ArgKind::Profile,
    tx!(
        "profile name; without it, the active tab's agent",
        "nome do perfil; sem ele, o do agente da aba ativa"
    ),
)
.greedy()];
const ARG_ROLE_NAME: &[ArgSpec] = &[ArgSpec::optional(
    tx!("name", "nome"),
    ArgKind::Text,
    tx!("name of the new role", "nome da role nova"),
)
.greedy()];
const ARG_ROLE: &[ArgSpec] = &[ArgSpec::optional(
    tx!("role", "role"),
    ArgKind::Role,
    tx!(
        "role name; without it, a list",
        "nome da role; sem ele, a lista"
    ),
)
.greedy()];
const ARG_ROLE_CHOICE: &[ArgSpec] = &[ArgSpec::optional(
    tx!("role", "role"),
    ArgKind::RoleChoice,
    tx!(
        "role name, or none; without it, a list",
        "nome da role, ou nenhuma; sem ele, a lista"
    ),
)
.greedy()];
const ARG_PROFILE_TO_OPEN: &[ArgSpec] = &[ArgSpec::optional(
    tx!("profile", "perfil"),
    ArgKind::Profile,
    tx!(
        "profile to open; without it, shows the picker",
        "perfil a abrir; sem ele, mostra o seletor"
    ),
)
.greedy()];
const ARG_DEFAULT_AGENT: &[ArgSpec] = &[ArgSpec::optional(
    tx!("profile", "perfil"),
    ArgKind::DefaultAgent,
    tx!(
        "default profile; none clears it; without it, shows it",
        "perfil padrão; nenhum desfaz; sem ele, diz qual é"
    ),
)
.greedy()];
const ARG_TAB: &[ArgSpec] = &[ArgSpec::optional(
    tx!("tab", "aba"),
    ArgKind::Tab,
    tx!(
        "tab position; without it, the active one",
        "posição da aba; sem ela, a ativa"
    ),
)];
const ARG_MODEL: &[ArgSpec] = &[
    ArgSpec::optional(
        tx!("model", "modelo"),
        ArgKind::Model,
        tx!(
            "name, default or current (keeps model); without it, a list",
            "nome, padrão ou atual (mantém o modelo); sem ele, a lista"
        ),
    ),
    ArgSpec::optional(
        tx!("effort", "esforço"),
        ArgKind::Effort,
        tx!(
            "level, or default; without it, what the model accepts",
            "nível, ou padrão; sem ele, os que o modelo aceita"
        ),
    ),
];
const ARG_COPY: &[ArgSpec] = &[ArgSpec::optional(
    tx!("what", "o quê"),
    ArgKind::Copy,
    tx!(
        "all, or a block number; without it, the last block",
        "tudo, ou o número do bloco; sem ele, o último bloco"
    ),
)];
const ARG_DIFF: &[ArgSpec] = &[ArgSpec::optional(
    tx!("file", "arquivo"),
    ArgKind::Text,
    tx!(
        "the path, or part of it; without it, the list",
        "o caminho, ou parte dele; sem ele, a lista"
    ),
)
.greedy()];
const ARG_MODE: &[ArgSpec] = &[ArgSpec::optional(
    tx!("mode", "modo"),
    ArgKind::Mode,
    tx!(
        "working mode; without it, shows what the agent offers",
        "modo de trabalho; sem ele, mostra os que o agente oferece"
    ),
)];

const ARG_SETTING: &[ArgSpec] = &[
    ArgSpec::optional(
        tx!("key", "chave"),
        ArgKind::Setting,
        tx!(
            "setting to view or change; without it, shows all",
            "configuração a ver ou mudar; sem ela, mostra todas"
        ),
    ),
    ArgSpec::optional(
        tx!("value", "valor"),
        ArgKind::SettingValue,
        tx!(
            "new value, or default; without it, shows the setting",
            "novo valor, ou padrão; sem ele, mostra a configuração"
        ),
    )
    .greedy(),
];

const ARG_TEAM: &[ArgSpec] = &[
    ArgSpec::optional(
        tx!("action", "ação"),
        ArgKind::TeamAction,
        tx!(
            "what to do with the team; none shows all",
            "o que fazer com a equipe; sem ela, mostra tudo"
        ),
    ),
    ArgSpec::optional(
        tx!("text", "texto"),
        ArgKind::Text,
        tx!(
            "the goal (plan) or the task id (done, retry)",
            "o objetivo (plan) ou o id da tarefa (done, retry)"
        ),
    )
    .verbatim(),
];

const ARG_MEMORY: &[ArgSpec] = &[
    ArgSpec::optional(
        tx!("action", "ação"),
        ArgKind::MemoryAction,
        tx!(
            "init, add, search, cite, consolidate; none shows all",
            "init, add, search, cite, consolidate; sem ela, mostra tudo"
        ),
    ),
    ArgSpec::optional(
        tx!("text", "texto"),
        ArgKind::Text,
        tx!(
            "the note (add), terms (search) or number (cite)",
            "a nota (add), os termos (search) ou o número (cite)"
        ),
    )
    .verbatim(),
];

/// O valor que devolve a escolha ao CLI: o perfil deixa de pedir um modelo
/// ou um nível de esforço.
pub const DEFAULT_CHOICE: Text = tx!("default", "padrão");

/// Os comandos, na ordem em que são listados.
fn library() -> Vec<Command<Handler>> {
    vec![
        Command {
            name: "help",
            aliases: &[],
            summary: tx!(
                "List commands or detail one",
                "Lista os comandos ou detalha um"
            ),
            details: &[tx!(
                "CLT's keys are in another window: ?",
                "As teclas do CLT estão em outra janela: ?"
            )],
            args: ARG_COMMAND,
            context: Context::Any,
            availability: READY,
            handler: help,
        },
        Command {
            name: "create-session",
            aliases: &[],
            summary: tx!(
                "Create a session for a project",
                "Cria uma sessão para um projeto"
            ),
            details: &[
                tx!(
                    "Opens the new session form, with the name and project directory.",
                    "Abre o formulário de nova sessão, com o nome e o diretório do projeto."
                ),
                tx!(
                    "Without a name, the session takes the folder's name.",
                    "Sem nome, a sessão fica com o nome da pasta."
                ),
            ],
            args: ARG_SESSION_NAME,
            context: Context::Any,
            availability: READY,
            handler: create_session,
        },
        Command {
            name: "rename-session",
            aliases: &[],
            summary: tx!("Rename the current session", "Renomeia a sessão atual"),
            details: &[
                tx!(
                    "With a name, renames right away; without it, opens the form.",
                    "Com o nome, renomeia na hora; sem ele, abre o formulário."
                ),
                tx!(
                    "Also with the R key (uppercase), in Navigation.",
                    "Também pela tecla R (maiúscula), na Navegação."
                ),
            ],
            args: ARG_SESSION_RENAME,
            context: Context::Session,
            availability: READY,
            handler: rename_session,
        },
        Command {
            name: "remove-session",
            aliases: &[],
            summary: tx!(
                "Remove a session and its chats",
                "Remove uma sessão e os chats dela"
            ),
            details: &[
                tx!(
                    "Without a name, the session of the selected chat (also the D key).",
                    "Sem o nome, a sessão do chat selecionado (também a tecla D)."
                ),
                tx!("Asks for confirmation.", "Pede confirmação."),
                tx!(
                    "The project directory, branches and worktrees are left as they are.",
                    "O diretório do projeto, as branches e os worktrees ficam como estão."
                ),
            ],
            args: ARG_SESSION,
            context: Context::Any,
            availability: READY,
            handler: remove_session,
        },
        Command {
            name: "create-chat",
            aliases: &[],
            summary: tx!(
                "Create a chat in the current session",
                "Cria um chat na sessão atual"
            ),
            details: &[
                tx!(
                    "With a name, the chat is created in the session directory.",
                    "Com o nome, o chat é criado no diretório da sessão."
                ),
                tx!(
                    "Without it, opens the form, where you pick a branch or worktree.",
                    "Sem o nome, abre o formulário, em que se escolhe branch ou worktree."
                ),
                tx!(
                    "An unnamed chat uses the title its first tab gives itself.",
                    "Um chat sem nome usa o título que a primeira aba dá a si mesma."
                ),
            ],
            args: ARG_CHAT_NAME,
            context: Context::Session,
            availability: READY,
            handler: create_chat,
        },
        Command {
            name: "new-conversation",
            aliases: &[],
            summary: tx!(
                "Create a conversation outside sessions",
                "Cria uma conversa fora das sessões"
            ),
            details: &[
                tx!(
                    "It goes in the Conversations group, at the bottom of the sidebar.",
                    "A conversa fica no grupo Conversas, no fim da barra lateral."
                ),
                tx!(
                    "It belongs to no project: agents run in ~/.clt/conversas.",
                    "Não é de nenhum projeto: os agentes rodam em ~/.clt/conversas."
                ),
                tx!(
                    "Without a name, it uses the first prompt as its name.",
                    "Sem nome, ela usa o primeiro prompt como nome."
                ),
            ],
            args: ARG_CHAT_NAME,
            context: Context::Any,
            availability: READY,
            handler: new_talk,
        },
        Command {
            name: "rename-chat",
            aliases: &[],
            summary: tx!("Rename the selected chat", "Renomeia o chat selecionado"),
            details: &[
                tx!(
                    "With a name, renames right away; without it, opens the form.",
                    "Com o nome, renomeia na hora; sem ele, abre o formulário."
                ),
                tx!(
                    "The chosen name is fixed: it stops following the first tab.",
                    "O nome escolhido fica fixo: deixa de acompanhar a primeira aba."
                ),
                tx!(
                    "In the form, clearing the name restores the automatic one.",
                    "No formulário, apagar o nome devolve o chat ao nome automático."
                ),
                tx!(
                    "Also with the r key, with the chat selected.",
                    "Também pela tecla r, com o chat selecionado."
                ),
            ],
            args: ARG_CHAT_RENAME,
            context: Context::Chat,
            availability: READY,
            handler: rename_chat,
        },
        Command {
            name: "remove-chat",
            aliases: &[],
            summary: tx!("Remove a chat", "Remove um chat"),
            details: &[
                tx!("Asks for confirmation.", "Pede confirmação."),
                tx!(
                    "Project files, branches and worktrees are left as they are.",
                    "Os arquivos do projeto, as branches e os worktrees ficam como estão."
                ),
            ],
            args: ARG_CHAT,
            context: Context::Any,
            availability: READY,
            handler: remove_chat,
        },
        Command {
            name: "create-agent",
            aliases: &[],
            summary: tx!("Create an agent profile", "Cria um perfil de agente"),
            details: &[tx!(
                "Opens the profile form, where you pick the CLI, model and the rest.",
                "Abre o formulário de perfil; nele se escolhem o CLI, o modelo e o resto."
            )],
            args: ARG_PROFILE_NAME,
            context: Context::Any,
            availability: READY,
            handler: create_agent,
        },
        Command {
            name: "edit-agent",
            aliases: &[],
            summary: tx!("Edit an agent profile", "Edita um perfil de agente"),
            details: &[tx!(
                "Tabs already open with the profile don't change; new ones do.",
                "As abas já abertas com o perfil não mudam: vale para as próximas."
            )],
            args: ARG_PROFILE,
            context: Context::Any,
            availability: READY,
            handler: edit_agent,
        },
        Command {
            name: "remove-agent",
            aliases: &[],
            summary: tx!("Remove an agent profile", "Remove um perfil de agente"),
            details: &[
                tx!("Asks for confirmation.", "Pede confirmação."),
                tx!(
                    "Tabs open with the profile stay; nothing changes in the CLI.",
                    "As abas abertas com o perfil continuam; nada muda no CLI."
                ),
            ],
            args: ARG_PROFILE,
            context: Context::Any,
            availability: READY,
            handler: remove_agent,
        },
        Command {
            name: "create-role",
            aliases: &[],
            summary: tx!(
                "Create a role with its prompt",
                "Cria uma role com o prompt"
            ),
            details: &[
                tx!(
                    "A role is a name and instructions, not tied to a model: the same",
                    "Uma role é um nome e instruções, sem modelo: a mesma role serve"
                ),
                tx!(
                    "role works for a Claude, a Codex or an Antigravity agent.",
                    "a um agente do Claude, do Codex ou do Antigravity."
                ),
            ],
            args: ARG_ROLE_NAME,
            context: Context::Any,
            availability: READY,
            handler: roles::create,
        },
        Command {
            name: "edit-role",
            aliases: &[],
            summary: tx!("Edit a role", "Edita uma role"),
            details: &[
                tx!(
                    "Agents with the role get the new text the next time they open.",
                    "Os agentes com a role recebem o texto novo na próxima abertura."
                ),
                tx!(
                    "In a role that comes with CLT, clearing the text restores it.",
                    "Numa role que vem com o CLT, apagar o texto devolve o original."
                ),
            ],
            args: ARG_ROLE,
            context: Context::Any,
            availability: READY,
            handler: roles::edit,
        },
        Command {
            name: "remove-role",
            aliases: &[],
            summary: tx!("Remove a role", "Remove uma role"),
            details: &[
                tx!("Asks for confirmation.", "Pede confirmação."),
                tx!(
                    "Agents that had it keep only its name.",
                    "Os agentes que a tinham ficam só com o nome dela."
                ),
            ],
            args: ARG_ROLE,
            context: Context::Any,
            availability: READY,
            handler: roles::remove,
        },
        Command {
            name: "list-roles",
            aliases: &[],
            summary: tx!("Show the roles", "Mostra as roles"),
            details: &[],
            args: &[],
            context: Context::Any,
            availability: READY,
            handler: roles::list,
        },
        Command {
            name: "role",
            aliases: &[],
            summary: tx!("Give the agent a role", "Dá uma role ao agente"),
            details: &[
                tx!(
                    "For CLT chat tabs: the agent takes the role from the next",
                    "Vale para abas de chat do CLT: o agente assume a role a partir"
                ),
                tx!(
                    "prompt on, in this conversation only. The profile stays as is.",
                    "do próximo prompt, só nesta conversa. O perfil não muda."
                ),
                tx!("/role none takes it away.", "/role nenhuma tira a role."),
            ],
            args: ARG_ROLE_CHOICE,
            context: Context::Agent,
            availability: READY,
            handler: roles::assign,
        },
        Command {
            name: "add-agent",
            aliases: &[],
            summary: tx!(
                "Open an agent in the selected chat",
                "Abre um agente no chat selecionado"
            ),
            details: &[tx!(
                "The same profile can be opened more than once in a chat.",
                "O mesmo perfil pode ser aberto mais de uma vez no chat."
            )],
            args: ARG_PROFILE_TO_OPEN,
            context: Context::Chat,
            availability: READY,
            handler: add_agent,
        },
        Command {
            name: "stop-agent",
            aliases: &[],
            summary: tx!("Stop a tab's agent", "Encerra o agente de uma aba"),
            details: &[
                tx!("Asks for confirmation.", "Pede confirmação."),
                tx!(
                    "The process ends and the tab stays open, with what was on screen.",
                    "O processo é encerrado e a aba fica aberta, com o que já estava na tela."
                ),
                tx!(
                    "To close the tab: /close-tab.",
                    "Para fechar a aba: /close-tab."
                ),
            ],
            args: ARG_TAB,
            context: Context::Tab,
            availability: READY,
            handler: stop_agent,
        },
        Command {
            name: "image",
            aliases: &[],
            summary: tx!(
                "Attach an image to the prompt",
                "Anexa uma imagem ao prompt"
            ),
            details: &[
                tx!(
                    "Adds [imagem: path] to the input area; write your request and",
                    "Põe [imagem: caminho] na área de entrada; escreva o pedido e"
                ),
                tx!(
                    "send it. PNG, JPEG, GIF or WebP, up to 5 MB. You can also paste",
                    "envie. PNG, JPEG, GIF ou WebP, até 5 MB. Vale também colar ou"
                ),
                tx!(
                    "or drag the file into the terminal, in a chat tab.",
                    "arrastar o arquivo para o terminal, em uma aba de chat."
                ),
            ],
            args: ARG_IMAGE,
            context: Context::Chat,
            availability: READY,
            handler: attach_image,
        },
        Command {
            name: "resume-agent",
            aliases: &[],
            summary: tx!(
                "Resume a conversation saved by the CLI",
                "Retoma uma conversa guardada pelo CLI"
            ),
            details: &[
                tx!(
                    "In a saved tab, or one whose agent has ended, resumes its",
                    "Em uma aba guardada, ou de um agente que já encerrou, retoma a"
                ),
                tx!(
                    "conversation in place, by its identifier when CLT knows it.",
                    "conversa dela no lugar, pelo identificador quando o CLT o conhece."
                ),
                tx!(
                    "With a profile, or in a running tab, opens a new tab and asks",
                    "Com um perfil, ou em uma aba em execução, abre uma aba nova e pede"
                ),
                tx!(
                    "the CLI for its most recent saved conversation; it picks which.",
                    "ao CLI a conversa mais recente que ele guardou; qual, ele decide."
                ),
            ],
            args: ARG_PROFILE,
            context: Context::Chat,
            availability: READY,
            handler: resume_agent,
        },
        Command {
            name: "list-agents",
            aliases: &[],
            summary: tx!(
                "Show open agents and profiles",
                "Mostra os agentes abertos e os perfis"
            ),
            details: &[],

            args: &[],
            context: Context::Any,
            availability: READY,
            handler: list_agents,
        },
        Command {
            name: "create-terminal",
            aliases: &[],
            summary: tx!(
                "Open a shell in the selected chat",
                "Abre um shell no chat selecionado"
            ),
            details: &[],

            args: &[],
            context: Context::Chat,
            availability: READY,
            handler: create_terminal,
        },
        Command {
            name: "close-tab",
            aliases: &[],
            summary: tx!("Close a tab", "Fecha uma aba"),
            details: &[
                tx!(
                    "Works on any tab, agent or shell.",
                    "Vale para qualquer aba, de agente ou de shell."
                ),
                tx!(
                    "With the process running, asks for confirmation.",
                    "Com o processo em execução, pede confirmação."
                ),
            ],
            args: ARG_TAB,
            context: Context::Tab,
            availability: READY,
            handler: close_tab_command,
        },
        Command {
            name: "model",
            aliases: &[],
            summary: tx!(
                "Choose the agent's model and effort",
                "Escolhe o modelo e o esforço do agente"
            ),
            details: &[
                tx!(
                    "Changes the model and reasoning effort of the active tab's agent.",
                    "Muda o modelo e o esforço de raciocínio do agente da aba ativa."
                ),
                tx!(
                    "After you pick a model, the next list shows the effort levels",
                    "Escolhido o modelo, a lista seguinte é a dos níveis de esforço"
                ),
                tx!(
                    "it accepts; Esc keeps just the model.",
                    "que ele aceita; Esc fica só com o modelo."
                ),
                tx!(
                    "/model current <level> changes only the effort.",
                    "/model atual <nível> muda só o esforço."
                ),
                tx!(
                    "In a CLT chat it applies now and is saved. In a terminal, it",
                    "No chat do CLT vale na hora, e fica no perfil. No terminal, muda"
                ),
                tx!(
                    "changes the profile and applies next time: /resume-agent",
                    "o perfil e vale a partir da próxima abertura: /resume-agent"
                ),
                tx!(
                    "opens another tab with the new choice, continuing the chat.",
                    "abre outra aba, já com a escolha nova, continuando a conversa."
                ),
                tx!(
                    "Without a name, shows the models the CLI says it offers.",
                    "Sem o nome, mostra os modelos que o próprio CLI diz oferecer."
                ),
                tx!(
                    "/model default hands the choice back to the CLI.",
                    "/model padrão devolve a escolha ao CLI."
                ),
                tx!(
                    "To switch in the ongoing conversation, use the CLI's command:",
                    "Para trocar na conversa em andamento, use o comando do CLI:"
                ),
                tx!(
                    "//model, in the prompt, sends /model to the agent.",
                    "//model, no prompt, envia /model ao agente."
                ),
            ],
            args: ARG_MODEL,
            context: Context::Agent,
            availability: READY,
            handler: model,
        },
        Command {
            name: "mode",
            aliases: &[],
            summary: tx!("Agent permissions", "Permissões do agente"),
            details: &[
                tx!(
                    "For CLT chat tabs: switches, in the ongoing conversation,",
                    "Vale para abas de chat do CLT: troca, na conversa em andamento,"
                ),
                tx!(
                    "the mode the agent offers (how much it asks before acting,",
                    "o modo que o agente oferece (quanto ele pergunta antes de agir,"
                ),
                tx!(
                    "or plan only). Without a mode, shows what the agent offers.",
                    "ou só planejar). Sem o modo, mostra os que o agente oferece."
                ),
                tx!(
                    "The choice stays with this conversation, also after reopening CLT.",
                    "A escolha fica nesta conversa, também depois de reabrir o CLT."
                ),
                tx!(
                    "It is not saved in the profile: other conversations are unaffected.",
                    "Não vai para o perfil: as outras conversas não mudam."
                ),
            ],
            args: ARG_MODE,
            context: Context::Agent,
            availability: READY,
            handler: mode,
        },
        Command {
            name: "copy",
            aliases: &[],
            summary: tx!("Copy the agent's answer", "Copia a resposta do agente"),
            details: &[
                tx!(
                    "Copies the last code block of the latest answer (or the whole",
                    "Copia o último bloco de código da última resposta (ou ela"
                ),
                tx!(
                    "answer if there's no block). /copy all copies the answer;",
                    "inteira, se não há bloco). /copy tudo copia a resposta;"
                ),
                tx!(
                    "/copy 2, the second block. Same as Ctrl+Y in the chat.",
                    "/copy 2, o segundo bloco. O mesmo que Ctrl+Y no chat."
                ),
            ],
            args: ARG_COPY,
            context: Context::AgentTab,
            availability: READY,
            handler: copy,
        },
        Command {
            name: "diff",
            aliases: &[],
            summary: tx!(
                "Files changed in the chat folder",
                "Arquivos mudados na pasta do chat"
            ),
            details: &[
                tx!(
                    "Files changed since the last commit, in the chat folder (its",
                    "Os arquivos mudados desde o último commit, na pasta do chat (o"
                ),
                tx!(
                    "worktree, if any), with lines added and removed.",
                    "worktree dele, se houver), com as linhas a mais e a menos."
                ),
                tx!(
                    "Opens a panel on the right; Enter shows one file. Read-only.",
                    "Abre um painel à direita; Enter mostra um arquivo. Só lê."
                ),
            ],
            args: ARG_DIFF,
            context: Context::Chat,
            availability: READY,
            handler: diff,
        },
        Command {
            name: "files",
            aliases: &[],
            summary: tx!("Browse the chat folder", "Navega pela pasta do chat"),
            details: &[
                tx!(
                    "Opens a panel on the right with the folders and files of the chat",
                    "Abre um painel à direita com as pastas e os arquivos da pasta do"
                ),
                tx!(
                    "folder. A text file opens in an editor: Ctrl+S saves it.",
                    "chat. Um arquivo de texto abre no editor: Ctrl+S grava."
                ),
            ],
            args: &[],
            context: Context::Chat,
            availability: READY,
            handler: files,
        },
        Command {
            name: "usage",
            aliases: &[],
            summary: tx!(
                "Show agents' usage and context",
                "Mostra o uso e o contexto dos agentes"
            ),
            details: &[
                tx!(
                    "For the active tab's agent: model, tokens, context, subscription",
                    "Do agente da aba ativa: modelo, tokens, contexto, limites da"
                ),
                tx!(
                    "limits and local processor and memory use.",
                    "assinatura e o uso local de processador e memória."
                ),
                tx!(
                    "For other open agents: a summary.",
                    "Dos demais agentes abertos: um resumo."
                ),
                tx!(
                    "Also shows what CLT asked the CLI when opening the agent: the",
                    "Traz também o que o CLT pediu ao CLI ao abrir o agente: as"
                ),
                tx!(
                    "profile instructions and the project memory notice.",
                    "instruções do perfil e o aviso da memória do projeto."
                ),
                tx!(
                    "Only what the CLI reports is shown; the rest is N/D.",
                    "Só aparece o que o próprio CLI informa; o resto fica N/D."
                ),
            ],
            args: &[],
            context: Context::Any,
            availability: READY,
            handler: usage,
        },
        Command {
            name: "memory",
            aliases: &[],
            summary: tx!("Shared project memory", "Memória compartilhada do projeto"),
            details: &[
                tx!(
                    "Memory is Markdown files in .clt/memory, in the session",
                    "A memória são arquivos Markdown em .clt/memory, no diretório da"
                ),
                tx!(
                    "directory. With no arguments, shows files and what agents get.",
                    "sessão. Sem argumentos, mostra os arquivos e o que os agentes recebem."
                ),
                tx!(
                    "init creates the six starter files; never changes existing ones.",
                    "init cria os seis arquivos iniciais; nunca altera um que existe."
                ),
                tx!(
                    "add <text> appends a dated note to KNOWLEDGE.md.",
                    "add <texto> acrescenta uma nota datada a KNOWLEDGE.md."
                ),
                tx!(
                    "search <terms> looks through sections, sending agents nothing.",
                    "search <termos> procura nas seções, sem enviar nada a nenhum agente."
                ),
                tx!(
                    "cite <n> puts a reference to search result n in the prompt.",
                    "cite <n> põe no prompt a referência ao resultado n da busca."
                ),
                tx!(
                    "consolidate puts in the prompt a request for the agent to record",
                    "consolidate põe no prompt o pedido para o agente registrar o que"
                ),
                tx!(
                    "what the chat produced; you send it.",
                    "o chat produziu; quem envia é você."
                ),
                tx!(
                    "When opening an agent, CLT only says where memory is: the agent",
                    "Ao abrir um agente, o CLT só avisa onde a memória está: o conteúdo"
                ),
                tx!(
                    "reads the content when needed (memory.notice, in /settings).",
                    "é lido pelo agente quando ele precisa (memory.notice, em /settings)."
                ),
            ],
            args: ARG_MEMORY,
            context: Context::Session,
            availability: READY,
            handler: memory,
        },
        Command {
            name: "clear",
            aliases: &[],
            summary: tx!("Clear the agent's context", "Limpa o contexto do agente"),
            details: &[
                tx!(
                    "Ends the active tab's agent and opens another in the same tab,",
                    "Encerra o agente da aba ativa e abre outro na mesma aba, pelo mesmo"
                ),
                tx!(
                    "same profile, new conversation. Asks for confirmation.",
                    "perfil, com uma conversa nova. Pede confirmação."
                ),
                tx!(
                    "The previous conversation stays where the CLI keeps it; the",
                    "A conversa anterior continua onde o CLI a guarda; a memória do"
                ),
                tx!("project memory doesn't change.", "projeto não muda."),
                tx!(
                    "For the CLI's own clear command, without restarting: //clear.",
                    "Para o comando de limpar do próprio CLI, sem reiniciar: //clear."
                ),
            ],
            args: &[],
            context: Context::AgentTab,
            availability: READY,
            handler: clear,
        },
        Command {
            name: "team",
            aliases: &[],
            summary: tx!(
                "Team of agents: roles, work and plans",
                "Equipe de agentes: roles, trabalho e planos"
            ),
            details: &[
                tx!(
                    "on chooses this project's team: the roles, the agent of each one",
                    "on escolhe a equipe deste projeto: as roles, o agente de cada uma"
                ),
                tx!(
                    "and what each one does here; TechLead always takes part. It is",
                    "e o que cada uma faz aqui; a TechLead sempre participa. Fica em"
                ),
                tx!(
                    "kept in the project's .clt. Requires two or more agents.",
                    ".clt, no projeto. Requer dois ou mais agentes cadastrados."
                ),
                tx!(
                    "With it on, talk normally in the chat. When the request is ready,",
                    "Com ela ligada, converse normalmente no chat. Com o pedido pronto,"
                ),
                tx!(
                    "CLT asks you to confirm and hands it to TechLead, who divides it",
                    "o CLT pede a sua confirmação e o entrega à TechLead, que o divide"
                ),
                tx!(
                    "among the others; each one works in a tab, where you can talk to it.",
                    "entre os demais; cada um trabalha em uma aba, onde você fala com ele."
                ),
                tx!(
                    "start hands it over or continues; cancel pauses; chat-off turns the",
                    "start entrega ou continua; cancel põe em pausa; chat-off desliga a"
                ),
                tx!("team off in this chat only.", "equipe só neste chat."),
                tx!(
                    "The plan is .clt/chats/<chat>/plan.toml, in the chat directory:",
                    "O plano é o arquivo .clt/chats/<chat>/plan.toml, no diretório do chat:"
                ),
                tx!(
                    "a list of tasks, each with a role (or profile) and, if needed,",
                    "uma lista de tarefas, cada uma com uma role (ou perfil) e, se for o"
                ),
                tx!(
                    "the tasks it depends on. With no arguments, shows the plan, what",
                    "caso, as tarefas de que depende. Sem argumentos, mostra o plano, o que"
                ),
                tx!(
                    "is wrong with it and the current run.",
                    "há de errado nele e a execução em andamento."
                ),
                tx!(
                    "init creates the file from a template; plan <goal> puts in the",
                    "init cria o arquivo com um modelo; plan <objetivo> põe no prompt o"
                ),
                tx!(
                    "prompt a request for an agent to write it (you send it).",
                    "pedido para um agente escrevê-lo (quem envia é você)."
                ),
                tx!(
                    "run checks the plan and asks to confirm; then each task opens an",
                    "run confere o plano e pede confirmação; depois, cada tarefa abre um"
                ),
                tx!(
                    "agent in a chat tab, gets its request when the agent says it is",
                    "agente em uma aba do chat, recebe o pedido quando o agente informa que"
                ),
                tx!(
                    "ready and finishes when it writes the result file.",
                    "está pronto e termina quando ele escreve o arquivo de resultado."
                ),
                tx!(
                    "cancel ends the run and its agents. done <task> marks a task",
                    "cancel encerra a execução e os agentes dela. done <tarefa> dá uma"
                ),
                tx!(
                    "as complete; retry <task> opens another agent for one that",
                    "tarefa por concluída; retry <tarefa> abre outro agente para uma que"
                ),
                tx!("failed.", "falhou."),
                tx!(
                    "CLT doesn't answer approval requests or add permissions: each",
                    "O CLT não responde a pedidos de aprovação nem acrescenta permissões:"
                ),
                tx!(
                    "agent's profile applies (limits in /settings: team.*).",
                    "valem as do perfil de cada agente (limites em /settings: team.*)."
                ),
            ],
            args: ARG_TEAM,
            context: Context::Team,
            availability: READY,
            handler: team,
        },
        Command {
            name: "settings",
            aliases: &[],
            summary: tx!(
                "Show or change CLT settings",
                "Mostra ou muda as configurações do CLT"
            ),
            details: &[
                tx!(
                    "With no arguments, shows each setting, its value and source.",
                    "Sem argumentos, mostra cada configuração, o valor e de onde ele vem."
                ),
                tx!(
                    "With a key and a value, saves the change; default undoes it.",
                    "Com a chave e um valor, guarda a mudança; com padrão, a desfaz."
                ),
                tx!(
                    "What config.toml sets only changes in the file: CLT never edits it.",
                    "O que o config.toml define só muda no arquivo: o CLT não o altera."
                ),
            ],
            args: ARG_SETTING,
            context: Context::Any,
            availability: READY,
            handler: settings,
        },
        Command {
            name: "default-agent",
            aliases: &[],
            summary: tx!(
                "Set the default agent for chats without tabs",
                "Define o agente padrão dos chats sem abas"
            ),
            details: &[
                tx!(
                    "In a chat without tabs, a prompt typed in the input opens the",
                    "Em um chat sem abas, o prompt escrito na área de entrada abre o agente"
                ),
                tx!(
                    "default agent and goes to it; Tab there switches it that once.",
                    "padrão e segue para ele; Tab, ali, troca o agente só daquela vez."
                ),
                tx!(
                    "With a profile name, it becomes the default; with none, the",
                    "Com o nome de um perfil, ele passa a ser o padrão; com nenhum, volta"
                ),
                tx!(
                    "first profile whose CLI is installed applies again.",
                    "a valer o primeiro perfil cujo CLI está instalado."
                ),
                tx!(
                    "With no arguments, says which is the default.",
                    "Sem argumentos, diz qual é o padrão."
                ),
            ],
            args: ARG_DEFAULT_AGENT,
            context: Context::Any,
            availability: READY,
            handler: default_agent,
        },
        Command {
            name: "quit",
            aliases: &[],
            summary: tx!("Quit CLT", "Sai do CLT"),
            details: &[tx!(
                "With processes running, asks for confirmation.",
                "Com processos em execução, pede confirmação."
            )],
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
        None => (tr!("Commands", "Comandos").to_string(), library_lines(app)),
        Some(name) => {
            let name = name.trim_start_matches('/');
            let command = registry()
                .find(name)
                .ok_or_else(|| trf!("unknown command: /{name}", "comando desconhecido: /{name}"))?;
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
        .ok_or(tr!(
            "loose conversations have no session to rename (r renames the chat)",
            "conversas soltas não têm sessão a renomear (r renomeia o chat)"
        ))?;
    let id = session.id;
    match args.first() {
        None => {
            let form = Form::rename(RenameTarget::Session(id), &session.name);
            app.set_overlay(Overlay::Form(Box::new(form)));
        }
        Some(name) => {
            let name = validate_name(name).map_err(|error| error.to_string())?;
            app.rename_session(id, &name)?;
            app.notify(
                trf!("session renamed: {name}", "sessão renomeada: {name}"),
                NoticeLevel::Info,
            );
        }
    }
    Ok(())
}

fn remove_session(app: &mut App, args: &[String]) -> Result<(), String> {
    let id = match args.first() {
        Some(name) => app.session_named(name)?,
        None => app.selected_session().map(|session| session.id).ok_or(tr!(
            "no session selected: /remove-session <session>",
            "nenhuma sessão selecionada: /remove-session <sessão>"
        ))?,
    };
    if app.is_talks(id) {
        return Err(tr!(
            "loose conversations have no session to remove (d removes the chat)",
            "conversas soltas não têm sessão a remover (d remove o chat)"
        )
        .into());
    }
    app.set_overlay(Overlay::Confirm(Confirm::RemoveSession(id)));
    Ok(())
}

fn create_chat(app: &mut App, args: &[String]) -> Result<(), String> {
    let Some(name) = args.first() else {
        app.open_chat_form();
        return Ok(());
    };
    let session = app.selected_session().map(|session| session.id).ok_or(tr!(
        "select a session to create the chat in",
        "selecione uma sessão para criar o chat"
    ))?;
    let name = validate_name(name).map_err(|error| error.to_string())?;
    app.create_chat(session, name, false, Workplace::CurrentDir)?;
    if let Some(chat) = app.selected_chat() {
        let text = trf!(
            "chat {:02} · {} created",
            "chat {:02} · {} criado",
            chat.id(),
            chat.name()
        );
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
    let chat = app.selected_chat().ok_or(tr!(
        "select the chat to rename",
        "selecione o chat a renomear"
    ))?;
    let id = chat.id();
    match args.first() {
        None => {
            let form = Form::rename(RenameTarget::Chat(id), chat.name());
            app.set_overlay(Overlay::Form(Box::new(form)));
        }
        Some(name) => {
            let name = validate_name(name).map_err(|error| error.to_string())?;
            app.rename_chat(id, Some(&name))?;
            app.notify(
                trf!(
                    "chat {id:02} renamed: {name}",
                    "chat {id:02} renomeado: {name}"
                ),
                NoticeLevel::Info,
            );
        }
    }
    Ok(())
}

fn remove_chat(app: &mut App, args: &[String]) -> Result<(), String> {
    let id = match args.first() {
        Some(number) => app.chat_numbered(number)?,
        None => app.selected_chat().map(super::Chat::id).ok_or(tr!(
            "no chat selected: /remove-chat <number>",
            "nenhum chat selecionado: /remove-chat <número>"
        ))?,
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
    let id = app.profile_or_active(args, tr!("/edit-agent <profile>", "/edit-agent <perfil>"))?;
    let form = app.profile(id).map(Form::edit_profile).ok_or(tr!(
        "the profile no longer exists",
        "o perfil não existe mais"
    ))?;
    app.begin_profile_flow();
    app.set_overlay(Overlay::Form(Box::new(form)));
    Ok(())
}

fn remove_agent(app: &mut App, args: &[String]) -> Result<(), String> {
    let id = app.profile_or_active(
        args,
        tr!("/remove-agent <profile>", "/remove-agent <perfil>"),
    )?;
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
        return Err(trf!(
            "{label} is not an agent; to close the tab: /close-tab",
            "{label} não é um agente; para fechar a aba: /close-tab"
        ));
    }
    let talking = app
        .active_talk()
        .is_some_and(crate::app::talk::Talk::is_live)
        && app.active_tab().is_some_and(|tab| tab.terminal == id);
    if !talking && !app.terminal(id).is_some_and(Terminal::is_running) {
        return Err(trf!(
            "{label}: the process has already ended",
            "{label}: o processo já encerrou"
        ));
    }
    app.set_overlay(Overlay::Confirm(Confirm::StopAgent(id)));
    Ok(())
}

fn attach_image(app: &mut App, args: &[String]) -> Result<(), String> {
    let written = args.join(" ");
    if written.trim().is_empty() {
        return Err(tr!(
            "type /image <file path>",
            "escreva /image <caminho do arquivo>"
        )
        .to_string());
    }
    app.attach_image(&written)
}

fn resume_agent(app: &mut App, args: &[String]) -> Result<(), String> {
    // Sem perfil, em uma aba que não tem mais processo: a conversa dela.
    if args.is_empty() && app.active_is_resumable() {
        return app.resume_in_place();
    }
    let id = app.profile_or_active(
        args,
        tr!("/resume-agent <profile>", "/resume-agent <perfil>"),
    )?;
    // Qual conversa é "a mais recente" quem decide é o CLI; o aviso diz o
    // que foi pedido, não o que ele fez.
    let asked = app.profile(id).map(|profile| {
        trf!(
            "{}: asked the CLI — continue {}",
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
    matches!(wanted.to_lowercase().as_str(), "atual" | "current" | "-")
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
                    remark = tr!(" (not in the CLI's list)", " (fora da lista do CLI)");
                    wanted.to_string()
                }
            },
            // Sem a lista, o nome vale como foi escrito, e o aviso diz que
            // ninguém o conferiu.
            _ => {
                remark = tr!(" (not checked with the CLI)", " (não conferido com o CLI)");
                wanted.to_string()
            }
        };
    }
    let settings = settings.validated().map_err(|error| error.to_string())?;
    let shown = shown_choice(&settings.model);
    let name = settings.name.clone();
    app.store_profile(Some(profile.id), settings)?;
    app.notify(
        trf!(
            "{name}: model {shown}{remark} · applies on reopen: /resume-agent",
            "{name}: modelo {shown}{remark} · vale ao reabrir: /resume-agent"
        ),
        NoticeLevel::Info,
    );
    Ok(())
}

/// `/copy`: a resposta do agente para a área de transferência.
fn copy(app: &mut App, args: &[String]) -> Result<(), String> {
    app.copy_answer(args.first().map(String::as_str))
}

/// `/diff`: o que mudou na pasta do chat.
fn files(app: &mut App, _args: &[String]) -> Result<(), String> {
    app.show_files()
}

fn diff(app: &mut App, args: &[String]) -> Result<(), String> {
    app.show_diff(args.first().map(String::as_str))
}

/// `/mode`: o modo de trabalho de uma conversa do chat.
fn mode(app: &mut App, args: &[String]) -> Result<(), String> {
    if app.is_home() {
        return app.open_home_agent_then(format!("/mode {}", args.join(" ")));
    }
    if app.active_talk().is_none() {
        return Err(tr!(
            "the mode is chosen here only in a CLT chat; in a terminal, use the CLI's own command",
            "o modo se escolhe aqui só no chat do CLT; no terminal, use o comando do próprio CLI"
        )
        .to_string());
    }
    talk_setting(app, args, SettingKind::Mode)
}

/// `/model` (modelo e esforço) e `/mode` em uma aba de chat: a troca vale já, na
/// conversa em andamento. O modelo e o esforço ficam também no perfil,
/// para a próxima abertura; o modo, não.
fn talk_setting(app: &mut App, args: &[String], kind: SettingKind) -> Result<(), String> {
    let (command, what) = match kind {
        SettingKind::Model => ("/model ", tr!("model", "modelo")),
        SettingKind::Effort => (
            tr!("/model current ", "/model atual "),
            tr!("effort", "esforço"),
        ),
        _ => ("/mode ", tr!("mode", "modo")),
    };
    let Some(wanted) = args.first().map(|value| value.trim()) else {
        if app
            .active_talk()
            .is_some_and(|talk| talk.setting(kind).is_none())
        {
            return Err(trf!(
                "this agent doesn't offer a choice of {what} in the chat",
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
        (None, _) => trf!(
            "{label}: no {what} set in the profile · the conversation stays as is",
            "{label}: {what} sem escolha no perfil · a conversa segue como está"
        ),
        (Some(value), SettingKind::Mode) => trf!(
            "{label}: mode {value} · kept in this conversation",
            "{label}: modo {value} · fica nesta conversa"
        ),
        (Some(value), _) => trf!(
            "{label}: {what} {value} · applies now, saved in the profile",
            "{label}: {what} {value} · vale já, e fica no perfil"
        ),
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
        tr!(" (not checked with the CLI)", " (não conferido com o CLI)")
    } else {
        ""
    };
    let settings = settings.validated().map_err(|error| error.to_string())?;
    let shown = shown_choice(&settings.effort);
    let name = settings.name.clone();
    app.store_profile(Some(profile.id), settings)?;
    app.notify(
        trf!(
            "{name}: effort {shown}{remark} · applies on reopen: /resume-agent",
            "{name}: esforço {shown}{remark} · vale ao reabrir: /resume-agent"
        ),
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
    let key = Key::named(name).ok_or_else(|| {
        trf!(
            "unknown setting: {name} — /settings lists all",
            "configuração desconhecida: {name} — /settings lista todas"
        )
    })?;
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
            // Havendo valores a escolher, a lista volta com eles.
            if !key.spec().options().is_empty() {
                app.palette_reopen = Some(format!("/settings {} ", key.spec().name));
            }
            Ok(())
        }
    }
}

fn default_agent(app: &mut App, args: &[String]) -> Result<(), String> {
    let Some(name) = args.first() else {
        let said = match (app.chosen_default_agent(), app.default_agent()) {
            (Some(profile), _) => trf!(
                "default agent: {}",
                "agente padrão: {}",
                profile.settings.name
            ),
            (None, Some(profile)) => trf!(
                "default agent: the first installed ({}) — /default-agent <profile> sets another",
                "agente padrão: o primeiro instalado ({}) — /default-agent <perfil> define outro",
                profile.settings.name
            ),
            (None, None) => tr!(
                "default agent: no profile exists",
                "agente padrão: nenhum perfil existe"
            )
            .to_string(),
        };
        app.notify(said, NoticeLevel::Info);
        return Ok(());
    };
    if matches!(
        name.trim().to_lowercase().as_str(),
        "nenhum" | "padrão" | "padrao" | "none" | "default"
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
            Err(trf!(
                "/memory {action} takes nothing else",
                "/memory {action} não recebe mais nada"
            ))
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
    trf!(
        "\"{action}\" is not a memory action (actions: {})",
        "\"{action}\" não é uma ação da memória (ações: {})",
        known.join(", ")
    )
}

fn team(app: &mut App, args: &[String]) -> Result<(), String> {
    app.reload_team();
    let Some(action) = args.first() else {
        return app.show_team();
    };
    let rest = args.get(1).map_or("", String::as_str);
    let unexpected = |action: &str| {
        if rest.trim().is_empty() {
            Ok(())
        } else {
            Err(trf!(
                "/team {action} takes nothing else",
                "/team {action} não recebe mais nada"
            ))
        }
    };
    match action.trim().to_lowercase().as_str() {
        "on" => unexpected("on").and_then(|()| app.team_on()),
        "off" => unexpected("off").and_then(|()| app.team_off()),
        "chat-off" => unexpected("chat-off").and_then(|()| app.flow_switch(false)),
        "chat-on" => unexpected("chat-on").and_then(|()| app.flow_switch(true)),
        "start" => unexpected("start").and_then(|()| app.flow_start()),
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
    trf!(
        "\"{action}\" is not a team action (actions: {})",
        "\"{action}\" não é uma ação da equipe (ações: {})",
        known.join(", ")
    )
}

/// `/clear`: limpar o contexto encerra um processo, e por isso pede
/// confirmação.
fn clear(app: &mut App, _: &[String]) -> Result<(), String> {
    let tab = app
        .active_tab()
        .ok_or_else(|| tr!("no open tab", "nenhuma aba aberta").to_string())?;
    let (id, label, is_agent) = (tab.terminal, tab.label.clone(), tab.agent.is_some());
    if !is_agent {
        return Err(trf!("{label} is not an agent", "{label} não é um agente"));
    }
    // O que impediria a limpeza é dito antes de pedir a confirmação.
    if let Some(task) = app.team_task_of(id) {
        return Err(trf!(
            "{label} is doing task {task} of the team plan: clear after it, or /team cancel",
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
        tr!("CLI default", "padrão do CLI").to_string()
    } else {
        value.to_string()
    }
}

fn list_agents(app: &mut App, _: &[String]) -> Result<(), String> {
    let lines = agent_lines(app);
    app.show_info(tr!("Agents", "Agentes").to_string(), lines);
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
        tx!(
            "/ opens this library: Tab completes, Enter runs.",
            "/ abre esta biblioteca: Tab completa, Enter executa."
        ),
        tx!(
            "/help <command> details a command. Keys are under ?",
            "/help <comando> detalha um comando. As teclas estão em ?"
        ),
        tx!(
            "//text sends /text to the agent (the CLI's own commands).",
            "//texto envia /texto ao agente (os comandos do próprio CLI)."
        ),
        tx!(
            "Dimmed: those needing another selection (a chat, an agent tab).",
            "Apagados: os que pedem outra seleção (um chat, uma aba de agente)."
        ),
    ] {
        lines.push(InfoLine::Text(text.to_string()));
    }
    lines
}

/// O que a lista diz de um comando, ao lado da sintaxe: a fase em que ele
/// chega (se ainda não existe), a descrição e os apelidos.
fn listed(command: &Command<Handler>) -> String {
    let mut text = match command.availability {
        Availability::Planned { phase, .. } => {
            trf!("Phase {phase} · {}", "Fase {phase} · {}", command.summary)
        }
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
        lines.push(InfoLine::Text(trf!(
            "Doesn't exist yet: it arrives in Phase {phase} ({topic}).",
            "Ainda não existe: chega na Fase {phase} ({topic})."
        )));
    }
    lines.push(InfoLine::Blank);
    for arg in command.args {
        lines.push(row(arg.name.get(), arg.help.to_string()));
    }
    if !command.aliases.is_empty() {
        let aliases: Vec<String> = command.aliases.iter().map(|a| format!("/{a}")).collect();
        lines.push(row(tr!("alias", "apelido"), aliases.join(" ")));
    }
    if let Some(requirement) = command.context.requirement() {
        lines.push(row(tr!("context", "contexto"), requirement.to_string()));
    }
    if !command.details.is_empty() {
        if !matches!(lines.last(), Some(InfoLine::Blank)) {
            lines.push(InfoLine::Blank);
        }
        lines.extend(
            command
                .details
                .iter()
                .map(|text| InfoLine::Text(text.to_string())),
        );
    }
    while matches!(lines.last(), Some(InfoLine::Blank)) {
        lines.pop();
    }
    lines
}

/// Os agentes abertos, em todos os chats, e os perfis, para `/list-agents`.
fn agent_lines(app: &App) -> Vec<InfoLine> {
    let mut lines = vec![InfoLine::Heading(
        tr!("Open agents", "Agentes abertos").to_string(),
    )];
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
            tr!(
                "None. /add-agent opens one in the selected chat.",
                "Nenhum. /add-agent abre um no chat selecionado."
            )
            .to_string(),
        ));
    } else {
        // A lista é montada ao abrir e não acompanha os agentes.
        lines.push(InfoLine::Text(
            tr!(
                "States as of when this list was opened; the header and tabs stay current.",
                "Estados de quando esta lista foi aberta; o cabeçalho e as abas acompanham."
            )
            .to_string(),
        ));
    }
    lines.push(InfoLine::Blank);
    lines.push(InfoLine::Heading(tr!("Profiles", "Perfis").to_string()));
    // O mesmo que o seletor mostra de cada perfil: o que ele pede ao CLI
    // ou o motivo de não poder ser aberto.
    for entry in app.launcher_entries() {
        if !matches!(entry.target, LaunchTarget::Profile(_)) {
            continue;
        }
        let mut right = entry.detail.clone();
        if !entry.unattended.is_empty() {
            right.push_str(tr!(" · reduced confirmations", " · confirmações reduzidas"));
        }
        lines.push(InfoLine::Row {
            left: entry.label.clone(),
            right,
            muted: !entry.is_available(),
        });
    }
    if app.profiles().is_empty() {
        lines.push(InfoLine::Text(
            tr!(
                "None. /create-agent creates one.",
                "Nenhum. /create-agent cria um."
            )
            .to_string(),
        ));
    }
    lines.push(InfoLine::Blank);
    lines.push(InfoLine::Heading(
        tr!("State indicators", "Indicadores de estado").to_string(),
    ));
    for (_, mark, meaning) in STATE_LEGEND {
        lines.push(InfoLine::Row {
            left: mark.to_string(),
            right: meaning.to_string(),
            muted: false,
        });
    }
    lines.push(InfoLine::Text(
        tr!(
            "State comes from what the agent reports; without that, it is N/D.",
            "O estado vem do que o agente informa; sem isso, fica N/D."
        )
        .to_string(),
    ));
    lines
}

/// A legenda dos indicadores de estado: o estado, a marca por extenso e o
/// que quer dizer. As marcas e as cores estão em `tui::indicator`, e um
/// teste de lá confere uma coisa com a outra.
pub const STATE_LEGEND: &[(AgentState, Text, Text)] = &[
    (
        AgentState::Working,
        tx!("● green, blinking", "● verde, piscando"),
        tx!("working", "trabalhando"),
    ),
    (
        AgentState::Completed,
        tx!("● orange", "● laranja"),
        tx!(
            "done: there is a result to see",
            "concluído: há um resultado para ver"
        ),
    ),
    (
        AgentState::AwaitingApproval,
        tx!("▲ orange, blinking", "▲ laranja, piscando"),
        tx!("awaiting approval", "aguardando aprovação"),
    ),
    (
        AgentState::AwaitingInput,
        tx!("? orange, blinking", "? laranja, piscando"),
        tx!("awaiting reply or login", "aguardando resposta ou login"),
    ),
    (
        AgentState::Error,
        tx!("● red", "● vermelho"),
        tx!("error", "erro"),
    ),
    (
        AgentState::Stopped,
        tx!("■ gray", "■ cinza"),
        tx!("stopped", "encerrado"),
    ),
    (
        AgentState::Idle,
        tx!("● gray", "● cinza"),
        tx!("idle", "ocioso"),
    ),
    (
        AgentState::Unknown,
        tx!("● blue", "● azul"),
        tx!(
            "running, state not reported (N/D)",
            "em execução, estado não informado (N/D)"
        ),
    ),
    (
        AgentState::Starting,
        tx!("○ blue", "○ azul"),
        tx!("starting", "iniciando"),
    ),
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

    /// Uma tecla que faz o mesmo que um comando: a recusa vira um aviso.
    pub(super) fn run_key(&mut self, line: &str) -> bool {
        if let Err(message) = self.run_command_line(line) {
            self.notify(message, NoticeLevel::Info);
        }
        true
    }

    fn session_named(&self, name: &str) -> Result<SessionId, String> {
        let sessions = self.projects().map(|s| (s.id, s.name.clone()));
        pick_by_name(sessions, name).map_err(|ambiguous| {
            if ambiguous {
                trf!(
                    "more than one session is named \"{}\": select it and omit the name",
                    "há mais de uma sessão chamada \"{}\": selecione-a e use o comando sem o nome",
                    name.trim()
                )
            } else {
                trf!(
                    "no session named \"{}\"",
                    "nenhuma sessão chamada \"{}\"",
                    name.trim()
                )
            }
        })
    }

    fn chat_numbered(&self, text: &str) -> Result<ChatId, String> {
        let number: u32 = text.trim().parse().map_err(|_| {
            trf!(
                "\"{}\" is not a chat number",
                "\"{}\" não é o número de um chat",
                text.trim()
            )
        })?;
        let id = ChatId(number);
        self.chat(id).map(|_| id).ok_or_else(|| {
            trf!(
                "there is no chat {number:02}",
                "não existe o chat {number:02}"
            )
        })
    }

    fn profile_named(&self, name: &str) -> Result<ProfileId, String> {
        let profiles = self
            .profiles
            .iter()
            .map(|profile| (profile.id, profile.settings.name.clone()));
        pick_by_name(profiles, name).map_err(|ambiguous| {
            if ambiguous {
                trf!(
                    "more than one profile is named \"{}\": type the exact name",
                    "há mais de um perfil chamado \"{}\": escreva o nome exato",
                    name.trim()
                )
            } else {
                trf!(
                    "no profile named \"{}\"",
                    "nenhum perfil chamado \"{}\"",
                    name.trim()
                )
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
            .ok_or_else(|| {
                trf!(
                    "specify the profile: {syntax}",
                    "informe o perfil: {syntax}"
                )
            })?;
        self.profile(agent.profile)
            .map(|profile| profile.id)
            .ok_or_else(|| {
                trf!(
                    "the profile \"{}\" no longer exists",
                    "o perfil \"{}\" não existe mais",
                    agent.profile_name
                )
            })
    }

    /// O perfil do agente da aba ativa.
    fn active_profile(&self) -> Result<Profile, String> {
        let agent = self
            .active_tab()
            .and_then(|tab| tab.agent.as_ref())
            .ok_or(tr!(
                "the active tab is not an agent's",
                "a aba ativa não é de um agente"
            ))?;
        self.profile(agent.profile).cloned().ok_or_else(|| {
            trf!(
                "the profile \"{}\" no longer exists",
                "o perfil \"{}\" não existe mais",
                agent.profile_name
            )
        })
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
                ArgKind::Model => trf!(
                    "{cli} doesn't list models; type the name",
                    "o {cli} não lista os modelos; escreva o nome"
                ),
                _ => trf!(
                    "{cli} doesn't list levels; type the level",
                    "o {cli} não lista os níveis; escreva o nível"
                ),
            });
        }
        match self.models() {
            Some(Lookup::Loading) => Some(trf!(
                "asking {cli} what it offers",
                "perguntando ao {cli} o que ele oferece"
            )),
            // O que fazer vem antes do motivo, que pode ser longo.
            Some(Lookup::Failed(error)) => Some(match kind {
                ArgKind::Model => trf!(
                    "type the name — no list: {error}",
                    "escreva o nome — sem lista: {error}"
                ),
                _ => trf!(
                    "type the level — no list: {error}",
                    "escreva o nível — sem lista: {error}"
                ),
            }),
            Some(Lookup::Ready(_)) if kind == ArgKind::Effort => match self.active_model_entry() {
                Some(entry) => Some(trf!(
                    "levels the model {} accepts",
                    "níveis que o modelo {} aceita",
                    entry.id
                )),
                None => Some(
                    tr!(
                        "levels of all models; each model accepts its own",
                        "níveis de todos os modelos; cada modelo aceita os seus"
                    )
                    .to_string(),
                ),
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
                        (true, true) => tr!("in use", "em uso").to_string(),
                        (true, false) => trf!("in use · {name}", "em uso · {name}"),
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
            (true, true) => tr!("in profile", "no perfil").to_string(),
            (true, false) => trf!("in profile · {detail}", "no perfil · {detail}"),
        };
        let mut options = vec![Candidate::new(
            DEFAULT_CHOICE.get(),
            mark(
                current.is_empty(),
                tr!("leaves the choice to the CLI", "deixa a escolha com o CLI").to_string(),
            ),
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
            (true, true) => tr!("in profile", "no perfil").to_string(),
            (true, false) => trf!("in profile · {detail}", "no perfil · {detail}"),
        };
        let mut options = vec![Candidate::new(
            DEFAULT_CHOICE.get(),
            mark(
                current.is_empty(),
                tr!("leaves the choice to the CLI", "deixa a escolha com o CLI"),
            ),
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
                    (true, true) => tr!("model default", "padrão do modelo").to_string(),
                    (true, false) => trf!(
                        "model default · {}",
                        "padrão do modelo · {}",
                        effort.description
                    ),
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
                    levels.push((
                        effort.level.clone(),
                        tr!("depends on the model", "depende do modelo").to_string(),
                    ));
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
                trf!(
                    "{value} is not a level of this CLI (valid: {})",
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
            trf!(
                "the model {} doesn't accept {value} (valid: {})",
                "o modelo {} não aceita {value} (valem: {})",
                entry.id,
                accepted.join(", ")
            )
        })
    }

    /// A aba do chat selecionado na posição informada (1, 2, …).
    fn tab_at(&self, text: &str) -> Result<&Tab, String> {
        let tabs = self.tabs();
        let position: usize = text.trim().parse().map_err(|_| {
            trf!(
                "\"{}\" is not a tab position",
                "\"{}\" não é a posição de uma aba",
                text.trim()
            )
        })?;
        position
            .checked_sub(1)
            .and_then(|index| tabs.get(index))
            .ok_or_else(|| match tabs.len() {
                0 => tr!(
                    "the selected chat has no tabs",
                    "o chat selecionado não tem abas"
                )
                .to_string(),
                1 => tr!(
                    "the selected chat only has tab 1",
                    "o chat selecionado só tem a aba 1"
                )
                .to_string(),
                count => trf!(
                    "the selected chat has tabs 1 to {count}",
                    "o chat selecionado tem as abas 1 a {count}"
                ),
            })
    }

    /// O estado de uma aba em uma lista: por extenso, ou o que se sabe do
    /// processo quando o programa não informa nada.
    fn state_line(&self, tab: &Tab) -> String {
        match self.tab_state(tab) {
            AgentState::Unknown => trf!(
                "running · state {nd}",
                "em execução · estado {nd}",
                nd = unavailable()
            ),
            _ => self.state_text(tab),
        }
    }

    /// A aba informada ou, sem argumento, a ativa.
    fn tab_or_active(&self, args: &[String]) -> Result<&Tab, String> {
        match args.first() {
            Some(position) => self.tab_at(position),
            None => self.active_tab().ok_or_else(|| {
                tr!(
                    "the selected chat has no tabs",
                    "o chat selecionado não tem abas"
                )
                .to_string()
            }),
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
            // Um plano em execução continua ao alcance, mesmo se um agente
            // saiu do cadastro no meio.
            Context::Team => {
                self.selected_session().is_some()
                    && (self.enough_for_a_team()
                        || self
                            .selected_chat()
                            .is_some_and(|chat| self.team_is_live(chat.id())))
            }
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
                .projects()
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
            ArgKind::Role => self
                .roles
                .iter()
                .map(|role| Candidate::new(&role.name, role.summary()))
                .collect(),
            ArgKind::RoleChoice => self
                .candidates(ArgKind::Role)
                .into_iter()
                .chain(std::iter::once(Candidate::new(
                    tr!("none", "nenhuma"),
                    tr!("takes the role away", "tira a role"),
                )))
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
                .map(|command| Candidate::new(command.name, command.summary.get()))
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
                .map(|(name, what)| Candidate::new(*name, what.to_string()))
                .collect(),
            ArgKind::TeamAction => TEAM_ACTIONS
                .iter()
                .map(|(name, what)| Candidate::new(*name, what.to_string()))
                .collect(),
            ArgKind::DefaultAgent => std::iter::once(Candidate::new(
                tr!("none", "nenhum"),
                tr!("clears the default", "desfaz o padrão"),
            ))
            .chain(self.candidates(ArgKind::Profile))
            .collect(),
            ArgKind::Copy => vec![Candidate::new(
                tr!("all", "tudo"),
                tr!("the whole answer", "a resposta inteira"),
            )],
            ArgKind::Text | ArgKind::SettingValue => Vec::new(),
        }
    }

    fn candidates_after(&self, kind: ArgKind, previous: &[&str]) -> Vec<Candidate> {
        if kind != ArgKind::SettingValue {
            return self.candidates(kind);
        }
        let Some(key) = previous.first().and_then(|name| Key::named(name)) else {
            return Vec::new();
        };
        let spec = key.spec();
        let used = match key {
            // Sem escolha, o idioma pode vir do ambiente.
            Key::Language => Value::Choice(match crate::i18n::language() {
                crate::i18n::Language::English => "en",
                crate::i18n::Language::Portuguese => "pt",
            }),
            _ => self.settings().value(key).0,
        };
        let options = spec.options();
        if options.is_empty() {
            // Um número se escreve; o que há para escolher é o padrão.
            return vec![Candidate::new(tr!("default", "padrão"), spec.accepts())];
        }
        options
            .into_iter()
            .map(|option| {
                let shown = spec.shown(option);
                let what = match shown.as_str() {
                    "en" => "English",
                    "pt" => "Português",
                    _ => "",
                };
                let detail = if option == used {
                    format!("{} {what}", tr!("in use", "em uso"))
                } else {
                    what.to_string()
                };
                Candidate::new(shown, detail.trim())
            })
            .collect()
    }

    fn check(&self, kind: ArgKind, value: &str) -> Result<(), String> {
        match kind {
            ArgKind::Session => self.session_named(value).map(drop),
            ArgKind::Chat => self.chat_numbered(value).map(drop),
            ArgKind::Profile => self.profile_named(value).map(drop),
            ArgKind::RoleChoice if crate::roles::is_none_name(value) => Ok(()),
            ArgKind::Role | ArgKind::RoleChoice => self.role_named(value).map(drop),
            ArgKind::Tab => self.tab_at(value).map(drop),
            ArgKind::Command => {
                let name = value.trim().trim_start_matches('/');
                match registry().find(name) {
                    Some(_) => Ok(()),
                    None => Err(trf!(
                        "unknown command: /{name}",
                        "comando desconhecido: /{name}"
                    )),
                }
            }
            // Um modelo fora da lista é aceito: o CLT não conhece todos.
            ArgKind::Text
            // Quem confere o valor é a mudança, que diz o que se aceita.
            | ArgKind::SettingValue
            | ArgKind::Model
            | ArgKind::Mode
            | ArgKind::DefaultAgent
            | ArgKind::Copy => Ok(()),
            // No chat, quem confere é a conversa, ao trocar.
            // No chat, quem confere é a conversa, ao trocar.
            ArgKind::Effort if self.active_talk().is_some() => Ok(()),
            ArgKind::Effort => self.effort_problem(value).map_or(Ok(()), Err),
            ArgKind::Setting => match Key::named(value) {
                Some(_) => Ok(()),
                None => Err(trf!(
                    "unknown setting: {}",
                    "configuração desconhecida: {}",
                    value.trim()
                )),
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
                "new-conversation",
                "rename-chat",
                "remove-chat",
                "create-agent",
                "edit-agent",
                "remove-agent",
                "create-role",
                "edit-role",
                "remove-role",
                "list-roles",
                "role",
                "add-agent",
                "stop-agent",
                "image",
                "resume-agent",
                "list-agents",
                "create-terminal",
                "close-tab",
                "model",
                "mode",
                "copy",
                "diff",
                "files",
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
        // apelidos. Nada pode ser cortado, em nenhum dos dois idiomas.
        type Pick = fn(Text) -> &'static str;
        let languages: [Pick; 2] = [|text| text.en, |text| text.pt];
        for pick in languages {
            let label = registry()
                .iter()
                .map(|command| {
                    // `/nome` e, por argumento, o espaço e os colchetes.
                    1 + command.name.len()
                        + command
                            .args
                            .iter()
                            .map(|arg| 3 + pick(arg.name).chars().count())
                            .sum::<usize>()
                })
                .max()
                .unwrap();
            assert!(label <= 26, "sintaxe longa demais: {label}");
            for command in registry().iter() {
                let summary = pick(command.summary);
                let aliases: usize = command.aliases.iter().map(|a| 4 + a.len()).sum();
                assert!(
                    label + 2 + summary.chars().count() + aliases <= 72,
                    "/{}: não cabe na lista: {summary}",
                    command.name
                );
                assert!(!summary.ends_with('.'), "/{}", command.name);
                // As linhas de detalhe do /help também não.
                for detail in command.details {
                    let detail = pick(*detail);
                    assert!(detail.chars().count() <= 72, "/{}: {detail}", command.name);
                }
                for arg in command.args {
                    let (name, help) = (pick(arg.name), pick(arg.help));
                    let width = name.chars().count().max(8) + 2 + help.chars().count();
                    assert!(width <= 72, "/{} {name}: {help}", command.name);
                }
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
