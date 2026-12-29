//! Benchmark das estratégias de contexto da memória do projeto.
//!
//! Uso: `cargo bench --bench context -- [exemplo|docs|limite]` (sem nome, os
//! dois corpos de texto e os cenários do tamanho máximo, com as formas de
//! arquivo feitas para custar caro).
//!
//! Compara, com números medidos, as formas de levar a memória (arquivos
//! Markdown) até um agente: tudo em cada prompt, só um aviso de onde ela
//! está, aviso com índice de títulos, trechos escolhidos por busca e
//! referências a trechos. Mede o que a especificação pede: quanto texto é
//! inserido, se o trecho certo é encontrado, quanto tempo leva e quanta
//! memória ocupa. A "continuidade entre sessões" entra como um indicador
//! indireto — o trecho certo chega ao agente dentro de um orçamento? —,
//! porque medir a resposta de um agente exigiria enviar prompts a um modelo.
//!
//! Dois corpos de texto:
//! - **exemplo**: a memória de um projeto fictício, em
//!   `benches/fixtures/context/memory/`;
//! - **docs**: uma cópia da documentação deste projeto (`README.md` e
//!   `docs/*.md`) como estava em 2026-12-29, em
//!   `benches/fixtures/context/docs/` — bem maior do que uma memória deveria
//!   ser. É uma cópia para os números não mudarem a cada edição da
//!   documentação (este benchmark, inclusive, é documentado nela).
//!
//! As consultas e a seção que responde a cada uma estão em
//! `benches/fixtures/context/*-queries.tsv`. Elas foram escritas por quem
//! não viu o código da busca. Metade (as de posição ímpar em cada categoria)
//! serve para escolher os parâmetros; a outra metade só confere a escolha —
//! e é nela que as buscas são comparadas. Se a regra de escolha apontar uma
//! combinação diferente da que o CLT usa, o benchmark falha.
//!
//! Nenhum agente é aberto e nenhum prompt é enviado.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::time::{Duration, Instant};

use clt::memory::search::words;
use clt::memory::{self, BYTES_PER_TOKEN, Document, Index, Matching, Section, notice};
use rusqlite::Connection;

/// A pasta da memória como o aviso e as referências a escrevem para um
/// agente que trabalha no diretório do projeto.
const MEMORY_PLACE: &str = ".clt/memory";

const CHILD_ENV: &str = "CLT_BENCH_CHILD";
/// Pasta em que os textos medidos são gravados, para contar tokens com um
/// tokenizador de fora (ver `docs/BENCHMARKS.md`).
const DUMP_ENV: &str = "CLT_BENCH_DUMP";
/// Os corpos de texto medidos.
const NAMES: [&str; 2] = ["exemplo", "docs"];
/// O cenário do tamanho máximo que o CLT aceita ler; não é um corpo com
/// consultas.
const LIMIT: &str = "limite";
const CATEGORIES: [&str; 5] = ["direta", "parafrase", "flexao", "ingles", "curta"];
/// Até que posição um resultado é procurado.
const DEPTH: usize = 10;
const BUDGETS: [u64; 5] = [250, 500, 1_000, 2_000, 4_000];

fn main() {
    if let Ok(scenario) = std::env::var(CHILD_ENV) {
        child(&scenario);
        return;
    }
    // `cargo bench` passa `--bench`; fora isso, só os nomes dos corpos.
    let asked: Vec<String> = std::env::args()
        .skip(1)
        .filter(|arg| !arg.starts_with('-'))
        .collect();
    if let Some(unknown) = asked
        .iter()
        .find(|name| !NAMES.contains(&name.as_str()) && name.as_str() != LIMIT)
    {
        eprintln!("corpo desconhecido: {unknown} (use exemplo, docs ou limite)");
        std::process::exit(2);
    }
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let corpora: Vec<Corpus> = NAMES
        .into_iter()
        .filter(|name| asked.is_empty() || asked.iter().any(|a| a == name))
        .map(|name| Corpus::load(&root, name))
        .collect();

    println!("# Benchmark de contexto da memória");
    println!();
    println!(
        "Estimativa de tokens: bytes ÷ {BYTES_PER_TOKEN} (ver a calibragem em docs/BENCHMARKS.md)."
    );
    println!("FTS5 no SQLite embutido: {}", fts5_available());
    for corpus in &corpora {
        corpus.describe();
    }

    // Só o cenário do tamanho máximo: não há consultas com que escolher.
    let chosen = if corpora.is_empty() {
        Matching::DEFAULT
    } else {
        choose_matching(&corpora)
    };
    for corpus in &corpora {
        inserted(corpus, chosen);
    }
    if !corpora.is_empty() {
        relevance(&corpora, chosen);
    }
    for corpus in &corpora {
        latency(corpus, chosen);
    }
    for corpus in &corpora {
        memory_use(corpus);
    }
    for corpus in &corpora {
        continuity(corpus, chosen);
    }
    if asked.is_empty() || asked.iter().any(|name| name == LIMIT) {
        at_the_limit(&root, chosen);
    }
    if let Ok(dir) = std::env::var(DUMP_ENV) {
        for corpus in &corpora {
            corpus.dump(Path::new(&dir), chosen);
        }
        println!();
        println!("Textos gravados em {dir}.");
    }
}

// -- os corpos de texto ----------------------------------------------------------

struct Query {
    category: String,
    text: String,
    /// A seção que responde, na lista de seções do corpo.
    target: usize,
}

struct Corpus {
    name: &'static str,
    /// Um projeto temporário com os arquivos em `.clt/memory`, para medir o
    /// caminho real de leitura.
    project: PathBuf,
    documents: Vec<Document>,
    sections: Vec<Section>,
    queries: Vec<Query>,
}

impl Corpus {
    fn load(root: &Path, name: &'static str) -> Self {
        let fixtures = root.join("benches/fixtures/context");
        let source = if name == "exemplo" { "memory" } else { "docs" };
        let sources: Vec<(String, PathBuf)> = listed(&fixtures.join(source))
            .into_iter()
            .map(|path| (file_name(&path), path))
            .collect();
        let project = root
            .join("target/tmp")
            // O número do processo com largura fixa: o caminho entra no
            // aviso, e o tamanho dele não deve mudar de uma execução a outra.
            .join(format!("bench-context-{name}-{:07}", std::process::id()));
        let folder = memory::folder(&project);
        fs::create_dir_all(&folder).expect("criar a pasta do benchmark");
        for (flat, path) in &sources {
            fs::copy(path, folder.join(flat)).expect("copiar o arquivo");
        }
        let listing = memory::list(&project)
            .expect("listar")
            .expect("a pasta existe");
        assert_eq!(
            listing.files.len(),
            sources.len(),
            "arquivo fora da memória"
        );
        let (documents, failed) = memory::read(&listing);
        assert_eq!(failed, 0);
        let sections = memory::sections(&documents);
        let queries = load_queries(
            &fixtures.join(if name == "exemplo" {
                "memory-queries.tsv"
            } else {
                "docs-queries.tsv"
            }),
            &documents,
            &sections,
        );
        Self {
            name,
            project,
            documents,
            sections,
            queries,
        }
    }

    fn bytes(&self) -> u64 {
        self.documents.iter().map(|d| d.info.bytes).sum()
    }

