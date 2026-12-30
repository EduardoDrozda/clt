//! Chats (ou *features*): um fluxo de trabalho dentro de uma sessão.
//!
//! Domínio puro, como [`crate::sessions`]. Um chat tem um número exclusivo no
//! CLT, um nome e um diretório de trabalho — o do projeto ou um worktree do
//! Git só dele. Agentes, terminais, histórico e contexto do chat são estado de
//! execução ou pertencem a fases posteriores, e não ficam aqui.

use std::fmt;
use std::path::PathBuf;

use unicode_segmentation::UnicodeSegmentation;

use crate::sessions::{MAX_NAME_BYTES, MAX_NAME_CHARS, SessionId, Timestamp, validate_name};

/// Nome dado a um chat quando o usuário não escolhe um.
pub const DEFAULT_CHAT_NAME: &str = "Novo chat";

/// O nome padrão de um chat no idioma em uso.
pub fn default_chat_name() -> &'static str {
    crate::tr!("New chat", DEFAULT_CHAT_NAME)
}

/// `name` é o nome padrão, em qualquer um dos idiomas.
pub fn is_default_chat_name(name: &str) -> bool {
    name == DEFAULT_CHAT_NAME || name == "New chat"
}

/// Número de um chat: sequencial, exclusivo do CLT e nunca reutilizado, nem
/// depois de o chat ser removido.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ChatId(pub u32);

impl fmt::Display for ChatId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Repassa largura e preenchimento: `{:02}` funciona como em um inteiro.
        fmt::Display::fmt(&self.0, f)
    }
}

impl PartialEq<u32> for ChatId {
    fn eq(&self, other: &u32) -> bool {
        self.0 == *other
    }
}

/// Um chat como é guardado: o que sobrevive a um reinício do CLT.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chat {
    pub id: ChatId,
    pub session: SessionId,
    pub name: String,
    /// O nome não foi escolhido pelo usuário: acompanha o título que o
    /// programa da primeira aba dá a si mesmo (ver [`name_from_title`]).
    /// Renomear o chat fixa o nome.
    pub auto_name: bool,
    /// Onde os agentes e terminais do chat são iniciados.
    pub work_dir: PathBuf,
    /// Branch escolhida na criação do chat, quando houve escolha. A branch
    /// realmente em uso é sempre lida do diretório de trabalho.
    pub branch: Option<String>,
    /// O diretório de trabalho é um worktree criado pelo CLT para este chat.
    pub worktree: bool,
    pub created_at: Timestamp,
    pub last_activity_at: Timestamp,
}

/// Onde um chat novo vai trabalhar. Nenhuma das opções com Git é obrigatória.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Workplace {
    /// O diretório da sessão, como está.
    CurrentDir,
    /// O diretório da sessão, depois de trocar para uma branch que já existe.
    ExistingBranch(String),
    /// O diretório da sessão, depois de criar uma branch e trocar para ela.
    NewBranch(String),
    /// Um worktree isolado, em outra pasta, na branch indicada (criada se
    /// ainda não existir).
    Worktree { branch: String },
}

/// Separadores que os programas põem entre o assunto e a pasta do projeto no
/// título do terminal (`Corrigir o login | clt`).
const TITLE_SEPARATORS: [char; 6] = ['|', '-', '–', '—', '·', '•'];

/// Quanto de um título é examinado para tirar dele um nome, em caracteres.
const MAX_TITLE_CHARS: usize = 512;

/// Tamanho máximo de um caractere visível em um nome tirado de um título.
/// Os maiores de uso comum (emojis compostos, bandeiras) têm menos de 40
/// bytes; acima disto é uma letra com marcas empilhadas.
const MAX_GRAPHEME_BYTES: usize = 64;

