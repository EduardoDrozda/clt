//! `/diff`: os arquivos mudados na pasta do chat.

use super::App;
use super::palette::InfoLine;
use super::usage::{paragraph, row};
use crate::git::{self, Change};

/// Até quantas linhas de um diff a janela mostra.
const DIFF_LINES: usize = 2000;

/// Sem caracteres de controle: o conteúdo é de arquivo, e vai para a tela.
fn safe(line: &str) -> String {
    line.replace('\t', "    ")
        .chars()
        .filter(|ch| !ch.is_control())
        .collect()
}

fn counts(change: &Change) -> String {
    match change.lines {
        Some((added, removed)) => format!("{} +{added} −{removed}", change.status),
        None => format!("{} binário", change.status),
    }
}

/// O arquivo pedido: o caminho inteiro ou, se só um combina, parte dele.
fn pick<'a>(found: &'a [Change], wanted: &str) -> Result<&'a Change, String> {
    if let Some(exact) = found.iter().find(|change| change.path == wanted) {
        return Ok(exact);
    }
    let wanted_lower = wanted.to_lowercase();
    let matches: Vec<&Change> = found
        .iter()
        .filter(|change| change.path.to_lowercase().contains(&wanted_lower))
        .collect();
    match matches.as_slice() {
        [only] => Ok(only),
        [] => Err(format!("nenhum arquivo mudado combina com \"{wanted}\"")),
        several => Err(format!(
            "{} arquivos combinam com \"{wanted}\": escreva mais do caminho",
            several.len()
        )),
    }
}

impl App {
    pub(super) fn show_diff(&mut self, wanted: Option<&str>) -> Result<(), String> {
        let chat = self.selected_chat().ok_or("selecione um chat")?;
        let (dir, number) = (chat.work_dir().to_path_buf(), chat.id());
        let found = git::changes(&dir)
            .map_err(|error| error.to_string())?
            .ok_or("a pasta deste chat não é um repositório Git")?;
        let wanted = wanted.map(str::trim).filter(|wanted| !wanted.is_empty());
        let mut lines = Vec::new();
        let title = match wanted {
            Some(wanted) => {
                let change = pick(&found, wanted)?;
                let diff = git::file_diff(&dir, change).map_err(|error| error.to_string())?;
                lines.push(InfoLine::Heading(counts(change)));
                // Do cabeçalho do Git interessa só onde cada trecho começa.
                let mut body = diff
                    .lines()
                    .skip_while(|line| !line.starts_with("@@") && !line.starts_with('+'));
                lines.extend(
                    body.by_ref()
                        .take(DIFF_LINES)
                        .map(|line| InfoLine::Text(safe(line))),
                );
                let left = body.count();
                if left > 0 {
                    lines.push(InfoLine::Text(format!("… mais {left} linhas")));
                }
                format!("Mudanças — {}", change.path)
            }
            None => {
                let (added, removed) = found
                    .iter()
                    .filter_map(|change| change.lines)
                    .fold((0, 0), |sum, lines| (sum.0 + lines.0, sum.1 + lines.1));
                let files = match found.len() {
                    1 => "1 arquivo".to_string(),
                    count => format!("{count} arquivos"),
                };
                lines.push(InfoLine::Heading(format!("{files} · +{added} −{removed}")));
                lines.extend(
                    found
                        .iter()
                        .map(|change| row(counts(change), safe(&change.path))),
                );
                if found.is_empty() {
                    paragraph(&mut lines, "Nada mudou desde o último commit.");
                } else {
                    lines.push(InfoLine::Blank);
                    paragraph(
                        &mut lines,
                        "/diff <arquivo> mostra as mudanças de um deles.",
                    );
                }
                format!("Mudanças — chat {number:02}")
            }
        };
        self.show_info(title, lines);
        Ok(())
    }
}
