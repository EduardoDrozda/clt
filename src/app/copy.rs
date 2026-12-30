//! Copiar para a área de transferência o que o agente escreveu.
//!
//! O CLT captura o mouse, e o terminal não seleciona o texto sozinho. A cópia
//! vai pela sequência OSC 52, que o terminal hospedeiro atende.

use super::talk::Entry;
use super::{App, NoticeLevel};

/// Os blocos de código (entre cercas) de um texto markdown.
fn code_blocks(text: &str) -> Vec<String> {
    let mut blocks = Vec::new();
    let mut open: Option<(&str, usize, Vec<&str>)> = None;
    for line in text.lines() {
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        match &mut open {
            Some((fence, margin, lines)) => {
                if trimmed.starts_with(*fence) {
                    blocks.push(lines.join("\n"));
                    open = None;
                } else {
                    // O recuo da cerca (um bloco dentro de uma lista) não é
                    // parte do comando.
                    let spaces = line.len() - line.trim_start_matches(' ').len();
                    lines.push(&line[spaces.min(*margin)..]);
                }
            }
            None => {
                for fence in ["```", "~~~"] {
                    if trimmed.starts_with(fence) {
                        open = Some((fence, indent, Vec::new()));
                        break;
                    }
                }
            }
        }
    }
    // Uma resposta interrompida no meio de um bloco.
    if let Some((_, _, lines)) = open {
        blocks.push(lines.join("\n"));
    }
    blocks.retain(|block| !block.trim().is_empty());
    blocks
}

/// Sem caracteres de controle, para colar não fazer nada além de escrever, e
/// sem a quebra final, que executaria o comando colado.
fn safe(text: &str) -> String {
    text.chars()
        .filter(|ch| *ch == '\n' || *ch == '\t' || !ch.is_control())
        .collect::<String>()
        .trim_end()
        .to_string()
}

impl App {
    /// `/copy` e `Ctrl+Y`: sem `what`, o último bloco de código da última
    /// resposta (ou ela inteira, se não há bloco); `tudo`, a resposta; um
    /// número, aquele bloco.
    pub(super) fn copy_answer(&mut self, what: Option<&str>) -> Result<(), String> {
        let talk = self.active_talk().ok_or(crate::tr!(
            "copy only works in a chat tab",
            "copiar vale em uma aba de chat"
        ))?;
        // A última resposta: tudo o que o agente escreveu depois do último
        // prompt que teve resposta.
        let mut answer: Vec<&str> = Vec::new();
        for entry in talk.entries.iter().rev() {
            match entry {
                Entry::Agent(text) => answer.push(text),
                Entry::User(_) if !answer.is_empty() => break,
                _ => {}
            }
        }
        answer.reverse();
        let answer = answer.join("\n\n");
        if answer.trim().is_empty() {
            return Err(crate::tr!(
                "there is no answer to copy yet",
                "ainda não há resposta para copiar"
            )
            .to_string());
        }
        let blocks = code_blocks(&answer);
        let (text, which) = match what.map(str::trim).filter(|what| !what.is_empty()) {
            Some("tudo" | "all") => (
                answer.clone(),
                crate::tr!("the answer", "a resposta").to_string(),
            ),
            Some(number) => {
                let found = number
                    .parse::<usize>()
                    .ok()
                    .and_then(|n| n.checked_sub(1))
                    .and_then(|n| blocks.get(n));
                let block = found.ok_or_else(|| {
                    crate::trf!(
                        "the answer has {} code block(s): use a number, or all",
                        "a resposta tem {} bloco(s) de código: use um número, ou tudo",
                        blocks.len()
                    )
                })?;
                (
                    block.clone(),
                    crate::trf!("block {number}", "o bloco {number}"),
                )
            }
            None => match blocks.last() {
                Some(block) if blocks.len() > 1 => (
                    block.clone(),
                    crate::trf!(
                        "the last of {} blocks (/copy 1 …)",
                        "o último de {} blocos (/copy 1 …)",
                        blocks.len()
                    ),
                ),
                Some(block) => (
                    block.clone(),
                    crate::tr!("the code block", "o bloco de código").to_string(),
                ),
                None => (
                    answer.clone(),
                    crate::tr!("the answer", "a resposta").to_string(),
                ),
            },
        };
        self.clipboard = Some(safe(&text));
        self.notify(
            crate::trf!("copied: {which}", "copiado: {which}"),
            NoticeLevel::Info,
        );
        Ok(())
    }

    /// O texto a mandar para a área de transferência, já na sequência OSC 52.
    pub fn take_clipboard(&mut self) -> Option<String> {
        let text = self.clipboard.take()?;
        Some(format!(
            "\x1b]52;c;{}\x07",
            super::attach::base64(text.as_bytes())
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_blocks_are_taken_as_written_and_pasting_runs_nothing() {
        let text = "Rode:\n\n```sh\ncargo test \\\n  --lib\n```\n\n- ou:\n  ```\n  ls -l\n  ```\n";
        assert_eq!(code_blocks(text), ["cargo test \\\n  --lib", "ls -l"]);
        assert_eq!(code_blocks("sem blocos"), Vec::<String>::new());
        assert_eq!(safe("ls\u{1b}[31m\r\n"), "ls[31m");
    }
}
