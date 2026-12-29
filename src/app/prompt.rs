//! Editor de prompts da área de entrada e histórico dos prompts enviados.
//!
//! Tudo aqui é puro: texto, cursor e quebra de linhas. Não há desenho nem
//! teclado — a interface traduz teclas em [`EditOp`]s e pinta o resultado de
//! [`layout`]. O cursor anda por *grafemas* (o que o usuário enxerga como um
//! caractere), nunca por bytes ou pontos de código.

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

/// Colunas ocupadas por uma tabulação na área de entrada. O caractere é
/// preservado no texto; só a exibição é simplificada (sem paradas de tabulação).
pub const TAB_WIDTH: usize = 4;

/// Tamanho máximo de um rascunho, em bytes.
pub const MAX_PROMPT_BYTES: usize = 256 * 1024;

/// Quantos prompts enviados são lembrados.
pub const HISTORY_CAPACITY: usize = 200;

/// Operação de edição ou de movimento do cursor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditOp {
    /// Insere texto digitado ou colado no cursor.
    Insert(String),
    Newline,
    Backspace,
    Delete,
    Left,
    Right,
    WordLeft,
    WordRight,
    /// Início da linha (delimitada por quebras explícitas).
    Home,
    /// Fim da linha.
    End,
    /// Linha visual acima, respeitando a quebra automática.
    Up,
    /// Linha visual abaixo.
    Down,
    /// Início do texto.
    Start,
    /// Fim do texto.
    Finish,
    DeleteWordBack,
    DeleteToLineStart,
    DeleteToLineEnd,
    /// Apaga o rascunho inteiro.
    Clear,
}

/// O que uma operação fez.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Nada mudou.
    Unchanged,
    /// Só o cursor mudou de lugar.
    Moved,
    /// O texto mudou.
    Edited,
    /// O texto mudou, mas parte da inserção foi descartada por exceder
    /// [`MAX_PROMPT_BYTES`].
    Truncated,
    /// `Up` na primeira linha visual: não há para onde subir.
    AtTop,
    /// `Down` na última linha visual.
    AtBottom,
}

impl Outcome {
    pub fn edited(self) -> bool {
        matches!(self, Self::Edited | Self::Truncated)
    }
}

/// Remove do texto o que não pode entrar em um rascunho.
///
/// Caracteres de controle (inclusive ESC) são descartados: o rascunho será
/// enviado a um terminal, e um controle colado junto com o texto agiria como
/// uma tecla (interromper, confirmar, mover o cursor). Quebras de linha e
/// tabulações são mantidas; `\r\n` e `\r` viram `\n`.
pub fn sanitize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push('\n');
            }
            '\n' | '\t' => out.push(c),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// Largura de exibição de um grafema.
fn grapheme_width(grapheme: &str) -> usize {
    if grapheme == "\t" {
        TAB_WIDTH
    } else {
        grapheme.width()
    }
}

/// Largura de exibição de um trecho sem quebras de linha.
pub fn display_width(text: &str) -> usize {
    text.graphemes(true).map(grapheme_width).sum()
}

fn is_space(grapheme: &str) -> bool {
    grapheme.chars().all(char::is_whitespace)
}

/// Uma linha visual: intervalo de bytes do texto e largura em colunas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    pub start: usize,
    pub end: usize,
    pub width: usize,
}

/// Quebra `text` em linhas visuais para uma área de `width` colunas.
///
/// A quebra ocorre de preferência depois de um espaço; palavras mais largas
/// que a linha são partidas entre grafemas. A última coluna é reservada: só
/// recebe o espaço em que a linha quebrou ou o cursor. Assim o cursor sempre
/// tem uma célula dentro da área — quando nem isso sobra (linha terminada em
/// espaço na última coluna), segue-se uma linha visual vazia.
pub fn layout(text: &str, width: usize) -> Vec<Row> {
    let width = width.max(1);
    let mut rows = Vec::new();
    let mut base = 0;
    for line in text.split('\n') {
        wrap_line(line, base, width, &mut rows);
        base += line.len() + 1;
    }
    rows
}