    fn describe(&self) {
        println!();
        println!(
            "Corpo `{}`: {} arquivos, {} bytes (≈ {} tokens), {} seções, {} consultas rotuladas.",
            self.name,
            self.documents.len(),
            self.bytes(),
            tokens(self.bytes()),
            self.sections.len(),
            self.queries.len(),
        );
        let duplicates = duplicates(&self.sections);
        println!(
            "Seções com texto igual ao de outra: {} ({} bytes).",
            duplicates.len(),
            duplicates
                .iter()
                .map(|index| self.sections[*index].body.len())
                .sum::<usize>()
        );
    }

    /// As consultas da metade de ajuste (`tune`) ou da de conferência.
    fn half(&self, tune: bool) -> Vec<&Query> {
        let mut seen: HashMap<&str, usize> = HashMap::new();
        self.queries
            .iter()
            .filter(|query| {
                let position = seen.entry(query.category.as_str()).or_default();
                *position += 1;
                (*position % 2 == 1) == tune
            })
            .collect()
    }

    /// O texto de uma seção como seria inserido em um prompt: de onde veio
    /// e o que diz.
    fn inline(&self, section: &Section) -> String {
        format!(
            "[{} › {}]\n{}\n",
            self.documents[section.file].info.name,
            section.trail(),
            section.body
        )
    }

    /// O índice de títulos: uma linha por seção, com o arquivo e as linhas.
    fn outline(&self) -> String {
        let mut text = String::new();
        for section in &self.sections {
            text.push_str(&format!(
                "{}:{}-{} {}\n",
                self.documents[section.file].info.name,
                section.first_line,
                section.last_line,
                section.trail()
            ));
        }
        text
    }

    fn notice(&self) -> String {
        let listing = memory::list(&self.project).expect("listar").expect("pasta");
        notice::launch(MEMORY_PLACE, &memory::written(&listing)).expect("aviso")
    }

    fn dump(&self, dir: &Path, matching: Matching) {
        fs::create_dir_all(dir).expect("criar a pasta dos textos");
        let write = |what: &str, text: &str| {
            fs::write(dir.join(format!("{}-{what}.txt", self.name)), text).expect("gravar");
        };
        let all: String = self.documents.iter().map(|d| d.text.as_str()).collect();
        write("tudo", &all);
        write("aviso", &self.notice());
        write("indice", &self.outline());
        let index = Index::build(&self.sections, matching);
        let mut top = String::new();
        let mut cited = String::new();
        for query in &self.queries {
            for hit in index.search(&query.text, 3) {
                let section = &self.sections[hit.section];
                top.push_str(&self.inline(section));
                cited.push_str(&notice::citation(
                    MEMORY_PLACE,
                    &self.documents[section.file].info.name,
                    (section.first_line, section.last_line),
                    section.title(),
                ));
                cited.push('\n');
            }
        }
        write("trechos", &top);
        write("referencias", &cited);
    }
}

impl Drop for Corpus {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.project);
    }
}

fn listed(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap_or_else(|error| panic!("{}: {error}", dir.display()))
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "md"))
        .collect();
    files.sort();
    files
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .expect("nome de arquivo")
        .to_string_lossy()
        .into_owned()
}

fn load_queries(path: &Path, documents: &[Document], sections: &[Section]) -> Vec<Query> {
    let text =
        fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let mut queries = Vec::new();
    for (number, line) in text.lines().enumerate().skip(1) {
        if line.trim().is_empty() {
            continue;
        }
        let fields: Vec<&str> = line.split('\t').collect();
        let [category, query, file, title] = fields[..] else {
            panic!("{}:{}: esperava 4 campos", path.display(), number + 1);
        };
        assert!(
            CATEGORIES.contains(&category),
            "{}:{}: categoria {category}",
            path.display(),
            number + 1
        );
        let flat = file.rsplit('/').next().unwrap_or(file);
        let found: Vec<usize> = sections
            .iter()
            .enumerate()
            .filter(|(_, section)| {
                documents[section.file].info.name == flat && section.title() == title.trim()
            })
            .map(|(index, _)| index)
            .collect();
        assert_eq!(
            found.len(),
            1,
            "{}:{}: {file} › {title}: {} seções",
            path.display(),
            number + 1,
            found.len()
        );
        queries.push(Query {
            category: category.to_string(),
            text: query.to_string(),
            target: found[0],
        });
    }
    queries
}

/// As seções cujo texto repete o de uma anterior.
fn duplicates(sections: &[Section]) -> Vec<usize> {
    let mut seen: HashMap<&str, usize> = HashMap::new();
    let mut repeated = Vec::new();
    for (index, section) in sections.iter().enumerate() {
        if seen.insert(section.body.trim(), index).is_some() {
            repeated.push(index);
        }
    }
    repeated
}

fn tokens(bytes: u64) -> u64 {
    memory::estimate_tokens(bytes)
}

// -- relevância ------------------------------------------------------------------

#[derive(Clone, Copy, Default)]
struct Score {
    count: usize,
    at1: usize,
    at3: usize,
    at5: usize,
    reciprocal: f64,
}

impl Score {
    fn add(&mut self, rank: Option<usize>) {
        self.count += 1;
        if let Some(rank) = rank {
            self.at1 += usize::from(rank == 1);
            self.at3 += usize::from(rank <= 3);
            self.at5 += usize::from(rank <= 5);
            self.reciprocal += 1.0 / rank as f64;
        }
    }

    fn merged(self, other: Score) -> Score {
        Score {
            count: self.count + other.count,
            at1: self.at1 + other.at1,
            at3: self.at3 + other.at3,
            at5: self.at5 + other.at5,
            reciprocal: self.reciprocal + other.reciprocal,
        }
    }

    fn cells(&self) -> String {
        let share = |hits: usize| 100.0 * hits as f64 / self.count.max(1) as f64;
        format!(
            "{:>5.1} % | {:>5.1} % | {:>5.1} % | {:.3}",
            share(self.at1),
            share(self.at3),
            share(self.at5),
            self.reciprocal / self.count.max(1) as f64
        )
    }
}

/// A posição (1 = primeira) em que `ranked` traz a seção `target` — ou
/// outra com o mesmo texto.
fn rank_of(sections: &[Section], ranked: &[usize], target: usize) -> Option<usize> {
    let wanted = sections[target].body.trim();
    ranked
        .iter()
        .position(|found| *found == target || sections[*found].body.trim() == wanted)
        .map(|position| position + 1)
}

fn score<'a>(
    corpus: &Corpus,
    queries: impl IntoIterator<Item = &'a Query>,
    search: &dyn Fn(&str) -> Vec<usize>,
) -> Score {
    let mut total = Score::default();
    for query in queries {
        total.add(rank_of(
            &corpus.sections,
            &search(&query.text),
            query.target,
        ));
    }
    total
}

fn bm25(corpus: &Corpus, matching: Matching) -> impl Fn(&str) -> Vec<usize> {
    let index = Index::build(&corpus.sections, matching);
    move |query: &str| {
        index
            .search(query, DEPTH)
            .into_iter()
            .map(|hit| hit.section)
            .collect()
    }
}

