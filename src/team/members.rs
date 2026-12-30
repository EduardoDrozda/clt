//! A equipe de um projeto: quem faz parte dela e o prompt de cada um.
//!
//! ```text
//! <projeto>/.clt/
//! ├── team.toml          quem lidera, e o agente de cada role
//! └── roles/
//!     ├── TechLead.md    o prompt da role, só neste projeto
//!     └── Backend.md
//! ```
//!
//! O prompt de uma role é copiado para o projeto quando ela entra na equipe:
//! dali em diante vale o do projeto, e mudá-lo não mexe nas roles do CLT. Um
//! arquivo que já existe só é trocado se o usuário mudou o texto na janela.
//!
//! Como o resto de `.clt`, isto pode ter vindo em um repositório clonado: a
//! leitura é estrita, atalhos não são seguidos, e nada é usado antes de o
//! usuário ligar a equipe no projeto.

use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use super::files::TeamError;
use super::plan::{MAX_NAME_CHARS, clean_prompt, one_line, shown};
use crate::agents::profile::MAX_INSTRUCTIONS_BYTES;
use crate::memory::{OpenError, PROJECT_FOLDER, open_plain};
use crate::roles::same_name;

/// Quem faz parte da equipe do projeto.
pub const TEAM_FILE: &str = "team.toml";
/// Os prompts das roles, no projeto.
pub const ROLES_FOLDER: &str = "roles";
/// Quantas roles uma equipe pode ter.
pub const MAX_MEMBERS: usize = 16;
/// Tamanho máximo de [`TEAM_FILE`].
const MAX_TEAM_BYTES: u64 = 16 * 1024;

/// Uma role da equipe e o agente que a faz.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    pub role: String,
    /// O nome do perfil de agente.
    pub agent: String,
}

/// A equipe de um projeto.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Members {
    /// A role que lidera: sempre uma das de `list`.
    pub leader: String,
    pub list: Vec<Member>,
}

impl Members {
    /// O membro que tem a role `role`.
    pub fn with_role(&self, role: &str) -> Option<&Member> {
        self.list
            .iter()
            .find(|member| same_name(&member.role, role))
    }

    /// Quem lidera.
    pub fn lead(&self) -> Option<&Member> {
        self.with_role(&self.leader)
    }

    /// Lê a equipe. `Err`: tudo o que há de errado, em frases.
    pub fn parse(text: &str) -> Result<Self, Vec<String>> {
        let table = text.parse::<toml::Table>().map_err(|error| {
            let error = error.to_string();
            let first = error.lines().next().unwrap_or("").trim().to_string();
            vec![crate::trf!(
                "the file is not valid TOML: {first}",
                "o arquivo não é TOML válido: {first}"
            )]
        })?;
        let mut problems = Vec::new();
        let mut leader = None;
        let mut list: Vec<Member> = Vec::new();
        for (key, value) in &table {
            match (key.as_str(), value) {
                ("leader", toml::Value::String(text)) => leader = one_line(text),
                ("member", toml::Value::Array(entries)) => {
                    for (position, entry) in entries.iter().enumerate() {
                        match member(entry) {
                            Some(found)
                                if list.iter().any(|m| same_name(&m.role, &found.role)) =>
                            {
                                problems.push(crate::trf!(
                                    "member: role {} appears twice",
                                    "member: a role {} aparece duas vezes",
                                    shown(&found.role)
                                ));
                            }
                            Some(found) => list.push(found),
                            None => problems.push(crate::trf!(
                                "member {}: needs role and agent, one line each of up to {MAX_NAME_CHARS} characters, and nothing else",
                                "member {}: precisa de role e agent, uma linha cada, de até {MAX_NAME_CHARS} caracteres, e nada mais",
                                position + 1
                            )),
                        }
                    }
                }
                (other, _) => problems.push(crate::trf!(
                    "unknown key or wrong value: {} (the keys are leader and [[member]])",
                    "chave desconhecida ou valor errado: {} (as chaves são leader e [[member]])",
                    shown(other)
                )),
            }
        }
        if list.len() > MAX_MEMBERS {
            problems.push(crate::trf!(
                "the team can have at most {MAX_MEMBERS} members",
                "a equipe pode ter no máximo {MAX_MEMBERS} membros"
            ));
        }
        match leader {
            Some(leader) if list.iter().any(|m| same_name(&m.role, &leader)) => {
                if problems.is_empty() {
                    return Ok(Self { leader, list });
                }
            }
            _ => problems.push(
                crate::tr!(
                    "leader must be the role of one of the members",
                    "leader deve ser a role de um dos membros"
                )
                .to_string(),
            ),
        }
        Err(problems)
    }

