//! Uma conversa de um prompt só com um agente de verdade, pela camada
//! `clt::acp::chat`: mostra os eventos como eles chegam. Serve para conferir
//! a camada contra os CLIs instalados; envia o prompt pela assinatura do
//! usuário, então é para prompts curtos.
//!
//! Uso: cargo run --example conversa -- <codex|claude|antigravity> <diretório> <prompt> [ajuste=valor ...]
//!
//! Um pedido de aprovação é recusado, a menos que `CLT_CONVERSA_PERMITIR`
//! esteja definida (para pastas de teste). Com o prompt vazio (`""`), só
//! abre a conversa e mostra o que ela oferece, sem enviar nada. Cada
//! `ajuste=valor` (por exemplo `model=...`) é pedido antes do prompt.

use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

use clt::acp::chat::{Choice, Command, Conversation, Event, Open};
use clt::acp::launch;
use clt::agents::Provider;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [provider, cwd, prompt, wanted @ ..] = args.as_slice() else {
        eprintln!(
            "uso: conversa <codex|claude|antigravity> <diretório> <prompt> [ajuste=valor ...]"
        );
        std::process::exit(2);
    };
    let Some(provider) = Provider::from_key(provider) else {
        eprintln!("agente desconhecido: {provider}");
        std::process::exit(2);
    };
    let Some(found) = launch::chat(provider, std::env::var_os("PATH").as_deref()) else {
        eprintln!("não encontrado: {}", launch::chat_hint(provider));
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
            Event::Settings(settings) => {
                for setting in settings {
                    let values: Vec<&str> = setting
                        .choices
                        .iter()
                        .map(|(value, _)| value.as_str())
                        .collect();
                    println!(
                        "Setting {:?} {} = {} [{}]",
                        setting.kind,
                        setting.id,
                        setting.current,
                        values.join(", ")
                    );
                }
            }
            Event::Ready { restored, .. } => println!("Ready (restored: {restored})"),
            other => println!("{other:?}"),
        }
        match event {
            Event::Ready { .. } if prompt.is_empty() => return,
            Event::Ready { .. } => {
                for (id, value) in wanted.iter().filter_map(|pair| pair.split_once('=')) {
                    conversation.send(Command::Set {
                        id: id.to_string(),
                        value: value.to_string(),
                    });
                }
                conversation.send(Command::Prompt(prompt.as_str().into()));
            }
            Event::Approval { id, .. } => conversation.send(Command::Answer {
                id,
                // Só numa pasta de teste: `CLT_CONVERSA_PERMITIR=1` permite uma vez.
                choice: if std::env::var_os("CLT_CONVERSA_PERMITIR").is_some() {
                    Choice::AllowOnce
                } else {
                    Choice::Deny
                },
            }),
            Event::TurnEnded(_) | Event::Closed(_) => return,
            _ => {}
        }
    }
    eprintln!("sem resposta em 180 s");
    std::process::exit(1);
}