fn wrap_line(line: &str, base: usize, width: usize, rows: &mut Vec<Row>) {
    let mut row_start = 0;
    let mut row_width = 0;
    // Ponto de quebra preferido: logo depois do último espaço desta linha
    // visual, com a largura acumulada até ali.
    let mut break_at: Option<(usize, usize)> = None;

    let content_limit = width.saturating_sub(1).max(1);
    for (index, grapheme) in line.grapheme_indices(true) {
        let w = grapheme_width(grapheme);
        let limit = if is_space(grapheme) {
            width
        } else {
            content_limit
        };
        while row_width + w > limit && index > row_start {
            match break_at.take() {
                Some((offset, width_at)) if !is_space(grapheme) && offset > row_start => {
                    rows.push(Row {
                        start: base + row_start,
                        end: base + offset,
                        width: width_at,
                    });
                    row_width -= width_at;
                    row_start = offset;
                }
                _ => {
                    rows.push(Row {
                        start: base + row_start,
                        end: base + index,
                        width: row_width,
                    });
                    row_width = 0;
                    row_start = index;
                }
            }
        }
        row_width += w;
        if is_space(grapheme) {
            break_at = Some((index + grapheme.len(), row_width));
        }
    }
    rows.push(Row {
        start: base + row_start,
        end: base + line.len(),
        width: row_width,
    });
    if row_width >= width {
        rows.push(Row {
            start: base + line.len(),
            end: base + line.len(),
            width: 0,
        });
    }
}

/// Linha visual e coluna em que o cursor (deslocamento em bytes) aparece.
pub fn cursor_position(text: &str, rows: &[Row], cursor: usize) -> (usize, usize) {
    let index = rows
        .iter()
        .rposition(|row| row.start <= cursor)
        .unwrap_or(0);
    let Some(row) = rows.get(index) else {
        return (0, 0);
    };
    let upto = cursor.clamp(row.start, row.end);
    (index, display_width(&text[row.start..upto]))
}

/// Texto e cursor de um rascunho de prompt.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PromptEditor {
    text: String,
    /// Deslocamento em bytes, sempre em um limite de grafema.
    cursor: usize,
    /// Coluna que o cursor tenta manter ao subir e descer.
    preferred_col: Option<usize>,
}

impl PromptEditor {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// Só espaços e quebras de linha: não há o que enviar.
    pub fn is_blank(&self) -> bool {
        self.text.trim().is_empty()
    }

    /// Substitui o rascunho e leva o cursor ao fim.
    pub fn set_text(&mut self, text: &str) {
        let mut clean = sanitize(text);
        truncate_at_boundary(&mut clean, MAX_PROMPT_BYTES);
        self.cursor = clean.len();
        self.text = clean;
        self.preferred_col = None;
    }

    /// Leva o cursor a `offset` (em bytes), ajustado ao limite de caractere
    /// mais próximo à frente.
    pub fn set_cursor(&mut self, offset: usize) {
        let mut offset = offset.min(self.text.len());
        while !self.text.is_char_boundary(offset) {
            offset -= 1;
        }
        self.cursor = self.snap(offset);
        self.preferred_col = None;
    }

    /// Esvazia o rascunho e devolve o texto que havia nele.
    pub fn take(&mut self) -> String {
        self.cursor = 0;
        self.preferred_col = None;
        std::mem::take(&mut self.text)
    }

    /// Aplica uma operação. `width` é a largura de quebra da área de entrada,
    /// usada pelos movimentos verticais.
    pub fn apply(&mut self, op: &EditOp, width: usize) -> Outcome {
        let vertical = matches!(op, EditOp::Up | EditOp::Down);
        let outcome = match op {
            EditOp::Insert(text) => self.insert(text),
            EditOp::Newline => self.insert("\n"),
            EditOp::Backspace => {
                let start = self.prev_boundary();
                self.delete_range(start, self.cursor)
            }
            EditOp::Delete => {
                let end = self.next_boundary();
                self.delete_range(self.cursor, end)
            }
            EditOp::Left => self.move_to(self.prev_boundary()),
            EditOp::Right => self.move_to(self.next_boundary()),
            EditOp::WordLeft => self.move_to(self.word_left()),
            EditOp::WordRight => self.move_to(self.word_right()),
            EditOp::Home => self.move_to(self.line_start()),
            EditOp::End => self.move_to(self.line_end()),
            EditOp::Start => self.move_to(0),
            EditOp::Finish => self.move_to(self.text.len()),
            EditOp::Up => self.move_vertical(-1, width),
            EditOp::Down => self.move_vertical(1, width),
            EditOp::DeleteWordBack => {
                let start = self.word_left();
                self.delete_range(start, self.cursor)
            }
            EditOp::DeleteToLineStart => {
                let start = self.line_start();
                self.delete_range(start, self.cursor)
            }
            EditOp::DeleteToLineEnd => {
                let end = self.line_end();
                self.delete_range(self.cursor, end)
            }
            EditOp::Clear => {
                if self.text.is_empty() {
                    Outcome::Unchanged
                } else {
                    self.text.clear();
                    self.cursor = 0;
                    Outcome::Edited
                }
            }
        };
        if !vertical {
            self.preferred_col = None;
        }
        outcome
    }