fn describe(matching: Matching) -> String {
    format!(
        "título ×{}, {}, {}",
        matching.title_weight,
        match matching.prefix {
            Some(keep) => format!("começo de {keep} letras"),
            None => "palavra inteira".to_string(),
        },
        if matching.stopwords {
            "sem palavras comuns"
        } else {
            "com palavras comuns"
        }
    )
}

/// Escolhe, na metade de ajuste dos dois corpos, a forma de comparar
/// palavras que mais acerta — e mostra como as melhores se saem na metade
/// que não participou da escolha.
fn choose_matching(corpora: &[Corpus]) -> Matching {
    // Da mais simples para a mais ajustada: em caso de empate, fica a que
    // vem antes.
    let mut grid = Vec::new();
    for title_weight in [1u8, 2, 3, 5] {
        for prefix in [None, Some(4u8), Some(5), Some(6), Some(7)] {
            for stopwords in [false, true] {
                grid.push(Matching {
                    title_weight,
                    prefix,
                    stopwords,
                    ..Matching::DEFAULT
                });
            }
        }
    }
    let both = |matching: Matching, tune: bool| {
        corpora
            .iter()
            .map(|corpus| score(corpus, corpus.half(tune), &bm25(corpus, matching)))
            .fold(Score::default(), Score::merged)
    };
    let mut ranked: Vec<(Matching, Score)> = grid
        .iter()
        .map(|matching| (*matching, both(*matching, true)))
        .collect();
    // Mais acertos entre os três primeiros; depois, a posição média.
    ranked.sort_by(|a, b| {
        b.1.at3
            .cmp(&a.1.at3)
            .then(b.1.reciprocal.total_cmp(&a.1.reciprocal))
    });
    println!();
    println!("## Escolha dos parâmetros da busca");
    println!();
    println!(
        "{} combinações avaliadas na metade de ajuste ({} consultas, os dois corpos). As dez \
         melhores, a busca sem ajustes e a que o CLT usa:",
        grid.len(),
        ranked[0].1.count
    );
    println!();
    println!(
        "| Combinação | Ajuste: 1º | entre 3 | entre 5 | MRR | Conferência: 1º | entre 3 | entre 5 | MRR |"
    );
    println!("|---|---|---|---|---|---|---|---|---|");
    let line = |label: String, matching: Matching| {
        println!(
            "| {label} | {} | {} |",
            both(matching, true).cells(),
            both(matching, false).cells()
        );
    };
    for (matching, _) in ranked.iter().take(10) {
        line(describe(*matching), *matching);
    }
    line(
        format!("sem ajustes ({})", describe(Matching::PLAIN)),
        Matching::PLAIN,
    );
    line(
        format!("em uso no CLT ({})", describe(Matching::DEFAULT)),
        Matching::DEFAULT,
    );
    line(
        "em uso no CLT, sem a regra do plural".to_string(),
        Matching {
            plural: false,
            ..Matching::DEFAULT
        },
    );
    let best = ranked[0].0;
    println!();
    println!("Melhor na metade de ajuste: {}.", describe(best));
    println!();
    println!(
        "A regra do plural (o \"s\" do fim sai; \"-ões\" e \"-ães\" viram \"-ão\") não entrou \
         na grade: vale em todas as combinações. É uma correção — sem ela \"sessão\" não \
         encontra \"sessões\" —, conferida por testes de unidade; a última linha mostra o que \
         ela muda nestas consultas."
    );
    if best != Matching::DEFAULT {
        // Os números seguintes seriam os de uma busca que a regra não
        // escolheu: melhor não os produzir.
        eprintln!(
            "ERRO: a regra escolheu \"{}\", e o CLT usa \"{}\". Atualize \
             `Matching::DEFAULT` (src/memory/search.rs) ou reveja a regra.",
            describe(best),
            describe(Matching::DEFAULT)
        );
        std::process::exit(1);
    }
    best
}

/// Uma busca: da consulta às seções, da melhor para a pior.
type Search<'a> = Box<dyn Fn(&str) -> Vec<usize> + 'a>;

/// O começo de palavra usado nas consultas ao FTS5: o da busca do CLT.
fn fts_query(matching: Matching) -> FtsQuery {
    match matching.prefix {
        Some(keep) => FtsQuery::Prefixes(usize::from(keep)),
        None => FtsQuery::Words,
    }
}

/// As buscas comparadas sobre um corpo, na ordem das tabelas.
fn engines<'a>(corpus: &'a Corpus, matching: Matching) -> Vec<(String, Search<'a>)> {
    let fts = Rc::new(Fts::build(
        &corpus.sections,
        FtsPlace::Memory,
        FtsKind::STANDARD,
    ));
    let accented = Fts::build(
        &corpus.sections,
        FtsPlace::Memory,
        FtsKind {
            fold: false,
            ..FtsKind::STANDARD
        },
    );
    let same_words = Fts::build(
        &corpus.sections,
        FtsPlace::Memory,
        FtsKind {
            normalized: Some(matching),
            ..FtsKind::STANDARD
        },
    );
    let start = match matching.prefix {
        Some(keep) => format!("começo de {keep} letras"),
        None => "palavra inteira".to_string(),
    };
    let prefixes = fts_query(matching);
    let with = |kind: FtsQuery, weight: f64| -> Search<'a> {
        let fts = Rc::clone(&fts);
        Box::new(move |query: &str| fts.search(query, kind, weight))
    };
    vec![
        (
            "BM25 em processo, em uso no CLT".to_string(),
            Box::new(bm25(corpus, matching)),
        ),
        (
            "BM25 em processo, sem ajustes".to_string(),
            Box::new(bm25(corpus, Matching::PLAIN)),
        ),
        (
            "FTS5, as palavras como digitadas (sem acentos)".to_string(),
            with(FtsQuery::Words, 1.0),
        ),
        (
            "FTS5, as palavras como digitadas, com acentos".to_string(),
            Box::new(move |query: &str| accented.search(query, FtsQuery::Words, 1.0)),
        ),
        ("FTS5, título ×3".to_string(), with(FtsQuery::Words, 3.0)),
        (format!("FTS5, {start}"), with(prefixes, 1.0)),
        (format!("FTS5, título ×3 + {start}"), with(prefixes, 3.0)),
        (
            "FTS5 com as palavras tratadas como no CLT".to_string(),
            Box::new(move |query: &str| same_words.search(query, FtsQuery::Words, 1.0)),
        ),
    ]
}

