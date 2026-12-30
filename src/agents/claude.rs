//! Anthropic Claude Code.
//!
//! Conferido com Claude Code `2.1.358` (`claude --help`): `--model`,
//! `--effort` (low, medium, high, xhigh, max), `--permission-mode`
//! (acceptEdits, auto, bypassPermissions, manual, dontAsk, plan),
//! `--append-system-prompt` e `--continue`. A forma `--opção=valor` é aceita
//! (executado: um valor inválido de `--permission-mode=` é recusado pelo
//! nome). O efeito de cada opção dentro de uma sessão não pôde ser observado
//! sem aceitar o diálogo de confiança do CLI, o que o CLT não faz pelo
//! usuário.
//!
//! Modelos e consumo (Fase 7), conferidos na mesma versão:
//!
//! - o CLI não tem um comando que liste os modelos; `--model` aceita um
//!   apelido ou o nome completo (`claude --help`);
//! - `--session-id <uuid>` abre a conversa com o identificador escolhido por
//!   quem chama (`claude --help`; executado: um valor que não é UUID é
//!   recusado, e com um UUID o CLI abre normalmente). Com ele o CLT sabe
//!   qual transcrito é o da aba, sem adivinhar;
//! - o transcrito (`projects/<projeto>/<id>.jsonl`, na pasta de dados do
//!   Claude Code) traz o modelo, o esforço e os tokens de cada resposta.
//!   Ele só é gravado depois da primeira mensagem — o que não pôde ser
//!   observado em uma sessão aberta pelo CLT sem enviar um prompt; o formato
//!   foi lido de um transcrito existente.
//!
//! Retomada por identificador (Fase 8), na mesma versão:
//!
//! - `claude --help`: `-r, --resume [value]`, "Resume a conversation by
//!   session ID or name"; `--fork-session`, "When resuming, create a new
//!   session ID instead of reusing the original" — sem ela, a conversa
//!   retomada mantém o identificador;
//! - executado, em uma pasta já confiada pelo usuário: `claude
//!   --resume=<uuid>` de uma conversa que não existe escreve "No
//!   conversation found with session ID: <uuid>" e sai com código 1. A
//!   retomada de uma conversa **com mensagens** não foi executada: exigiria
//!   enviar um prompt com a conta do usuário.

mod transcript;

use std::path::Path;

use super::usage::{Channel, Cursor, Plan, SessionUsage, Tracking};
use super::{
    AgentAdapter, InstructionsVia, Launch, LaunchMode, PermissionChoice, PermissionSetting,
    Provider, ValuedFlag, is_session_id, option_value, scan_unattended,
};

pub struct Claude;

/// Opções com que o usuário escolhe qual conversa abrir (`claude --help`).
const PICKS_CONVERSATION: &[&str] = &["-c", "--continue", "-r", "--resume", "--fork-session"];

/// Os argumentos escritos pelo usuário já escolhem qual conversa abrir?
fn picks_conversation(user_args: &[String]) -> bool {
    user_args.iter().any(|arg| {
        let name = arg.split('=').next().unwrap_or(arg);
        PICKS_CONVERSATION.contains(&name)
    })
}

/// O identificador de sessão que os argumentos do usuário escolhem.
fn own_session_id(user_args: &[String]) -> Option<&str> {
    (0..user_args.len()).find_map(|index| option_value(user_args, index, "--session-id"))
}

