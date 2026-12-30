//! Os arquivos de uma equipe, dentro do diretório de trabalho do chat.
//!
//! ```text
//! <diretório do chat>/.clt/chats/02/
//! ├── plan.toml          o plano, editável
//! ├── run-1/             uma execução
//! │   ├── plan.toml      cópia do plano como foi executado
//! │   ├── api.md         resultado da tarefa "api", escrito pelo agente
//! │   └── REPORT.md      relatório montado pelo CLT ao fim
//! └── run-2/
//! ```
//!
//! A pasta fica no diretório de trabalho do chat — o mesmo em que os
//! agentes dele são abertos —, e por isso os caminhos entregues aos agentes
//! são sempre relativos. Cada execução tem a sua pasta: um resultado antigo
//! nunca é tomado por um novo, e nada é sobrescrito.
//!
//! Tudo aqui pode ter sido escrito por um agente ou vindo de um repositório
//! clonado: só entram pastas e arquivos comuns, e atalhos (links
//! simbólicos) não são seguidos.

use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use super::plan::MAX_PLAN_BYTES;
use super::run::ResultView;
use crate::memory::{OpenError, PROJECT_FOLDER, open_plain};

/// A pasta dos chats, dentro da pasta do CLT no projeto.
pub const CHATS_FOLDER: &str = "chats";
/// O arquivo do plano.
pub const PLAN_FILE: &str = "plan.toml";
/// O relatório de uma execução.
pub const REPORT_FILE: &str = "REPORT.md";
/// O relatório enquanto é escrito (ver [`write_report`]). Com ponto no
/// nome: não é o resultado de nenhuma tarefa.
const REPORT_DRAFT: &str = "REPORT.md.novo";
/// Quanto de cada resultado entra no relatório.
pub const MAX_RESULT_BYTES: u64 = 64 * 1024;
/// Quantas execuções um chat pode ter guardadas.
pub const MAX_RUNS: u32 = 9_999;
/// Até que tamanho um resultado é lido só para saber se tem algo escrito.
const BLANK_CHECK_BYTES: usize = 1024;

/// Por que um arquivo da equipe não pôde ser lido ou escrito.
#[derive(Debug)]
pub enum TeamError {
    /// No caminho há algo que não é uma pasta de verdade (um atalho).
    NotAFolder(PathBuf),
    /// O que há no lugar não é um arquivo comum.
    NotAFile(PathBuf),
    /// O arquivo e o tamanho máximo dele, em bytes.
    TooBig(PathBuf, u64),
    /// O chat já tem [`MAX_RUNS`] execuções guardadas.
    TooManyRuns,
    Io(PathBuf, io::Error),
}

impl std::fmt::Display for TeamError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let shown = |path: &Path| crate::memory::plain_line(&crate::config::display_path(path), 80);
        match self {
            TeamError::NotAFolder(path) => f.write_str(&crate::trf!(
                "{} is not a regular folder (it is a link or a file): CLT does not write there",
                "{} não é uma pasta comum (é um atalho ou um arquivo): o CLT não escreve ali",
                shown(path)
            )),
            TeamError::NotAFile(path) => f.write_str(&crate::trf!(
                "{} is not a regular file (it is a link or a folder)",
                "{} não é um arquivo comum (é um atalho ou uma pasta)",
                shown(path)
            )),
            TeamError::TooBig(path, max) => f.write_str(&crate::trf!(
                "{} is larger than {} KiB",
                "{} tem mais de {} KiB",
                shown(path),
                max / 1024
            )),
            TeamError::TooManyRuns => f.write_str(&crate::trf!(
                "the chat already has {MAX_RUNS} saved runs: delete the old ones",
                "o chat já tem {MAX_RUNS} execuções guardadas: apague as antigas"
            )),
            TeamError::Io(path, error) => write!(f, "{}: {error}", shown(path)),
        }
    }
}

impl std::error::Error for TeamError {}

/// A pasta do chat `chat`, como é escrita para um agente e para o usuário:
/// relativa ao diretório de trabalho.
pub fn chat_place(chat: u32) -> String {
    format!("{PROJECT_FOLDER}/{CHATS_FOLDER}/{chat:02}")
}

/// O plano do chat, relativo ao diretório de trabalho.
pub fn plan_place(chat: u32) -> String {
    format!("{}/{PLAN_FILE}", chat_place(chat))
}

