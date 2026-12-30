//! O painel à direita: `/diff`, os arquivos mudados e o diff de um deles, e
//! `/files`, as pastas do projeto e o conteúdo de um arquivo. Só lê.

use std::io::Read;
use std::path::{Path, PathBuf};

use super::editor::Editor;
use super::prompt::EditOp;
use super::{App, NoticeLevel, Overlay};
use crate::git::{self, Change};
use crate::terminal::ScrollTarget;

/// Até quantas linhas de um diff ou de um arquivo o painel guarda.
const MAX_LINES: usize = 2000;
/// Até quanto de um arquivo é lido.
const MAX_BYTES: u64 = 512 * 1024;
/// Até quantas entradas de uma pasta são listadas.
const MAX_ENTRIES: usize = 2000;

/// Uma linha da lista.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// O que vem antes do nome: a situação no Git, as linhas a mais e a menos.
    pub mark: String,
    /// Como é mostrado, sem caracteres de controle; uma pasta termina em `/`.
    pub name: String,
    pub folder: bool,
}

/// O que o painel percorre.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Source {
    Diff {
        dir: PathBuf,
        changes: Vec<Change>,
    },
    Files {
        /// A pasta do chat: o painel não sai dela.
        root: PathBuf,
        /// A pasta mostrada, a partir de `root`.
        at: PathBuf,
        /// Os nomes como estão no disco, na ordem da lista.
        names: Vec<std::ffi::OsString>,
        /// A situação no Git dos arquivos mudados, pelo caminho inteiro.
        changed: Vec<(PathBuf, char)>,
    },
}

/// O arquivo aberto no painel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    pub title: String,
    pub summary: String,
    pub lines: Vec<String>,
    /// Um arquivo de texto abre no editor; o resto é só leitura.
    pub editor: Option<Editor>,
}

/// O painel aberto.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SidePanel {
    pub title: String,
    pub summary: String,
    pub entries: Vec<Entry>,
    /// A entrada marcada na lista.
    pub selected: usize,
    /// O arquivo aberto; `None` mostra a lista.
    pub open: Option<Page>,
    /// Primeira linha mostrada do arquivo aberto.
    pub scroll: usize,
    source: Source,
}

/// Sem caracteres de controle: o conteúdo é de arquivo, e vai para a tela.
fn safe(line: &str) -> String {
    line.replace('\t', "    ")
        .chars()
        .filter(|ch| !ch.is_control())
        .collect()
}

/// As linhas de um texto, até o limite, dizendo quantas ficaram de fora.
fn bounded<'a>(mut lines: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut kept: Vec<String> = lines.by_ref().take(MAX_LINES).map(safe).collect();
    let left = lines.count();
    if left > 0 {
        kept.push(crate::trf!("… {left} more lines", "… mais {left} linhas"));
    }
    kept
}

fn counts(change: &Change) -> String {
    match change.lines {
        Some((added, removed)) => format!("{} +{added} −{removed}", change.status),
        None => crate::trf!("{} binary", "{} binário", change.status),
    }
}

fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// O conteúdo de um arquivo, para leitura. Só abre um arquivo comum.
fn read_file(path: &Path) -> Result<Page, String> {
    let failed = |error: std::io::Error| error.to_string();
    let meta = std::fs::metadata(path).map_err(failed)?;
    if !meta.is_file() {
        return Err(crate::tr!("not a regular file", "não é um arquivo comum").to_string());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(failed)?
        .take(MAX_BYTES)
        .read_to_end(&mut bytes)
        .map_err(failed)?;
    let size = meta.len();
    let size = if size < 1024 {
        format!("{size} B")
    } else {
        format!("{} KiB", size.div_ceil(1024))
    };
    let mut page = Page {
        title: String::new(),
        summary: size,
        lines: Vec::new(),
        editor: None,
    };
    if bytes.contains(&0) {
        page.lines = vec![crate::tr!("binary file", "arquivo binário").to_string()];
    } else if meta.len() > MAX_BYTES {
        // Grande demais para editar: gravar perderia o que não foi lido.
        page.lines = bounded(String::from_utf8_lossy(&bytes).lines());
        page.lines.push(crate::trf!(
            "… only the first 512 KiB, read-only",
            "… só os primeiros 512 KiB, só leitura"
        ));
    } else if let Ok(text) = std::str::from_utf8(&bytes) {
        let mut editor = Editor::new(path.to_path_buf(), bytes.clone(), text);
        editor.highlight(200);
        if let Some(language) = editor.language() {
            page.summary = format!("{} · {language}", page.summary);
        }
        page.editor = Some(editor);
    } else {
        // Sem ser UTF-8, gravar estragaria o arquivo.
        page.lines = bounded(String::from_utf8_lossy(&bytes).lines());
    }
    Ok(page)
}

impl SidePanel {
    /// Cor de diff nas linhas do arquivo aberto.
    pub fn is_diff(&self) -> bool {
        matches!(self.source, Source::Diff { .. })
    }

    /// O editor do arquivo aberto, se ele é editável.
    pub fn editor(&self) -> Option<&Editor> {
        self.open.as_ref()?.editor.as_ref()
    }

    fn editor_mut(&mut self) -> Option<&mut Editor> {
        self.open.as_mut()?.editor.as_mut()
    }

    /// A lista da pasta atual de um painel de arquivos, com `focus` marcado.
    fn list(&mut self, focus: Option<&std::ffi::OsStr>) -> Result<(), String> {
        let Source::Files {
            root,
            at,
            names,
            changed,
        } = &mut self.source
        else {
            return Ok(());
        };
        let dir = root.join(at.as_path());
        let mut found: Vec<(bool, std::ffi::OsString)> = std::fs::read_dir(&dir)
            .map_err(|error| error.to_string())?
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name() != ".git")
            .take(MAX_ENTRIES)
            .map(|entry| (entry.path().is_dir(), entry.file_name()))
            .collect();
        // Pastas primeiro; dentro de cada grupo, pelo nome.
        found.sort_by_key(|(folder, name)| (!folder, name.to_string_lossy().to_lowercase()));
        self.entries = found
            .iter()
            .map(|(folder, name)| {
                let path = dir.join(name);
                let status = changed.iter().find(|(changed, _)| {
                    if *folder {
                        changed.starts_with(&path)
                    } else {
                        changed == &path
                    }
                });
                let mark = match status {
                    Some(_) if *folder => "● ".to_string(),
                    Some((_, status)) => format!("{status} "),
                    None => "  ".to_string(),
                };
                let slash = if *folder { "/" } else { "" };
                Entry {
                    mark,
                    name: format!("{}{slash}", safe(&name.to_string_lossy())),
                    folder: *folder,
                }
            })
            .collect();
        let folders = self.entries.iter().filter(|entry| entry.folder).count();
        self.summary = format!(
            "{} · {}",
            count(
                folders,
                crate::tr!("folder", "pasta"),
                crate::tr!("folders", "pastas")
            ),
            count(
                self.entries.len() - folders,
                crate::tr!("file", "arquivo"),
                crate::tr!("files", "arquivos")
            ),
        );
        let here = safe(&at.to_string_lossy());
        self.title = if here.is_empty() {
            let name = root.file_name().map(|name| name.to_string_lossy());
            format!("{}/", safe(&name.unwrap_or_default()))
        } else {
            format!("{here}/")
        };
        self.selected = focus
            .and_then(|focus| found.iter().position(|(_, name)| name == focus))
            .unwrap_or(0);
        *names = found.into_iter().map(|(_, name)| name).collect();
        Ok(())
    }

    /// `Enter`: entra na pasta marcada ou abre o arquivo marcado.
    fn enter(&mut self) -> Result<(), String> {
        let Some(entry) = self.entries.get(self.selected).cloned() else {
            return Ok(());
        };
        match &mut self.source {
            Source::Diff { dir, changes } => {
                let Some(change) = changes.get(self.selected) else {
                    return Ok(());
                };
                let diff = git::file_diff(dir, change).map_err(|error| error.to_string())?;
                // Do cabeçalho do Git interessa só onde cada trecho começa. O
                // de um arquivo não rastreado não tem cabeçalho.
                let untracked = change.status == '?';
                let body = diff
                    .lines()
                    .skip_while(|line| !untracked && !line.starts_with("@@"));
                self.open = Some(Page {
                    title: entry.name,
                    summary: entry.mark,
                    lines: bounded(body),
                    editor: None,
                });
                self.scroll = 0;
            }
            Source::Files {
                root, at, names, ..
            } => {
                let Some(name) = names.get(self.selected) else {
                    return Ok(());
                };
                let path = root.join(at.as_path()).join(name);
                // Um atalho que aponta para fora do projeto não é seguido.
                let real = std::fs::canonicalize(&path).map_err(|error| error.to_string())?;
                let inside =
                    std::fs::canonicalize(root.as_path()).is_ok_and(|root| real.starts_with(root));
                if !inside {
                    return Err(crate::tr!(
                        "it points outside the project folder",
                        "aponta para fora da pasta do projeto"
                    )
                    .to_string());
                }
                if entry.folder {
                    let previous = at.clone();
                    at.push(name);
                    if let Err(error) = self.list(None) {
                        if let Source::Files { at, .. } = &mut self.source {
                            *at = previous;
                        }
                        return Err(error);
                    }
                } else {
                    let mut page = read_file(&real)?;
                    page.title = entry.name;
                    self.open = Some(page);
                    self.scroll = 0;
                }
            }
        }
        Ok(())
    }

    /// Um nível para trás: do arquivo à lista, da pasta à de cima. `false`:
    /// não há para onde voltar, e o painel fecha.
    fn back(&mut self) -> bool {
        if self.open.take().is_some() {
            self.scroll = 0;
            return true;
        }
        let Source::Files { at, .. } = &mut self.source else {
            return false;
        };
        let left = at.file_name().map(std::ffi::OsStr::to_os_string);
        if !at.pop() {
            return false;
        }
        self.list(left.as_deref()).is_ok()
    }
}

