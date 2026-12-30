//! O editor de arquivos do painel `/files`: o texto, o cursor, desfazer,
//! gravar e a classificação da sintaxe. Não conhece a interface: diz o que
//! cada trecho é, e a tela escolhe a cor.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxSet};

use super::prompt::EditOp;

/// Linhas maiores que isto (arquivos minificados) ficam sem cor.
const LONG_LINE: usize = 2000;
/// Quantos passos podem ser desfeitos.
const UNDO_STEPS: usize = 500;

/// O que um trecho de código é.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Token {
    Plain,
    Comment,
    Text,
    Constant,
    Keyword,
    Function,
    Type,
    Tag,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Undo {
    at: usize,
    removed: Vec<String>,
    inserted: usize,
    cursor: (usize, usize),
    /// Digitação seguida em uma linha só: desfaz-se de uma vez.
    typing: bool,
}

/// A sintaxe da linha em que se parou: de onde continuar.
#[derive(Clone, Debug, PartialEq, Eq)]
struct State {
    parse: ParseState,
    scopes: ScopeStack,
}

/// Um arquivo aberto para edição.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Editor {
    path: PathBuf,
    pub lines: Vec<String>,
    /// Linha e caractere do cursor.
    pub line: usize,
    pub col: usize,
    /// A coluna que ↑↓ tentam manter.
    goal: usize,
    /// Primeira linha mostrada.
    pub top: usize,
    crlf: bool,
    final_newline: bool,
    /// Como o arquivo estava no disco, para saber se outro o mudou.
    disk: Vec<u8>,
    saved: Vec<String>,
    undo: Vec<Undo>,
    /// Um segundo `Esc` descarta; um segundo `Ctrl+S` grava por cima.
    pub discard_armed: bool,
    overwrite_armed: bool,
    syntax: Option<String>,
    /// As linhas já classificadas, e o estado depois de cada uma.
    pub colors: Vec<Vec<(usize, Token)>>,
    states: Vec<State>,
}

fn syntaxes() -> &'static SyntaxSet {
    static SET: OnceLock<SyntaxSet> = OnceLock::new();
    SET.get_or_init(two_face::syntax::extra_newlines)
}

/// O nome da sintaxe de `path`, pelo nome, pela extensão ou pela primeira linha.
fn syntax_of(path: &Path, first: &str) -> Option<String> {
    let set = syntaxes();
    let name = path.file_name()?.to_str()?;
    let extension = path.extension().and_then(|e| e.to_str()).unwrap_or(name);
    set.find_syntax_by_extension(name)
        .or_else(|| set.find_syntax_by_extension(extension))
        .or_else(|| set.find_syntax_by_first_line(first))
        .map(|syntax| syntax.name.clone())
}

/// O que dizem os escopos de um trecho, do mais específico ao mais geral.
fn classify(scopes: &ScopeStack) -> Token {
    static TABLE: OnceLock<Vec<(Scope, Token)>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        [
            ("comment", Token::Comment),
            ("string", Token::Text),
            ("constant", Token::Constant),
            ("keyword.operator", Token::Plain),
            ("keyword", Token::Keyword),
            ("storage", Token::Keyword),
            ("entity.name.function", Token::Function),
            ("support.function", Token::Function),
            ("variable.function", Token::Function),
            ("markup.heading", Token::Function),
            ("entity.name.tag", Token::Tag),
            ("entity.name", Token::Type),
            ("support.type", Token::Type),
            ("support.class", Token::Type),
            ("markup.raw", Token::Text),
        ]
        .into_iter()
        .filter_map(|(name, token)| Scope::new(name).ok().map(|scope| (scope, token)))
        .collect()
    });
    // Um comentário ou um texto vale por inteiro, com o que houver dentro.
    for scope in scopes.as_slice() {
        for (prefix, token) in table.iter().take(2) {
            if prefix.is_prefix_of(*scope) {
                return *token;
            }
        }
    }
    scopes
        .as_slice()
        .iter()
        .rev()
        .find_map(|scope| {
            table
                .iter()
                .find(|(prefix, _)| prefix.is_prefix_of(*scope))
                .map(|(_, token)| *token)
        })
        .unwrap_or(Token::Plain)
}

/// O byte em que começa o caractere `col` de `line`.
fn byte_at(line: &str, col: usize) -> usize {
    line.char_indices()
        .nth(col)
        .map_or(line.len(), |(at, _)| at)
}

fn length(line: &str) -> usize {
    line.chars().count()
}