// O que cada modo faz vem da documentação oficial
// (code.claude.com/docs/en/permission-modes), lida em 2026-12-28.
const PERMISSIONS: &[PermissionSetting] = &[PermissionSetting {
    key: "mode",
    label: crate::tx!("Mode", "Modo"),
    flag: "--permission-mode",
    choices: &[
        PermissionChoice {
            value: "manual",
            note: crate::tx!(
                "asks before editing, running or using the network",
                "pergunta antes de editar, executar ou usar a rede"
            ),
            unattended: false,
        },
        PermissionChoice {
            value: "plan",
            note: crate::tx!(
                "plans first; edits wait for your approval",
                "planeja antes; edições esperam a sua aprovação"
            ),
            unattended: false,
        },
        PermissionChoice {
            value: "dontAsk",
            note: crate::tx!(
                "denies, without asking, what is not pre-approved",
                "nega, sem perguntar, o que não está pré-aprovado"
            ),
            unattended: false,
        },
        PermissionChoice {
            value: "acceptEdits",
            note: crate::tx!(
                "auto-approves edits and file commands",
                "aprova sozinho edições e comandos de arquivo"
            ),
            unattended: true,
        },
        PermissionChoice {
            value: "auto",
            note: crate::tx!(
                "acts without asking; a classifier blocks risks",
                "age sem perguntar; um classificador barra riscos"
            ),
            unattended: true,
        },
        PermissionChoice {
            value: "bypassPermissions",
            note: crate::tx!(
                "turns off nearly all prompts and checks",
                "desliga quase todas as perguntas e verificações"
            ),
            unattended: true,
        },
    ],
}];

// `--allowedTools` pré-aprova ferramentas ("list of tool names to allow", na
// ajuda): o que estiver na lista deixa de pedir confirmação.
const UNATTENDED_FLAGS: &[&str] = &[
    "--dangerously-skip-permissions",
    "--allow-dangerously-skip-permissions",
    "--allowedTools",
    "--allowed-tools",
];

/// Trechos de um JSON de `--settings` que reduzem confirmações: o modo padrão
/// de permissão e uma lista de regras "allow" que não esteja vazia. O texto é
/// comparado sem espaços.
const UNATTENDED_SETTINGS: &[(&str, &str)] = &[
    (
        "\"defaultMode\":\"bypassPermissions\"",
        "defaultMode bypassPermissions",
    ),
    ("\"defaultMode\":\"acceptEdits\"", "defaultMode acceptEdits"),
    ("\"defaultMode\":\"auto\"", "defaultMode auto"),
    ("\"allow\":[\"", "permissions.allow"),
];

/// O que um `--settings` escrito como JSON na linha de comando traz de
/// [`UNATTENDED_SETTINGS`]. Um caminho de arquivo não é examinado.
fn unattended_settings(value: &str) -> Vec<String> {
    let compact: String = value.chars().filter(|c| !c.is_whitespace()).collect();
    UNATTENDED_SETTINGS
        .iter()
        .filter(|(needle, _)| compact.contains(needle))
        .map(|(_, label)| format!("--settings {label}"))
        .collect()
}

const UNATTENDED_VALUES: &[ValuedFlag] = &[ValuedFlag {
    names: &["--permission-mode"],
    values: &["acceptEdits", "auto", "bypassPermissions"],
}];

impl AgentAdapter for Claude {
    fn provider(&self) -> Provider {
        Provider::Claude
    }

