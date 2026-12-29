//! Busca lexical nas seções da memória.
//!
//! Sem índice em disco, sem modelo e sem serviço: as seções são lidas, as
//! palavras contadas e cada seção recebe uma nota BM25. Para o tamanho que
//! uma memória de projeto tem — dezenas ou centenas de seções —, isso leva
//! menos que um quadro da interface (os números estão em
//! `docs/BENCHMARKS.md`).

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use super::section::Section;

/// Saturação da frequência de uma palavra (valor usual do BM25).
const K1: f32 = 1.2;
/// Quanto o tamanho da seção pesa (valor usual do BM25).
const B: f32 = 0.75;

/// Como as palavras são comparadas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Matching {
    /// Quantas vezes as palavras dos títulos contam.
    pub title_weight: u8,
    /// Só o começo de cada palavra conta, até este número de letras: assim
    /// "retomar", "retomada" e "retomadas" são a mesma palavra — e, com
    /// cinco letras, também "confirmar" e "configurar", que não são. `None`:
    /// a palavra inteira.
    pub prefix: Option<u8>,
    /// O plural conta como o singular: o "s" do fim sai ("erros" e "erro"),
    /// e "-ões" e "-ães" viram "-ão" ("sessões" e "sessão"). Sem isso, o
    /// começo da palavra não basta: "sessa" e "sesso" são diferentes, e uma
    /// palavra de quatro letras não alcança o próprio plural.
    pub plural: bool,
    /// Palavras muito comuns ("de", "que", "the") são deixadas de lado.
    pub stopwords: bool,
}

impl Matching {
    /// O que o CLT usa: a combinação que mais acertou na metade de ajuste
    /// do benchmark de contexto (`cargo bench --bench context`; os números
    /// e as ressalvas estão em `docs/BENCHMARKS.md`). O peso extra dos
    /// títulos foi medido e não ajudou: ficou em 1.
    pub const DEFAULT: Matching = Matching {
        title_weight: 1,
        prefix: Some(5),
        plural: true,
        stopwords: true,
    };

    /// Palavras inteiras, títulos sem peso extra, nada descartado.
    pub const PLAIN: Matching = Matching {
        title_weight: 1,
        prefix: None,
        plural: false,
        stopwords: false,
    };
}

/// Quantas palavras de títulos contam para cada seção: as do título dela
/// primeiro, depois as dos títulos acima, do mais próximo ao mais distante.
/// Um caminho de títulos de verdade tem uma ou duas dezenas; o limite existe
/// porque as palavras dos títulos de cima se repetem em cada seção abaixo
/// deles, e um arquivo feito para isso multiplicaria o custo do índice.
pub const MAX_TITLE_WORDS: usize = 64;

/// Uma seção encontrada.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    /// Posição da seção na lista com que o índice foi montado.
    pub section: usize,
    pub score: f32,
}

/// As seções, prontas para a busca.
#[derive(Clone, Debug)]
pub struct Index {
    matching: Matching,
    /// Por palavra: em quais seções aparece, e quantas vezes.
    postings: HashMap<String, Vec<(u32, f32)>>,
    /// Tamanho de cada seção, em palavras (as dos títulos, com o peso).
    lengths: Vec<f32>,
    average: f32,
    /// Por seção: a primeira seção com o mesmo texto (ela mesma, se for a
    /// primeira). De cada grupo assim, a busca devolve uma só.
    twin: Vec<u32>,
}

impl Index {
    pub fn build(sections: &[Section], matching: Matching) -> Self {
        let mut postings: HashMap<String, Vec<(u32, f32)>> = HashMap::new();
        let mut lengths = Vec::with_capacity(sections.len());
        let mut seen: HashMap<u64, Vec<usize>> = HashMap::new();
        let mut twin = Vec::with_capacity(sections.len());
        // Um título é compartilhado pelas seções abaixo dele: é separado em
        // palavras uma vez só, e não uma vez por seção.
        let mut titles: HashMap<*const u8, Vec<String>> = HashMap::new();
        for (index, section) in sections.iter().enumerate() {
            let mut counts: HashMap<String, f32> = HashMap::new();
            let mut length = 0.0;
            let weight = f32::from(matching.title_weight.max(1));
            // Do título da própria seção para os que estão acima dela, até
            // o limite de palavras.
            let mut left = MAX_TITLE_WORDS;
            for title in section.path.iter().rev() {
                let split =
                    || -> Vec<String> { words(title, matching).take(MAX_TITLE_WORDS).collect() };
                let own;
                // Só os títulos compartilhados ficam guardados: o de uma
                // seção sem outras abaixo dela é usado uma vez.
                let found: &[String] = if Arc::strong_count(title) > 1 {
                    titles
                        .entry(Arc::as_ptr(title).cast::<u8>())
                        .or_insert_with(split)
                } else {
                    own = split();
                    &own
                };
                for word in found.iter().take(left) {
                    *counts.entry(word.clone()).or_default() += weight;
                    length += weight;
                }
                left = left.saturating_sub(found.len());
                if left == 0 {
                    break;
                }
            }
            for word in words(&section.body, matching) {
                *counts.entry(word).or_default() += 1.0;
                length += 1.0;
            }
            for (word, count) in counts {
                postings
                    .entry(word)
                    .or_default()
                    .push((index as u32, count));
            }
            lengths.push(length);
            // O mesmo texto copiado em dois lugares é devolvido uma vez só.
            let body = section.body.trim();
            let mut hasher = DefaultHasher::new();
            body.hash(&mut hasher);
            let same = seen.entry(hasher.finish()).or_default();
            let first = same
                .iter()
                .copied()
                .find(|earlier| sections[*earlier].body.trim() == body);
            twin.push(first.unwrap_or(index) as u32);
            if first.is_none() {
                same.push(index);
            }
        }
        let total: f32 = lengths.iter().sum();
        let average = if lengths.is_empty() {
            0.0
        } else {
            total / lengths.len() as f32
        };
        Self {
            matching,
            postings,
            lengths,
            average,
            twin,
        }
    }

