//! Uma conversa de um prompt só com um agente de verdade, pela camada
//! `clt::acp::chat`: mostra os eventos como eles chegam. Serve para conferir
//! a camada contra os CLIs instalados; envia o prompt pela assinatura do
//! usuário, então é para prompts curtos.
//!
//! Uso: cargo run --example conversa -- <codex|claude|antigravity> <diretório> <prompt>
//!
//! Um pedido de aprovação é sempre recusado.

use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

use clt::acp::chat::{Choice, Command, Conversation, Event, Open};
use clt::acp::launch;
use clt::agents::Provider;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [provider, cwd, prompt] = args.as_slice() else {
        eprintln!("uso: conversa <codex|claude|antigravity> <diretório> <prompt>");
        std::process::exit(2);
    };
    let Some(provider) = Provider::from_key(provider) else {
        eprintln!("agente desconhecido: {provider}");
        std::process::exit(2);
    };
    let Some(found) = launch::detect(provider, std::env::var_os("PATH").as_deref()) else {
        eprintln!("não encontrado: {}", launch::install_hint(provider));
        std::process::exit(1);
    };
    let (sender, events) = mpsc::channel();
    let open = Open {
        cwd: PathBuf::from(cwd),
        resume: None,
    };
    let conversation = match Conversation::open(provider, &found, open, move |event| {
        let _ = sender.send(event);
    }) {
        Ok(conversation) => conversation,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    while let Ok(event) = events.recv_timeout(Duration::from_secs(180)) {
        match &event {
            // A lista de comandos internos é longa: só a contagem.
            Event::Commands(names) => println!("Commands({} comandos)", names.len()),
            other => println!("{other:?}"),
        }
        match event {
            Event::Ready { .. } => conversation.send(Command::Prompt(prompt.clone())),
            Event::Approval { id, .. } => conversation.send(Command::Answer {
                id,
                choice: Choice::Deny,
            }),
            Event::TurnEnded(_) | Event::Closed(_) => return,
            _ => {}
        }
    }
    eprintln!("sem resposta em 180 s");
    std::process::exit(1);
}
