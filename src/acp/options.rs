//! O que o perfil pede em "Argumentos" e nas permissões, na forma que o
//! servidor de cada agente aceita numa conversa do chat.
//!
//! Cada servidor aceita um conjunto próprio de opções. Uma que ele não
//! entende, ou que mude quem paga a conversa, é recusada com o motivo: nada é
//! ignorado em silêncio.

use crate::agents::{Launch, LaunchMode, Provider};

/// O que acrescentar à abertura do servidor e o modo a pedir depois dela.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ChatOptions {
    pub args: Vec<String>,
    /// Modo que o servidor só aceita como ajuste da conversa.
    pub mode: Option<String>,
}

/// Opções do Claude que desfazem o protocolo do chat, escolhem outra conversa
/// ou mudam de onde vem o login.
const CLAUDE_REFUSED: &[&str] = &[
    "-p",
    "--print",
    "--input-format",
    "--output-format",
    "--permission-prompt-tool",
    "--settings",
    "--bare",
    "-c",
    "--continue",
    "-r",
    "--resume",
    "--session-id",
    "--model",
    "--effort",
];

/// Chaves de configuração do Codex que escolhem provedor, endereço ou login.
const CODEX_REFUSED_KEYS: &[&str] = &["model_provider", "base_url", "forced_login", "auth"];

/// Traduz as escolhas do perfil (`permissions`) e os argumentos dele
/// (`extra`) para o servidor de `provider`.
pub fn chat_options(
    provider: Provider,
    permissions: &[(String, String)],
    extra: &[String],
) -> Result<ChatOptions, String> {
    let mut options = ChatOptions::default();
    match provider {
        Provider::Claude => {
            if let Some(option) = extra
                .iter()
                .find(|arg| CLAUDE_REFUSED.contains(&name_of(arg)))
            {
                return Err(refused(option));
            }
            // As permissões são as mesmas opções do terminal.
            options.args = provider.adapter().arguments(&Launch {
                mode: LaunchMode::New,
                resume: None,
                model: None,
                effort: None,
                instructions: None,
                permissions,
                tracking: &[],
                extra_args: extra,
            });
        }
        Provider::Codex => {
            for (key, value) in permissions {
                let key = match key.as_str() {
                    "sandbox" => "sandbox_mode",
                    "approval" => "approval_policy",
                    _ => continue,
                };
                options
                    .args
                    .extend(["-c".to_string(), format!("{key}=\"{value}\"")]);
            }
            let mut rest = extra.iter();
            while let Some(arg) = rest.next() {
                let (name, inline) = match arg.split_once('=') {
                    Some((name, value)) if name.starts_with("--") => (name, Some(value)),
                    _ => (arg.as_str(), None),
                };
                let value = |rest: &mut std::slice::Iter<'_, String>| {
                    inline
                        .map(str::to_string)
                        .or_else(|| rest.next().cloned())
                        .ok_or_else(|| {
                            crate::trf!("{name}: missing value", "{name}: falta o valor")
                        })
                };
                match name {
                    "-c" | "--config" => {
                        let value = value(&mut rest)?;
                        let key = value.split('=').next().unwrap_or("");
                        if CODEX_REFUSED_KEYS.iter().any(|bad| key.contains(bad)) {
                            return Err(refused(&value));
                        }
                        options.args.extend(["-c".to_string(), value]);
                    }
                    "--enable" | "--disable" => {
                        let value = value(&mut rest)?;
                        options.args.extend([name.to_string(), value]);
                    }
                    _ => return Err(refused(arg)),
                }
            }
        }
        Provider::Antigravity => {
            for (key, value) in permissions {
                match key.as_str() {
                    "mode" => options.mode = Some(value.clone()),
                    "sandbox" => options.args.push("--sandbox".to_string()),
                    _ => {}
                }
            }
            let mut rest = extra.iter();
            while let Some(arg) = rest.next() {
                match name_of(arg) {
                    "--sandbox" | "--dangerously-skip-permissions" => {
                        options.args.push(arg.clone());
                    }
                    "--add-dir" | "--agent" => {
                        options.args.push(arg.clone());
                        if !arg.contains('=') {
                            let value = rest.next().ok_or_else(|| {
                                crate::trf!("{arg}: missing value", "{arg}: falta o valor")
                            })?;
                            options.args.push(value.clone());
                        }
                    }
                    _ => return Err(refused(arg)),
                }
            }
        }
    }
    Ok(options)
}

/// O nome de uma opção, sem o `=valor`.
fn name_of(arg: &str) -> &str {
    arg.split_once('=').map_or(arg, |(name, _)| name)
}

fn refused(option: &str) -> String {
    crate::trf!(
        "CLT chat does not accept \"{option}\" in this agent's arguments \
         (remove it from the profile or use the terminal interface)",
        "o chat do CLT não aceita \"{option}\" nos argumentos deste agente \
         (tire do perfil ou use a interface de terminal)"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str) -> Vec<String> {
        text.split_whitespace().map(str::to_string).collect()
    }

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect()
    }

    #[test]
    fn each_server_gets_the_options_it_understands() {
        let claude = chat_options(
            Provider::Claude,
            &pairs(&[("mode", "plan")]),
            &words("--add-dir /tmp"),
        )
        .expect("claude");
        assert_eq!(claude.args, words("--permission-mode=plan --add-dir /tmp"));
        let codex = chat_options(
            Provider::Codex,
            &pairs(&[("sandbox", "workspace-write")]),
            &words("--config=a=1 --enable x"),
        )
        .expect("codex");
        assert_eq!(
            codex.args,
            words("-c sandbox_mode=\"workspace-write\" -c a=1 --enable x")
        );
        let agy = chat_options(
            Provider::Antigravity,
            &pairs(&[("mode", "plan")]),
            &words("--sandbox"),
        )
        .expect("agy");
        assert_eq!(agy.args, words("--sandbox"));
        assert_eq!(agy.mode.as_deref(), Some("plan"));
    }

    #[test]
    fn what_changes_the_billing_or_the_protocol_is_refused() {
        for (provider, extra) in [
            (Provider::Claude, "--settings x.json"),
            (Provider::Claude, "--output-format=text"),
            (Provider::Codex, "-c model_provider=outro"),
            (Provider::Codex, "-c openai_base_url=x"),
            (Provider::Codex, "--search"),
            (Provider::Antigravity, "--cloud_code_endpoint=x"),
        ] {
            assert!(
                chat_options(provider, &[], &words(extra)).is_err(),
                "{extra}"
            );
        }
    }
}
