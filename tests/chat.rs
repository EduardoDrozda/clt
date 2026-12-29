//! A conversa com um agente, nos dois protocolos, contra o agente fictício
//! do simulador (`clt sim acp`). Cada cenário roda igual pelo ACP e pelo
//! servidor do Codex: quem conversa não vê a diferença. Nenhum agente real
//! é aberto e nenhum prompt sai da máquina.

mod common;

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use clt::acp::Launch;
use clt::acp::chat::SettingKind;
use clt::acp::chat::{Choice, Command, Conversation, Detail, Event, Open, Sign, Stop, ToolStatus};
use clt::agents::Provider;

/// Os dois caminhos: ACP (como o Antigravity) e o servidor
/// do Codex, com a conversa que o fictício de cada um sabe retomar.
const BOTH: [(Provider, &str); 2] = [
    (Provider::Antigravity, "sessao-ficticia"),
    (Provider::Codex, "conversa-ficticia"),
];

struct Talk {
    conversation: Conversation,
    events: Receiver<Event>,
    seen: Vec<Event>,
}

fn launch(provider: Provider, extra: &[&str]) -> Launch {
    let mut launch = Launch::new(common::clt_bin());
    launch.args = vec!["sim".to_string(), "acp".to_string()];
    match provider {
        Provider::Codex => launch.args.push("--app-server".to_string()),
        Provider::Claude => launch.args.push("--claude".to_string()),
        Provider::Antigravity => {}
    }
    launch.args.extend(extra.iter().map(|arg| arg.to_string()));
    launch
}

fn open(provider: Provider, resume: Option<&str>, extra: &[&str]) -> Talk {
    let (sender, events) = mpsc::channel();
    let how = Open {
        cwd: PathBuf::from("/tmp"),
        resume: resume.map(str::to_string),
    };
    let conversation = Conversation::open(provider, &launch(provider, extra), how, move |event| {
        let _ = sender.send(event);
    })
    .expect("abrir a conversa");
    Talk {
        conversation,
        events,
        seen: Vec::new(),
    }
}

impl Talk {
    /// Espera até `wanted` chegar e devolve tudo o que veio desde a última
    /// espera, com ele no fim.
    fn until(&mut self, wanted: impl Fn(&Event) -> bool) -> Vec<Event> {
        let deadline = Instant::now() + common::TIMEOUT;
        let from = self.seen.len();
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.events.recv_timeout(left) {
                Ok(event) => {
                    let found = wanted(&event);
                    self.seen.push(event);
                    if found {
                        return self.seen[from..].to_vec();
                    }
                }
                Err(_) => panic!(
                    "o evento esperado não chegou; vieram: {:?}",
                    &self.seen[from..]
                ),
            }
        }
    }

    fn ready(&mut self) -> Vec<Event> {
        self.until(|event| matches!(event, Event::Ready { .. }))
    }

    fn turn_end(&mut self) -> Vec<Event> {
        self.until(|event| matches!(event, Event::TurnEnded(_)))
    }

    fn prompt(&self, text: &str) {
        self.conversation.send(Command::Prompt(text.to_string()));
    }

    /// Nada mais chega por um instante.
    fn quiet(&self) {
        let extra = self.events.recv_timeout(Duration::from_millis(150));
        assert!(extra.is_err(), "não se esperava mais nada: {extra:?}");
    }
}

#[test]
fn a_prompt_is_answered_in_pieces_and_the_turn_ends() {
    for (provider, session) in BOTH {
        let mut talk = open(provider, None, &[]);
        let opening = talk.ready();
        let ready = Event::Ready {
            session: session.to_string(),
            restored: false,
        };
        assert_eq!(opening.last(), Some(&ready), "{provider:?}");
        // Só o ACP anuncia comandos internos.
        let commands = opening.contains(&Event::Commands(vec!["status".to_string()]));
        assert_eq!(commands, provider != Provider::Codex);

        talk.prompt("oi");
        let turn = talk.turn_end();
        assert_eq!(
            turn,
            [
                Event::Thought("pensando".into()),
                Event::Message("po".into()),
                Event::Message("ng".into()),
                Event::Usage {
                    used: Some(1200),
                    window: Some(200_000)
                },
                Event::TurnEnded(Stop::Completed),
            ],
            "{provider:?}"
        );

        // A conversa segue: outro prompt, outro turno.
        talk.prompt("de novo");
        assert_eq!(
            talk.turn_end().last(),
            Some(&Event::TurnEnded(Stop::Completed))
        );
    }
}