    /// O texto de [`TEAM_FILE`].
    pub fn render(&self) -> String {
        let mut text = String::from(crate::tr!(
            "# This project's team in CLT. /team on edits it.\n# The prompt of each role is in roles/.\n",
            "# A equipe deste projeto no CLT. /team on a edita.\n# O prompt de cada role está em roles/.\n"
        ));
        text.push_str(&format!("leader = {}\n", quoted(&self.leader)));
        for member in &self.list {
            text.push_str(&format!(
                "\n[[member]]\nrole = {}\nagent = {}\n",
                quoted(&member.role),
                quoted(&member.agent)
            ));
        }
        text
    }
}

/// Um texto de uma linha como o TOML o escreve.
fn quoted(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            c if c.is_control() => out.push_str(&format!("\\u{:04X}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn member(entry: &toml::Value) -> Option<Member> {
    let fields = entry.as_table().filter(|fields| fields.len() == 2)?;
    let text = |key: &str| fields.get(key)?.as_str().and_then(one_line);
    Some(Member {
        role: text("role")?,
        agent: text("agent")?,
    })
}

/// O nome do arquivo do prompt da role `role`. O que não serve em um nome de
/// arquivo vira hífen.
pub fn role_file(role: &str) -> String {
    let name: String = role
        .trim()
        .chars()
        .map(|c| match c {
            c if c.is_alphanumeric() => c,
            '-' | '_' | ' ' => c,
            _ => '-',
        })
        .collect();
    format!("{name}.md")
}

/// O prompt da role, relativo ao projeto.
pub fn role_place(role: &str) -> String {
    format!("{PROJECT_FOLDER}/{ROLES_FOLDER}/{}", role_file(role))
}

/// A pasta dos prompts, relativa ao projeto.
pub fn roles_place() -> String {
    format!("{PROJECT_FOLDER}/{ROLES_FOLDER}")
}

/// A equipe, relativa ao projeto.
pub fn team_place() -> String {
    format!("{PROJECT_FOLDER}/{TEAM_FILE}")
}

/// `path` é uma pasta de verdade? `Ok(false)`: não existe.
fn real_dir(path: &Path) -> Result<bool, TeamError> {
    match fs::symlink_metadata(path) {
        Ok(found) if found.file_type().is_dir() => Ok(true),
        Ok(_) => Err(TeamError::NotAFolder(path.to_path_buf())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(TeamError::Io(path.to_path_buf(), error)),
    }
}

fn make_dir(path: &Path) -> Result<(), TeamError> {
    match fs::create_dir(path) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(TeamError::Io(path.to_path_buf(), error)),
    }
    real_dir(path).map(drop)
}

/// O texto do arquivo `name` de `dir`, se ele existe.
fn read(dir: &Path, name: &str, max: u64) -> Result<Option<String>, TeamError> {
    if !real_dir(dir)? {
        return Ok(None);
    }
    let path = dir.join(name);
    let file = match open_plain(OpenOptions::new().read(true), &path) {
        Ok(file) => file,
        Err(OpenError::NotAFile) => return Err(TeamError::NotAFile(path)),
        Err(OpenError::Io(error)) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(OpenError::Io(error)) => return Err(TeamError::Io(path, error)),
    };
    let mut bytes = Vec::new();
    file.take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| TeamError::Io(path.clone(), error))?;
    if bytes.len() as u64 > max {
        return Err(TeamError::TooBig(path, max));
    }
    Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
}

/// Põe `text` no arquivo `name` de `dir`. O que houver lá é trocado de uma
/// vez, sem ser aberto: um atalho com esse nome não leva a escrita para fora.
fn write(dir: &Path, name: &str, text: &str) -> Result<(), TeamError> {
    let path = dir.join(name);
    let draft = dir.join(format!("{name}.novo"));
    match fs::remove_file(&draft) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(TeamError::Io(draft, error)),
    }
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&draft)
        .and_then(|mut file| file.write_all(text.as_bytes()))
        .and_then(|()| fs::rename(&draft, &path))
        .map_err(|error| {
            let _ = fs::remove_file(&draft);
            TeamError::Io(path, error)
        })
}

/// A equipe guardada no projeto. `Ok(None)`: ele não tem uma.
pub fn load(project: &Path) -> Result<Option<Members>, String> {
    let text = read(&project.join(PROJECT_FOLDER), TEAM_FILE, MAX_TEAM_BYTES)
        .map_err(|error| error.to_string())?;
    text.map(|text| Members::parse(&text))
        .transpose()
        .map_err(|problems| format!("{}: {}", team_place(), problems.join("; ")))
}