/// Os arquivos mudados de `dir`, pelo caminho inteiro; sem Git, nenhum.
fn changed_in(dir: &Path) -> Vec<(PathBuf, char)> {
    match (git::repository_root(dir), git::changes(dir)) {
        (Ok(Some(top)), Ok(Some(changes))) => changes
            .into_iter()
            .map(|change| (top.join(change.path), change.status))
            .collect(),
        _ => Vec::new(),
    }
}

/// O arquivo pedido: o caminho inteiro ou, se só um combina, parte dele.
fn pick(found: &[Change], wanted: &str) -> Result<usize, String> {
    if let Some(exact) = found.iter().position(|change| change.path == wanted) {
        return Ok(exact);
    }
    let wanted_lower = wanted.to_lowercase();
    let matches: Vec<usize> = found
        .iter()
        .enumerate()
        .filter(|(_, change)| change.path.to_lowercase().contains(&wanted_lower))
        .map(|(index, _)| index)
        .collect();
    match matches.as_slice() {
        [only] => Ok(*only),
        [] => Err(crate::trf!(
            "no changed file matches \"{wanted}\"",
            "nenhum arquivo mudado combina com \"{wanted}\""
        )),
        several => Err(crate::trf!(
            "{} files match \"{wanted}\": type more of the path",
            "{} arquivos combinam com \"{wanted}\": escreva mais do caminho",
            several.len()
        )),
    }
}

impl App {
    pub(super) fn show_diff(&mut self, wanted: Option<&str>) -> Result<(), String> {
        let chat = self
            .selected_chat()
            .ok_or(crate::tr!("select a chat", "selecione um chat"))?;
        let (dir, number) = (chat.work_dir().to_path_buf(), chat.id());
        let changes = git::changes(&dir)
            .map_err(|error| error.to_string())?
            .ok_or(crate::tr!(
                "this chat's folder is not a Git repository",
                "a pasta deste chat não é um repositório Git"
            ))?;
        let (added, removed) = changes
            .iter()
            .filter_map(|change| change.lines)
            .fold((0, 0), |sum, lines| (sum.0 + lines.0, sum.1 + lines.1));
        let files = count(
            changes.len(),
            crate::tr!("file", "arquivo"),
            crate::tr!("files", "arquivos"),
        );
        let wanted = wanted.map(str::trim).filter(|wanted| !wanted.is_empty());
        let selected = match wanted {
            Some(wanted) => Some(pick(&changes, wanted)?),
            None => None,
        };
        let mut panel = SidePanel {
            title: crate::trf!("Changes — chat {number:02}", "Mudanças — chat {number:02}"),
            summary: format!("{files} · +{added} −{removed}"),
            entries: changes
                .iter()
                .map(|change| Entry {
                    mark: counts(change),
                    name: safe(&change.path),
                    folder: false,
                })
                .collect(),
            selected: selected.unwrap_or(0),
            open: None,
            scroll: 0,
            source: Source::Diff { dir, changes },
        };
        if selected.is_some() {
            panel.enter()?;
        }
        self.set_overlay(Overlay::Side(Box::new(panel)));
        Ok(())
    }

    /// `/files`: as pastas e os arquivos da pasta do chat.
    pub(super) fn show_files(&mut self) -> Result<(), String> {
        let root = self
            .selected_chat()
            .ok_or(crate::tr!("select a chat", "selecione um chat"))?
            .work_dir()
            .to_path_buf();
        let changed = changed_in(&root);
        let mut panel = SidePanel {
            title: String::new(),
            summary: String::new(),
            entries: Vec::new(),
            selected: 0,
            open: None,
            scroll: 0,
            source: Source::Files {
                root,
                at: PathBuf::new(),
                names: Vec::new(),
                changed,
            },
        };
        panel.list(None)?;
        self.set_overlay(Overlay::Side(Box::new(panel)));
        Ok(())
    }

    /// ↑↓: na lista, troca o marcado; no arquivo, rola.
    pub(super) fn move_side(&mut self, delta: isize) -> bool {
        let page = usize::from(self.panel.rows).max(1);
        let Overlay::Side(panel) = &mut self.overlay else {
            return false;
        };
        if panel.editor().is_some() {
            return false;
        }
        match &panel.open {
            Some(open) => {
                let end = open.lines.len().saturating_sub(page / 2);
                let next = panel.scroll.saturating_add_signed(delta).min(end);
                let moved = next != panel.scroll;
                panel.scroll = next;
                moved
            }
            None => {
                let last = panel.entries.len().saturating_sub(1);
                let next = panel.selected.saturating_add_signed(delta).min(last);
                let moved = next != panel.selected;
                panel.selected = next;
                moved
            }
        }
    }