#[test]
fn an_approval_is_asked_and_the_answer_decides() {
    for (provider, _) in BOTH {
        for (choice, status, said) in [
            (Choice::AllowOnce, ToolStatus::Done, "feito"),
            (Choice::AllowAlways, ToolStatus::Done, "feito"),
            (Choice::Deny, ToolStatus::Failed, "recusado"),
        ] {
            let mut talk = open(provider, None, &[]);
            talk.ready();
            talk.prompt("aprovar");
            let asked = talk.until(|event| matches!(event, Event::Approval { .. }));
            let [
                Event::Tool { id, title, .. },
                Event::Approval {
                    id: approval,
                    title: what,
                    choices,
                },
            ] = asked.as_slice()
            else {
                panic!("{provider:?}: {asked:?}");
            };
            assert_eq!((title.as_str(), what.as_str()), ("echo ok", "echo ok"));
            assert_eq!(
                choices,
                &[Choice::AllowOnce, Choice::AllowAlways, Choice::Deny]
            );
            // Enquanto ninguém responde, o agente espera.
            talk.quiet();

            talk.conversation.send(Command::Answer {
                id: *approval,
                choice,
            });
            let rest = talk.turn_end();
            assert_eq!(
                rest,
                [
                    Event::ToolUpdate {
                        id: id.clone(),
                        status: Some(status),
                        title: None,
                        // A saída do comando vem com o fim dele, sem a
                        // cerca de código em volta.
                        detail: (status == ToolStatus::Done)
                            .then(|| vec![Detail::Output("ok".into())]),
                    },
                    Event::Message(said.into()),
                    Event::TurnEnded(Stop::Completed),
                ],
                "{provider:?} {choice:?}"
            );
        }
    }
}

#[test]
fn an_edit_arrives_with_its_diff_whatever_the_protocol_calls_it() {
    let diff = || {
        vec![Detail::Diff {
            // Relativo ao diretório de trabalho da conversa.
            path: "nota.txt".into(),
            lines: vec![
                (Sign::Same, "um".into()),
                (Sign::Removed, "dois".into()),
                (Sign::Added, "três".into()),
            ],
        }]
    };
    let update = |id: &str, status, title: Option<&str>, detail| Event::ToolUpdate {
        id: id.into(),
        status,
        title: title.map(str::to_string),
        detail,
    };
    for (provider, _) in BOTH {
        let mut talk = open(provider, None, &[]);
        talk.ready();
        talk.prompt("editar");
        let mut turn = talk.turn_end();
        let expected = if provider == Provider::Codex {
            // O Codex manda o diff já pronto, com o item.
            vec![
                Event::Tool {
                    id: "edit-1".into(),
                    title: "alterar nota.txt".into(),
                    kind: "fileChange".into(),
                    status: ToolStatus::Running,
                    detail: diff(),
                },
                update("edit-1", Some(ToolStatus::Done), None, Some(diff())),
            ]
        } else {
            // No ACP o título e o diff chegam depois, em atualizações; o
            // diff sai dos textos de antes e de depois.
            vec![
                Event::Tool {
                    id: "ferramenta-2".into(),
                    title: "Preparing file…".into(),
                    kind: "edit".into(),
                    status: ToolStatus::Pending,
                    detail: Vec::new(),
                },
                update("ferramenta-2", None, Some("Write nota.txt"), None),
                update("ferramenta-2", None, None, Some(diff())),
                update("ferramenta-2", Some(ToolStatus::Done), None, None),
            ]
        };
        let rest = turn.split_off(expected.len());
        assert_eq!(turn, expected, "{provider:?}");
        assert_eq!(
            rest,
            [
                Event::Message("editado".into()),
                Event::TurnEnded(Stop::Completed)
            ]
        );
    }
}