/// Nome de chat tirado do título que o programa de uma aba deu ao terminal,
/// ou `None` quando o título não serve de nome.
///
/// O título é texto de um programa, e não do usuário: caracteres de controle
/// e marcas invisíveis saem, os espaços são reduzidos e o tamanho é limitado.
/// Também sai o que os CLIs de agentes põem em volta do assunto: o indicador
/// animado no começo (`⠋ Corrigir o login`) e a pasta do projeto no fim
/// (`Corrigir o login | clt`). `folders` são os nomes de pasta que o chat já
/// mostra de outra forma; um título que é só a pasta não diz nada sobre o
/// chat e não vira nome.
pub fn name_from_title(title: &str, folders: &[&str]) -> Option<String> {
    let flatten = |text: &str| {
        // Só o começo é examinado: o título não tem tamanho máximo, e o
        // nome usa no máximo `MAX_NAME_CHARS` caracteres dele.
        let visible: String = text
            .chars()
            .take(MAX_TITLE_CHARS)
            .map(|c| {
                if c.is_control() || is_invisible(c) {
                    ' '
                } else {
                    c
                }
            })
            .collect();
        visible.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    let clean = flatten(title);
    // O indicador animado: símbolos soltos antes do texto.
    let mut text = clean.as_str();
    while let Some((first, rest)) = text.split_once(' ') {
        if first.chars().any(char::is_alphanumeric) {
            break;
        }
        text = rest;
    }
    for folder in folders.iter().map(|folder| flatten(folder)) {
        if folder.is_empty() {
            continue;
        }
        if text == folder {
            return None;
        }
        let subject = text
            .strip_suffix(folder.as_str())
            .and_then(|rest| rest.strip_suffix(' '))
            .and_then(|rest| rest.strip_suffix(TITLE_SEPARATORS))
            .and_then(|rest| rest.strip_suffix(' '));
        if let Some(subject) = subject {
            text = subject;
            break;
        }
    }
    if !text.chars().any(char::is_alphanumeric) {
        return None;
    }
    // O limite vale em caracteres visíveis e em bytes: um caractere só pode
    // ser composto de quantas marcas o programa quiser. O nome para onde
    // aparecer um caractere assim.
    let mut name = String::new();
    for grapheme in text.graphemes(true).take(MAX_NAME_CHARS) {
        if grapheme.len() > MAX_GRAPHEME_BYTES || name.len() + grapheme.len() > MAX_NAME_BYTES {
            break;
        }
        name.push_str(grapheme);
    }
    if !name.chars().any(char::is_alphanumeric) {
        return None;
    }
    validate_name(&name).ok()
}

/// Marcas que não ocupam espaço na tela, mas mudam a ordem ou a aparência do
/// texto em volta (largura zero e direção da escrita).
fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{200B}'
            | '\u{200E}'
            | '\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'
            | '\u{2066}'..='\u{2069}'
            | '\u{FEFF}'
    )
}

