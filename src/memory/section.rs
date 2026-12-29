//! Um arquivo Markdown dividido em seções, pelos títulos.
//!
//! A seção é a unidade da busca e das referências: é pequena o bastante
//! para um agente ler só ela, e tem um endereço estável o bastante para ser
//! apontada — o arquivo, o caminho de títulos e as linhas.
//!
//! O arquivo pode ter vindo pronto em um repositório clonado: o que ele
//! consegue custar tem limite. Os títulos são cortados em um tamanho máximo
//! e compartilhados entre as seções abaixo deles, e o número de seções tem
//! um teto.

use std::borrow::Cow;
use std::sync::Arc;

/// Tamanho máximo do título de uma seção, em caracteres; um maior é
/// cortado. O título entra no caminho de todas as seções abaixo dele: sem
/// um limite, um arquivo com um título enorme e milhares de seções custaria
/// o tamanho do título vezes o número de seções.
pub const MAX_TITLE_CHARS: usize = 160;
/// Quantas seções a memória inteira pode ter. Daí em diante os títulos
/// deixam de dividir: o texto continua na última seção, e nada se perde.
pub const MAX_SECTIONS: usize = 16_384;

/// Um trecho de um arquivo: o que está sob um título, até o próximo título
/// de qualquer nível.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    /// Posição do arquivo na lista de onde a seção veio.
    pub file: usize,
    /// Os títulos acima desta seção e o dela, do mais alto para o mais
    /// baixo. Vazio para o que vem antes do primeiro título do arquivo. Cada
    /// título existe uma vez só, e as seções abaixo dele o compartilham.
    pub path: Vec<Arc<str>>,
    /// Primeira linha da seção (a do título), contada a partir de 1.
    pub first_line: usize,
    /// Última linha da seção.
    pub last_line: usize,
    /// O texto sob o título, sem a linha do título.
    pub body: String,
}

impl Section {
    /// O título da própria seção, sem os que estão acima dela.
    pub fn title(&self) -> &str {
        self.path.last().map_or("", |title| title)
    }

    /// Os títulos, do mais alto para o mais baixo, em uma linha.
    pub fn trail(&self) -> String {
        let titles: Vec<&str> = self.path.iter().map(|title| &**title).collect();
        titles.join(" › ")
    }
}

/// Divide `text` em seções. Títulos são os de cerquilha (`#` a `######`);
/// uma cerquilha dentro de um bloco de código não é um título. Seções sem
/// nenhum texto (um título seguido de outro) não entram: o título delas
/// continua no caminho das que estão abaixo.
pub fn split(file: usize, text: &str) -> Vec<Section> {
    split_within(file, text, MAX_SECTIONS)
}

/// Como [`split`], com no máximo `room` seções (ao menos uma): quando o
/// limite chega, os títulos seguintes são texto da última.
pub fn split_within(file: usize, text: &str, room: usize) -> Vec<Section> {
    let room = room.max(1);
    // A marca de ordem de bytes do começo não faz parte do primeiro título.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    // Quebras de linha só com retorno de carro contam como quebras.
    let text: Cow<'_, str> = if text.contains('\r') {
        Cow::Owned(text.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        Cow::Borrowed(text)
    };
    let mut sections = Vec::new();
    // Títulos em vigor, por nível (1 a 6).
    let mut trail: Vec<(usize, Arc<str>)> = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    let mut current = Open {
        path: Vec::new(),
        first_line: 1,
        body: String::new(),
    };
    let mut last_line = 0;
    for (index, line) in text.lines().enumerate() {
        let number = index + 1;
        last_line = number;
        match fence {
            Some(open) => {
                if closes(line, open) {
                    fence = None;
                }
            }
            None => fence = opens(line),
        }
        let heading = if fence.is_none() && sections.len() + 1 < room {
            heading(line)
        } else {
            None
        };
        let Some((level, title)) = heading else {
            current.body.push_str(line);
            current.body.push('\n');
            continue;
        };
        current.close(file, number - 1, &mut sections);
        trail.retain(|(known, _)| *known < level);
        trail.push((level, Arc::from(title)));
        current = Open {
            // Só os ponteiros são copiados: o texto de cada título é um só.
            path: trail.iter().map(|(_, title)| Arc::clone(title)).collect(),
            first_line: number,
            body: String::new(),
        };
    }
    current.close(file, last_line, &mut sections);
    sections
}