fn relevance(corpora: &[Corpus], matching: Matching) {
    println!();
    println!("## Relevância: a seção certa é encontrada?");
    println!();
    println!(
        "Posição da seção rotulada entre os {DEPTH} primeiros resultados. A comparação entre \
         as buscas é a da metade de conferência — as consultas que não participaram da escolha \
         dos parâmetros; as tabelas com todas as consultas incluem a metade de ajuste, em que a \
         busca do CLT foi escolhida por ser a melhor."
    );
    println!();
    println!(
        "Nas linhas do FTS5, o texto entra no índice como está e o tokenizador é o `unicode61`. \
         \"Começo de N letras\" é a consulta por prefixo do FTS5 (`\"abcde\"*`): vale também \
         para palavras da consulta com menos de N letras, e as palavras comuns não são \
         descartadas. Na última linha, o texto e a consulta passam antes pelo mesmo tratamento \
         de palavras do CLT (sem acentos, singular, começo, sem palavras comuns): o que sobra \
         de diferença é do motor. O FTS5 não junta seções de texto igual."
    );
    let all: Vec<Vec<(String, Search)>> = corpora
        .iter()
        .map(|corpus| engines(corpus, matching))
        .collect();
    let table = |title: &str, rows: &[(String, Score)]| {
        println!();
        println!("{title}");
        println!();
        println!("| Busca | 1º | entre 3 | entre 5 | MRR |");
        println!("|---|---|---|---|---|");
        for (label, score) in rows {
            println!("| {label} | {} |", score.cells());
        }
    };
    // Os dois corpos juntos, só a metade de conferência: a comparação que
    // vale.
    if corpora.len() > 1 {
        let labels: Vec<&String> = all[0].iter().map(|(label, _)| label).collect();
        let mut rows = Vec::new();
        let mut count = 0;
        for (position, label) in labels.into_iter().enumerate() {
            let merged = corpora
                .iter()
                .zip(&all)
                .map(|(corpus, engines)| {
                    score(corpus, corpus.half(false), engines[position].1.as_ref())
                })
                .fold(Score::default(), Score::merged);
            count = merged.count;
            rows.push((label.clone(), merged));
        }
        table(
            &format!("### Metade de conferência, os dois corpos ({count} consultas)"),
            &rows,
        );
    }
    for (corpus, engines) in corpora.iter().zip(&all) {
        println!();
        println!("### Corpo `{}`", corpus.name);
        let held: Vec<(String, Score)> = engines
            .iter()
            .map(|(label, search)| {
                (
                    label.clone(),
                    score(corpus, corpus.half(false), search.as_ref()),
                )
            })
            .collect();
        table(
            &format!(
                "#### Metade de conferência ({} consultas)",
                corpus.half(false).len()
            ),
            &held,
        );
        let every: Vec<(String, Score)> = engines
            .iter()
            .map(|(label, search)| {
                (
                    label.clone(),
                    score(corpus, &corpus.queries, search.as_ref()),
                )
            })
            .collect();
        table(
            &format!(
                "#### Todas as consultas ({}), metade de ajuste incluída",
                corpus.queries.len()
            ),
            &every,
        );
        println!();
        println!("Por tipo de consulta (todas), com a busca em uso no CLT:");
        println!();
        println!("| Tipo | Consultas | 1º | entre 3 | entre 5 | MRR |");
        println!("|---|---|---|---|---|---|");
        let search = bm25(corpus, matching);
        for category in CATEGORIES {
            let of_kind: Vec<&Query> = corpus
                .queries
                .iter()
                .filter(|query| query.category == category)
                .collect();
            let result = score(corpus, of_kind.iter().copied(), &search);
            println!("| {category} | {} | {} |", result.count, result.cells());
        }
        let missed: Vec<&Query> = corpus
            .queries
            .iter()
            .filter(|query| rank_of(&corpus.sections, &search(&query.text), query.target).is_none())
            .collect();
        println!();
        println!(
            "Consultas em que a seção certa não apareceu entre os {DEPTH} primeiros: {}.",
            missed.len()
        );
        for query in missed {
            println!("- ({}) {}", query.category, query.text);
        }
    }
}

// -- FTS5 --------------------------------------------------------------------------

fn fts5_available() -> &'static str {
    let conn = Connection::open_in_memory().expect("abrir o SQLite");
    match conn.execute_batch("CREATE VIRTUAL TABLE t USING fts5(x); DROP TABLE t;") {
        Ok(()) => "disponível (tabela criada nesta execução)",
        Err(_) => "indisponível",
    }
}

enum FtsPlace {
    Memory,
    /// Em arquivo, com o que o SQLite faz por padrão: diário e `fsync`.
    Durable(PathBuf),
    /// Em arquivo, como um cache que pode ser refeito: sem diário e sem
    /// `fsync`.
    Cache(PathBuf),
}

/// Como o texto entra no índice FTS5.
#[derive(Clone, Copy)]
struct FtsKind {
    /// O tokenizador tira os acentos.
    fold: bool,
    /// As palavras passam antes pelo tratamento da busca do CLT, no índice
    /// e na consulta.
    normalized: Option<Matching>,
    /// O texto também é guardado (o padrão do FTS5). Sem ele (`content=''`),
    /// a tabela só tem o índice.
    stored: bool,
}

impl FtsKind {
    const STANDARD: FtsKind = FtsKind {
        fold: true,
        normalized: None,
        stored: true,
    };
    const INDEX_ONLY: FtsKind = FtsKind {
        stored: false,
        ..FtsKind::STANDARD
    };
}

#[derive(Clone, Copy)]
enum FtsQuery {
    /// Cada palavra da consulta, inteira.
    Words,
    /// O começo de cada palavra, com este número de letras.
    Prefixes(usize),
}

struct Fts {
    conn: Connection,
    kind: FtsKind,
}

impl Fts {
    fn build(sections: &[Section], place: FtsPlace, kind: FtsKind) -> Self {
        let conn = Self::open(&place);
        let diacritics = if kind.fold { 2 } else { 0 };
        let content = if kind.stored {
            ""
        } else {
            "content = '', contentless_delete = 1, "
        };
        conn.execute_batch(&format!(
            "CREATE VIRTUAL TABLE s USING fts5(title, body, {content}\
             tokenize = \"unicode61 remove_diacritics {diacritics}\");"
        ))
        .expect("criar a tabela FTS5");
        let mut fts = Self { conn, kind };
        fts.insert(sections, |_| true);
        fts
    }

    fn open(place: &FtsPlace) -> Connection {
        match place {
            FtsPlace::Memory => Connection::open_in_memory().expect("abrir o SQLite"),
            FtsPlace::Durable(path) => Connection::open(path).expect("abrir o SQLite"),
            FtsPlace::Cache(path) => {
                let conn = Connection::open(path).expect("abrir o SQLite");
                conn.execute_batch("PRAGMA journal_mode = OFF; PRAGMA synchronous = OFF;")
                    .expect("configurar o arquivo de cache");
                conn
            }
        }
    }

    /// Um índice já gravado em `place`, aberto de novo.
    fn reopen(place: &FtsPlace, kind: FtsKind) -> Self {
        Self {
            conn: Self::open(place),
            kind,
        }
    }

    fn insert(&mut self, sections: &[Section], wanted: impl Fn(&Section) -> bool) {
        let kind = self.kind;
        let tx = self.conn.transaction().expect("transação");
        {
            let mut statement = tx
                .prepare("INSERT INTO s (rowid, title, body) VALUES (?1, ?2, ?3)")
                .expect("preparar");
            let text = |raw: &str| match kind.normalized {
                Some(matching) => words(raw, matching).collect::<Vec<_>>().join(" "),
                None => raw.to_string(),
            };
            for (index, section) in sections.iter().enumerate() {
                if wanted(section) {
                    statement
                        .execute(rusqlite::params![
                            index as i64 + 1,
                            text(&section.trail()),
                            text(&section.body),
                        ])
                        .expect("inserir");
                }
            }
        }
        tx.commit().expect("gravar");
    }