fn roles_dir(project: &Path) -> PathBuf {
    project.join(PROJECT_FOLDER).join(ROLES_FOLDER)
}

/// O prompt da role `role` no projeto. `Ok(None)`: não há um, ou está vazio.
/// O que não se vê na tela não segue para o agente.
pub fn role_prompt(project: &Path, role: &str) -> Result<Option<String>, TeamError> {
    if !real_dir(&project.join(PROJECT_FOLDER))? {
        return Ok(None);
    }
    let text = read(
        &roles_dir(project),
        &role_file(role),
        MAX_INSTRUCTIONS_BYTES as u64,
    )?;
    Ok(text
        .map(|text| clean_prompt(&text))
        .filter(|text| !text.is_empty()))
}

/// Grava a equipe no projeto, com os prompts de `prompts` (role e texto). Os
/// prompts vão antes: a equipe só aparece quando está completa.
pub fn save(
    project: &Path,
    members: &Members,
    prompts: &[(String, String)],
) -> Result<(), TeamError> {
    let clt = project.join(PROJECT_FOLDER);
    let roles = roles_dir(project);
    make_dir(&clt)?;
    make_dir(&roles)?;
    for (role, text) in prompts {
        write(&roles, &role_file(role), &format!("{}\n", text.trim_end()))?;
    }
    write(&clt, TEAM_FILE, &members.render())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn project(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("clt-members-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn team() -> Members {
        let member = |role: &str, agent: &str| Member {
            role: role.into(),
            agent: agent.into(),
        };
        Members {
            leader: "TechLead".into(),
            list: vec![
                member("TechLead", "Claude"),
                member("Back \"end\"", "Codex"),
            ],
        }
    }

    #[test]
    fn a_team_goes_to_the_project_and_comes_back() {
        let dir = project("volta");
        assert_eq!(load(&dir), Ok(None));
        assert_eq!(role_prompt(&dir, "TechLead").unwrap(), None);
        let prompts = [("TechLead".to_string(), "Lidere.\n\n".to_string())];
        save(&dir, &team(), &prompts).unwrap();
        assert_eq!(load(&dir), Ok(Some(team())));
        assert_eq!(
            fs::read_to_string(dir.join(".clt/roles/TechLead.md")).unwrap(),
            "Lidere.\n"
        );
        assert_eq!(
            role_prompt(&dir, "TechLead").unwrap().as_deref(),
            Some("Lidere.")
        );
        // De novo, sem prompts: o arquivo do prompt fica como está.
        save(&dir, &team(), &[]).unwrap();
        assert!(role_prompt(&dir, "TechLead").unwrap().is_some());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_broken_team_says_everything_that_is_wrong() {
        let parse = |text: &str| Members::parse(text).unwrap_err().join("\n");
        assert!(parse("leader = ").contains("TOML"));
        assert!(parse("leader = \"A\"").contains("leader deve ser"));
        let text = "leader = \"A\"\nmode = 1\n[[member]]\nrole = \"A\"\nagent = \"X\"\n\
                    [[member]]\nrole = \"a\"\nagent = \"Y\"\n[[member]]\nrole = \"B\"\n";
        let said = parse(text);
        for expected in ["mode", "duas vezes", "member 3"] {
            assert!(said.contains(expected), "{expected}: {said}");
        }
    }

    #[test]
    fn a_role_name_never_leaves_the_folder() {
        assert_eq!(role_file("../../x"), "------x.md");
        assert_eq!(role_file("Revisão de código"), "Revisão de código.md");
    }

    #[test]
    fn links_are_neither_followed_nor_written_through() {
        let dir = project("atalho");
        let outside = project("fora");
        fs::write(outside.join("alvo.md"), "de fora").unwrap();
        fs::create_dir_all(dir.join(".clt/roles")).unwrap();
        symlink(outside.join("alvo.md"), dir.join(".clt/roles/TechLead.md")).unwrap();
        assert!(role_prompt(&dir, "TechLead").is_err());
        let prompts = [("TechLead".to_string(), "meu".to_string())];
        save(&dir, &team(), &prompts).unwrap();
        assert_eq!(
            fs::read_to_string(outside.join("alvo.md")).unwrap(),
            "de fora"
        );
        assert_eq!(
            role_prompt(&dir, "TechLead").unwrap().as_deref(),
            Some("meu")
        );

        let linked = project("pasta");
        symlink(&outside, linked.join(".clt")).unwrap();
        assert!(load(&linked).is_err());
        assert!(save(&linked, &team(), &prompts).is_err());
        assert!(!outside.join("team.toml").exists());
        for dir in [dir, outside, linked] {
            fs::remove_dir_all(&dir).unwrap();
        }
    }
}