    fn display_name(&self) -> &'static str {
        "Anthropic Claude Code"
    }

    fn short_name(&self) -> &'static str {
        "Claude"
    }

    fn icon(&self) -> &'static str {
        "✳"
    }

    fn executables(&self) -> &'static [&'static str] {
        &["claude"]
    }

    // Os que a ajuda do `claude --model` cita, mais o `haiku`.
    fn model_aliases(&self) -> &'static [&'static str] {
        &["opus", "sonnet", "haiku", "fable"]
    }

    fn efforts(&self) -> &'static [&'static str] {
        &["low", "medium", "high", "xhigh", "max"]
    }

    fn permission_settings(&self) -> &'static [PermissionSetting] {
        PERMISSIONS
    }

    fn instructions_via(&self) -> InstructionsVia {
        InstructionsVia::SystemPrompt
    }

    // code.claude.com/docs/en/commands: "Free up context by summarizing the
    // conversation so far."
    fn compact_command(&self) -> Option<&'static str> {
        Some("/compact")
    }

    fn continue_scope(&self) -> &'static str {
        crate::tr!(
            "the latest Claude Code conversation in this directory",
            "a conversa mais recente do Claude Code neste diretório"
        )
    }

    fn picks_conversation(&self, user_args: &[String]) -> bool {
        picks_conversation(user_args) || own_session_id(user_args).is_some()
    }

    fn arguments(&self, launch: &Launch<'_>) -> Vec<String> {
        let mut args: Vec<String> = Vec::new();
        match (launch.mode, launch.resume) {
            (LaunchMode::ContinueLast, _) => args.push("--continue".to_string()),
            // Se o perfil já escolhe a conversa (ou o identificador dela)
            // nos argumentos dele, é essa que vale: o CLT não acrescenta
            // outra.
            (LaunchMode::Resume, Some(id))
                if is_session_id(id, true) && !self.picks_conversation(launch.extra_args) =>
            {
                args.push(format!("--resume={id}"));
            }
            (LaunchMode::New | LaunchMode::Resume, _) => {}
        }
        if let Some(model) = launch.model {
            args.push(format!("--model={model}"));
        }
        if let Some(effort) = launch.effort {
            args.push(format!("--effort={effort}"));
        }
        for setting in PERMISSIONS {
            if let Some(value) = launch.permission(setting.key) {
                args.push(format!("{}={value}", setting.flag));
            }
        }
        // Com `=`, um texto que comece com `-` não é lido como outra opção.
        if let Some(text) = launch.instructions {
            args.push(format!("--append-system-prompt={text}"));
        }
        args.extend(launch.tracking.iter().cloned());
        args.extend(launch.extra_args.iter().cloned());
        args
    }

    fn unattended(&self, args: &[String]) -> Vec<String> {
        let mut found = scan_unattended(args, UNATTENDED_FLAGS, UNATTENDED_VALUES);
        for index in 0..args.len() {
            let settings = option_value(args, index, "--settings")
                .map(unattended_settings)
                .unwrap_or_default();
            for entry in settings {
                if !found.contains(&entry) {
                    found.push(entry);
                }
            }
        }
        found
    }

    fn resumes_by_id(&self) -> bool {
        true
    }

    fn track(&self, mode: LaunchMode, user_args: &[String], session: Option<String>) -> Plan {
        if mode == LaunchMode::ContinueLast || picks_conversation(user_args) {
            return Plan::none(crate::tr!(
                "resumed conversation: CLT does not know which session Claude Code continued",
                "conversa retomada: o CLT não sabe qual sessão o Claude Code continuou"
            ));
        }
        // O perfil já escolhe o identificador: é esse que vale.
        let chosen = own_session_id(user_args);
        if mode == LaunchMode::Resume && chosen.is_none() {
            // A conversa retomada segue no mesmo arquivo, com o mesmo
            // identificador (`claude --help`: só `--fork-session` cria outro).
            return match session.filter(|id| is_session_id(id, true)) {
                Some(id) => Plan {
                    args: Vec::new(),
                    tracking: Tracking::by(Channel::SessionFile, Some(id)),
                },
                None => Plan::none(crate::tr!(
                    "resume without a valid session ID",
                    "retomada sem um identificador de sessão válido"
                )),
            };
        }
        // Com o identificador escolhido pelo perfil, o que o CLT traria
        // (novo, ou o de uma retomada) não é usado.
        let fresh_id = session.filter(|_| mode == LaunchMode::New);
        let (args, session) = match (chosen, fresh_id) {
            (Some(id), _) => (Vec::new(), id.to_string()),
            (None, Some(id)) => (vec![format!("--session-id={id}")], id),
            (None, None) => {
                return Plan::none(crate::tr!(
                    "could not generate a session ID",
                    "não foi possível gerar um identificador de sessão"
                ));
            }
        };
        if !is_session_id(&session, true) {
            return Plan::none(crate::tr!(
                "the session ID is not a UUID",
                "o identificador de sessão não é um UUID"
            ));
        }
        Plan {
            args,
            tracking: Tracking::by(Channel::SessionFile, Some(session)),
        }
    }

    fn data_dir(&self) -> Option<(&'static str, &'static str)> {
        Some(("CLAUDE_CONFIG_DIR", ".claude"))
    }

    fn session_exists(&self, dir: &Path, session: &str) -> Option<bool> {
        Some(transcript::exists(dir, session))
    }

    fn read_session(
        &self,
        dir: &Path,
        session: &str,
        cursor: &mut Cursor,
    ) -> Result<Option<SessionUsage>, String> {
        transcript::read(dir, session, cursor)
    }
}