    /// Quantas seções o índice tem.
    pub fn len(&self) -> usize {
        self.lengths.len()
    }

    pub fn is_empty(&self) -> bool {
        self.lengths.is_empty()
    }

    /// As seções que melhor respondem a `query`, da melhor para a pior, no
    /// máximo `limit`. Uma seção sem nenhuma das palavras não é devolvida.
    pub fn search(&self, query: &str, limit: usize) -> Vec<Hit> {
        let mut scores: HashMap<u32, f32> = HashMap::new();
        let mut asked: Vec<String> = words(query, self.matching).collect();
        asked.sort();
        asked.dedup();
        let total = self.lengths.len() as f32;
        for word in &asked {
            let Some(found) = self.postings.get(word) else {
                continue;
            };
            let holders = found.len() as f32;
            let rarity = (1.0 + (total - holders + 0.5) / (holders + 0.5)).ln();
            for (section, count) in found {
                let length = self.lengths[*section as usize];
                let relative = if self.average > 0.0 {
                    length / self.average
                } else {
                    1.0
                };
                let gain = count * (K1 + 1.0) / (count + K1 * (1.0 - B + B * relative));
                *scores.entry(*section).or_default() += rarity * gain;
            }
        }
        let mut hits: Vec<Hit> = scores
            .into_iter()
            .map(|(section, score)| Hit {
                section: section as usize,
                score,
            })
            .collect();
        // Mesma nota: a que vem antes nos arquivos, para o resultado não
        // depender da ordem de um mapa.
        hits.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.section.cmp(&b.section)));
        // De seções com o mesmo texto, fica a de melhor nota — a que foi
        // achada pelo título, se só uma foi.
        let mut returned: Vec<u32> = Vec::new();
        hits.retain(|hit| {
            if returned.len() >= limit {
                return false;
            }
            let group = self.twin[hit.section];
            let fresh = !returned.contains(&group);
            if fresh {
                returned.push(group);
            }
            fresh
        });
        hits
    }
}

/// As palavras de `text` como a busca as compara: sem acentos, minúsculas,
/// separadas por tudo o que não é letra nem dígito.
pub fn words(text: &str, matching: Matching) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|piece| !piece.is_empty())
        .map(fold)
        .filter(move |word| {
            word.chars().count() >= 2
                && !(matching.stopwords && STOPWORDS.binary_search(&word.as_str()).is_ok())
        })
        .map(move |word| {
            if matching.plural {
                singular(word)
            } else {
                word
            }
        })
        .map(move |word| match matching.prefix {
            Some(keep) => word.chars().take(usize::from(keep.max(1))).collect(),
            None => word,
        })
}

/// O singular de uma palavra já sem acentos, pelas duas regras que cobrem a
/// maior parte dos plurais do português (e o "s" do inglês): "-oes" e
/// "-aes" viram "-ao"; o "s" do fim sai, menos em "-ss". Palavras de até
/// três letras ficam como estão. Não é um radicalizador: "meses" e "mês"
/// continuam diferentes.
fn singular(mut word: String) -> String {
    if word.chars().count() <= 3 {
        return word;
    }
    if word.ends_with("oes") || word.ends_with("aes") {
        word.truncate(word.len() - 3);
        word.push_str("ao");
    } else if word.ends_with('s') && !word.ends_with("ss") {
        word.pop();
    }
    word
}

/// `text` em minúsculas e sem acentos.
pub fn fold(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .map(unaccented)
        .collect()
}