    fn insert(&mut self, text: &str) -> Outcome {
        let mut clean = sanitize(text);
        let room = MAX_PROMPT_BYTES.saturating_sub(self.text.len());
        let truncated = clean.len() > room;
        truncate_at_boundary(&mut clean, room);
        if clean.is_empty() {
            return if truncated {
                Outcome::Truncated
            } else {
                Outcome::Unchanged
            };
        }
        self.text.insert_str(self.cursor, &clean);
        self.cursor += clean.len();
        // A inserção pode ter completado um grafema com o que vinha depois
        // (um acento combinante, por exemplo): o cursor volta a um limite.
        self.cursor = self.snap(self.cursor);
        if truncated {
            Outcome::Truncated
        } else {
            Outcome::Edited
        }
    }

    fn delete_range(&mut self, start: usize, end: usize) -> Outcome {
        if start >= end {
            return Outcome::Unchanged;
        }
        self.text.replace_range(start..end, "");
        self.cursor = self.snap(start);
        Outcome::Edited
    }

    fn move_to(&mut self, offset: usize) -> Outcome {
        if offset == self.cursor {
            return Outcome::Unchanged;
        }
        self.cursor = offset;
        Outcome::Moved
    }

    fn move_vertical(&mut self, delta: isize, width: usize) -> Outcome {
        let rows = layout(&self.text, width);
        let (current, col) = cursor_position(&self.text, &rows, self.cursor);
        let Some(target) = current
            .checked_add_signed(delta)
            .filter(|index| *index < rows.len())
        else {
            return if delta < 0 {
                Outcome::AtTop
            } else {
                Outcome::AtBottom
            };
        };
        let wanted = *self.preferred_col.get_or_insert(col);
        let row = rows[target];

        let mut offset = row.start;
        let mut reached = 0;
        let mut last_start = row.start;
        for (index, grapheme) in self.text[row.start..row.end].grapheme_indices(true) {
            let w = grapheme_width(grapheme);
            if reached + w > wanted {
                break;
            }
            reached += w;
            last_start = row.start + index;
            offset = row.start + index + grapheme.len();
        }
        // No fim de uma linha quebrada automaticamente, o deslocamento é o
        // mesmo do início da linha visual seguinte; o cursor fica antes do
        // último grafema para permanecer na linha pretendida.
        let soft_wrapped = rows
            .get(target + 1)
            .is_some_and(|next| next.start == row.end);
        if soft_wrapped && offset == row.end && row.end > row.start {
            offset = last_start;
        }
        self.cursor = offset;
        Outcome::Moved
    }

    /// Menor limite de grafema a partir de `offset` (que deve ser um limite
    /// de caractere). Grafemas não atravessam quebras de linha, então basta
    /// examinar a linha em que o deslocamento está.
    fn snap(&self, offset: usize) -> usize {
        let offset = offset.min(self.text.len());
        let line_start = self.text[..offset].rfind('\n').map_or(0, |i| i + 1);
        let line_end = self.text[offset..]
            .find('\n')
            .map_or(self.text.len(), |i| offset + i);
        self.text[line_start..line_end]
            .grapheme_indices(true)
            .map(|(index, _)| line_start + index)
            .find(|index| *index >= offset)
            .unwrap_or(line_end)
    }