impl Editor {
    pub fn new(path: PathBuf, disk: Vec<u8>, text: &str) -> Self {
        let crlf = text.contains("\r\n");
        let final_newline = text.ends_with('\n');
        let mut lines: Vec<String> = text
            .split('\n')
            .map(|line| {
                if crlf {
                    line.strip_suffix('\r').unwrap_or(line).to_string()
                } else {
                    line.to_string()
                }
            })
            .collect();
        if final_newline {
            lines.pop();
        }
        if lines.is_empty() {
            lines.push(String::new());
        }
        let syntax = syntax_of(&path, &lines[0]);
        Self {
            path,
            saved: lines.clone(),
            lines,
            line: 0,
            col: 0,
            goal: 0,
            top: 0,
            crlf,
            final_newline,
            disk,
            undo: Vec::new(),
            discard_armed: false,
            overwrite_armed: false,
            syntax,
            colors: Vec::new(),
            states: Vec::new(),
        }
    }

    pub fn is_dirty(&self) -> bool {
        self.lines != self.saved
    }

    /// A linguagem reconhecida.
    pub fn language(&self) -> Option<&str> {
        self.syntax.as_deref()
    }

    /// Troca as linhas `at..at + count` por `new`, guardando como desfazer.
    fn replace(&mut self, at: usize, count: usize, new: Vec<String>, typing: bool) {
        let joins = typing
            && self
                .undo
                .last()
                .is_some_and(|last| last.typing && last.at == at && last.inserted == 1);
        let inserted = new.len();
        let removed: Vec<String> = self.lines.splice(at..at + count, new).collect();
        if !joins {
            if self.undo.len() == UNDO_STEPS {
                self.undo.remove(0);
            }
            self.undo.push(Undo {
                at,
                removed,
                inserted,
                cursor: (self.line, self.col),
                typing,
            });
        }
        self.forget_colors(at);
    }

    fn forget_colors(&mut self, from: usize) {
        self.colors.truncate(from);
        self.states.truncate(from);
    }

    pub fn undo(&mut self) -> bool {
        let Some(step) = self.undo.pop() else {
            return false;
        };
        self.lines
            .splice(step.at..step.at + step.inserted, step.removed);
        (self.line, self.col) = step.cursor;
        self.goal = self.col;
        self.forget_colors(step.at);
        true
    }

    /// O recuo de um nível neste arquivo: o que ele já usa.
    fn indent(&self) -> String {
        for line in &self.lines {
            if line.starts_with('\t') {
                return "\t".to_string();
            }
            let spaces = line.len() - line.trim_start_matches(' ').len();
            if spaces >= 2 && spaces < line.len() {
                return " ".repeat(spaces.min(8));
            }
        }
        "    ".to_string()
    }

    /// Escreve `text` no cursor; pode ter várias linhas (colado).
    fn insert(&mut self, text: &str, typing: bool) {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let line = &self.lines[self.line];
        let split = byte_at(line, self.col);
        let (head, tail) = (line[..split].to_string(), line[split..].to_string());
        let mut new: Vec<String> = text.split('\n').map(String::from).collect();
        let last = new.len() - 1;
        let col = if last == 0 {
            self.col + length(&new[0])
        } else {
            length(&new[last])
        };
        new[0].insert_str(0, &head);
        new[last].push_str(&tail);
        self.replace(self.line, 1, new, typing && last == 0);
        self.line += last;
        self.col = col;
    }

    /// Apaga do cursor até `(line, col)`, que vem antes dele.
    fn delete_back_to(&mut self, line: usize, col: usize) {
        let head = &self.lines[line][..byte_at(&self.lines[line], col)];
        let tail = &self.lines[self.line][byte_at(&self.lines[self.line], self.col)..];
        let joined = format!("{head}{tail}");
        self.replace(line, self.line - line + 1, vec![joined], false);
        (self.line, self.col) = (line, col);
    }

    fn word_left(&self) -> usize {
        let chars: Vec<char> = self.lines[self.line].chars().take(self.col).collect();
        let mut at = chars.len();
        while at > 0 && !chars[at - 1].is_alphanumeric() {
            at -= 1;
        }
        while at > 0 && chars[at - 1].is_alphanumeric() {
            at -= 1;
        }
        at
    }

    fn word_right(&self) -> usize {
        let chars: Vec<char> = self.lines[self.line].chars().collect();
        let mut at = self.col;
        while at < chars.len() && !chars[at].is_alphanumeric() {
            at += 1;
        }
        while at < chars.len() && chars[at].is_alphanumeric() {
            at += 1;
        }
        at
    }

    /// Põe o cursor na linha `line`, o mais perto possível de `col`.
    pub fn place(&mut self, line: usize, col: usize) {
        self.line = line.min(self.lines.len() - 1);
        self.col = col.min(length(&self.lines[self.line]));
        self.goal = self.col;
    }

    fn move_lines(&mut self, delta: isize) {
        self.line = self
            .line
            .saturating_add_signed(delta)
            .min(self.lines.len() - 1);
        self.col = self.goal.min(length(&self.lines[self.line]));
    }

