//! Google Antigravity CLI (`agy`).
//!
//! Conferido com `agy 1.6.4` (`agy --help`): `--model`, `--effort`
//! (none, low, medium, high, xhigh, max), `--mode` (accept-edits, auto,
//! plan), `--sandbox`, `--continue` e `--prompt-interactive`. A forma
//! `--opção=valor` é aceita (executado). O CLI não tem opção de prompt de
//! sistema: as instruções de um perfil só podem chegar como a primeira
//! mensagem da conversa, e o agente responde a ela ao abrir.
//!
//! Modelos e consumo (Fase 7), conferidos na mesma versão, executando:
//!
//! - `agy models` lista os modelos, um por linha;
//! - `agy usage --json` informa os limites da conta (quanto resta de cada
//!   janela e, às vezes, quando ela volta);
//! - nada no CLI informa o consumo de uma conversa.

mod query;

use super::usage::{LimitGroup, Plan};
use super::{
    AgentAdapter, InstructionsVia, Launch, LaunchMode, ModelEntry, PermissionChoice,
    PermissionSetting, Provider, ValuedFlag, scan_unattended,
};

pub struct Antigravity;

// O que cada modo faz vem da documentação oficial
// (antigravity.google/docs/cli/modes.md), lida em 2026-12-28.
const PERMISSIONS: &[PermissionSetting] = &[
    PermissionSetting {
        key: "mode",
        label: crate::tx!("Mode", "Modo"),
        flag: "--mode",
        choices: &[
            PermissionChoice {
                value: "plan",
                note: crate::tx!(
                    "analyzes and outlines steps before writing code",
                    "analisa e descreve os passos antes de escrever código"
                ),
                unattended: false,
            },
            PermissionChoice {
                value: "accept-edits",
                note: crate::tx!(
                    "auto-approves file creation and edits; commands ask",
                    "aprova sozinho criar e editar arquivos; comandos perguntam"
                ),
                unattended: true,
            },
            PermissionChoice {
                value: "auto",
                note: crate::tx!(
                    "approves edits and sandboxed commands; irreversible ones ask",
                    "aprova edições e comandos no sandbox; o irreversível pergunta"
                ),
                unattended: true,
            },
        ],
    },
    PermissionSetting {
        key: "sandbox",
        label: crate::tx!("Sandbox", "Sandbox"),
        flag: "--sandbox",
        choices: &[PermissionChoice {
            value: "ligado",
            note: crate::tx!(
                "commands run in a sandbox with system restrictions",
                "comandos em um sandbox com restrições do sistema"
            ),
            unattended: false,
        }],
    },
];

const UNATTENDED_FLAGS: &[&str] = &["--dangerously-skip-permissions"];

const UNATTENDED_VALUES: &[ValuedFlag] = &[ValuedFlag {
    names: &["--mode"],
    values: &["accept-edits", "auto"],
}];

impl AgentAdapter for Antigravity {
    fn provider(&self) -> Provider {
        Provider::Antigravity
    }

    fn display_name(&self) -> &'static str {
        "Google Antigravity CLI"
    }

    fn short_name(&self) -> &'static str {
        "Antigravity"
    }

    fn icon(&self) -> &'static str {
        "✦"
    }

    fn executables(&self) -> &'static [&'static str] {
        &["agy"]
    }

    fn efforts(&self) -> &'static [&'static str] {
        &["none", "low", "medium", "high", "xhigh", "max"]
    }

    fn permission_settings(&self) -> &'static [PermissionSetting] {
        PERMISSIONS
    }

    fn instructions_via(&self) -> InstructionsVia {
        InstructionsVia::FirstMessage
    }

    // antigravity.google/docs/cli/reference: "Summarize the conversation into
    // a compaction checkpoint to free context".
    fn compact_command(&self) -> Option<&'static str> {
        Some("/compact")
    }

    fn continue_scope(&self) -> &'static str {
        crate::tr!(
            "the latest Antigravity conversation in this directory",
            "a conversa mais recente do Antigravity neste diretório"
        )
    }

    fn arguments(&self, launch: &Launch<'_>) -> Vec<String> {
        let mut args: Vec<String> = Vec::new();
        // O `agy` retoma por identificador (`--conversation`), mas não diz
        // ao CLT qual é o de cada conversa: aqui só existe "a mais recente".
        let continuing = launch.mode == LaunchMode::ContinueLast;
        if continuing {
            args.push("--continue".to_string());
        }
        if let Some(model) = launch.model {
            args.push(format!("--model={model}"));
        }
        if let Some(effort) = launch.effort {
            args.push(format!("--effort={effort}"));
        }
        if let Some(mode) = launch.permission("mode") {
            args.push(format!("--mode={mode}"));
        }
        if launch.permission("sandbox").is_some() {
            args.push("--sandbox".to_string());
        }
        // As instruções são uma mensagem da conversa: ao continuar uma, elas
        // já estão nela, e reenviá-las custaria uma rodada a mais.
        if let (Some(text), false) = (launch.instructions, continuing) {
            args.push(format!("--prompt-interactive={text}"));
        }
        args.extend(launch.tracking.iter().cloned());
        args.extend(launch.extra_args.iter().cloned());
        args
    }

    fn models_query(&self) -> Option<&'static [&'static str]> {
        Some(&["models"])
    }

    fn parse_models(&self, output: &str) -> Result<Vec<ModelEntry>, String> {
        query::parse_models(output)
    }

    fn limits_query(&self) -> Option<&'static [&'static str]> {
        Some(&["usage", "--json"])
    }

    fn parse_limits(&self, output: &str) -> Result<Vec<LimitGroup>, String> {
        query::parse_limits(output)
    }

    fn track(&self, _: LaunchMode, _: &[String], _: Option<String>) -> Plan {
        Plan::none(crate::tr!(
            "Antigravity CLI does not report conversation usage",
            "o Antigravity CLI não informa o consumo de uma conversa"
        ))
    }

    fn unattended(&self, args: &[String]) -> Vec<String> {
        // O `agy` aceita as opções longas também com um traço só
        // (executado: `agy -mode=plan --version` é aceito, `-modo=plan` é
        // recusado como opção inexistente).
        let normalized: Vec<String> = args
            .iter()
            .map(|arg| {
                let single = arg.starts_with('-') && !arg.starts_with("--");
                let name = arg.split('=').next().unwrap_or(arg);
                if single && name.chars().count() > 2 {
                    format!("-{arg}")
                } else {
                    arg.clone()
                }
            })
            .collect();
        scan_unattended(&normalized, UNATTENDED_FLAGS, UNATTENDED_VALUES)
    }
}
