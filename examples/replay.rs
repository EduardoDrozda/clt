//! Reproduz uma gravação bruta de PTY no emulador do CLT e imprime a tela
//! resultante. Serve para investigar diferenças de renderização sem precisar
//! executar o programa original de novo.
//!
//! Gravação: `CLT_PTY_DUMP=<dir> clt …` cria `<dir>/pty-<id>.raw`.
//! Uso: `cargo run --example replay -- <arquivo> <colunas> <linhas>`

use std::process::ExitCode;
use std::sync::Arc;

use clt::terminal::{Emulator, EmulatorHost, Palette, Snapshot, TermSize};

/// As respostas a consultas não têm para onde ir em uma reprodução.
struct Discard;

impl EmulatorHost for Discard {
    fn pty_write(&self, _: Vec<u8>) {}
    fn title_changed(&self, _: Option<String>) {}
    fn bell(&self) {}
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(path), Some(cols), Some(rows)) = (
        args.first(),
        args.get(1).and_then(|v| v.parse().ok()),
        args.get(2).and_then(|v| v.parse().ok()),
    ) else {
        eprintln!("uso: replay <arquivo> <colunas> <linhas>");
        return ExitCode::FAILURE;
    };
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("replay: {path}: {error}");
            return ExitCode::FAILURE;
        }
    };

    let mut emulator = Emulator::new(
        TermSize::new(cols, rows),
        0,
        Arc::new(Palette::default()),
        Box::new(Discard),
    );
    emulator.advance(&bytes);
    let mut snapshot = Snapshot::default();
    emulator.snapshot(&mut snapshot);
    for row in 0..snapshot.rows {
        println!("{}", snapshot.row_text(row).trim_end());
    }
    ExitCode::SUCCESS
}
