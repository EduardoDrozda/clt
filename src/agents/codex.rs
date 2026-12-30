//! OpenAI Codex CLI.
//!
//! Conferido com `codex-cli 0.180.0`:
//!
//! - `codex --help` e `codex resume --help` listam `--model`, `--sandbox`,
//!   `--ask-for-approval`, `--config` e `resume --last`;
//! - o esforço não tem opção própria: vai pela chave de configuração
//!   `model_reasoning_effort` (executado: a tela `/status` do Codex mostra o
//!   valor pedido);
//! - as instruções vão pela chave `developer_instructions` (executado com
//!   `codex debug prompt-input`: o texto entra como uma mensagem de
//!   desenvolvedor a mais, sem substituir as instruções do próprio Codex).
//!
//! A ajuda marca `--config` como obsoleta ("Prefer a dedicated flag or set
//! the key in `config.toml`"). Não há opção dedicada para esforço nem para
//! instruções, e gravar no `config.toml` do usuário seria mexer na
//! configuração dele; por isso o CLT usa `--config` (ver ADR-037).

//!
//! Modelos e consumo (Fase 7), também conferidos na versão 0.180.0:
//!
//! - `codex debug models` escreve o catálogo de modelos em JSON (executado);
//! - a chave `tui.terminal_title` define os itens do título do terminal, e
//!   entre eles estão o modelo, o esforço, o identificador da conversa, o
//!   contexto em uso, os tokens e os limites da assinatura (código-fonte:
//!   `tui/src/bottom_pane/title_setup.rs`; executado sem enviar prompt: o
//!   título chega como pedido). Passada por `--config`, ela vale só para
//!   aquela abertura;
//! - qualquer `--config` faz o Codex abrir sem o servidor compartilhado em
//!   segundo plano e avisar disso na tela dele ("Running without the shared
//!   background server: a command-line configuration override … requires
//!   embedded mode") — executado;
//! - os totais exatos, a janela de contexto e a hora em que os limites
//!   voltam estão no arquivo de sessão (`rollout-…-<id>.jsonl`).

//!
//! Retomada por identificador (Fase 8), na mesma versão:
//!
//! - `codex resume --help`: `codex resume [OPTIONS] [SESSION_ID] [PROMPT]`,
//!   "Session id (UUID) or session name";
//! - executado, sem enviar prompt: `codex resume <id>` de uma conversa
//!   recém-criada abriu com o mesmo identificador no título e continuou no
//!   mesmo arquivo de sessão (um registro `thread_settings_applied` a mais).

mod models;
mod rollout;
mod title;

use std::path::Path;

use super::usage::{Channel, Cursor, Plan, Reported, SessionUsage, Tracking};
use super::{
    AgentAdapter, InstructionsVia, Launch, LaunchMode, ModelEntry, PermissionChoice,
    PermissionSetting, Provider, ValuedFlag, is_session_id, option_value, scan_unattended,
    toml_string,
};

pub struct Codex;

// O que cada valor faz vem da ajuda do CLI e da documentação oficial
// (learn.chatgpt.com/docs/agent-approvals-security), lida em 2026-12-28.
const PERMISSIONS: &[PermissionSetting] = &[
    PermissionSetting {
        key: "sandbox",
        label: crate::tx!("Sandbox", "Sandbox"),
        flag: "--sandbox",
        choices: &[
            PermissionChoice {
                value: "read-only",
                note: crate::tx!(
                    "reads files and runs commands, cannot write",
                    "lê arquivos e executa comandos sem poder escrever"
                ),
                unattended: false,
            },
            PermissionChoice {
                value: "workspace-write",
                note: crate::tx!(
                    "writes only in the working directory; no network by default",
                    "escreve só no diretório de trabalho; sem rede por padrão"
                ),
                unattended: false,
            },
            PermissionChoice {
                value: "danger-full-access",
                note: crate::tx!(
                    "turns isolation off entirely",
                    "desliga o isolamento por completo"
                ),
                unattended: true,
            },
        ],
    },
    PermissionSetting {
        key: "approval",
        label: crate::tx!("Approval", "Aprovação"),
        flag: "--ask-for-approval",
        choices: &[
            PermissionChoice {
                value: "on-request",
                note: crate::tx!(
                    "asks to leave the directory or use the network",
                    "pede aprovação para sair do diretório ou usar rede"
                ),
                unattended: false,
            },
            PermissionChoice {
                value: "never",
                note: crate::tx!("never asks for approval", "nunca pede aprovação"),
                unattended: true,
            },
        ],
    },
];