    /// Troca as seções do arquivo `file`: o que um índice em disco teria de
    /// fazer a cada alteração de um arquivo de memória.
    fn replace_file(&mut self, sections: &[Section], file: usize) {
        {
            let tx = self.conn.transaction().expect("transação");
            {
                let mut delete = tx
                    .prepare("DELETE FROM s WHERE rowid = ?1")
                    .expect("preparar");
                for (index, section) in sections.iter().enumerate() {
                    if section.file == file {
                        delete.execute([index as i64 + 1]).expect("apagar");
                    }
                }
            }
            tx.commit().expect("gravar");
        }
        self.insert(sections, |section| section.file == file);
    }

    fn search(&self, query: &str, kind: FtsQuery, title_weight: f64) -> Vec<usize> {
        let terms: Vec<String> = match self.kind.normalized {
            // As mesmas palavras que a busca do CLT compararia.
            Some(matching) => words(query, matching)
                .map(|word| format!("\"{word}\""))
                .collect(),
            None => query
                .split(|c: char| !c.is_alphanumeric())
                .filter(|word| word.chars().count() >= 2)
                .map(|word| match kind {
                    FtsQuery::Words => format!("\"{word}\""),
                    FtsQuery::Prefixes(keep) => {
                        let start: String = word.chars().take(keep).collect();
                        format!("\"{start}\"*")
                    }
                })
                .collect(),
        };
        if terms.is_empty() {
            return Vec::new();
        }
        let mut statement = self
            .conn
            .prepare_cached(
                "SELECT rowid FROM s WHERE s MATCH ?1 ORDER BY bm25(s, ?2, 1.0) LIMIT ?3",
            )
            .expect("preparar");
        let rows = statement
            .query_map(
                rusqlite::params![terms.join(" OR "), title_weight, DEPTH as i64],
                |row| row.get::<_, i64>(0),
            )
            .expect("consultar");
        // As linhas são numeradas a partir de 1. Um erro aqui é um erro do
        // benchmark, e não um resultado a menos.
        rows.map(|row| (row.expect("ler o resultado") - 1) as usize)
            .collect()
    }
}

// -- quanto texto é inserido ---------------------------------------------------------

fn inserted(corpus: &Corpus, matching: Matching) {
    println!();
    println!("## Texto inserido — corpo `{}`", corpus.name);
    println!();
    println!("| Estratégia | Quando | Bytes | ≈ tokens |");
    println!("|---|---|---|---|");
    let row = |label: &str, when: &str, bytes: u64| {
        println!("| {label} | {when} | {bytes} | {} |", tokens(bytes));
    };
    let notice = corpus.notice().len() as u64;
    let outline = corpus.outline().len() as u64;
    row("Tudo em cada prompt", "a cada prompt", corpus.bytes());
    row(
        "Aviso de onde a memória está",
        "uma vez por conversa",
        notice,
    );
    row(
        "Aviso + índice de títulos",
        "uma vez por conversa",
        notice + outline,
    );
    let index = Index::build(&corpus.sections, matching);
    for depth in [1usize, 3, 5] {
        let sizes: Vec<u64> = corpus
            .queries
            .iter()
            .map(|query| {
                index
                    .search(&query.text, depth)
                    .iter()
                    .map(|hit| corpus.inline(&corpus.sections[hit.section]).len() as u64)
                    .sum()
            })
            .collect();
        row(
            &format!("{depth} trecho(s) da busca, inteiros (média)"),
            "a cada prompt",
            mean(&sizes),
        );
        row(
            &format!("{depth} trecho(s) da busca, inteiros (maior)"),
            "a cada prompt",
            sizes.iter().copied().max().unwrap_or(0),
        );
    }
    for depth in [1usize, 3] {
        let sizes: Vec<u64> = corpus
            .queries
            .iter()
            .map(|query| {
                index
                    .search(&query.text, depth)
                    .iter()
                    .map(|hit| {
                        let section = &corpus.sections[hit.section];
                        notice::citation(
                            MEMORY_PLACE,
                            &corpus.documents[section.file].info.name,
                            (section.first_line, section.last_line),
                            section.title(),
                        )
                        .len() as u64
                            + 1
                    })
                    .sum()
            })
            .collect();
        row(
            &format!("{depth} referência(s) a trechos (média)"),
            "quando o usuário cita",
            mean(&sizes),
        );
    }
    let targets: Vec<u64> = corpus
        .queries
        .iter()
        .map(|query| corpus.sections[query.target].body.len() as u64)
        .collect();
    row(
        "O trecho certo, lido pelo agente (média)",
        "quando ele lê",
        mean(&targets),
    );
    let files: Vec<u64> = corpus
        .queries
        .iter()
        .map(|query| {
            corpus.documents[corpus.sections[query.target].file]
                .info
                .bytes
        })
        .collect();
    row(
        "O arquivo certo inteiro, lido pelo agente (média)",
        "quando ele lê",
        mean(&files),
    );
    println!();
    println!(
        "O aviso escreve a pasta como `{MEMORY_PLACE}` (o agente trabalha no diretório do \
         projeto) e só leva o nome dos arquivos iniciais; os trechos levam uma linha dizendo de \
         onde vieram."
    );
}

fn mean(values: &[u64]) -> u64 {
    if values.is_empty() {
        0
    } else {
        values.iter().sum::<u64>() / values.len() as u64
    }
}

// -- latência ----------------------------------------------------------------------------

struct Timing {
    median: Duration,
    /// Só com rodadas bastantes para um percentil 99 ser outra coisa que o
    /// maior valor.
    p99: Option<Duration>,
    max: Duration,
}

fn time(rounds: usize, mut work: impl FnMut()) -> Timing {
    // Uma rodada de aquecimento, fora da medição.
    work();
    let mut samples: Vec<Duration> = (0..rounds)
        .map(|_| {
            let started = Instant::now();
            work();
            started.elapsed()
        })
        .collect();
    samples.sort();
    Timing {
        median: samples[samples.len() / 2],
        p99: (rounds >= 200).then(|| samples[(samples.len() * 99 / 100).min(samples.len() - 1)]),
        max: samples[samples.len() - 1],
    }
}

fn micros(duration: Duration) -> String {
    let value = duration.as_secs_f64() * 1e6;
    if value >= 1000.0 {
        format!("{:.2} ms", value / 1000.0)
    } else {
        format!("{value:.1} µs")
    }
}

