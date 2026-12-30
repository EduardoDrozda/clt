//! Onde está o servidor de cada provedor e como abri-lo.
//!
//! Para conversar ([`chat`]), os três são o próprio CLI. Para o monitor de
//! uso ([`detect`]), o Claude Code ainda é lido pelo adaptador ACP dele. O
//! CLT não instala nada: usa o que encontrar no `PATH`.

use std::ffi::OsStr;

use super::Launch;
use crate::agents::{Provider, find_executable};

/// Nome do executável que atende `provider`: o próprio CLI, no Codex e no
/// Antigravity; o adaptador ACP, no Claude Code.
pub fn adapter_name(provider: Provider) -> &'static str {
    match provider {
        Provider::Codex => "codex",
        Provider::Claude => "claude-agent-acp",
        Provider::Antigravity => "agy",
    }
}

/// Nome do executável com que o chat do CLT conversa com `provider`: o
/// próprio CLI nos três.
pub fn chat_name(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => "claude",
        other => adapter_name(other),
    }
}

/// Como abrir a conversa do chat com `provider`. O Claude Code é o próprio
/// `claude`, no modo de conversa por JSON ([`super::claude`]): nenhum
/// adaptador. Os outros, como em [`detect`].
pub fn chat(provider: Provider, path: Option<&OsStr>) -> Option<Launch> {
    find_executable(&[chat_name(provider)], path).map(|program| chat_at(provider, program))
}

/// Como [`chat`], com o executável já escolhido (o do perfil).
pub fn chat_at(provider: Provider, program: std::path::PathBuf) -> Launch {
    let mut launch = Launch::new(program);
    let args: &[&str] = match provider {
        Provider::Codex => &super::appserver::ARGS,
        Provider::Claude => &super::claude::ARGS,
        Provider::Antigravity => &["acp"],
    };
    launch.args = args.iter().map(|arg| arg.to_string()).collect();
    launch
}

/// Como instalar o que falta para o chat.
pub fn chat_hint(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => crate::tr!("install Claude Code", "instale o Claude Code"),
        other => install_hint(other),
    }
}

/// Como instalar o que falta.
pub fn install_hint(provider: Provider) -> &'static str {
    match provider {
        Provider::Codex => crate::tr!("install Codex CLI", "instale o Codex CLI"),
        Provider::Claude => {
            crate::tr!(
                "binary at github.com/agentclientprotocol/claude-agent-acp/releases, \
                 or npm install -g @agentclientprotocol/claude-agent-acp",
                "binário em github.com/agentclientprotocol/claude-agent-acp/releases, \
                 ou npm install -g @agentclientprotocol/claude-agent-acp"
            )
        }
        Provider::Antigravity => crate::tr!(
            "install Antigravity CLI (agy)",
            "instale o Antigravity CLI (agy)"
        ),
    }
}

/// Como abrir o servidor de `provider`, procurado em `path`.
///
/// - **Codex:** o servidor do próprio CLI (`codex app-server`), que não é
///   ACP ([`super::appserver`]). Nenhum adaptador, nenhum Node.
/// - **Claude Code:** o adaptador ACP, apontado para o `claude` instalado,
///   para rodar o executável que o usuário autenticou e não uma cópia.
/// - **Antigravity:** o servidor ACP do próprio `agy`.
pub fn detect(provider: Provider, path: Option<&OsStr>) -> Option<Launch> {
    let mut launch = Launch::new(find_executable(&[adapter_name(provider)], path)?);
    match provider {
        Provider::Codex => {
            launch.args = super::appserver::ARGS
                .iter()
                .map(|arg| arg.to_string())
                .collect();
        }
        Provider::Claude => {
            if let Some(claude) = find_executable(&["claude"], path) {
                let claude = claude.display().to_string();
                launch.env.push(("CLAUDE_CODE_EXECUTABLE".into(), claude));
            }
        }
        Provider::Antigravity => launch.args.push("acp".into()),
    }
    Some(launch)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    fn executable(dir: &std::path::Path, name: &str) {
        let path = dir.join(name);
        fs::write(&path, "#!/bin/sh\n").expect("escrever");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("permissão");
    }

    #[test]
    fn each_agent_is_opened_its_own_way() {
        let dir = std::env::temp_dir().join(format!("clt-acp-launch-{}", std::process::id()));
        fs::create_dir_all(&dir).expect("criar");
        for name in ["codex-acp", "codex", "claude-agent-acp", "claude", "agy"] {
            executable(&dir, name);
        }
        let path = Some(dir.as_os_str());

        // O Codex é o próprio CLI, com o login do ChatGPT exigido; o
        // adaptador que depende de Node não é usado.
        let codex = detect(Provider::Codex, path).expect("codex");
        assert_eq!(codex.program, dir.join("codex"));
        assert_eq!(
            codex.args,
            ["app-server", "--forced-login-method", "chatgpt"]
        );
        assert!(codex.env.is_empty());

        let claude = detect(Provider::Claude, path).expect("claude");
        assert_eq!(claude.program, dir.join("claude-agent-acp"));
        let installed = dir.join("claude").display().to_string();
        assert_eq!(
            claude.env,
            [("CLAUDE_CODE_EXECUTABLE".to_string(), installed)]
        );

        let agy = detect(Provider::Antigravity, path).expect("agy");
        assert_eq!(
            (agy.program, agy.args),
            (dir.join("agy"), vec!["acp".to_string()])
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_is_not_installed_is_not_detected() {
        let dir = std::env::temp_dir().join(format!("clt-acp-none-{}", std::process::id()));
        fs::create_dir_all(&dir).expect("criar");
        executable(&dir, "claude");
        assert_eq!(detect(Provider::Claude, Some(dir.as_os_str())), None);
        assert_eq!(detect(Provider::Codex, Some(dir.as_os_str())), None);
        assert_eq!(detect(Provider::Codex, None), None);
        let _ = fs::remove_dir_all(&dir);
    }
}