    fn prev_boundary(&self) -> usize {
        self.text[..self.cursor]
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |(index, _)| index)
    }

    fn next_boundary(&self) -> usize {
        self.text[self.cursor..]
            .graphemes(true)
            .next()
            .map_or(self.text.len(), |grapheme| self.cursor + grapheme.len())
    }

    /// Início da palavra à esquerda: salta os espaços e depois a palavra.
    fn word_left(&self) -> usize {
        let mut offset = self.cursor;
        let mut in_word = false;
        for (index, grapheme) in self.text[..self.cursor].grapheme_indices(true).rev() {
            if is_space(grapheme) {
                if in_word {
                    break;
                }
            } else {
                in_word = true;
            }
            offset = index;
        }
        offset
    }

    /// Fim da palavra à direita: salta os espaços e depois a palavra.
    fn word_right(&self) -> usize {
        let mut offset = self.cursor;
        let mut in_word = false;
        for (index, grapheme) in self.text[self.cursor..].grapheme_indices(true) {
            if is_space(grapheme) {
                if in_word {
                    break;
                }
            } else {
                in_word = true;
            }
            offset = self.cursor + index + grapheme.len();
        }
        offset
    }

    fn line_start(&self) -> usize {
        self.text[..self.cursor].rfind('\n').map_or(0, |i| i + 1)
    }

    fn line_end(&self) -> usize {
        self.text[self.cursor..]
            .find('\n')
            .map_or(self.text.len(), |i| self.cursor + i)
    }
}

/// Corta `text` em no máximo `max` bytes, sem partir um caractere.
fn truncate_at_boundary(text: &mut String, max: usize) {
    if text.len() <= max {
        return;
    }
    let mut end = max;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
}

/// Prompts já enviados em um chat, do mais antigo ao mais recente.
///
/// Aqui é só a lista em memória. O que foi enviado em execuções anteriores
/// do CLT é guardado pela aplicação e entra por [`History::preload`].
#[derive(Clone, Debug, Default)]
pub struct History {
    entries: Vec<String>,
    /// Entrada exibida enquanto o usuário percorre o histórico.
    position: Option<usize>,
    /// Rascunho que estava em edição quando a consulta começou.
    stash: String,
}

impl History {
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn is_browsing(&self) -> bool {
        self.position.is_some()
    }

    /// Registra um prompt enviado. Repetições consecutivas contam uma vez.
    /// Devolve se o prompt entrou no histórico.
    pub fn push(&mut self, text: &str) -> bool {
        self.reset();
        if text.trim().is_empty() || self.entries.last().is_some_and(|last| last == text) {
            return false;
        }
        self.entries.push(text.to_string());
        self.trim();
        true
    }

    /// Põe, antes do que já está aqui, os prompts de execuções anteriores
    /// (do mais antigo ao mais recente). Encerra a consulta em andamento.
    pub fn preload(&mut self, older: Vec<String>) {
        self.reset();
        let newer = std::mem::replace(&mut self.entries, older);
        for entry in newer {
            if self.entries.last() != Some(&entry) {
                self.entries.push(entry);
            }
        }
        self.trim();
    }

    fn trim(&mut self) {
        if self.entries.len() > HISTORY_CAPACITY {
            let excess = self.entries.len() - HISTORY_CAPACITY;
            self.entries.drain(..excess);
        }
    }

    /// Passa à entrada anterior. Na primeira chamada guarda `current` para
    /// devolvê-lo quando o usuário voltar ao presente.
    pub fn older(&mut self, current: &str) -> Option<&str> {
        let next = match self.position {
            None => self.entries.len().checked_sub(1)?,
            Some(position) => position.checked_sub(1)?,
        };
        if self.position.is_none() {
            self.stash = current.to_string();
        }
        self.position = Some(next);
        self.entries.get(next).map(String::as_str)
    }

    /// Passa à entrada seguinte; depois da mais recente, devolve o rascunho
    /// guardado. `None` quando o histórico não está sendo percorrido.
    pub fn newer(&mut self) -> Option<String> {
        let position = self.position?;
        match self.entries.get(position + 1) {
            Some(entry) => {
                self.position = Some(position + 1);
                Some(entry.clone())
            }
            None => {
                self.position = None;
                Some(std::mem::take(&mut self.stash))
            }
        }
    }

    /// Abandona a consulta e devolve o rascunho que estava guardado.
    pub fn cancel(&mut self) -> Option<String> {
        self.position
            .take()
            .map(|_| std::mem::take(&mut self.stash))
    }