/// A pasta da execução `number`, relativa ao diretório de trabalho.
pub fn run_place(chat: u32, number: u32) -> String {
    format!("{}/run-{number}", chat_place(chat))
}

/// O arquivo de resultado da tarefa `id`, relativo ao diretório de
/// trabalho. `id` é um nome conferido ([`super::plan::valid_id`]).
pub fn result_place(chat: u32, number: u32, id: &str) -> String {
    format!("{}/{id}.md", run_place(chat, number))
}

/// As pastas, de fora para dentro, até a do chat ou a de uma execução.
fn chain(work_dir: &Path, chat: u32, run: Option<u32>) -> Vec<PathBuf> {
    let clt = work_dir.join(PROJECT_FOLDER);
    let chats = clt.join(CHATS_FOLDER);
    let own = chats.join(format!("{chat:02}"));
    let mut dirs = vec![clt, chats, own.clone()];
    if let Some(number) = run {
        dirs.push(own.join(format!("run-{number}")));
    }
    dirs
}

/// Confere que cada pasta do caminho é uma pasta de verdade. `Ok(false)`:
/// alguma ainda não existe.
fn real_dirs(work_dir: &Path, chat: u32, run: Option<u32>) -> Result<bool, TeamError> {
    for path in chain(work_dir, chat, run) {
        match fs::symlink_metadata(&path) {
            Ok(found) if found.file_type().is_dir() => {}
            Ok(_) => return Err(TeamError::NotAFolder(path)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(TeamError::Io(path, error)),
        }
    }
    Ok(true)
}

/// Cria as pastas que faltam até a do chat, uma por vez, e confere o
/// caminho inteiro: se alguma já existir como atalho, nada é escrito.
fn make_chat_dirs(work_dir: &Path, chat: u32) -> Result<PathBuf, TeamError> {
    let dirs = chain(work_dir, chat, None);
    for path in &dirs {
        match fs::create_dir(path) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(TeamError::Io(path.clone(), error)),
        }
        // A cada nível: um atalho aqui desviaria as pastas seguintes.
        match fs::symlink_metadata(path) {
            Ok(found) if found.file_type().is_dir() => {}
            Ok(_) => return Err(TeamError::NotAFolder(path.clone())),
            Err(error) => return Err(TeamError::Io(path.clone(), error)),
        }
    }
    Ok(dirs[dirs.len() - 1].clone())
}

/// Cria o plano do chat com `template`, se ele não existir. Devolve o
/// arquivo e se foi criado agora. Um plano que existe nunca é alterado.
pub fn init_plan(work_dir: &Path, chat: u32, template: &str) -> Result<(PathBuf, bool), TeamError> {
    let path = make_chat_dirs(work_dir, chat)?.join(PLAN_FILE);
    // `create_new` falha se já existe qualquer coisa com esse nome,
    // inclusive um atalho: nada é sobrescrito nem seguido.
    match OpenOptions::new().write(true).create_new(true).open(&path) {
        Ok(mut file) => {
            file.write_all(template.as_bytes())
                .map_err(|error| TeamError::Io(path.clone(), error))?;
            Ok((path, true))
        }
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            if fs::symlink_metadata(&path).is_ok_and(|found| !found.is_file()) {
                return Err(TeamError::NotAFile(path));
            }
            Ok((path, false))
        }
        Err(error) => Err(TeamError::Io(path, error)),
    }
}

/// Lê o plano do chat. `Ok(None)`: o chat ainda não tem plano.
pub fn read_plan(work_dir: &Path, chat: u32) -> Result<Option<String>, TeamError> {
    if !real_dirs(work_dir, chat, None)? {
        return Ok(None);
    }
    let path = chain(work_dir, chat, None)
        .pop()
        .unwrap_or_default()
        .join(PLAN_FILE);
    if matches!(fs::symlink_metadata(&path), Err(error) if error.kind() == io::ErrorKind::NotFound)
    {
        return Ok(None);
    }
    let file = match open_plain(OpenOptions::new().read(true), &path) {
        Ok(file) => file,
        Err(OpenError::NotAFile) => return Err(TeamError::NotAFile(path)),
        Err(OpenError::Io(error)) => return Err(TeamError::Io(path, error)),
    };
    let io_error = |error| TeamError::Io(path.clone(), error);
    if file.metadata().map_err(io_error)?.len() > MAX_PLAN_BYTES {
        return Err(TeamError::TooBig(path, MAX_PLAN_BYTES));
    }
    // O limite vale também para um arquivo que cresça durante a leitura.
    let mut bytes = Vec::new();
    file.take(MAX_PLAN_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(io_error)?;
    if bytes.len() as u64 > MAX_PLAN_BYTES {
        return Err(TeamError::TooBig(path, MAX_PLAN_BYTES));
    }
    Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
}

/// O número da execução mais recente guardada no chat.
pub fn last_run(work_dir: &Path, chat: u32) -> Option<u32> {
    if !real_dirs(work_dir, chat, None).ok()? {
        return None;
    }
    let own = chain(work_dir, chat, None).pop()?;
    fs::read_dir(own)
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|entry| run_number(&entry.file_name().to_string_lossy()))
        .max()
}