/// Opções sem valor que dispensam confirmações ou a revisão do usuário.
// `--yolo` e `--not-so-yolo` não aparecem na ajuda: são apelidos declarados
// no código-fonte da versão 0.180.0 (`utils/cli/src/shared_options.rs`) para
// `--dangerously-bypass-approvals-and-sandbox` e `--approve-for-me`.
const UNATTENDED_FLAGS: &[&str] = &[
    "--dangerously-bypass-approvals-and-sandbox",
    "--yolo",
    "--dangerously-bypass-hook-trust",
    "--approve-for-me",
    "--not-so-yolo",
];

const UNATTENDED_VALUES: &[ValuedFlag] = &[
    ValuedFlag {
        names: &["-a", "--ask-for-approval"],
        values: &["never"],
    },
    ValuedFlag {
        names: &["-s", "--sandbox"],
        values: &["danger-full-access"],
    },
];

/// As mesmas escolhas, escritas como chaves de configuração (`-c`,
/// `--config`): chave e valor que reduzem confirmações.
///
/// `approvals_reviewer` é a chave por trás de `--approve-for-me`; os valores
/// vêm do código-fonte da versão 0.180.0 (`protocol/src/config_types.rs`).
const UNATTENDED_CONFIG: &[(&str, &str)] = &[
    ("approval_policy", "never"),
    ("sandbox_mode", "danger-full-access"),
    ("approvals_reviewer", "auto_review"),
    ("approvals_reviewer", "guardian_subagent"),
];

/// Opções pelas quais uma chave de configuração chega ao Codex.
const CONFIG_OPTIONS: &[&str] = &["-c", "--config"];

/// Se `entry` (`chave=valor`, como o Codex recebe em `--config`) é uma das
/// escolhas de [`UNATTENDED_CONFIG`], devolve-a em forma normalizada. O valor
/// é TOML: pode vir com aspas e com espaços em volta do `=`. A chave pode
/// estar dentro de uma tabela (`profiles.x.approval_policy`).
fn unattended_config(entry: &str) -> Option<String> {
    let (key, value) = entry.split_once('=')?;
    let key = key.trim();
    let value = value.trim().trim_matches(['"', '\'']).trim();
    let name = key.rsplit('.').next().unwrap_or(key).trim();
    UNATTENDED_CONFIG
        .iter()
        .any(|(known, risky)| name == *known && value == *risky)
        .then(|| format!("--config {key}={value}"))
}

impl AgentAdapter for Codex {
    fn provider(&self) -> Provider {
        Provider::Codex
    }