#[test]
fn what_the_conversation_offers_is_chosen_and_reaches_the_agent() {
    let current = |events: &[Event]| -> Vec<(SettingKind, String)> {
        let settings = events.iter().rev().find_map(|event| match event {
            Event::Settings(settings) => Some(settings),
            _ => None,
        });
        let settings = settings.unwrap_or_else(|| panic!("sem ajustes: {events:?}"));
        settings
            .iter()
            .map(|setting| (setting.kind, setting.current.clone()))
            .collect()
    };
    let set = |talk: &Talk, id: &str, value: &str| {
        talk.conversation.send(Command::Set {
            id: id.into(),
            value: value.into(),
        });
    };
    use SettingKind::{Effort, Mode, Model};
    for (provider, _) in BOTH {
        let mut talk = open(provider, None, &[]);
        let opened = talk.ready();
        // Modelo, esforço e modo já vêm com a abertura.
        let (model, mode, told) = if provider == Provider::Codex {
            (
                "modelo-ficticio",
                "read-only",
                "model=modelo-b effort=low sandbox=workspaceWrite",
            )
        } else {
            ("modelo-a", "default", "modelo-b · low · plan")
        };
        assert_eq!(
            current(&opened),
            [
                (Model, model.into()),
                (Effort, "medium".into()),
                (Mode, mode.into())
            ],
            "{provider:?}"
        );

        set(&talk, "model", "modelo-b");
        set(&talk, "effort", "low");
        let wanted = if provider == Provider::Codex {
            "workspace-write"
        } else {
            "plan"
        };
        set(&talk, "mode", wanted);
        let changed = talk.until(|event| {
            matches!(event, Event::Settings(settings)
                if settings.iter().any(|setting| setting.kind == Mode && setting.current == wanted))
        });
        assert_eq!(
            current(&changed),
            [
                (Model, "modelo-b".into()),
                (Effort, "low".into()),
                (Mode, wanted.into())
            ],
            "{provider:?}"
        );

        // O agente trabalha com o que foi escolhido.
        talk.prompt("ajustes");
        let turn = talk.turn_end();
        assert!(
            turn.contains(&Event::Message(told.into())),
            "{provider:?}: {turn:?}"
        );

        // Uma escolha que não existe é recusada, e a conversa segue.
        set(&talk, "model", "nao-existe");
        let refused = talk.until(|event| matches!(event, Event::Rejected(_)));
        assert!(
            !refused
                .iter()
                .any(|event| matches!(event, Event::Settings(_)))
        );
        talk.prompt("ajustes");
        // O que valia continua valendo.
        assert!(talk.turn_end().contains(&Event::Message(told.into())));
    }
}

#[test]
fn a_turn_is_cancelled_while_the_agent_answers() {
    for (provider, _) in BOTH {
        let mut talk = open(provider, None, &[]);
        talk.ready();
        talk.prompt("demorar");
        talk.until(|event| event == &Event::Message("1\n".into()));
        // Um prompt no meio do turno não é enviado.
        talk.prompt("outro");
        talk.until(|event| event == &Event::Rejected("o agente ainda está respondendo".into()));

        talk.conversation.send(Command::Cancel);
        assert_eq!(
            talk.turn_end(),
            [Event::TurnEnded(Stop::Cancelled)],
            "{provider:?}"
        );

        // Depois do cancelamento a conversa continua valendo.
        talk.prompt("oi");
        assert_eq!(
            talk.turn_end().last(),
            Some(&Event::TurnEnded(Stop::Completed))
        );
    }
}

#[test]
fn cancelling_withdraws_a_pending_approval() {
    for (provider, _) in BOTH {
        let mut talk = open(provider, None, &[]);
        talk.ready();
        talk.prompt("aprovar");
        talk.until(|event| matches!(event, Event::Approval { .. }));
        talk.conversation.send(Command::Cancel);
        assert_eq!(
            talk.turn_end(),
            [
                Event::ApprovalWithdrawn { id: 1 },
                Event::TurnEnded(Stop::Cancelled)
            ],
            "{provider:?}"
        );
        // A resposta atrasada já não vale nada.
        talk.conversation.send(Command::Answer {
            id: 1,
            choice: Choice::AllowOnce,
        });
        talk.until(|event| {
            event == &Event::Rejected("esse pedido de aprovação já não vale".into())
        });
    }
}