/// `run-12` → 12. Só a forma que o CLT escreve: sem zeros à esquerda.
fn run_number(name: &str) -> Option<u32> {
    let digits = name.strip_prefix("run-")?;
    let number: u32 = digits.parse().ok()?;
    ((1..=MAX_RUNS).contains(&number) && number.to_string() == digits).then_some(number)
}

/// Cria a pasta de uma execução nova do chat, com a cópia do plano como
/// vai ser executado. Devolve o número dela.
pub fn new_run(work_dir: &Path, chat: u32, plan_text: &str) -> Result<u32, TeamError> {
    let own = make_chat_dirs(work_dir, chat)?;
    let mut number = last_run(work_dir, chat).map_or(1, |last| last + 1);
    let dir = loop {
        if number > MAX_RUNS {
            return Err(TeamError::TooManyRuns);
        }
        let dir = own.join(format!("run-{number}"));
        // Só uma pasta criada agora serve: uma que já exista pode ter
        // resultados de outra execução — ou ser um atalho.
        match fs::create_dir(&dir) {
            Ok(()) => break dir,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => number += 1,
            Err(error) => return Err(TeamError::Io(dir, error)),
        }
    };
    let copy = dir.join(PLAN_FILE);
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&copy)
        .and_then(|mut file| file.write_all(plan_text.as_bytes()))
        .map_err(|error| TeamError::Io(copy, error))?;
    Ok(number)
}

/// O arquivo de resultado da tarefa `id` na execução `number`.
fn result_path(work_dir: &Path, chat: u32, number: u32, id: &str) -> PathBuf {
    chain(work_dir, chat, Some(number))
        .pop()
        .unwrap_or_default()
        .join(format!("{id}.md"))
}

/// O que há no lugar do resultado da tarefa `id`. Um arquivo vazio, ou só
/// com espaços, ainda não é um resultado.
pub fn result_view(work_dir: &Path, chat: u32, number: u32, id: &str) -> ResultView {
    // As pastas são conferidas a cada vez: um agente pode trocá-las.
    match real_dirs(work_dir, chat, Some(number)) {
        Ok(true) => {}
        Ok(false) => return ResultView::Missing,
        Err(_) => return ResultView::Odd,
    }
    let path = result_path(work_dir, chat, number, id);
    match fs::symlink_metadata(&path) {
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => return ResultView::Missing,
        Err(_) => return ResultView::Odd,
    }
    let Ok(mut file) = open_plain(OpenOptions::new().read(true), &path) else {
        return ResultView::Odd;
    };
    let mut start = [0u8; BLANK_CHECK_BYTES];
    let read = match file.read(&mut start) {
        Ok(read) => read,
        Err(_) => return ResultView::Odd,
    };
    let written =
        read == BLANK_CHECK_BYTES || start[..read].iter().any(|byte| !byte.is_ascii_whitespace());
    if written {
        ResultView::Ready
    } else {
        ResultView::Missing
    }
}

/// Quantos arquivos postos de lado cabem por tarefa em uma execução.
const MAX_ASIDE: u32 = 99;