fn latency(corpus: &Corpus, matching: Matching) {
    println!();
    println!("## Latência — corpo `{}`", corpus.name);
    println!();
    println!("| Operação | Mediana | p99 | Maior | Rodadas |");
    println!("|---|---|---|---|---|");
    let row = |label: &str, rounds: usize, timing: Timing| {
        println!(
            "| {label} | {} | {} | {} | {rounds} |",
            micros(timing.median),
            timing.p99.map_or("—".to_string(), micros),
            micros(timing.max)
        );
    };
    let project = &corpus.project;
    let rounds = 200;
    row(
        "Abrir um agente: listar a pasta e montar o aviso",
        rounds,
        time(rounds, || {
            let listing = memory::list(project).expect("listar").expect("pasta");
            let text = notice::launch(MEMORY_PLACE, &memory::written(&listing));
            std::hint::black_box(text);
        }),
    );
    row(
        "Ler todos os arquivos do disco",
        rounds,
        time(rounds, || {
            let listing = memory::list(project).expect("listar").expect("pasta");
            std::hint::black_box(memory::read(&listing));
        }),
    );
    row(
        "Dividir em seções",
        rounds,
        time(rounds, || {
            std::hint::black_box(memory::sections(&corpus.documents));
        }),
    );
    row(
        "Montar o índice em processo",
        rounds,
        time(rounds, || {
            std::hint::black_box(Index::build(&corpus.sections, matching));
        }),
    );
    let index = Index::build(&corpus.sections, matching);
    let queries: Vec<&str> = corpus.queries.iter().map(|q| q.text.as_str()).collect();
    let mut next = 0;
    let searches = 2_000;
    row(
        "Uma busca no índice em processo",
        searches,
        time(searches, || {
            next = (next + 1) % queries.len();
            std::hint::black_box(index.search(queries[next], DEPTH));
        }),
    );
    row(
        "`/memory search` inteiro: ler, dividir, indexar e buscar",
        rounds,
        time(rounds, || {
            next = (next + 1) % queries.len();
            let listing = memory::list(project).expect("listar").expect("pasta");
            let (documents, _) = memory::read(&listing);
            let sections = memory::sections(&documents);
            let index = Index::build(&sections, matching);
            std::hint::black_box(index.search(queries[next], DEPTH));
        }),
    );

    // FTS5: o que um índice em disco custaria.
    let file = corpus.project.join("fts.db");
    let fresh = |path: &Path| {
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let _ = fs::remove_file(format!("{}{suffix}", path.display()));
        }
    };
    let prefixes = fts_query(matching);
    let few = 30;
    row(
        "FTS5: criar o índice em memória",
        few,
        time(few, || {
            let built = Fts::build(&corpus.sections, FtsPlace::Memory, FtsKind::STANDARD);
            std::hint::black_box(built.conn);
        }),
    );
    row(
        "FTS5: criar o índice em arquivo, como cache (sem diário, sem fsync)",
        few,
        time(few, || {
            fresh(&file);
            let place = FtsPlace::Cache(file.clone());
            std::hint::black_box(Fts::build(&corpus.sections, place, FtsKind::STANDARD).conn);
        }),
    );
    row(
        "FTS5: criar o índice em arquivo, com diário e fsync (o padrão do SQLite)",
        few,
        time(few, || {
            fresh(&file);
            let place = FtsPlace::Durable(file.clone());
            std::hint::black_box(Fts::build(&corpus.sections, place, FtsKind::STANDARD).conn);
        }),
    );
    // O tamanho do arquivo, com e sem o texto guardado.
    fresh(&file);
    drop(Fts::build(
        &corpus.sections,
        FtsPlace::Cache(file.clone()),
        FtsKind::INDEX_ONLY,
    ));
    let index_only = fs::metadata(&file).map_or(0, |found| found.len());
    fresh(&file);
    let mut fts = Fts::build(
        &corpus.sections,
        FtsPlace::Cache(file.clone()),
        FtsKind::STANDARD,
    );
    let size = fs::metadata(&file).map_or(0, |found| found.len());
    row(
        "FTS5: uma busca, com o índice em arquivo já aberto",
        searches,
        time(searches, || {
            next = (next + 1) % queries.len();
            std::hint::black_box(fts.search(queries[next], prefixes, 1.0));
        }),
    );
    row(
        "FTS5 em arquivo, nada mudou: conferir a pasta, abrir o índice e buscar",
        rounds,
        time(rounds, || {
            next = (next + 1) % queries.len();
            // O que diria se algum arquivo mudou: nomes, tamanhos e datas.
            std::hint::black_box(memory::list(project).expect("listar"));
            let opened = Fts::reopen(&FtsPlace::Cache(file.clone()), FtsKind::STANDARD);
            std::hint::black_box(opened.search(queries[next], prefixes, 1.0));
        }),
    );
    // O maior arquivo: o pior caso de uma atualização.
    let largest = corpus
        .documents
        .iter()
        .enumerate()
        .max_by_key(|(_, document)| document.info.bytes)
        .map_or(0, |(index, _)| index);
    row(
        "FTS5: atualizar o índice quando o maior arquivo muda (cache)",
        few,
        time(few, || fts.replace_file(&corpus.sections, largest)),
    );
    drop(fts);
    fresh(&file);
    let mut durable = Fts::build(
        &corpus.sections,
        FtsPlace::Durable(file.clone()),
        FtsKind::STANDARD,
    );
    row(
        "FTS5: atualizar o índice quando o maior arquivo muda (diário e fsync)",
        few,
        time(few, || durable.replace_file(&corpus.sections, largest)),
    );
    println!();
    println!(
        "Índice FTS5 em arquivo: {size} bytes com o texto guardado (o padrão) e {index_only} \
         bytes só com o índice (`content=''`), para {} bytes de texto. \"—\" no p99: são \
         poucas rodadas, e o percentil seria o maior valor.",
        corpus.bytes()
    );
}

// -- memória ------------------------------------------------------------------------------

/// Mede, sobre o projeto em `project`, o que o CLT faz com a memória
/// inteira: o aviso de abertura, `/memory` e `/memory search` — e a memória
/// residente de um processo próprio que lê, divide e indexa tudo.
fn measure_whole(project: &Path, matching: Matching, query: &str) {
    println!();
    println!("| Operação | Mediana | Maior | Rodadas |");
    println!("|---|---|---|---|");
    let rounds = 7;
    let row = |label: &str, mut work: Box<dyn FnMut() + '_>| {
        work();
        let mut samples: Vec<Duration> = (0..rounds)
            .map(|_| {
                let started = Instant::now();
                work();
                started.elapsed()
            })
            .collect();
        samples.sort();
        println!(
            "| {label} | {} | {} | {rounds} |",
            micros(samples[samples.len() / 2]),
            micros(samples[samples.len() - 1])
        );
    };
    row(
        "Abrir um agente: listar a pasta e montar o aviso",
        Box::new(|| {
            let listing = memory::list(project).expect("listar").expect("pasta");
            std::hint::black_box(notice::launch(MEMORY_PLACE, &memory::written(&listing)));
        }),
    );
    row(
        "`/memory`: ler tudo e contar as seções",
        Box::new(|| {
            let listing = memory::list(project).expect("listar").expect("pasta");
            let (documents, _) = memory::read(&listing);
            std::hint::black_box(memory::sections(&documents).len());
        }),
    );
    row(
        "`/memory search` inteiro: ler, dividir, indexar e buscar",
        Box::new(|| {
            let listing = memory::list(project).expect("listar").expect("pasta");
            let (documents, _) = memory::read(&listing);
            let sections = memory::sections(&documents);
            let index = Index::build(&sections, matching);
            std::hint::black_box(index.search(query, 8));
        }),
    );
    // Em um processo próprio, para a memória das rodadas acima não entrar.
    let output = Command::new(std::env::current_exe().expect("o próprio executável"))
        .env(CHILD_ENV, format!("{LIMIT}:{}", project.display()))
        .output()
        .expect("executar a medição de memória");
    assert!(output.status.success(), "a medição de memória falhou");
    let text = String::from_utf8_lossy(&output.stdout);
    let mut numbers = text
        .split_whitespace()
        .filter_map(|n| n.parse::<u64>().ok());
    let (before, after) = (
        numbers.next().expect("antes"),
        numbers.next().expect("depois"),
    );
    println!();
    println!(
        "Memória residente de um processo próprio: {before} kB antes e {after} kB com os \
         arquivos lidos, divididos em seções e indexados ({} kB a mais).",
        after.saturating_sub(before)
    );
}