    /// Uma tecla de edição ou de movimento.
    pub fn apply(&mut self, op: &EditOp) {
        self.discard_armed = false;
        match op {
            EditOp::Up => return self.move_lines(-1),
            EditOp::Down => return self.move_lines(1),
            _ => {}
        }
        match op {
            EditOp::Insert(text) if text == "\t" => {
                let indent = self.indent();
                self.insert(&indent, false);
            }
            EditOp::Insert(text) => {
                let typing = length(text) == 1 && text != " ";
                self.insert(text, typing);
            }
            EditOp::Newline => {
                // A linha nova começa no recuo da atual.
                let line = &self.lines[self.line];
                let indent: String = line
                    .chars()
                    .take(self.col)
                    .take_while(|c| *c == ' ' || *c == '\t')
                    .collect();
                self.insert(&format!("\n{indent}"), false);
            }
            EditOp::Backspace if self.col > 0 => self.delete_back_to(self.line, self.col - 1),
            EditOp::Backspace if self.line > 0 => {
                let above = self.line - 1;
                self.delete_back_to(above, length(&self.lines[above]));
            }
            EditOp::Delete => {
                if self.col < length(&self.lines[self.line]) {
                    self.col += 1;
                    self.delete_back_to(self.line, self.col - 1);
                } else if self.line + 1 < self.lines.len() {
                    let end = self.col;
                    (self.line, self.col) = (self.line + 1, 0);
                    self.delete_back_to(self.line - 1, end);
                }
            }
            EditOp::DeleteWordBack if self.col > 0 => {
                self.delete_back_to(self.line, self.word_left());
            }
            EditOp::Left if self.col > 0 => self.col -= 1,
            EditOp::Left if self.line > 0 => {
                self.line -= 1;
                self.col = length(&self.lines[self.line]);
            }
            EditOp::Right if self.col < length(&self.lines[self.line]) => self.col += 1,
            EditOp::Right if self.line + 1 < self.lines.len() => {
                (self.line, self.col) = (self.line + 1, 0);
            }
            EditOp::WordLeft => self.col = self.word_left(),
            EditOp::WordRight => self.col = self.word_right(),
            EditOp::Home => self.col = 0,
            EditOp::End => self.col = length(&self.lines[self.line]),
            EditOp::Start => (self.line, self.col) = (0, 0),
            EditOp::Finish => {
                self.line = self.lines.len() - 1;
                self.col = length(&self.lines[self.line]);
            }
            _ => {}
        }
        self.goal = self.col;
    }

    /// Uma página para cima ou para baixo.
    pub fn page(&mut self, delta: isize) {
        self.move_lines(delta);
    }

    /// A tela acompanha o cursor.
    pub fn follow(&mut self, rows: usize) {
        let rows = rows.max(1);
        self.top = self.top.min(self.line);
        if self.line >= self.top + rows {
            self.top = self.line + 1 - rows;
        }
    }

    /// A roda do mouse move a tela; o cursor fica dentro dela.
    pub fn wheel(&mut self, delta: isize, rows: usize) {
        let rows = rows.max(1);
        let last = self.lines.len().saturating_sub(rows / 2);
        self.top = self.top.saturating_add_signed(delta).min(last);
        let line = self.line.clamp(self.top, self.top + rows - 1);
        self.line = line.min(self.lines.len() - 1);
        self.col = self.goal.min(length(&self.lines[self.line]));
    }

    /// Classifica a sintaxe até a linha `upto`.
    pub fn highlight(&mut self, upto: usize) {
        let set = syntaxes();
        let Some(syntax) = self
            .syntax
            .as_deref()
            .and_then(|name| set.find_syntax_by_name(name))
        else {
            return;
        };
        let upto = upto.min(self.lines.len());
        while self.colors.len() < upto {
            let mut state = self.states.last().cloned().unwrap_or_else(|| State {
                parse: ParseState::new(syntax),
                scopes: ScopeStack::new(),
            });
            let line = &self.lines[self.colors.len()];
            let mut spans = Vec::new();
            if line.len() <= LONG_LINE {
                let with_end = format!("{line}\n");
                let mut at = 0;
                let ops = state.parse.parse_line(&with_end, set).unwrap_or_default();
                for (next, op) in ops.into_iter().chain(std::iter::once((
                    with_end.len(),
                    syntect::parsing::ScopeStackOp::Noop,
                ))) {
                    let next = next.min(line.len());
                    if next > at {
                        spans.push((length(&line[at..next]), classify(&state.scopes)));
                        at = next;
                    }
                    // Um passo que não se aplica deixa a cor como está.
                    let _ = state.scopes.apply(&op);
                }
            }
            self.colors.push(spans);
            self.states.push(state);
        }
    }