#[test]
fn an_answer_the_agent_did_not_offer_is_not_sent() {
    for (provider, _) in BOTH {
        let mut talk = open(provider, None, &[]);
        talk.ready();
        talk.prompt("aprovar");
        talk.until(|event| matches!(event, Event::Approval { .. }));
        talk.conversation.send(Command::Answer {
            id: 1,
            choice: Choice::DenyAlways,
        });
        talk.until(|event| event == &Event::Rejected("o agente não ofereceu essa resposta".into()));
        // O pedido continua à espera de uma resposta que valha.
        talk.conversation.send(Command::Answer {
            id: 1,
            choice: Choice::Deny,
        });
        assert_eq!(
            talk.turn_end().last(),
            Some(&Event::TurnEnded(Stop::Completed))
        );
    }
}

#[test]
fn a_failed_turn_says_why_and_the_conversation_goes_on() {
    for (provider, _) in BOTH {
        let mut talk = open(provider, None, &[]);
        talk.ready();
        talk.prompt("falhar");
        assert_eq!(
            talk.turn_end(),
            [Event::TurnEnded(Stop::Failed("limite esgotado".into()))],
            "{provider:?}"
        );
        talk.prompt("oi");
        assert_eq!(
            talk.turn_end().last(),
            Some(&Event::TurnEnded(Stop::Completed))
        );
    }
}

#[test]
fn a_refusal_is_told_apart_from_a_finished_turn() {
    let mut talk = open(Provider::Antigravity, None, &[]);
    talk.ready();
    talk.prompt("recusar");
    assert_eq!(talk.turn_end(), [Event::TurnEnded(Stop::Refused)]);
}

#[test]
fn a_conversation_is_restored_with_its_history() {
    for (provider, session) in BOTH {
        let mut talk = open(provider, Some(session), &[]);
        let mut history = talk.ready();
        // Uma conversa retomada também diz o que oferece.
        let before = history.len();
        history.retain(|event| !matches!(event, Event::Settings(_)));
        assert_eq!(history.len(), before - 1, "{provider:?}");
        let mut expected = vec![Event::User("olá".into()), Event::Message("oi".into())];
        if provider == Provider::Codex {
            expected.push(Event::Tool {
                id: "c1".into(),
                title: "ls".into(),
                kind: "commandExecution".into(),
                status: ToolStatus::Done,
                detail: Vec::new(),
            });
        }
        expected.push(Event::Ready {
            session: session.to_string(),
            restored: true,
        });
        assert_eq!(history, expected, "{provider:?}");

        // E segue de onde parou.
        talk.prompt("oi");
        assert_eq!(
            talk.turn_end().last(),
            Some(&Event::TurnEnded(Stop::Completed))
        );
    }
}

#[test]
fn a_conversation_that_cannot_be_opened_closes_with_the_reason() {
    for (provider, _) in BOTH {
        let mut talk = open(provider, Some("nao-existe"), &[]);
        let closed = talk.until(|event| matches!(event, Event::Closed(_)));
        let [Event::Closed(why)] = closed.as_slice() else {
            panic!("{provider:?}: {closed:?}");
        };
        assert!(why.starts_with("abrir a conversa: "), "{why}");
        // Depois de fechada, nada mais é aceito nem sai.
        talk.prompt("oi");
        talk.quiet();
    }

    let mut other = open(Provider::Antigravity, None, &["--protocol", "7"]);
    let closed = other.until(|event| matches!(event, Event::Closed(_)));
    assert_eq!(
        closed,
        [Event::Closed(
            "o agente fala outra versão do protocolo (7)".into()
        )]
    );
}

#[test]
fn an_agent_that_exits_closes_the_conversation() {
    for (provider, _) in BOTH {
        let (sender, events) = mpsc::channel();
        let how = Open {
            cwd: PathBuf::from("/tmp"),
            resume: None,
        };
        let mut gone = Launch::new("/bin/sh");
        gone.args = vec!["-c".to_string(), "exit 0".to_string()];
        let conversation = Conversation::open(provider, &gone, how, move |event| {
            let _ = sender.send(event);
        })
        .expect("abrir");
        let event = events.recv_timeout(common::TIMEOUT).expect("um evento");
        assert!(matches!(event, Event::Closed(_)), "{event:?}");
        drop(conversation);
    }
}