/// A letra sem o acento, para as letras acentuadas do português e das
/// línguas vizinhas. As demais ficam como estão.
fn unaccented(c: char) -> char {
    match c {
        'á' | 'à' | 'â' | 'ã' | 'ä' | 'å' => 'a',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
        'ú' | 'ù' | 'û' | 'ü' => 'u',
        'ç' => 'c',
        'ñ' => 'n',
        other => other,
    }
}

/// Palavras que aparecem em quase toda seção e não distinguem nenhuma, em
/// português e em inglês, já sem acentos. Em ordem alfabética.
const STOPWORDS: &[&str] = &[
    "about", "and", "ao", "aos", "are", "as", "at", "com", "como", "da", "das", "de", "do", "dos",
    "ela", "ele", "em", "entre", "era", "essa", "esse", "esta", "estao", "este", "eu", "foi",
    "for", "from", "ha", "has", "have", "in", "into", "is", "isso", "isto", "it", "ja", "mais",
    "mas", "na", "nao", "nas", "no", "nos", "not", "of", "on", "or", "os", "ou", "para", "pela",
    "pelas", "pelo", "pelos", "por", "qual", "quando", "que", "quem", "sao", "se", "sem", "ser",
    "seu", "so", "sua", "tem", "that", "the", "this", "to", "um", "uma", "was", "what", "when",
    "where", "which", "with",
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::section::split;

    fn sections(text: &str) -> Vec<Section> {
        split(0, text)
    }

    fn found(index: &Index, sections: &[Section], query: &str) -> Vec<String> {
        index
            .search(query, 10)
            .into_iter()
            .map(|hit| sections[hit.section].title().to_string())
            .collect()
    }

    const NOTES: &str = "\
# Banco de dados

Usamos SQLite em modo WAL. As migrações rodam em uma transação.

# Sessões

Uma sessão é um projeto. Retomar uma conversa usa o identificador dela.

# Convenções de código

Erros explícitos, sem unwrap fora dos testes. Comentários em português.

# Cópia

Erros explícitos, sem unwrap fora dos testes. Comentários em português.
";

    #[test]
    fn the_section_that_talks_about_the_subject_comes_first() {
        let sections = sections(NOTES);
        let index = Index::build(&sections, Matching::DEFAULT);
        assert_eq!(index.len(), 4);
        // A seção certa vem primeiro. Comparar só o começo das palavras tem
        // um preço: "conversa" também alcança "convenções", mais abaixo.
        assert_eq!(
            found(&index, &sections, "como retomar a conversa?"),
            vec!["Sessões", "Convenções de código"]
        );
        assert_eq!(
            found(&index, &sections, "migração do banco"),
            vec!["Banco de dados"]
        );
        // Nenhuma palavra em comum: nada é devolvido, em vez de um palpite.
        assert!(index.search("kubernetes", 10).is_empty());
        assert!(index.search("", 10).is_empty());
        assert!(index.search("de que para", 10).is_empty());
    }

    #[test]
    fn accents_case_and_endings_do_not_separate_the_same_word() {
        // Cada forma aparece em um lugar só: no texto de uma seção.
        let text = "\
# Um

Cada sessão tem um diretório.

# Dois

Retomar usa o identificador.

# Três

Os erros ficam no registro.

# Quatro

A aba fica guardada.

# Cinco

As funções puras não leem o relógio.
";
        let sections = sections(text);
        let index = Index::build(&sections, Matching::DEFAULT);
        for query in ["SESSAO", "sessão", "sessoes", "Sessões"] {
            assert_eq!(found(&index, &sections, query), ["Um"], "{query}");
        }
        // "retomada" e "retomar" têm o mesmo começo.
        assert_eq!(found(&index, &sections, "retomada"), ["Dois"]);
        // Plurais de palavras curtas, nos dois sentidos.
        assert_eq!(found(&index, &sections, "erro"), ["Três"]);
        assert_eq!(found(&index, &sections, "abas"), ["Quatro"]);
        assert_eq!(found(&index, &sections, "função"), ["Cinco"]);
        // Com palavras inteiras, nada disso se encontra.
        let plain = Index::build(&sections, Matching::PLAIN);
        for query in ["sessões", "retomada", "erro", "abas", "função"] {
            assert!(plain.search(query, 10).is_empty(), "{query}");
        }
        assert_eq!(fold("AÇÃO Órgão"), "acao orgao");
        let one = |word: &str| singular(word.to_string());
        assert_eq!(one("sessoes"), "sessao");
        assert_eq!(one("paes"), "pao");
        assert_eq!(one("testes"), "teste");
        assert_eq!(one("chats"), "chat");
        // Curtas demais, ou terminadas em "ss": ficam como estão.
        assert_eq!(one("tls"), "tls");
        assert_eq!(one("access"), "access");
        assert_eq!(one("acao"), "acao");
    }

    #[test]
    fn the_weight_of_title_words_is_a_parameter() {
        let text = "\
# Testes

Rodamos tudo antes de entregar, sempre, sem exceção, em toda entrega, e só então abrimos a revisão.

# Entrega

Testes.
";
        let sections = sections(text);
        // Sem peso extra, ganha a seção curta que só tem a palavra.
        let even = Index::build(&sections, Matching::DEFAULT);
        assert_eq!(Matching::DEFAULT.title_weight, 1);
        assert_eq!(found(&even, &sections, "testes"), ["Entrega", "Testes"]);
        // Com o título valendo por três, ganha a que tem a palavra no título.
        let weighted = Index::build(
            &sections,
            Matching {
                title_weight: 3,
                ..Matching::DEFAULT
            },
        );
        assert_eq!(found(&weighted, &sections, "testes"), ["Testes", "Entrega"]);
    }

    #[test]
    fn the_same_text_in_two_places_is_returned_once() {
        let sections = sections(NOTES);
        let index = Index::build(&sections, Matching::DEFAULT);
        // "Cópia" repete "Convenções de código": só uma das duas volta.
        assert_eq!(index.search("unwrap nos testes", 10).len(), 1);
        // Achada pelo título, é a que tem o título procurado que volta.
        assert_eq!(found(&index, &sections, "cópia unwrap"), ["Cópia"]);
        // ("conversa", em Sessões, começa como "convenções": vem depois.)
        assert_eq!(
            found(&index, &sections, "convenções unwrap"),
            ["Convenções de código", "Sessões"]
        );
    }

    #[test]
    fn the_title_words_counted_for_a_section_have_a_ceiling() {
        // Seis níveis de títulos, cada um com 30 palavras diferentes: o
        // caminho da última seção tem 180. Contam as do título dela e as dos
        // mais próximos, até o limite.
        // (Palavras de quatro letras: as 30 cabem no tamanho de um título.)
        let word = |level: usize, n: usize| {
            format!("{}{n:02}x", ["k", "m", "p", "q", "v", "z"][level - 1])
        };
        let mut text = String::new();
        for level in 1..=6 {
            let title: Vec<String> = (0..30).map(|n| word(level, n)).collect();
            text.push_str(&format!("{} {}\n", "#".repeat(level), title.join(" ")));
        }
        text.push_str("corpo\n");
        let sections = sections(&text);
        assert_eq!(sections.len(), 1);
        let index = Index::build(&sections, Matching::PLAIN);
        let hit = |query: &str| !index.search(query, 1).is_empty();
        // O título da própria seção (nível 6), inteiro; o de cima, inteiro;
        // do nível 4, só as primeiras quatro palavras (30 + 30 + 4 = 64).
        assert!(hit(&word(6, 0)) && hit(&word(6, 29)));
        assert!(hit(&word(5, 0)) && hit(&word(5, 29)));
        assert!(hit(&word(4, 3)));
        assert!(!hit(&word(4, 4)));
        assert!(!hit(&word(1, 0)));
        assert!(hit("corpo"));
        assert_eq!(MAX_TITLE_WORDS, 64);
    }

    #[test]
    fn sections_with_the_same_short_text_are_still_found_by_their_titles() {
        let text = "# Deploy\n\nA definir.\n\n# Rollback\n\nA definir.\n";
        let sections = sections(text);
        let index = Index::build(&sections, Matching::DEFAULT);
        assert_eq!(found(&index, &sections, "rollback"), ["Rollback"]);
        assert_eq!(found(&index, &sections, "deploy"), ["Deploy"]);
        // Pelo texto, que é o mesmo, vem uma só: a primeira.
        assert_eq!(found(&index, &sections, "definir"), ["Deploy"]);
    }

    #[test]
    fn the_result_is_limited_and_does_not_depend_on_map_order() {
        let text: String = (0..30)
            .map(|n| format!("# Nota {n}\n\nassunto comum {n}\n\n"))
            .collect();
        let sections = sections(&text);
        let index = Index::build(&sections, Matching::DEFAULT);
        let first = index.search("assunto comum", 5);
        assert_eq!(first.len(), 5);
        for _ in 0..5 {
            let again = Index::build(&sections, Matching::DEFAULT).search("assunto comum", 5);
            assert_eq!(again, first);
        }
        // Com a mesma nota, vale a ordem dos arquivos.
        let order: Vec<usize> = first.iter().map(|hit| hit.section).collect();
        assert_eq!(order, vec![0, 1, 2, 3, 4]);
    }

    #[test]
    fn the_stopword_list_is_sorted_and_already_folded() {
        let mut sorted = STOPWORDS.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted, STOPWORDS);
        assert!(STOPWORDS.iter().all(|word| fold(word) == *word));
    }
}
