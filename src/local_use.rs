//! Uso local de CPU e memória da árvore de processos de um terminal.
//!
//! É medido nesta máquina, lendo `/proc`: não vem do provedor e não diz nada
//! sobre tokens, limites ou cobrança. Vale para o processo aberto na aba e
//! os descendentes dele que ainda existem; um processo que se desligou da
//! árvore (um servidor em segundo plano, por exemplo) fica de fora.

use std::collections::HashMap;
use std::fs;

/// O que a árvore de processos de um terminal usa agora.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalUse {
    /// Processos vivos na árvore, com a raiz.
    pub processes: usize,
    /// Memória residente somada. Páginas compartilhadas entre processos
    /// contam uma vez para cada um.
    pub rss_bytes: u64,
    /// Tempo de processador gasto desde o início, com o dos descendentes
    /// que já terminaram e foram colhidos.
    pub cpu_millis: u64,
}

/// Uma linha de `/proc/<pid>/stat`, com o que interessa.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stat {
    pid: u32,
    parent: u32,
    /// Tempo de processador, em tiques do relógio do sistema.
    ticks: u64,
    rss_pages: u64,
}

/// Mede a árvore de processos de raiz `root`. `None`: o processo não existe
/// mais, ou o sistema não expõe `/proc`.
pub fn tree_use(root: u32) -> Option<LocalUse> {
    let stats: Vec<Stat> = fs::read_dir("/proc")
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().to_str()?.parse::<u32>().ok())
        // O nome do programa pode não ser UTF-8; os números são sempre.
        .filter_map(|pid| fs::read(format!("/proc/{pid}/stat")).ok())
        .filter_map(|bytes| parse_stat(&String::from_utf8_lossy(&bytes)))
        .collect();
    let ticks_per_second = rustix::param::clock_ticks_per_second().max(1);
    let page = rustix::param::page_size() as u64;
    sum_tree(&stats, root).map(|(processes, ticks, pages)| LocalUse {
        processes,
        rss_bytes: pages.saturating_mul(page),
        cpu_millis: ticks.saturating_mul(1000) / ticks_per_second,
    })
}

/// Quando o processo `pid` começou, em tiques desde a partida do sistema.
/// Com o número do processo, identifica uma execução dele mesmo que o
/// número venha a ser reaproveitado. `None`: o processo não existe.
pub fn process_start(pid: u32) -> Option<u64> {
    let bytes = fs::read(format!("/proc/{pid}/stat")).ok()?;
    start_field(&String::from_utf8_lossy(&bytes))
}

/// O campo `starttime` de uma linha de `/proc/<pid>/stat` (o 22º; o 20º
/// depois do nome do programa).
fn start_field(text: &str) -> Option<u64> {
    let rest = text.get(text.rfind(')')? + 1..)?;
    rest.split_whitespace().nth(19)?.parse().ok()
}

/// Soma a raiz e os descendentes dela: (processos, tiques, páginas).
fn sum_tree(stats: &[Stat], root: u32) -> Option<(usize, u64, u64)> {
    let by_pid: HashMap<u32, &Stat> = stats.iter().map(|stat| (stat.pid, stat)).collect();
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for stat in stats {
        children.entry(stat.parent).or_default().push(stat.pid);
    }
    by_pid.get(&root)?;
    let (mut processes, mut ticks, mut pages) = (0usize, 0u64, 0u64);
    let mut pending = vec![root];
    let mut seen = std::collections::HashSet::new();
    while let Some(pid) = pending.pop() {
        // Um número de processo reaproveitado no meio da leitura não pode
        // fazer a árvore dar voltas.
        if !seen.insert(pid) {
            continue;
        }
        let Some(stat) = by_pid.get(&pid) else {
            continue;
        };
        processes += 1;
        ticks = ticks.saturating_add(stat.ticks);
        pages = pages.saturating_add(stat.rss_pages);
        pending.extend(children.get(&pid).into_iter().flatten().copied());
    }
    Some((processes, ticks, pages))
}