    fn display_name(&self) -> &'static str {
        "OpenAI Codex CLI"
    }

    fn short_name(&self) -> &'static str {
        "Codex"
    }

    fn icon(&self) -> &'static str {
        "⌘"
    }

    fn executables(&self) -> &'static [&'static str] {
        &["codex"]
    }

    fn efforts(&self) -> &'static [&'static str] {
        // Cada modelo do catálogo aceita um conjunto próprio de níveis.
        &[]
    }

    fn permission_settings(&self) -> &'static [PermissionSetting] {
        PERMISSIONS
    }

    fn instructions_via(&self) -> InstructionsVia {
        InstructionsVia::DeveloperMessage
    }

    // Comandos do Codex CLI (learn.chatgpt.com/docs/developer-commands), lida
    // em resumo: "Summarize the visible chat to free tokens."
    fn compact_command(&self) -> Option<&'static str> {
        Some("/compact")
    }

    fn continue_scope(&self) -> &'static str {
        crate::tr!(
            "the latest Codex session in this directory",
            "a sessão mais recente do Codex neste diretório"
        )
    }

    fn arguments(&self, launch: &Launch<'_>) -> Vec<String> {
        let mut args: Vec<String> = Vec::new();
        match (launch.mode, launch.resume) {
            (LaunchMode::ContinueLast, _) => {
                args.extend(["resume", "--last"].map(String::from));
            }
            // O identificador entra como argumento do subcomando: só segue
            // se tiver a forma de um (letras hexadecimais e hifens).
            (LaunchMode::Resume, Some(id)) if is_session_id(id, true) => {
                args.extend(["resume".to_string(), id.to_string()]);
            }
            (LaunchMode::New | LaunchMode::Resume, _) => {}
        }
        if let Some(model) = launch.model {
            args.extend(["--model".to_string(), model.to_string()]);
        }
        if let Some(effort) = launch.effort {
            args.extend([
                "--config".to_string(),
                format!("model_reasoning_effort={}", toml_string(effort)),
            ]);
        }
        for setting in PERMISSIONS {
            if let Some(value) = launch.permission(setting.key) {
                args.extend([setting.flag.to_string(), value.to_string()]);
            }
        }
        if let Some(text) = launch.instructions {
            args.extend([
                "--config".to_string(),
                format!("developer_instructions={}", toml_string(text)),
            ]);
        }
        args.extend(launch.tracking.iter().cloned());
        args.extend(launch.extra_args.iter().cloned());
        args
    }

    fn unattended(&self, args: &[String]) -> Vec<String> {
        let mut found = scan_unattended(args, UNATTENDED_FLAGS, UNATTENDED_VALUES);
        for index in 0..args.len() {
            for option in CONFIG_OPTIONS {
                let entry = option_value(args, index, option).and_then(unattended_config);
                if let Some(entry) = entry.filter(|entry| !found.contains(entry)) {
                    found.push(entry);
                }
            }
        }
        found
    }

    fn models_query(&self) -> Option<&'static [&'static str]> {
        Some(&["debug", "models"])
    }

    fn parse_models(&self, output: &str) -> Result<Vec<ModelEntry>, String> {
        models::parse(output)
    }

    fn resumes_by_id(&self) -> bool {
        true
    }

    fn track(&self, mode: LaunchMode, user_args: &[String], session: Option<String>) -> Plan {
        // Em uma retomada, a conversa já é conhecida antes do primeiro
        // título; em uma conversa nova, é o Codex quem escolhe o
        // identificador, e ele chega pelo título.
        let resumed = session.filter(|id| mode == LaunchMode::Resume && is_session_id(id, true));
        // O perfil que define o próprio título fica com ele: o CLT não o
        // sobrepõe, e sem o formato pedido não há o que ler. O
        // identificador de uma conversa retomada continua conhecido.
        if user_args.iter().any(|arg| arg.contains(title::CONFIG_KEY)) {
            let mut plan = Plan::none(crate::trf!(
                "the profile sets its own Codex title ({})",
                "o perfil define o próprio título do Codex ({})",
                title::CONFIG_KEY
            ));
            plan.tracking.session_whole = resumed.is_some();
            plan.tracking.session = resumed;
            return plan;
        }
        Plan {
            args: vec!["--config".to_string(), title::config_entry()],
            tracking: Tracking::by(Channel::Title, resumed),
        }
    }

    fn read_title(&self, text: &str) -> Option<Reported> {
        title::read(text)
    }

    fn data_dir(&self) -> Option<(&'static str, &'static str)> {
        Some(("CODEX_HOME", ".codex"))
    }

    fn session_exists(&self, dir: &Path, session: &str) -> Option<bool> {
        // Só uma procura que viu tudo diz que a conversa não foi gravada;
        // na dúvida (`None`), quem responde é o Codex.
        rollout::exists(dir, session)
    }

    fn whole_session(&self, dir: &Path, prefix: &str) -> Option<String> {
        rollout::whole_id(dir, prefix)
    }

    fn read_session(
        &self,
        dir: &Path,
        session: &str,
        cursor: &mut Cursor,
    ) -> Result<Option<SessionUsage>, String> {
        rollout::read(dir, session, cursor)
    }
}