/// Uma pasta de projeto com os arquivos de memória dados, para um cenário.
fn scenario_project(root: &Path, name: &str, files: &[String]) -> PathBuf {
    let project = root
        .join("target/tmp")
        .join(format!("bench-context-{name}-{:07}", std::process::id()));
    let folder = memory::folder(&project);
    fs::create_dir_all(&folder).expect("criar a pasta do benchmark");
    for (number, text) in files.iter().enumerate() {
        fs::write(folder.join(format!("arquivo-{number:02}.md")), text).expect("gravar");
    }
    project
}

/// O que há no projeto de um cenário: arquivos, bytes e seções.
fn scenario_size(project: &Path, files: usize) -> (u64, usize) {
    let listing = memory::list(project).expect("listar").expect("pasta");
    assert_eq!(listing.files.len(), files);
    assert!(listing.left_out.is_empty(), "{:?}", listing.left_out);
    let (documents, failed) = memory::read(&listing);
    assert_eq!(failed, 0);
    let bytes: u64 = documents.iter().map(|d| d.text.len() as u64).sum();
    (bytes, memory::sections(&documents).len())
}

/// O maior tamanho que o CLT aceita ler: o número máximo de arquivos, que
/// juntos somam o tamanho máximo da memória. O texto é o da memória
/// fictícia, repetido com os títulos numerados — não é um texto plausível,
/// é o teto.
fn at_the_limit(root: &Path, matching: Matching) {
    let source: String = listed(&root.join("benches/fixtures/context/memory"))
        .iter()
        .map(|path| fs::read_to_string(path).expect("ler o arquivo"))
        .collect::<Vec<_>>()
        .join("\n");
    let each = (memory::MAX_TOTAL_BYTES / memory::MAX_FILES as u64) as usize;
    assert!(each as u64 <= memory::MAX_FILE_BYTES);
    let files: Vec<String> = (0..memory::MAX_FILES)
        .map(|file| {
            let mut text = String::with_capacity(each);
            let mut copy = 0;
            'file: loop {
                for line in source.lines() {
                    let line = if line.starts_with('#') {
                        format!("{line} ({file}-{copy})\n")
                    } else {
                        format!("{line}\n")
                    };
                    if text.len() + line.len() > each {
                        break 'file;
                    }
                    text.push_str(&line);
                }
                copy += 1;
            }
            text
        })
        .collect();
    let project = scenario_project(root, "limite", &files);
    let (bytes, sections) = scenario_size(&project, files.len());

    println!();
    println!("## No tamanho máximo");
    println!();
    println!(
        "{} arquivos, {bytes} bytes ao todo (o máximo é {}; ≈ {} tokens), {sections} seções. É \
         o texto da memória fictícia repetido, com os títulos numerados.",
        memory::MAX_FILES,
        memory::MAX_TOTAL_BYTES,
        tokens(bytes),
    );
    measure_whole(&project, matching, "remarcar a consulta do paciente");
    // São megabytes: não ficam para trás.
    fs::remove_dir_all(&project).expect("apagar a pasta do benchmark");

    hostile_shapes(root, matching);
}

/// Palavras de três letras, todas diferentes, a partir de `from`: o texto
/// mais caro de indexar por byte que a busca aceita.
fn distinct_words(from: &mut usize, chars: usize) -> String {
    const LETTERS: &[u8] = b"bcdfghjklmnpqrtvwxyz";
    let mut text = String::with_capacity(chars);
    while text.len() + 3 <= chars {
        if !text.is_empty() {
            text.push(' ');
        }
        let mut n = *from;
        for _ in 0..3 {
            text.push(char::from(LETTERS[n % LETTERS.len()]));
            n /= LETTERS.len();
        }
        *from += 1;
    }
    text
}

/// Arquivos dentro dos limites, mas com a forma feita para custar o máximo:
/// o que um repositório clonado poderia trazer em `.clt/memory`.
fn hostile_shapes(root: &Path, matching: Matching) {
    let each = memory::MAX_FILE_BYTES as usize;
    let count = (memory::MAX_TOTAL_BYTES / memory::MAX_FILE_BYTES) as usize;
    let title = memory::section::MAX_TITLE_CHARS;

    // Um título do tamanho de meio arquivo, e depois seções de uma linha.
    let huge: Vec<String> = (0..count)
        .map(|_| {
            let mut text = format!("# {}\n", "t".repeat(each / 2));
            while text.len() + 5 <= each {
                text.push_str("##\nb\n");
            }
            text
        })
        .collect();
    // Seis níveis de títulos no tamanho máximo, de palavras todas
    // diferentes, e depois seções mínimas, cada uma com um título assim: o
    // caminho de cada seção tem seis títulos cheios.
    let mut word = 0;
    let deep: Vec<String> = (0..count)
        .map(|_| {
            let mut text = String::with_capacity(each);
            for level in 1..=5 {
                text.push_str(&"#".repeat(level));
                text.push(' ');
                text.push_str(&distinct_words(&mut word, title));
                text.push('\n');
            }
            loop {
                let section = format!("###### {}\nb\n", distinct_words(&mut word, title));
                if text.len() + section.len() > each {
                    break;
                }
                text.push_str(&section);
            }
            text
        })
        .collect();

    println!();
    println!("### Formas feitas para custar caro");
    println!();
    println!(
        "{count} arquivos de {each} bytes — o máximo de cada um, e juntos o máximo da memória. \
         Não são textos plausíveis: são o que um repositório clonado poderia trazer para \
         deixar o CLT lento. Os limites que valem aqui: títulos cortados em {title} \
         caracteres, no máximo {} seções na memória inteira e, na busca, no máximo {} \
         palavras de títulos por seção.",
        memory::section::MAX_SECTIONS,
        memory::search::MAX_TITLE_WORDS
    );
    for (name, what, files, query) in [
        (
            "hostil-titulo",
            "Um título de meio arquivo (262 144 letras) e, depois, seções de uma linha",
            huge,
            "tttt b",
        ),
        (
            "hostil-niveis",
            "Seis níveis de títulos no tamanho máximo, de palavras todas diferentes, em cada \
             seção",
            deep,
            "bcd fgh jkl",
        ),
    ] {
        let project = scenario_project(root, name, &files);
        let (bytes, sections) = scenario_size(&project, files.len());
        println!();
        println!("**{what}** — {bytes} bytes, {sections} seções.");
        measure_whole(&project, matching, query);
        fs::remove_dir_all(&project).expect("apagar a pasta do benchmark");
    }
}

fn resident_kb() -> u64 {
    fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            status
                .lines()
                .find_map(|line| line.strip_prefix("VmRSS:"))
                .and_then(|rest| rest.split_whitespace().next()?.parse().ok())
        })
        .unwrap_or(0)
}

/// Quantos índices ficam vivos ao mesmo tempo na medição de memória: um só
/// ocupa menos do que a medida distingue (páginas de 4 kB).
fn copies(corpus: &str) -> usize {
    if corpus == "exemplo" { 200 } else { 20 }
}