    /// Grava o arquivo. Se outro o mudou desde a leitura, só na segunda vez.
    pub fn save(&mut self) -> Result<(), String> {
        let changed = std::fs::read(&self.path).map_or(true, |now| now != self.disk);
        if changed && !self.overwrite_armed {
            self.overwrite_armed = true;
            return Err(crate::tr!(
                "the file changed on disk: Ctrl+S again overwrites it, Esc leaves it",
                "o arquivo mudou no disco: Ctrl+S de novo grava por cima, Esc o deixa"
            )
            .to_string());
        }
        let end = if self.crlf { "\r\n" } else { "\n" };
        let mut text = self.lines.join(end);
        if self.final_newline {
            text.push_str(end);
        }
        std::fs::write(&self.path, &text)
            .map_err(|error| crate::trf!("not saved: {error}", "não foi gravado: {error}"))?;
        self.disk = text.into_bytes();
        self.saved = self.lines.clone();
        self.overwrite_armed = false;
        self.discard_armed = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor(name: &str, text: &str) -> Editor {
        Editor::new(PathBuf::from(name), text.as_bytes().to_vec(), text)
    }

    fn typed(editor: &mut Editor, text: &str) {
        for ch in text.chars() {
            editor.apply(&EditOp::Insert(ch.to_string()));
        }
    }

    #[test]
    fn typing_new_lines_deleting_and_undoing() {
        let mut e = editor("a.rs", "fn a() {\n    um();\n}\n");
        e.apply(&EditOp::Down);
        e.apply(&EditOp::End);
        e.apply(&EditOp::Newline);
        typed(&mut e, "dois();");
        assert_eq!(e.lines, ["fn a() {", "    um();", "    dois();", "}"]);
        assert!(e.is_dirty());
        e.apply(&EditOp::Home);
        e.apply(&EditOp::Backspace);
        assert_eq!(e.lines[1], "    um();    dois();");
        while e.undo() {}
        assert!(!e.is_dirty());
        assert_eq!(e.lines, ["fn a() {", "    um();", "}"]);
        // Colar várias linhas e apagar no fim de uma junta a seguinte.
        e.place(0, 0);
        e.apply(&EditOp::Insert("// x\n// y\n".to_string()));
        assert_eq!(e.lines[..3], ["// x", "// y", "fn a() {"]);
        e.place(0, 4);
        e.apply(&EditOp::Delete);
        assert_eq!(e.lines[0], "// x// y");
    }

    #[test]
    fn code_is_classified_by_the_language_of_the_file() {
        for (name, code) in [
            ("a.rs", "let x = \"oi\"; // c"),
            ("a.ts", "const x = \"oi\"; // c"),
            ("a.py", "def f(): return \"oi\" # c"),
        ] {
            let mut e = editor(name, code);
            e.highlight(1);
            let kinds: Vec<Token> = e.colors[0].iter().map(|(_, token)| *token).collect();
            for expected in [Token::Keyword, Token::Text, Token::Comment] {
                assert!(kinds.contains(&expected), "{name}: {kinds:?}");
            }
            assert_eq!(
                e.colors[0].iter().map(|(n, _)| n).sum::<usize>(),
                code.len()
            );
        }
        assert_eq!(editor("Cargo.toml", "a = 1").language(), Some("TOML"));
        // Editar uma linha refaz a cor dali para baixo.
        let mut e = editor("a.rs", "let a = 1;\nlet b = 2;\n");
        e.highlight(2);
        e.place(0, 0);
        typed(&mut e, "/*");
        e.highlight(2);
        assert_eq!(e.colors[1], [(10, Token::Comment)]);
    }

    #[test]
    fn saving_keeps_the_line_endings_and_warns_of_changes_on_disk() {
        let dir = std::env::temp_dir().join(format!("clt-editor-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("criar");
        let path = dir.join("a.txt");
        std::fs::write(&path, "um\r\ndois\r\n").expect("gravar");
        let mut e = Editor::new(
            path.clone(),
            std::fs::read(&path).expect("ler"),
            "um\r\ndois\r\n",
        );
        typed(&mut e, "x");
        e.save().expect("gravado");
        assert_eq!(std::fs::read(&path).expect("ler"), b"xum\r\ndois\r\n");
        std::fs::write(&path, "de outro\n").expect("gravar");
        typed(&mut e, "y");
        assert!(e.save().is_err(), "outro mudou o arquivo");
        assert_eq!(std::fs::read(&path).expect("ler"), b"de outro\n");
        e.save().expect("na segunda vez grava");
        assert!(!e.is_dirty());
        std::fs::remove_dir_all(dir).expect("limpar");
    }
}