    /// Encerra a consulta: o texto atual passa a ser o rascunho.
    pub fn reset(&mut self) {
        self.position = None;
        self.stash.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDE: usize = 80;

    fn editor(text: &str) -> PromptEditor {
        let mut editor = PromptEditor::default();
        editor.set_text(text);
        editor
    }

    fn apply(editor: &mut PromptEditor, ops: &[EditOp]) {
        for op in ops {
            editor.apply(op, WIDE);
        }
    }

    fn insert(text: &str) -> EditOp {
        EditOp::Insert(text.to_string())
    }

    fn slices<'a>(text: &'a str, rows: &[Row]) -> Vec<&'a str> {
        rows.iter().map(|row| &text[row.start..row.end]).collect()
    }

    #[test]
    fn the_cursor_is_placed_on_a_character_boundary() {
        let mut e = editor("ação e\u{301} fim");
        e.set_cursor(2);
        assert_eq!(e.cursor(), 1, "no meio de um caractere, recua");
        e.apply(&insert("X"), WIDE);
        assert_eq!(e.text(), "aXção e\u{301} fim");
        // Além do fim, fica no fim; no começo, no começo.
        e.set_cursor(999);
        assert_eq!(e.cursor(), e.text().len());
        e.set_cursor(0);
        assert_eq!(e.cursor(), 0);
        // Nunca entre uma letra e o acento que a acompanha.
        let accent = e.text().find('\u{301}').unwrap();
        e.set_cursor(accent);
        assert_ne!(e.cursor(), accent);
        assert!(e.text().is_char_boundary(e.cursor()));
    }

    #[test]
    fn typing_and_erasing() {
        let mut e = PromptEditor::default();
        assert_eq!(e.apply(&insert("olá"), WIDE), Outcome::Edited);
        assert_eq!(e.apply(&EditOp::Newline, WIDE), Outcome::Edited);
        apply(&mut e, &[insert("mundo")]);
        assert_eq!(e.text(), "olá\nmundo");
        assert_eq!(e.cursor(), e.text().len());

        apply(&mut e, &[EditOp::Backspace, EditOp::Backspace]);
        assert_eq!(e.text(), "olá\nmun");
        apply(&mut e, &[EditOp::Home, EditOp::Delete]);
        assert_eq!(e.text(), "olá\nun");
        // Apagar no início da linha junta com a anterior.
        apply(&mut e, &[EditOp::Backspace]);
        assert_eq!(e.text(), "oláun");
        assert_eq!(e.cursor(), "olá".len());

        assert_eq!(e.apply(&EditOp::Clear, WIDE), Outcome::Edited);
        assert!(e.is_empty());
        assert_eq!(e.apply(&EditOp::Clear, WIDE), Outcome::Unchanged);
        assert_eq!(e.apply(&EditOp::Backspace, WIDE), Outcome::Unchanged);
    }

    #[test]
    fn cursor_moves_by_grapheme_not_by_byte() {
        // Família (várias junções), bandeira e letra com acento combinante.
        let text = "a👨‍👩‍👧b🇧🇷e\u{301}";
        let mut e = editor(text);
        let mut stops = vec![e.cursor()];
        while e.apply(&EditOp::Left, WIDE) == Outcome::Moved {
            stops.push(e.cursor());
        }
        stops.reverse();
        let expected: Vec<usize> = text
            .grapheme_indices(true)
            .map(|(index, _)| index)
            .chain([text.len()])
            .collect();
        assert_eq!(stops, expected);
        assert_eq!(stops.len(), 6, "cinco grafemas, seis posições");

        // Apagar remove o grafema inteiro, nunca meio emoji.
        apply(&mut e, &[EditOp::Right, EditOp::Right, EditOp::Backspace]);
        assert_eq!(e.text(), "ab🇧🇷e\u{301}");
        apply(&mut e, &[EditOp::Finish, EditOp::Backspace]);
        assert_eq!(e.text(), "ab🇧🇷");
    }

    #[test]
    fn word_movement_and_deletion() {
        let mut e = editor("um dois  três");
        apply(&mut e, &[EditOp::WordLeft]);
        assert_eq!(&e.text()[e.cursor()..], "três");
        apply(&mut e, &[EditOp::WordLeft]);
        assert_eq!(&e.text()[e.cursor()..], "dois  três");
        apply(&mut e, &[EditOp::WordRight]);
        assert_eq!(&e.text()[..e.cursor()], "um dois");
        apply(&mut e, &[EditOp::WordRight]);
        assert_eq!(e.cursor(), e.text().len());

        apply(&mut e, &[EditOp::DeleteWordBack]);
        assert_eq!(e.text(), "um dois  ");
        apply(&mut e, &[EditOp::DeleteWordBack]);
        assert_eq!(e.text(), "um ");
        apply(&mut e, &[EditOp::Start, EditOp::DeleteWordBack]);
        assert_eq!(e.text(), "um ");
    }

    #[test]
    fn line_operations_respect_explicit_breaks() {
        let mut e = editor("primeira\nsegunda linha\nterceira");
        apply(&mut e, &[EditOp::Up, EditOp::Home]);
        assert_eq!(&e.text()[e.cursor()..], "segunda linha\nterceira");
        apply(&mut e, &[EditOp::End]);
        assert_eq!(&e.text()[..e.cursor()], "primeira\nsegunda linha");
        apply(&mut e, &[EditOp::WordLeft, EditOp::DeleteToLineEnd]);
        assert_eq!(e.text(), "primeira\nsegunda \nterceira");
        apply(&mut e, &[EditOp::DeleteToLineStart]);
        assert_eq!(e.text(), "primeira\n\nterceira");
        apply(&mut e, &[EditOp::Start]);
        assert_eq!(e.cursor(), 0);
    }

    #[test]
    fn layout_wraps_at_spaces() {
        let text = "contrate agentes, não funcionários";
        let rows = layout(text, 13);
        assert_eq!(
            slices(text, &rows),
            ["contrate ", "agentes, não ", "funcionários"]
        );
        // Só o espaço da quebra ocupa a última coluna.
        assert_eq!(rows[1].width, 13);
        assert!(rows.iter().all(|row| row.width <= 13));
        // Na mesma largura da palavra, a coluna reservada obriga a parti-la.
        assert_eq!(slices(text, &layout(text, 12)).last(), Some(&"s"));
    }

    #[test]
    fn layout_splits_words_longer_than_the_row() {
        let text = "abcdefghij kl";
        let rows = layout(text, 5);
        assert_eq!(slices(text, &rows), ["abcd", "efgh", "ij ", "kl"]);
    }

    #[test]
    fn layout_never_splits_a_wide_character() {
        let text = "日本語のテキスト";
        let rows = layout(text, 5);
        // Cada ideograma ocupa duas colunas: cabem dois por linha de cinco.
        assert_eq!(slices(text, &rows), ["日本", "語の", "テキ", "スト"]);
        assert!(rows.iter().all(|row| row.width == 4));
        // Largura menor que um grafema: ainda assim há progresso.
        assert_eq!(slices("日本", &layout("日本", 1))[..2], ["日", "本"]);
    }

    #[test]
    fn layout_covers_every_byte_exactly_once() {
        let text = "linha um bem comprida\n\n\tcom tabulação e 👨‍👩‍👧 emoji\nfim";
        for width in 1..40 {
            let rows = layout(text, width);
            let mut rebuilt = String::new();
            for (index, row) in rows.iter().enumerate() {
                if index > 0 && rows[index - 1].end != row.start {
                    rebuilt.push('\n');
                }
                rebuilt.push_str(&text[row.start..row.end]);
                assert_eq!(row.width, display_width(&text[row.start..row.end]));
            }
            assert_eq!(rebuilt, text, "largura {width}");
        }
    }

    #[test]
    fn empty_text_and_empty_lines_have_rows() {
        assert_eq!(
            layout("", 10),
            [Row {
                start: 0,
                end: 0,
                width: 0
            }]
        );
        let rows = layout("a\n\nb", 10);
        assert_eq!(slices("a\n\nb", &rows), ["a", "", "b"]);
        assert_eq!(layout("\t", 10)[0].width, TAB_WIDTH);
    }

    #[test]
    fn cursor_position_at_wrap_boundaries() {
        let text = "aaaa bbbb";
        let rows = layout(text, 5);
        assert_eq!(slices(text, &rows), ["aaaa ", "bbbb"]);
        // Antes do espaço: ainda na primeira linha.
        assert_eq!(cursor_position(text, &rows, 4), (0, 4));
        // No limite da quebra automática: início da linha seguinte.
        assert_eq!(cursor_position(text, &rows, 5), (1, 0));
        assert_eq!(cursor_position(text, &rows, 9), (1, 4));

        // Fim de linha explícito: o cursor fica depois do último caractere.
        let text = "ab\ncd";
        let rows = layout(text, 5);
        assert_eq!(cursor_position(text, &rows, 2), (0, 2));
        assert_eq!(cursor_position(text, &rows, 3), (1, 0));

        // Linha que termina em espaço na última coluna: o cursor do fim vai
        // para a linha extra, e nunca para fora da área.
        let text = "abcd ";
        let rows = layout(text, 5);
        assert_eq!(slices(text, &rows), ["abcd ", ""]);
        assert_eq!(cursor_position(text, &rows, 5), (1, 0));
        for width in 1..12 {
            let text = "palavras de vários tamanhos  e espaços   repetidos ";
            let rows = layout(text, width);
            for cursor in (0..=text.len()).filter(|i| text.is_char_boundary(*i)) {
                let (_, col) = cursor_position(text, &rows, cursor);
                assert!(col < width.max(2), "largura {width}, cursor {cursor}");
            }
        }
    }

    #[test]
    fn vertical_movement_keeps_the_column() {
        let mut e = editor("uma linha longa\ncurta\noutra linha longa");
        // Cursor no fim da última linha (coluna 17).
        assert_eq!(e.apply(&EditOp::Up, WIDE), Outcome::Moved);
        assert_eq!(&e.text()[..e.cursor()], "uma linha longa\ncurta");
        // Sobe de novo: volta à coluna original, limitada ao fim da linha.
        assert_eq!(e.apply(&EditOp::Up, WIDE), Outcome::Moved);
        assert_eq!(e.cursor(), "uma linha longa".len());
        assert_eq!(e.apply(&EditOp::Up, WIDE), Outcome::AtTop);

        apply(&mut e, &[EditOp::Home, EditOp::Right, EditOp::Right]);
        apply(&mut e, &[EditOp::Down, EditOp::Down]);
        assert_eq!(&e.text()[e.cursor()..], "tra linha longa");
        assert_eq!(e.apply(&EditOp::Down, WIDE), Outcome::AtBottom);
    }

    #[test]
    fn vertical_movement_follows_soft_wraps() {
        let text = "aaaa bbbb cccc";
        let mut e = editor(text);
        // Largura 5: "aaaa ", "bbbb ", "cccc".
        assert_eq!(e.apply(&EditOp::Up, 5), Outcome::Moved);
        let rows = layout(text, 5);
        // A coluna 4 da linha do meio fica antes do espaço final, e não no
        // início da linha seguinte (que tem o mesmo deslocamento do fim).
        assert_eq!(cursor_position(text, &rows, e.cursor()), (1, 4));
        assert_eq!(e.apply(&EditOp::Up, 5), Outcome::Moved);
        assert_eq!(cursor_position(text, &rows, e.cursor()), (0, 4));
        assert_eq!(e.apply(&EditOp::Up, 5), Outcome::AtTop);
        assert_eq!(e.apply(&EditOp::Down, 5), Outcome::Moved);
        assert_eq!(e.apply(&EditOp::Down, 5), Outcome::Moved);
        assert_eq!(e.cursor(), text.len());
    }

    #[test]
    fn control_characters_never_enter_the_draft() {
        // ESC, Ctrl+C, DEL, um controle C1 e a própria colagem delimitada.
        let hostile = "a\x1b[31mb\x03c\x7fd\u{9b}e\x1b[201~f";
        assert_eq!(sanitize(hostile), "a[31mbcde[201~f");
        assert_eq!(
            sanitize("um\r\ndois\rtrês\tquatro"),
            "um\ndois\ntrês\tquatro"
        );

        let mut e = PromptEditor::default();
        e.apply(&insert("x\x1b\x00y"), WIDE);
        assert_eq!(e.text(), "xy");
        e.set_text("\x07z\x1b");
        assert_eq!(e.text(), "z");
        assert!(e.text().chars().all(|c| !c.is_control()));
    }

    #[test]
    fn draft_size_is_bounded() {
        let mut e = PromptEditor::default();
        let big = "é".repeat(MAX_PROMPT_BYTES);
        assert_eq!(e.apply(&insert(&big), WIDE), Outcome::Truncated);
        assert_eq!(e.text().len(), MAX_PROMPT_BYTES);
        assert!(e.text().chars().all(|c| c == 'é'), "sem caractere partido");
        assert_eq!(e.apply(&insert("x"), WIDE), Outcome::Truncated);
        assert_eq!(e.text().len(), MAX_PROMPT_BYTES);
        apply(&mut e, &[EditOp::Backspace]);
        assert_eq!(e.apply(&insert("x"), WIDE), Outcome::Edited);
    }

    #[test]
    fn inserting_in_the_middle_keeps_the_cursor_on_a_boundary() {
        let mut e = editor("ae");
        apply(&mut e, &[EditOp::Left, insert("b")]);
        assert_eq!(e.text(), "abe");
        assert_eq!(e.cursor(), 2);
        // Um acento combinante inserido depois de uma letra passa a fazer
        // parte do grafema dela.
        apply(&mut e, &[insert("\u{301}")]);
        assert_eq!(e.text(), "ab\u{301}e");
        apply(&mut e, &[EditOp::Backspace]);
        assert_eq!(e.text(), "ae");
        assert!(e.text().is_char_boundary(e.cursor()));
    }

    #[test]
    fn take_empties_the_draft() {
        let mut e = editor("enviar");
        assert!(!e.is_blank());
        assert_eq!(e.take(), "enviar");
        assert!(e.is_empty());
        assert_eq!(e.cursor(), 0);
        assert!(editor("  \n \t").is_blank());
    }

    #[test]
    fn history_walks_back_and_returns_to_the_draft() {
        let mut h = History::default();
        assert_eq!(h.older("rascunho"), None);
        h.push("primeiro");
        h.push("segundo");
        h.push("segundo");
        h.push("   ");
        assert_eq!(h.len(), 2);

        assert_eq!(h.older("rascunho"), Some("segundo"));
        assert!(h.is_browsing());
        assert_eq!(h.older("ignorado"), Some("primeiro"));
        assert_eq!(h.older("ignorado"), None);
        assert_eq!(h.newer().as_deref(), Some("segundo"));
        assert_eq!(h.newer().as_deref(), Some("rascunho"));
        assert!(!h.is_browsing());
        assert_eq!(h.newer(), None);
    }

    #[test]
    fn history_is_bounded_and_reset_drops_the_stash() {
        let mut h = History::default();
        for n in 0..HISTORY_CAPACITY + 50 {
            h.push(&format!("prompt {n}"));
        }
        assert_eq!(h.len(), HISTORY_CAPACITY);
        assert_eq!(
            h.older(""),
            Some(format!("prompt {}", HISTORY_CAPACITY + 49).as_str())
        );
        h.reset();
        assert!(!h.is_browsing());
        assert_eq!(h.newer(), None);

        // Cancelar devolve o rascunho guardado, uma única vez.
        assert_eq!(h.cancel(), None);
        h.older("em edição");
        assert_eq!(h.cancel().as_deref(), Some("em edição"));
        assert!(!h.is_browsing());
        assert_eq!(h.cancel(), None);
    }

    #[test]
    fn history_says_whether_a_prompt_was_kept() {
        let mut h = History::default();
        assert!(h.push("um"));
        // Repetição seguida e texto em branco não entram.
        assert!(!h.push("um"));
        assert!(!h.push("   \n"));
        assert!(h.push("dois"));
        assert!(h.push("um"));
        assert_eq!(h.older(""), Some("um"));
        assert_eq!(h.older(""), Some("dois"));
        assert_eq!(h.older(""), Some("um"));
        assert_eq!(h.older(""), None);
    }

    #[test]
    fn prompts_of_earlier_runs_come_before_the_ones_of_this_run() {
        let mut h = History::default();
        h.push("de agora");
        h.push("mais um");
        h.preload(vec!["antigo 1".to_string(), "antigo 2".to_string()]);
        let mut seen = Vec::new();
        while let Some(entry) = h.older("") {
            seen.push(entry.to_string());
        }
        assert_eq!(seen, ["mais um", "de agora", "antigo 2", "antigo 1"]);

        // O último antigo igual ao primeiro de agora conta uma vez.
        let mut h = History::default();
        h.push("igual");
        h.preload(vec!["outro".to_string(), "igual".to_string()]);
        assert_eq!(h.older(""), Some("igual"));
        assert_eq!(h.older(""), Some("outro"));
        assert_eq!(h.older(""), None);

        // O limite vale para a soma: ficam os mais recentes.
        let mut h = History::default();
        h.push("novo");
        h.preload(
            (0..HISTORY_CAPACITY + 50)
                .map(|n| format!("antigo {n}"))
                .collect(),
        );
        let mut count = 0;
        let mut last = String::new();
        while let Some(entry) = h.older("") {
            if count == 0 {
                assert_eq!(entry, "novo");
            }
            last = entry.to_string();
            count += 1;
        }
        assert_eq!(count, HISTORY_CAPACITY);
        assert_eq!(last, "antigo 51");

        // Carregar no meio de uma consulta a encerra, sem perder o rascunho
        // que estava guardado: quem chama carrega antes de consultar.
        let mut h = History::default();
        h.push("a");
        assert_eq!(h.older("rascunho"), Some("a"));
        h.preload(vec!["b".to_string()]);
        assert_eq!(h.older("rascunho"), Some("a"));
    }
}