/// Em um processo próprio: quanto a memória residente cresce ao montar
/// várias cópias do índice.
fn child(scenario: &str) {
    let (name, what) = scenario.split_once(':').expect("corpo:índice");
    if name == LIMIT {
        // `what` é a pasta do projeto montado por `at_the_limit`.
        let before = resident_kb();
        let listing = memory::list(Path::new(what))
            .expect("listar")
            .expect("pasta");
        let (documents, _) = memory::read(&listing);
        let sections = memory::sections(&documents);
        let index = Index::build(&sections, Matching::DEFAULT);
        let after = resident_kb();
        std::hint::black_box((&documents, &sections, &index));
        println!("{before} {after}");
        return;
    }
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let name: &'static str = if name == "exemplo" { "exemplo" } else { "docs" };
    let corpus = Corpus::load(&root, name);
    let count = copies(name);
    let loaded = resident_kb();
    let built = match what {
        "bm25" => {
            let indexes: Vec<Index> = (0..count)
                .map(|_| Index::build(&corpus.sections, Matching::DEFAULT))
                .collect();
            let built = resident_kb();
            std::hint::black_box(&indexes);
            built
        }
        other => {
            let kind = if other == "fts5-indice" {
                FtsKind::INDEX_ONLY
            } else {
                FtsKind::STANDARD
            };
            let indexes: Vec<Fts> = (0..count)
                .map(|_| Fts::build(&corpus.sections, FtsPlace::Memory, kind))
                .collect();
            let built = resident_kb();
            std::hint::black_box(indexes.len());
            built
        }
    };
    println!("{loaded} {built}");
}

fn memory_use(corpus: &Corpus) {
    let count = copies(corpus.name);
    println!();
    println!("## Memória — corpo `{}`", corpus.name);
    println!();
    println!(
        "Memória residente de um processo próprio, antes e depois de montar {count} índices \
         que ficam vivos ao mesmo tempo; a última coluna é a diferença dividida por {count}."
    );
    println!();
    println!("| Índice | Antes (kB) | Depois (kB) | Por índice (kB) |");
    println!("|---|---|---|---|");
    let exe = std::env::current_exe().expect("o próprio executável");
    for (what, label) in [
        ("bm25", "BM25 em processo (só o índice)"),
        ("fts5-indice", "SQLite FTS5 em memória, só o índice"),
        ("fts5", "SQLite FTS5 em memória, com o texto guardado"),
    ] {
        let output = Command::new(&exe)
            .env(CHILD_ENV, format!("{}:{what}", corpus.name))
            .output()
            .expect("medir em outro processo");
        let text = String::from_utf8_lossy(&output.stdout);
        let numbers: Vec<i64> = text
            .split_whitespace()
            .filter_map(|word| word.parse().ok())
            .collect();
        match numbers[..] {
            [loaded, built] => {
                println!(
                    "| {label} | {loaded} | {built} | {:.1} |",
                    (built - loaded) as f64 / count as f64
                );
            }
            _ => println!("| {label} | N/D | N/D | N/D |"),
        }
    }
    let held: usize = corpus
        .sections
        .iter()
        .map(|section| section.body.len())
        .sum();
    println!();
    println!(
        "Texto do corpo: {} bytes. Para mostrar um resultado, a busca em processo precisa \
         também das seções na memória ({held} bytes de texto, fora os títulos) — elas não \
         entram na linha do BM25, como o texto não entra na do FTS5 \"só o índice\".",
        corpus.bytes()
    );
}

// -- continuidade (indicador indireto) -------------------------------------------------------

fn continuity(corpus: &Corpus, matching: Matching) {
    println!();
    println!(
        "## O trecho certo chega ao agente dentro do orçamento? — corpo `{}`",
        corpus.name
    );
    println!();
    println!(
        "Parcela das consultas em que o trecho rotulado é entregue gastando, por prompt, até o \
         orçamento (em tokens estimados). É um indicador indireto de continuidade: não mede a \
         resposta de nenhum agente."
    );
    println!();
    print!("| Estratégia |");
    for budget in BUDGETS {
        print!(" ≤ {budget} |");
    }
    println!();
    print!("|---|");
    for _ in BUDGETS {
        print!("---|");
    }
    println!();
    let index = Index::build(&corpus.sections, matching);
    // O que as referências a estas seções ocupam no prompt, e o que o
    // agente lê ao abrir os trechos citados.
    let cited = |ranked: &[usize]| -> u64 {
        ranked
            .iter()
            .map(|found| {
                let section = &corpus.sections[*found];
                notice::citation(
                    MEMORY_PLACE,
                    &corpus.documents[section.file].info.name,
                    (section.first_line, section.last_line),
                    section.title(),
                )
                .len() as u64
                    + 1
            })
            .sum()
    };
    let read = |ranked: &[usize]| -> u64 {
        ranked
            .iter()
            .map(|found| corpus.sections[*found].body.len() as u64)
            .sum()
    };
    type Cost<'a> = Box<dyn Fn(&Query) -> Option<u64> + 'a>;
    let strategies: Vec<(&str, Cost)> = vec![
        ("Tudo em cada prompt", Box::new(|_| Some(corpus.bytes()))),
        (
            "Trechos da busca, inteiros, até chegar ao certo (medido)",
            Box::new(|query| {
                let hits = index.search(&query.text, DEPTH);
                let ranked: Vec<usize> = hits.iter().map(|hit| hit.section).collect();
                let rank = rank_of(&corpus.sections, &ranked, query.target)?;
                Some(
                    ranked[..rank]
                        .iter()
                        .map(|found| corpus.inline(&corpus.sections[*found]).len() as u64)
                        .sum(),
                )
            }),
        ),
        (
            "Referência ao 1º resultado + o agente lê esse trecho (medido; vale quando o 1º é o \
             certo)",
            Box::new(|query| {
                let hits = index.search(&query.text, 1);
                let ranked: Vec<usize> = hits.iter().map(|hit| hit.section).collect();
                rank_of(&corpus.sections, &ranked, query.target)?;
                Some(cited(&ranked) + read(&ranked))
            }),
        ),
        (
            "Referências aos 3 primeiros + o agente lê os três trechos (medido)",
            Box::new(|query| {
                let hits = index.search(&query.text, 3);
                let ranked: Vec<usize> = hits.iter().map(|hit| hit.section).collect();
                rank_of(&corpus.sections, &ranked, query.target)?;
                Some(cited(&ranked) + read(&ranked))
            }),
        ),
        (
            "Aviso + o agente abre o arquivo certo (suposto: ele acerta o arquivo)",
            Box::new(|query| {
                Some(
                    corpus.documents[corpus.sections[query.target].file]
                        .info
                        .bytes,
                )
            }),
        ),
        (
            "Índice de títulos + o agente lê o trecho certo (suposto: ele acerta o trecho)",
            Box::new(|query| Some(corpus.sections[query.target].body.len() as u64)),
        ),
    ];
    for (label, cost) in &strategies {
        print!("| {label} |");
        for budget in BUDGETS {
            let within = corpus
                .queries
                .iter()
                .filter(|query| cost(query).is_some_and(|bytes| tokens(bytes) <= budget))
                .count();
            print!(
                " {:.0} % |",
                100.0 * within as f64 / corpus.queries.len().max(1) as f64
            );
        }
        println!();
    }
}
