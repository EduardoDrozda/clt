//! Caminhos e parâmetros locais do CLT.

pub mod settings;

use std::env;
use std::ffi::OsString;
use std::path::PathBuf;

/// Diretório global de dados (`~/.clt`), substituível por `CLT_HOME`.
pub fn clt_home() -> Option<PathBuf> {
    resolve_home(env::var_os("CLT_HOME"), env::var_os("HOME"))
}

fn resolve_home(custom: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    if let Some(custom) = custom.filter(|v| !v.is_empty()) {
        // Um caminho relativo vale a partir de onde o CLT foi chamado. Ele
        // precisa virar absoluto aqui: a pasta dos worktrees é entregue ao
        // `git -C <projeto>`, que a leria a partir do projeto.
        let custom = PathBuf::from(custom);
        return Some(std::path::absolute(&custom).unwrap_or(custom));
    }
    home.filter(|v| !v.is_empty())
        .map(|home| PathBuf::from(home).join(".clt"))
}

/// Banco de dados (`~/.clt/clt.db`).
pub fn database_path() -> Option<PathBuf> {
    clt_home().map(|home| home.join("clt.db"))
}

/// Arquivo de configuração escrito pelo usuário (`~/.clt/config.toml`). O
/// CLT só o lê.
pub fn config_path() -> Option<PathBuf> {
    clt_home().map(|home| home.join("config.toml"))
}

/// Pasta dos worktrees criados pelo CLT (`~/.clt/worktrees`).
pub fn worktrees_dir() -> Option<PathBuf> {
    clt_home().map(|home| home.join("worktrees"))
}

/// Diretório de logs (`~/.clt/logs`).
pub fn logs_dir() -> Option<PathBuf> {
    clt_home().map(|home| home.join("logs"))
}

/// Abrevia o diretório pessoal como `~` para exibição.
pub fn display_path(path: &std::path::Path) -> String {
    if let Some(home) = env::var_os("HOME").filter(|v| !v.is_empty())
        && let Ok(rest) = path.strip_prefix(&home)
    {
        return if rest.as_os_str().is_empty() {
            "~".to_string()
        } else {
            format!("~/{}", rest.display())
        };
    }
    path.display().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_folder_comes_from_the_environment_and_is_always_absolute() {
        let os = |text: &str| Some(OsString::from(text));
        assert_eq!(
            resolve_home(None, os("/home/ana")),
            Some(PathBuf::from("/home/ana/.clt"))
        );
        assert_eq!(
            resolve_home(os("/dados/clt"), os("/home/ana")),
            Some(PathBuf::from("/dados/clt"))
        );
        // Valores vazios não contam.
        assert_eq!(
            resolve_home(os(""), os("/home/ana")),
            Some(PathBuf::from("/home/ana/.clt"))
        );
        assert_eq!(resolve_home(None, os("")), None);
        assert_eq!(resolve_home(None, None), None);
        // Um caminho relativo vira absoluto, a partir do diretório atual.
        let relative = resolve_home(os("dados"), None).expect("caminho");
        assert!(relative.is_absolute(), "{relative:?}");
        assert!(relative.ends_with("dados"), "{relative:?}");
    }
}