    /// PgUp, PgDn, Home, End e a roda do mouse.
    pub(super) fn scroll_side(&mut self, target: ScrollTarget) -> bool {
        let page = isize::try_from(self.panel.rows).unwrap_or(10).max(2) - 1;
        let far = isize::MAX / 2;
        let rows = usize::from(self.panel.rows);
        if let Overlay::Side(panel) = &mut self.overlay
            && let Some(editor) = panel.editor_mut()
        {
            match target {
                ScrollTarget::Lines(lines) => editor.wheel(-(lines as isize), rows),
                ScrollTarget::PageUp => editor.page(-page),
                ScrollTarget::PageDown => editor.page(page),
                ScrollTarget::Top => editor.apply(&EditOp::Start),
                ScrollTarget::Bottom => editor.apply(&EditOp::Finish),
            }
            if !matches!(target, ScrollTarget::Lines(_)) {
                editor.follow(rows);
            }
            editor.highlight(editor.top + rows + 200);
            return true;
        }
        self.move_side(match target {
            ScrollTarget::Lines(lines) => -(lines as isize),
            ScrollTarget::PageUp => -page,
            ScrollTarget::PageDown => page,
            ScrollTarget::Top => -far,
            ScrollTarget::Bottom => far,
        })
    }

    /// `Enter` (ou um clique): abre a entrada `index`, ou a marcada.
    pub(super) fn open_side_entry(&mut self, index: Option<usize>) -> bool {
        let Overlay::Side(panel) = &mut self.overlay else {
            return false;
        };
        if panel.open.is_some() {
            return false;
        }
        if let Some(index) = index {
            if index >= panel.entries.len() {
                return false;
            }
            panel.selected = index;
        }
        if let Err(message) = panel.enter() {
            self.notify(message, NoticeLevel::Error);
        }
        true
    }

    /// Uma mudança no editor, seguida pela tela e pelas cores.
    fn edit_with(&mut self, change: impl FnOnce(&mut Editor)) -> bool {
        let rows = usize::from(self.panel.rows);
        let Overlay::Side(panel) = &mut self.overlay else {
            return false;
        };
        let Some(editor) = panel.editor_mut() else {
            return false;
        };
        change(editor);
        editor.follow(rows);
        editor.highlight(editor.top + rows + 200);
        true
    }

    pub(super) fn edit_file(&mut self, op: &EditOp) -> bool {
        self.edit_with(|editor| editor.apply(op))
    }

    pub(super) fn undo_file(&mut self) -> bool {
        self.edit_with(|editor| {
            editor.undo();
        })
    }

    /// Um clique no texto.
    pub(super) fn place_cursor(&mut self, line: usize, col: usize) -> bool {
        self.edit_with(|editor| editor.place(line, col))
    }

    /// `Ctrl+S`: grava o arquivo aberto.
    pub(super) fn save_file(&mut self) -> bool {
        let Overlay::Side(panel) = &mut self.overlay else {
            return false;
        };
        let Some(editor) = panel.editor_mut() else {
            return false;
        };
        match editor.save() {
            Ok(()) => {
                // As marcas de mudança e a lista ficam em dia.
                if let Source::Files {
                    root,
                    changed,
                    names,
                    ..
                } = &mut panel.source
                {
                    *changed = changed_in(root);
                    let focus = names.get(panel.selected).cloned();
                    if let Err(error) = panel.list(focus.as_deref()) {
                        tracing::warn!(%error, "a lista não foi relida");
                    }
                }
                self.notify(crate::tr!("saved", "gravado"), NoticeLevel::Info);
            }
            Err(message) => self.notify(message, NoticeLevel::Error),
        }
        true
    }

    /// `Esc`: um nível para trás e, no primeiro, fecha o painel. O que não
    /// foi gravado só se descarta no segundo `Esc`.
    pub(super) fn leave_side(&mut self) -> bool {
        if let Overlay::Side(panel) = &mut self.overlay
            && let Some(editor) = panel.editor_mut()
            && editor.is_dirty()
            && !editor.discard_armed
        {
            editor.discard_armed = true;
            self.notify(
                crate::tr!(
                    "not saved: Ctrl+S saves · Esc again discards",
                    "não gravado: Ctrl+S grava · Esc de novo descarta"
                ),
                NoticeLevel::Attention,
            );
            return true;
        }
        if let Overlay::Side(panel) = &mut self.overlay
            && panel.back()
        {
            return true;
        }
        self.set_overlay(Overlay::None)
    }
}