/// Tira do caminho o que houver no lugar do resultado da tarefa `id`, sem
/// apagar: passa a se chamar `<id>.anterior-<k>.md`, na mesma pasta, com o
/// primeiro `k` livre. É chamada logo antes de o pedido ser enviado: o que
/// está ali nessa hora não foi escrito por quem vai receber o pedido — é de
/// uma tentativa anterior, ou de outro agente —, e o agente seria dado por
/// concluído com ele. Devolve o nome novo, se havia o que tirar. (Um id não
/// tem ponto: o nome novo não é o resultado de nenhuma tarefa.)
pub fn set_aside_result(
    work_dir: &Path,
    chat: u32,
    number: u32,
    id: &str,
) -> Result<Option<String>, TeamError> {
    if !real_dirs(work_dir, chat, Some(number))? {
        return Ok(None);
    }
    let path = result_path(work_dir, chat, number, id);
    match fs::symlink_metadata(&path) {
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(TeamError::Io(path, error)),
    }
    for k in 1..=MAX_ASIDE {
        let name = format!("{id}.anterior-{k}.md");
        let aside = path.with_file_name(&name);
        match fs::symlink_metadata(&aside) {
            Ok(_) => continue,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(TeamError::Io(aside, error)),
        }
        // `rename` não segue um link no fim do caminho: move o próprio link.
        fs::rename(&path, &aside).map_err(|error| TeamError::Io(path, error))?;
        return Ok(Some(name));
    }
    Err(TeamError::NotAFile(path))
}

/// O começo do resultado da tarefa `id`, até [`MAX_RESULT_BYTES`], e se
/// ficou algo de fora. `None`: não há um arquivo comum ali.
pub fn read_result(work_dir: &Path, chat: u32, number: u32, id: &str) -> Option<(String, bool)> {
    if !real_dirs(work_dir, chat, Some(number)).ok()? {
        return None;
    }
    let path = result_path(work_dir, chat, number, id);
    let file = open_plain(OpenOptions::new().read(true), &path).ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_RESULT_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    let cut = bytes.len() as u64 > MAX_RESULT_BYTES;
    bytes.truncate(MAX_RESULT_BYTES as usize);
    Some((String::from_utf8_lossy(&bytes).into_owned(), cut))
}