/// Lê uma linha de `/proc/<pid>/stat`. O nome do programa vem entre
/// parênteses e pode conter espaços e parênteses: os campos são contados a
/// partir do último `)`.
fn parse_stat(text: &str) -> Option<Stat> {
    let pid = text.split_once(' ')?.0.parse().ok()?;
    let rest = text.get(text.rfind(')')? + 1..)?;
    let fields: Vec<&str> = rest.split_whitespace().collect();
    // Depois do nome: estado (0), pai (1), …, utime (11), stime (12),
    // cutime (13), cstime (14), …, rss em páginas (21).
    let number = |index: usize| fields.get(index)?.parse::<u64>().ok();
    let waited = |index: usize| {
        fields
            .get(index)?
            .parse::<i64>()
            .ok()
            .map(|n| n.max(0) as u64)
    };
    Some(Stat {
        pid,
        parent: fields.get(1)?.parse().ok()?,
        ticks: [number(11)?, number(12)?, waited(13)?, waited(14)?]
            .iter()
            .fold(0u64, |all, more| all.saturating_add(*more)),
        rss_pages: fields.get(21)?.parse::<i64>().ok()?.max(0) as u64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINE: &str = "4242 (um (programa) x) S 100 4242 4242 34816 4242 4194304 1500 300 2 1 \
                        70 30 5 -1 20 0 3 0 123456 22222222 250 18446744073709551615 1 1 0 0 0 0";

    #[test]
    fn a_stat_line_is_read_even_with_a_tricky_program_name() {
        let stat = parse_stat(LINE).expect("linha válida");
        assert_eq!(stat.pid, 4242);
        assert_eq!(stat.parent, 100);
        // utime 70 + stime 30 + cutime 5; um cstime negativo não desconta.
        assert_eq!(stat.ticks, 105);
        assert_eq!(stat.rss_pages, 250);
        // Um nome que não é UTF-8 chega com os bytes trocados, e os
        // números continuam no lugar.
        let mut bytes = LINE.as_bytes().to_vec();
        bytes.splice(6..8, [0xff, 0xfe, b')', b'(']);
        assert_eq!(parse_stat(&String::from_utf8_lossy(&bytes)), Some(stat));
        // Números enormes não estouram a soma.
        let huge = LINE.replace(" 70 30 ", " 18446744073709551615 18446744073709551615 ");
        assert_eq!(parse_stat(&huge).map(|stat| stat.ticks), Some(u64::MAX));
        assert_eq!(parse_stat(""), None);
        assert_eq!(parse_stat("1 (init) S 0"), None);
        assert_eq!(parse_stat("x (y) S 1 1"), None);
    }

    #[test]
    fn the_tree_is_the_root_and_its_live_descendants() {
        let stat = |pid, parent, ticks, rss_pages| Stat {
            pid,
            parent,
            ticks,
            rss_pages,
        };
        let stats = [
            stat(1, 0, 1000, 1000),
            stat(10, 1, 5, 100),
            stat(11, 10, 7, 20),
            stat(12, 11, 1, 3),
            // Outra árvore.
            stat(20, 1, 900, 900),
            stat(21, 20, 900, 900),
        ];
        assert_eq!(sum_tree(&stats, 10), Some((3, 13, 123)));
        assert_eq!(sum_tree(&stats, 12), Some((1, 1, 3)));
        assert_eq!(sum_tree(&stats, 99), None);
        // Uma volta na árvore não prende a soma.
        let looped = [stat(5, 6, 1, 1), stat(6, 5, 1, 1)];
        assert_eq!(sum_tree(&looped, 5), Some((2, 2, 2)));
    }

    #[test]
    fn this_process_and_a_child_are_measured() {
        let own = tree_use(std::process::id()).expect("o próprio processo");
        assert!(own.processes >= 1);
        assert!(own.rss_bytes > 0);

        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .expect("abrir um filho");
        let with_child = tree_use(std::process::id()).expect("o próprio processo");
        let alone = tree_use(child.id()).expect("o filho");
        child.kill().expect("encerrar o filho");
        child.wait().expect("colher o filho");
        assert!(with_child.processes >= 2, "{with_child:?}");
        assert_eq!(alone.processes, 1);
        assert_eq!(
            tree_use(child.id()),
            None,
            "um processo que acabou não tem uso"
        );
    }
    #[test]
    fn the_start_of_a_process_identifies_it() {
        assert_eq!(start_field(LINE), Some(123_456));
        assert_eq!(start_field("sem parênteses"), None);
        assert_eq!(start_field("1 (x) S 1 2"), None);
        // Este processo existe e começou em algum momento; um número que
        // não é de processo nenhum não tem começo.
        let me = std::process::id();
        let start = process_start(me).expect("o próprio processo");
        assert_eq!(process_start(me), Some(start));
        assert_eq!(process_start(u32::MAX), None);
    }
}