#[test]
fn a_launch_with_a_billing_variable_never_starts() {
    let mut launch = launch(Provider::Antigravity, &[]);
    launch.env.push(("ANTHROPIC_API_KEY".into(), "x".into()));
    let how = Open {
        cwd: PathBuf::from("/tmp"),
        resume: None,
    };
    let refused = Conversation::open(Provider::Antigravity, &launch, how, |_| {});
    assert!(
        matches!(refused, Err(clt::acp::AcpError::Blocked(names)) if names == ["ANTHROPIC_API_KEY"])
    );
}

// -- o Claude Code pelo próprio `claude`, sem adaptador ---------------------------

fn setting_of(events: &[Event], kind: SettingKind) -> (String, Vec<String>) {
    let settings = events
        .iter()
        .rev()
        .find_map(|event| match event {
            Event::Settings(settings) => Some(settings),
            _ => None,
        })
        .expect("os ajustes");
    let setting = settings
        .iter()
        .find(|setting| setting.kind == kind)
        .unwrap_or_else(|| panic!("sem {kind:?}: {settings:?}"));
    let choices = setting.choices.iter().map(|(value, _)| value.clone());
    (setting.current.clone(), choices.collect())
}

#[test]
fn claude_opens_without_an_adapter_and_answers_in_pieces() {
    let mut talk = open(Provider::Claude, None, &[]);
    let opening = talk.ready();
    assert_eq!(
        opening.last(),
        Some(&Event::Ready {
            session: "sessao-claude".to_string(),
            restored: false
        })
    );
    assert!(opening.contains(&Event::Commands(vec!["status".to_string()])));
    assert_eq!(
        setting_of(&opening, SettingKind::Model),
        (
            "default".to_string(),
            vec!["default".into(), "modelo-b".into()]
        )
    );
    assert_eq!(setting_of(&opening, SettingKind::Effort).0, "medium");
    // Os modos que dispensam as confirmações não são oferecidos.
    assert_eq!(
        setting_of(&opening, SettingKind::Mode),
        (
            "default".to_string(),
            vec![
                "default".into(),
                "acceptEdits".into(),
                "plan".into(),
                "auto".into()
            ]
        )
    );

    talk.prompt("ping");
    let turn = talk.turn_end();
    assert_eq!(
        turn,
        [
            Event::Thought("pensando".into()),
            Event::Message("po".into()),
            Event::Message("ng".into()),
            // A mensagem inteira não repete o que veio em pedaços.
            Event::Usage {
                used: Some(1200),
                window: None
            },
            // A janela do modelo só chega com o fim do turno.
            Event::Usage {
                used: Some(1200),
                window: Some(200_000)
            },
            Event::TurnEnded(Stop::Completed),
        ]
    );
    talk.quiet();
}

#[test]
fn claude_asks_approval_and_the_answer_decides() {
    for (choice, said, status) in [
        (Choice::AllowOnce, "feito", ToolStatus::Done),
        (Choice::AllowAlways, "feito", ToolStatus::Done),
        (Choice::Deny, "recusado", ToolStatus::Failed),
    ] {
        let mut talk = open(Provider::Claude, None, &[]);
        talk.ready();
        talk.prompt("aprovar");
        let asked = talk.until(|event| matches!(event, Event::Approval { .. }));
        assert!(
            matches!(&asked[0], Event::Tool { title, kind, status: ToolStatus::Running, .. }
                if title == "echo ok" && kind == "execute"),
            "{asked:?}"
        );
        let Some(Event::Approval { id, title, choices }) = asked.last() else {
            panic!("{asked:?}");
        };
        assert_eq!(title, "echo ok");
        assert_eq!(
            choices,
            &[Choice::AllowOnce, Choice::AllowAlways, Choice::Deny]
        );
        talk.conversation.send(Command::Answer { id: *id, choice });
        let rest = talk.turn_end();
        assert!(
            matches!(&rest[0], Event::ToolUpdate { status: Some(found), .. } if *found == status),
            "{choice:?}: {rest:?}"
        );
        assert!(rest.contains(&Event::Message(said.into())), "{rest:?}");
        assert_eq!(rest.last(), Some(&Event::TurnEnded(Stop::Completed)));
    }
}