/// A seção em construção.
struct Open {
    path: Vec<Arc<str>>,
    first_line: usize,
    body: String,
}

impl Open {
    fn close(self, file: usize, last_line: usize, sections: &mut Vec<Section>) {
        if self.body.trim().is_empty() {
            return;
        }
        // As linhas em branco do fim pertencem ao intervalo entre seções.
        let trailing = self
            .body
            .lines()
            .rev()
            .take_while(|line| line.trim().is_empty())
            .count();
        // O que vem antes do primeiro título começa na primeira linha com
        // texto, não nas linhas em branco do começo do arquivo.
        let leading = if self.path.is_empty() {
            self.body
                .lines()
                .take_while(|line| line.trim().is_empty())
                .count()
        } else {
            0
        };
        let first_line = self.first_line + leading;
        sections.push(Section {
            file,
            path: self.path,
            first_line,
            last_line: last_line.saturating_sub(trailing).max(first_line),
            body: self.body.trim_end().to_string(),
        });
    }
}

/// `line` é um título? Devolve o nível e o texto.
fn heading(line: &str) -> Option<(usize, String)> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let rest = &line[indent..];
    let level = rest.len() - rest.trim_start_matches('#').len();
    if !(1..=6).contains(&level) {
        return None;
    }
    let after = &rest[level..];
    if !(after.is_empty() || after.starts_with([' ', '\t'])) {
        return None;
    }
    // `## Título ##` vale o mesmo que `## Título`; em `## C#`, a cerquilha
    // é do título: as do fim só saem quando há um espaço antes delas.
    let title = after.trim();
    let unclosed = title.trim_end_matches('#');
    let title = if unclosed.is_empty() || unclosed.ends_with([' ', '\t']) {
        unclosed.trim_end()
    } else {
        title
    };
    if title.chars().count() <= MAX_TITLE_CHARS {
        return Some((level, title.to_string()));
    }
    let cut: String = title.chars().take(MAX_TITLE_CHARS - 1).collect();
    Some((level, format!("{}…", cut.trim_end())))
}

/// `line` abre um bloco de código cercado? Devolve o caractere e quantos.
fn opens(line: &str) -> Option<(char, usize)> {
    let trimmed = line.trim_start_matches(' ');
    if line.len() - trimmed.len() > 3 {
        return None;
    }
    let mark = trimmed.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let count = trimmed.chars().take_while(|c| *c == mark).count();
    // Com crases, o resto da linha não pode ter outra crase: uma linha como
    // "```make deploy``` é o comando" é código na linha, não um bloco.
    let inline = mark == '`' && trimmed[count..].contains('`');
    (count >= 3 && !inline).then_some((mark, count))
}