/// Grava o relatório da execução `number`. O arquivo é do CLT: um que já
/// exista (de um relatório anterior da mesma execução) é substituído.
pub fn write_report(
    work_dir: &Path,
    chat: u32,
    number: u32,
    text: &str,
) -> Result<PathBuf, TeamError> {
    let dirs = chain(work_dir, chat, Some(number));
    let dir = dirs[dirs.len() - 1].clone();
    if !real_dirs(work_dir, chat, Some(number))? {
        return Err(TeamError::NotAFolder(dir));
    }
    let path = dir.join(REPORT_FILE);
    // O relatório é escrito em um arquivo **novo** e posto no lugar com
    // `rename`. O que houver com o nome do relatório nunca é aberto nem
    // escrito: um atalho, ou um segundo nome de um arquivo de fora da pasta
    // (um "hard link", que `O_NOFOLLOW` não vê), seria truncado e receberia
    // o relatório — os agentes escrevem nessa pasta.
    let draft = dir.join(REPORT_DRAFT);
    // Um rascunho que sobrou (o CLT foi encerrado no meio) sai antes:
    // `create_new` não abre o que já existe, nem um atalho.
    match fs::remove_file(&draft) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(TeamError::Io(draft, error)),
    }
    let written = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&draft)
        .and_then(|mut file| file.write_all(text.as_bytes()))
        .and_then(|()| fs::rename(&draft, &path));
    if let Err(error) = written {
        let _ = fs::remove_file(&draft);
        // Uma pasta com o nome do relatório: `rename` não a substitui.
        return Err(match fs::symlink_metadata(&path) {
            Ok(found) if found.is_dir() => TeamError::NotAFile(path),
            _ => TeamError::Io(path, error),
        });
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// Um diretório de trabalho de teste, apagado ao sair de escopo.
    struct Work(PathBuf);

    impl Work {
        fn new(name: &str) -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let dir = std::env::temp_dir().join(format!(
                "clt-team-{name}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&dir).expect("criar a pasta de teste");
            Self(dir)
        }

        fn run_dir(&self, chat: u32, number: u32) -> PathBuf {
            self.0.join(run_place(chat, number))
        }
    }

    impl Drop for Work {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn places_are_relative_and_predictable() {
        assert_eq!(chat_place(2), ".clt/chats/02");
        assert_eq!(plan_place(2), ".clt/chats/02/plan.toml");
        assert_eq!(run_place(123, 4), ".clt/chats/123/run-4");
        assert_eq!(result_place(2, 4, "api"), ".clt/chats/02/run-4/api.md");
    }

    #[test]
    fn the_plan_is_created_once_and_never_overwritten() {
        let work = Work::new("plano");
        assert_eq!(read_plan(&work.0, 1).expect("sem plano"), None);
        let (path, created) = init_plan(&work.0, 1, "# modelo\n").expect("criar");
        assert!(created);
        assert_eq!(path, work.0.join(".clt/chats/01/plan.toml"));
        fs::write(&path, "name = \"meu\"\n").expect("editar");
        let (_, created) = init_plan(&work.0, 1, "# modelo\n").expect("de novo");
        assert!(!created);
        assert_eq!(
            read_plan(&work.0, 1).expect("ler").as_deref(),
            Some("name = \"meu\"\n")
        );
        // Outro chat, outra pasta.
        assert_eq!(read_plan(&work.0, 2).expect("sem plano"), None);
    }

    #[test]
    fn a_plan_that_is_too_big_or_not_a_file_is_refused() {
        let work = Work::new("plano-ruim");
        let (path, _) = init_plan(&work.0, 1, "").expect("criar");
        fs::write(&path, vec![b'#'; MAX_PLAN_BYTES as usize + 1]).expect("encher");
        assert!(matches!(read_plan(&work.0, 1), Err(TeamError::TooBig(..))));
        fs::remove_file(&path).expect("apagar");
        // Um atalho no lugar do plano: nem lido, nem tomado por "já existe".
        let outside = work.0.join("fora.toml");
        fs::write(&outside, "segredo = true\n").expect("fora");
        symlink(&outside, &path).expect("atalho");
        assert!(matches!(read_plan(&work.0, 1), Err(TeamError::NotAFile(_))));
        assert!(matches!(
            init_plan(&work.0, 1, "x"),
            Err(TeamError::NotAFile(_))
        ));
        assert_eq!(
            fs::read_to_string(&outside).expect("fora"),
            "segredo = true\n"
        );
    }

    #[test]
    fn a_symlinked_folder_is_never_written_through() {
        let work = Work::new("atalho");
        let elsewhere = work.0.join("outro-lugar");
        fs::create_dir_all(&elsewhere).expect("outro lugar");
        // `.clt` é um atalho.
        symlink(&elsewhere, work.0.join(".clt")).expect("atalho");
        assert!(matches!(
            init_plan(&work.0, 1, "x"),
            Err(TeamError::NotAFolder(_))
        ));
        assert!(matches!(
            new_run(&work.0, 1, "x"),
            Err(TeamError::NotAFolder(_))
        ));
        assert!(matches!(
            read_plan(&work.0, 1),
            Err(TeamError::NotAFolder(_))
        ));
        assert_eq!(fs::read_dir(&elsewhere).expect("listar").count(), 0);

        // A pasta do chat é um atalho.
        let work = Work::new("atalho-chat");
        fs::create_dir_all(work.0.join(".clt/chats")).expect("pastas");
        let elsewhere = work.0.join("outro-lugar");
        fs::create_dir_all(&elsewhere).expect("outro lugar");
        symlink(&elsewhere, work.0.join(".clt/chats/01")).expect("atalho");
        assert!(matches!(
            new_run(&work.0, 1, "x"),
            Err(TeamError::NotAFolder(_))
        ));
        assert_eq!(fs::read_dir(&elsewhere).expect("listar").count(), 0);
    }

    #[test]
    fn each_run_gets_a_new_folder_with_a_copy_of_the_plan() {
        let work = Work::new("execucoes");
        assert_eq!(last_run(&work.0, 1), None);
        assert_eq!(new_run(&work.0, 1, "plano A").expect("1ª"), 1);
        assert_eq!(new_run(&work.0, 1, "plano B").expect("2ª"), 2);
        assert_eq!(last_run(&work.0, 1), Some(2));
        assert_eq!(
            fs::read_to_string(work.run_dir(1, 1).join(PLAN_FILE)).expect("cópia"),
            "plano A"
        );
        // Nomes que não são do CLT não contam; um buraco não é reaproveitado.
        for odd in ["run-07", "run-x", "run-0", "run-99999", "outra"] {
            fs::create_dir(work.0.join(chat_place(1)).join(odd)).expect("pasta estranha");
        }
        fs::remove_dir_all(work.run_dir(1, 1)).expect("apagar a 1ª");
        assert_eq!(new_run(&work.0, 1, "plano C").expect("3ª"), 3);
        // Uma pasta com o próximo número, criada por fora, é pulada.
        fs::create_dir(work.run_dir(1, 4)).expect("pasta alheia");
        fs::remove_dir(work.run_dir(1, 4)).expect("tirar");
        symlink(&work.0, work.run_dir(1, 4)).expect("atalho no lugar do próximo");
        assert_eq!(last_run(&work.0, 1), Some(4));
        assert_eq!(new_run(&work.0, 1, "plano D").expect("5ª"), 5);
    }

    #[test]
    fn a_result_counts_only_when_it_is_a_plain_file_with_something_written() {
        let work = Work::new("resultado");
        let number = new_run(&work.0, 1, "p").expect("execução");
        let dir = work.run_dir(1, number);
        let view = |id: &str| result_view(&work.0, 1, number, id);
        assert_eq!(view("api"), ResultView::Missing);
        fs::write(dir.join("api.md"), "").expect("vazio");
        assert_eq!(view("api"), ResultView::Missing);
        fs::write(dir.join("api.md"), " \n\t\n").expect("em branco");
        assert_eq!(view("api"), ResultView::Missing);
        fs::write(dir.join("api.md"), "feito\n").expect("escrito");
        assert_eq!(view("api"), ResultView::Ready);
        // Um atalho, uma pasta, um canal: não valem.
        fs::write(work.0.join("fora.md"), "de fora").expect("fora");
        symlink(work.0.join("fora.md"), dir.join("link.md")).expect("atalho");
        assert_eq!(view("link"), ResultView::Odd);
        assert_eq!(read_result(&work.0, 1, number, "link"), None);
        fs::create_dir(dir.join("pasta.md")).expect("pasta");
        assert_eq!(view("pasta"), ResultView::Odd);
        // Um canal sem ninguém do outro lado: não vale, e olhar não trava.
        rustix::fs::mknodat(
            rustix::fs::CWD,
            dir.join("canal.md"),
            rustix::fs::FileType::Fifo,
            rustix::fs::Mode::from_raw_mode(0o600),
            0,
        )
        .expect("canal");
        assert_eq!(view("canal"), ResultView::Odd);
        assert_eq!(read_result(&work.0, 1, number, "canal"), None);
        // Um atalho quebrado também é "algo no lugar".
        symlink(dir.join("nada"), dir.join("quebrado.md")).expect("atalho quebrado");
        assert_eq!(view("quebrado"), ResultView::Odd);
        // Outra execução não enxerga este resultado.
        let other = new_run(&work.0, 1, "p").expect("outra");
        assert_eq!(result_view(&work.0, 1, other, "api"), ResultView::Missing);
    }

    #[test]
    fn a_run_folder_swapped_for_a_symlink_stops_counting() {
        let work = Work::new("troca");
        let number = new_run(&work.0, 1, "p").expect("execução");
        let dir = work.run_dir(1, number);
        fs::write(dir.join("api.md"), "feito").expect("resultado");
        assert_eq!(result_view(&work.0, 1, number, "api"), ResultView::Ready);
        let moved = work.0.join("movida");
        fs::rename(&dir, &moved).expect("mover");
        symlink(&moved, &dir).expect("atalho no lugar da pasta");
        assert_eq!(result_view(&work.0, 1, number, "api"), ResultView::Odd);
        assert_eq!(read_result(&work.0, 1, number, "api"), None);
        assert!(matches!(
            write_report(&work.0, 1, number, "r"),
            Err(TeamError::NotAFolder(_))
        ));
    }

    #[test]
    fn what_is_in_the_place_of_the_result_is_set_aside_and_kept() {
        let dir = Work::new("aside");
        let run = new_run(&dir.0, 3, "plano").expect("execução");
        assert_eq!(set_aside_result(&dir.0, 3, run, "api").expect("nada"), None);
        fs::write(dir.run_dir(3, run).join("api.md"), "pela metade").expect("gravar");
        assert_eq!(result_view(&dir.0, 3, run, "api"), ResultView::Ready);
        assert_eq!(
            set_aside_result(&dir.0, 3, run, "api").expect("tirar"),
            Some("api.anterior-1.md".to_string())
        );
        assert_eq!(result_view(&dir.0, 3, run, "api"), ResultView::Missing);
        // Um link no lugar do resultado também sai do caminho, sem ser
        // seguido — e sem passar por cima do que já foi guardado.
        let outside = dir.0.join("fora.md");
        fs::write(&outside, "fora").expect("gravar");
        symlink(&outside, dir.run_dir(3, run).join("api.md")).expect("link");
        assert_eq!(
            set_aside_result(&dir.0, 3, run, "api").expect("tirar o link"),
            Some("api.anterior-2.md".to_string())
        );
        assert_eq!(fs::read_to_string(&outside).expect("ler"), "fora");
        assert_eq!(result_view(&dir.0, 3, run, "api"), ResultView::Missing);
        assert_eq!(
            fs::read_to_string(dir.run_dir(3, run).join("api.anterior-1.md")).expect("ler"),
            "pela metade"
        );
        // Sem a pasta da execução, nada é feito.
        assert_eq!(set_aside_result(&dir.0, 3, 77, "api").expect("nada"), None);
    }

    #[test]
    fn a_long_result_is_cut_for_the_report() {
        let work = Work::new("longo");
        let number = new_run(&work.0, 1, "p").expect("execução");
        let dir = work.run_dir(1, number);
        fs::write(dir.join("a.md"), "curto").expect("curto");
        assert_eq!(
            read_result(&work.0, 1, number, "a"),
            Some(("curto".to_string(), false))
        );
        fs::write(dir.join("b.md"), vec![b'x'; MAX_RESULT_BYTES as usize + 10]).expect("longo");
        let (text, cut) = read_result(&work.0, 1, number, "b").expect("ler");
        assert!(cut);
        assert_eq!(text.len() as u64, MAX_RESULT_BYTES);
        assert_eq!(read_result(&work.0, 1, number, "nada"), None);
    }

    #[test]
    fn the_report_is_written_in_the_run_folder_and_replaced() {
        let work = Work::new("relatorio");
        let number = new_run(&work.0, 1, "p").expect("execução");
        let path = write_report(&work.0, 1, number, "primeiro").expect("gravar");
        assert_eq!(path, work.run_dir(1, number).join(REPORT_FILE));
        write_report(&work.0, 1, number, "2º").expect("de novo");
        assert_eq!(fs::read_to_string(&path).expect("ler"), "2º");
        // Um atalho no lugar do relatório é substituído, não seguido.
        fs::remove_file(&path).expect("apagar");
        let outside = work.0.join("fora.md");
        fs::write(&outside, "intacto").expect("fora");
        symlink(&outside, &path).expect("atalho");
        write_report(&work.0, 1, number, "3º").expect("por cima do atalho");
        assert_eq!(fs::read_to_string(&outside).expect("fora"), "intacto");
        assert!(fs::symlink_metadata(&path).expect("relatório").is_file());
        assert_eq!(fs::read_to_string(&path).expect("ler"), "3º");
        // Um segundo nome de um arquivo de fora da pasta (hard link): o
        // arquivo de fora não é truncado nem recebe o relatório.
        fs::remove_file(&path).expect("apagar");
        fs::hard_link(&outside, &path).expect("segundo nome");
        write_report(&work.0, 1, number, "4º").expect("por cima do segundo nome");
        assert_eq!(fs::read_to_string(&outside).expect("fora"), "intacto");
        assert_eq!(fs::read_to_string(&path).expect("ler"), "4º");
        // Um rascunho que sobrou, mesmo sendo um atalho, não atrapalha nem
        // é seguido.
        symlink(&outside, path.with_file_name(REPORT_DRAFT)).expect("rascunho");
        write_report(&work.0, 1, number, "5º").expect("com rascunho antigo");
        assert_eq!(fs::read_to_string(&outside).expect("fora"), "intacto");
        assert_eq!(fs::read_to_string(&path).expect("ler"), "5º");
        assert!(!path.with_file_name(REPORT_DRAFT).exists());
        // Uma pasta no lugar do relatório é recusada, e nada sobra.
        fs::remove_file(&path).expect("apagar");
        fs::create_dir(&path).expect("pasta");
        assert!(matches!(
            write_report(&work.0, 1, number, "x"),
            Err(TeamError::NotAFile(_))
        ));
        assert!(!path.with_file_name(REPORT_DRAFT).exists());
        fs::remove_dir(&path).expect("tirar a pasta");
        // Sem a pasta da execução, nada é criado.
        assert!(write_report(&work.0, 1, 77, "x").is_err());
        assert!(!work.run_dir(1, 77).exists());
    }
}