#[test]
fn claude_shows_an_edit_as_a_diff_and_keeps_it_when_the_tool_ends() {
    let mut talk = open(Provider::Claude, None, &[]);
    talk.ready();
    talk.prompt("editar");
    let turn = talk.turn_end();
    let Some(Event::Tool {
        title,
        kind,
        detail,
        ..
    }) = turn.first()
    else {
        panic!("{turn:?}");
    };
    assert_eq!((title.as_str(), kind.as_str()), ("Editar nota.txt", "edit"));
    assert_eq!(
        detail,
        &[Detail::Diff {
            path: "nota.txt".into(),
            lines: vec![
                (Sign::Same, "um".into()),
                (Sign::Removed, "dois".into()),
                (Sign::Added, "três".into()),
            ]
        }]
    );
    assert!(
        matches!(
            &turn[2],
            Event::ToolUpdate {
                status: Some(ToolStatus::Done),
                detail: None,
                ..
            }
        ),
        "{turn:?}"
    );
}

#[test]
fn claude_changes_model_effort_and_mode_by_request() {
    let mut talk = open(Provider::Claude, None, &[]);
    talk.ready();
    let set = |talk: &mut Talk, id: &str, value: &str| {
        talk.conversation.send(Command::Set {
            id: id.to_string(),
            value: value.to_string(),
        });
        talk.until(|event| matches!(event, Event::Settings(_) | Event::Rejected(_)))
    };
    // O modelo novo não tem o esforço que valia: o agente diz o que passou
    // a valer, e as escolhas de esforço são as dele.
    let after = set(&mut talk, "effort", "high");
    assert_eq!(setting_of(&after, SettingKind::Effort).0, "high");
    let after = set(&mut talk, "model", "modelo-b");
    assert_eq!(setting_of(&after, SettingKind::Model).0, "modelo-b");
    assert_eq!(
        setting_of(&after, SettingKind::Effort),
        ("low".to_string(), vec!["low".into(), "medium".into()])
    );
    let after = set(&mut talk, "mode", "plan");
    assert_eq!(setting_of(&after, SettingKind::Mode).0, "plan");
    // O que não é oferecido não chega ao agente.
    for (id, value) in [
        ("mode", "bypassPermissions"),
        ("effort", "high"),
        ("model", "outro"),
    ] {
        let refused = set(&mut talk, id, value);
        assert_eq!(
            refused.last(),
            Some(&Event::Rejected(format!(
                "o Claude Code não oferece {value} aqui"
            )))
        );
    }
    talk.prompt("ajustes");
    let turn = talk.turn_end();
    assert_eq!(turn[0], Event::Message("modelo-b · low · plan".into()));
}

#[test]
fn claude_is_interrupted_and_a_failed_turn_says_why() {
    let mut talk = open(Provider::Claude, None, &[]);
    talk.ready();
    talk.prompt("demorar");
    talk.until(|event| matches!(event, Event::Message(_)));
    talk.conversation.send(Command::Cancel);
    assert_eq!(
        talk.turn_end().last(),
        Some(&Event::TurnEnded(Stop::Cancelled))
    );
    talk.prompt("falhar");
    assert_eq!(
        talk.turn_end().last(),
        Some(&Event::TurnEnded(Stop::Failed("limite esgotado".into())))
    );
    // A conversa continua.
    talk.prompt("ping");
    assert_eq!(
        talk.turn_end().last(),
        Some(&Event::TurnEnded(Stop::Completed))
    );
}

#[test]
fn claude_without_a_subscription_login_never_gets_a_prompt() {
    let mut talk = open(Provider::Claude, None, &["--api-key"]);
    let events = talk.until(|event| matches!(event, Event::Closed(_)));
    let Some(Event::Closed(why)) = events.last() else {
        panic!("{events:?}");
    };
    assert!(why.contains("não está usando uma assinatura"), "{why}");
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, Event::Ready { .. }))
    );
}

#[test]
fn claude_resumes_a_conversation_by_the_command_line() {
    let mut talk = open(Provider::Claude, Some("sessao-claude"), &[]);
    let opening = talk.ready();
    assert_eq!(
        opening.last(),
        Some(&Event::Ready {
            session: "sessao-claude".to_string(),
            restored: true
        })
    );
}