/// `line` fecha o bloco aberto por `open`?
fn closes(line: &str, (mark, count): (char, usize)) -> bool {
    let trimmed = line.trim();
    trimmed.chars().all(|c| c == mark) && trimmed.chars().count() >= count
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(sections: &[Section]) -> Vec<String> {
        sections.iter().map(Section::trail).collect()
    }

    #[test]
    fn a_file_is_split_at_its_headings_and_each_section_knows_its_lines() {
        let text = "\
intro antes de tudo

# Projeto

O que é.

## Como rodar

cargo run

## Sem texto
### Filha

detalhe
";
        let sections = split(2, text);
        assert_eq!(
            paths(&sections),
            vec![
                "",
                "Projeto",
                "Projeto › Como rodar",
                "Projeto › Sem texto › Filha"
            ]
        );
        assert!(sections.iter().all(|section| section.file == 2));
        let lines: Vec<(usize, usize)> = sections
            .iter()
            .map(|section| (section.first_line, section.last_line))
            .collect();
        // As linhas em branco do fim de uma seção não contam como dela.
        assert_eq!(lines, vec![(1, 1), (3, 5), (7, 9), (12, 14)]);
        assert_eq!(sections[1].body.trim(), "O que é.");
        assert_eq!(sections[1].title(), "Projeto");
        assert_eq!(sections[0].title(), "");
    }

    #[test]
    fn a_heading_of_a_higher_level_closes_the_ones_below_it() {
        let text = "# A\na\n## B\nb\n### C\nc\n## D\nd\n# E\ne\n";
        assert_eq!(
            paths(&split(0, text)),
            vec!["A", "A › B", "A › B › C", "A › D", "E"]
        );
    }

    #[test]
    fn a_hash_inside_a_code_block_is_not_a_heading() {
        let text = "\
# Convenções

```sh
# isto é um comentário de shell
cargo test
```

~~~
## nem isto
~~~

## Nomes

x
";
        let sections = split(0, text);
        assert_eq!(paths(&sections), vec!["Convenções", "Convenções › Nomes"]);
        assert!(sections[0].body.contains("# isto é um comentário de shell"));
        assert!(sections[0].body.contains("## nem isto"));
    }

    #[test]
    fn only_real_headings_count() {
        // Sem espaço depois das cerquilhas, com sete delas, ou recuada como
        // código: nada disso é título.
        let text = "#semespaço\n####### sete\n    # recuada\n#\tcom tab\nfim\n";
        let sections = split(0, text);
        assert_eq!(paths(&sections), vec!["", "com tab"]);
        assert_eq!(heading("## Título ##"), Some((2, "Título".to_string())));
        assert_eq!(heading("#"), Some((1, String::new())));
    }

    #[test]
    fn details_of_markdown_that_would_misplace_a_section() {
        // Código na linha, com três crases, não abre um bloco.
        let text = "# A\n```make deploy``` é o comando\n## B\nb\n";
        assert_eq!(paths(&split(0, text)), vec!["A", "A › B"]);
        // A cerquilha de `C#` é do título.
        assert_eq!(heading("## C#"), Some((2, "C#".to_string())));
        assert_eq!(heading("## C# ##"), Some((2, "C#".to_string())));
        assert_eq!(heading("## ##"), Some((2, String::new())));
        // A marca de ordem de bytes não esconde o primeiro título.
        assert_eq!(paths(&split(0, "\u{feff}# A\na\n")), vec!["A"]);
        // Quebras de linha antigas, só com retorno de carro.
        let old = split(0, "# A\ra\r## B\rb\r");
        assert_eq!(paths(&old), vec!["A", "A › B"]);
        assert_eq!((old[1].first_line, old[1].last_line), (3, 4));
        // O que vem antes do primeiro título começa onde há texto.
        let preamble = split(0, "\n\n\nintro\nmais\n\n# A\na\n");
        assert_eq!((preamble[0].first_line, preamble[0].last_line), (4, 5));
    }

    #[test]
    fn a_long_title_is_cut_and_shared_by_the_sections_below_it() {
        // Metade do arquivo é um título; depois, milhares de seções mínimas.
        // Sem o corte e sem compartilhar, cada seção guardaria uma cópia.
        let title = "t".repeat(200_000);
        let mut text = format!("# {title}\n");
        for _ in 0..5_000 {
            text.push_str("##\nb\n");
        }
        let sections = split(0, &text);
        assert_eq!(sections.len(), 5_000);
        let first = &sections[0].path[0];
        assert_eq!(first.chars().count(), MAX_TITLE_CHARS);
        assert!(first.ends_with('…'));
        assert!(
            sections
                .iter()
                .all(|section| Arc::ptr_eq(&section.path[0], first))
        );
        assert_eq!(sections[4_999].trail().chars().count(), MAX_TITLE_CHARS + 3);
        // Um título no tamanho máximo passa inteiro.
        let exact = "é".repeat(MAX_TITLE_CHARS);
        assert_eq!(heading(&format!("# {exact}")), Some((1, exact)));
    }

    #[test]
    fn the_number_of_sections_has_a_ceiling_and_no_text_is_lost() {
        let text = "# A\na\n# B\nb\n# C\nc\n# D\nd\n";
        let sections = split_within(0, text, 3);
        assert_eq!(paths(&sections), vec!["A", "B", "C"]);
        // O que viria depois ficou na última, com as linhas até o fim.
        assert_eq!(sections[2].body, "c\n# D\nd");
        assert_eq!((sections[2].first_line, sections[2].last_line), (5, 8));
        // Sem espaço nenhum, o arquivo inteiro é uma seção só.
        let one = split_within(0, text, 0);
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].title(), "");
        assert!(one[0].body.contains("# D"));
        assert_eq!(split(0, text).len(), 4);
    }

    #[test]
    fn an_empty_file_has_no_sections() {
        assert!(split(0, "").is_empty());
        assert!(split(0, "\n\n  \n").is_empty());
        assert!(split(0, "# Só o título\n").is_empty());
    }
}