/// Nome de pasta derivado de uma branch: barras e caracteres incomuns viram
/// hífen, para que `feature/login` não crie subpastas.
pub fn worktree_dir_name(branch: &str) -> String {
    let mut name = String::with_capacity(branch.len());
    for ch in branch.chars() {
        let keep = ch.is_alphanumeric() || matches!(ch, '-' | '_' | '.');
        match (keep, name.ends_with('-')) {
            (true, _) => name.push(ch),
            (false, false) => name.push('-'),
            (false, true) => {}
        }
    }
    let name = name.trim_matches(|c| c == '-' || c == '.');
    if name.is_empty() {
        "worktree".to_string()
    } else {
        name.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_numbers_format_like_integers() {
        assert_eq!(format!("{:02}", ChatId(7)), "07");
        assert_eq!(format!("{}", ChatId(123)), "123");
        assert!(ChatId(7) == 7);
    }

    #[test]
    fn a_title_becomes_a_name_without_what_surrounds_the_subject() {
        let name = |title: &str| name_from_title(title, &["clt"]);
        assert_eq!(
            name("Corrigir o login").as_deref(),
            Some("Corrigir o login")
        );
        // O indicador animado dos agentes, quadro a quadro, dá o mesmo nome.
        for spinner in ["⠋", "⠙", "⠹", "✳", "●", "*", "⠋ ⠙"] {
            assert_eq!(
                name(&format!("{spinner} Corrigir o login")).as_deref(),
                Some("Corrigir o login"),
                "{spinner}"
            );
        }
        // A pasta do projeto no fim, como o Codex escreve.
        assert_eq!(
            name("⠧ Responder PRONTO | clt").as_deref(),
            Some("Responder PRONTO")
        );
        assert_eq!(name("Revisão — clt").as_deref(), Some("Revisão"));
        // Só a pasta, com ou sem indicador, não diz nada sobre o chat.
        assert_eq!(name("clt"), None);
        assert_eq!(name("⠋ clt"), None);
        // Mas a pasta no meio de um texto fica: só o fim é do programa.
        assert_eq!(name("clt | notas").as_deref(), Some("clt | notas"));
        assert_eq!(name("subclt").as_deref(), Some("subclt"));
        assert_eq!(name("a-clt").as_deref(), Some("a-clt"));
        // Um título de shell fica como está.
        assert_eq!(
            name("ana@maquina: ~/projetos/clt").as_deref(),
            Some("ana@maquina: ~/projetos/clt")
        );
        // Pastas com espaço no nome, e mais de uma pasta conhecida.
        assert_eq!(
            name_from_title("Testes | Meu  Projeto", &["clt", "Meu Projeto"]).as_deref(),
            Some("Testes")
        );
        assert_eq!(name_from_title("clt", &[]).as_deref(), Some("clt"));
        assert_eq!(name_from_title("x | ", &[""]).as_deref(), Some("x |"));
    }

    #[test]
    fn a_title_that_is_not_a_name_is_ignored() {
        let name = |title: &str| name_from_title(title, &["clt"]);
        assert_eq!(name(""), None);
        assert_eq!(name("   "), None);
        assert_eq!(name("⠋"), None);
        assert_eq!(name("~ $ >"), None);
        // Controles e marcas invisíveis não chegam ao nome.
        assert_eq!(
            name("um\u{1b}[31m\ttítulo\r\ncom\u{202e}truques\u{200b}").as_deref(),
            Some("um [31m título com truques")
        );
        // O tamanho é o de um nome digitado.
        let long = name(&"ção ".repeat(40)).unwrap();
        assert_eq!(long.graphemes(true).count(), MAX_NAME_CHARS - 1);
        assert!(validate_name(&long).is_ok());
        assert_eq!(
            name(&"ã".repeat(MAX_NAME_CHARS + 5)),
            Some("ã".repeat(MAX_NAME_CHARS))
        );
    }

    #[test]
    fn a_huge_title_costs_and_yields_a_bounded_name() {
        let name = |title: &str| name_from_title(title, &["clt"]);
        // Um caractere visível feito de um milhão de acentos: conta como um
        // só, e ainda assim não vira um nome de megabytes.
        let stacked = format!("a{} resto", "\u{301}".repeat(1_000_000));
        assert_eq!(stacked.graphemes(true).next().unwrap().len(), 2_000_001);
        assert_eq!(name(&stacked), None);
        // O nome para onde aparece um caractere assim, mesmo pequeno.
        let piled = format!("Deploy o{} resto", "\u{301}".repeat(40));
        assert_eq!(name(&piled).as_deref(), Some("Deploy"));
        // Os caracteres compostos de uso comum passam inteiros.
        assert_eq!(
            name("Família 👨‍👩‍👧‍👦 e bandeira 🏴󠁧󠁢󠁥󠁮󠁧󠁿 | clt").as_deref(),
            Some("Família 👨‍👩‍👧‍👦 e bandeira 🏴󠁧󠁢󠁥󠁮󠁧󠁿")
        );
        // E o limite em bytes vale para o nome inteiro.
        let emojis = "👨‍👩‍👧‍👦".repeat(MAX_NAME_CHARS);
        let bounded = name(&format!("x{emojis}")).unwrap();
        assert!(bounded.len() <= MAX_NAME_BYTES, "{}", bounded.len());
        assert!(validate_name(&bounded).is_ok());
        // Um título de megabytes rende o mesmo nome que o começo dele, e o
        // que vem depois do trecho examinado não é nem lido como sufixo.
        let subject = "Corrigir o login ".repeat(4);
        let huge = format!("{subject}{} | clt", "x".repeat(2_000_000));
        let from_huge = name(&huge).unwrap();
        // (59 e não 60: o sexagésimo caractere é um espaço, que não fica na ponta.)
        assert_eq!(from_huge.graphemes(true).count(), MAX_NAME_CHARS - 1);
        assert!(from_huge.starts_with("Corrigir o login Corrigir"));
    }

    #[test]
    fn worktree_folders_are_flat_and_safe() {
        assert_eq!(worktree_dir_name("feature/login"), "feature-login");
        assert_eq!(worktree_dir_name("correção/ação"), "correção-ação");
        assert_eq!(worktree_dir_name("a//b  c"), "a-b-c");
        // Nada de sair da pasta dos worktrees ou criar arquivos ocultos.
        assert_eq!(worktree_dir_name("../../etc"), "etc");
        assert_eq!(worktree_dir_name(".oculto"), "oculto");
        assert_eq!(worktree_dir_name("///"), "worktree");
    }
}
