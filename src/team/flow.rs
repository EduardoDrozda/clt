//! O trabalho em equipe de um chat: do pedido refinado no chat principal ao
//! resultado, passando por quem lidera.
//!
//! ```text
//! chat principal ──(o usuário confirma)──▶ quem lidera ──▶ Backend, QA, …
//!       ▲                                   ▲   │              │
//!       └──────────── avisos ───────────────┴───┘◀─ resultados ┘
//! ```
//!
//! Os agentes não falam entre si. O que um quer mandar vai em um **bloco** no
//! fim da resposta dele ([`blocks`]), e quem entrega é o CLT, como um prompt,
//! quando o outro está em repouso. Só os blocos do chat principal e de quem
//! lidera valem: os demais só respondem.
//!
//! Nada anda sozinho sem fim: cada role recebe no máximo [`MAX_GIVEN`] tarefas
//! desde a última palavra do usuário, e qualquer coisa fora do comum (um
//! turno que falha ou é interrompido, uma aba fechada) põe a equipe em pausa.
//!
//! Aqui só há estado e regras; abrir abas e enviar prompts é da aplicação.

use serde_json::{Value, json};

use super::members::Members;
use super::run::AgentRef;
use crate::roles::same_name;
use crate::{tr, trf};

/// Tarefas que uma role recebe sem o usuário dizer nada: a primeira e três
/// correções.
pub const MAX_GIVEN: u32 = 4;
/// Quanto da resposta de um agente segue para outro.
const MAX_ANSWER_CHARS: usize = 12_000;
/// Quanto da resposta de quem lidera vira aviso, quando ela não escreveu um.
const MAX_FALLBACK_CHARS: usize = 1_500;

/// O que um agente pede ao CLT no fim da resposta.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    /// O chat principal: o pedido está pronto para a equipe.
    Start(String),
    /// Quem lidera: uma tarefa para uma role.
    Task { role: String, text: String },
    /// Quem lidera: um recado para o usuário.
    User(String),
    /// Quem lidera: o trabalho terminou.
    Done(String),
}

/// Uma resposta separada em blocos, o que havia fora deles e o que não deu
/// para entender.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Answer {
    pub blocks: Vec<Block>,
    pub rest: String,
    pub problems: Vec<String>,
}

/// Uma linha que abre ou fecha um bloco de código: quantas crases e o que vem
/// depois delas.
fn fence(line: &str) -> Option<(usize, &str)> {
    let line = line.trim();
    let ticks = line.chars().take_while(|c| *c == '`').count();
    (ticks >= 3).then(|| (ticks, line[ticks..].trim()))
}

/// Um trecho de uma resposta: texto comum ou um bloco, como foi escrito.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Piece {
    Text(String),
    Block { what: String, text: String },
}

/// Separa uma resposta em trechos. Um bloco é um trecho de código com
/// ` ```clt <o quê>`; dentro dele pode haver outros trechos de código. Um
/// bloco dentro de um trecho de código comum é só texto.
pub fn pieces(text: &str) -> Vec<Piece> {
    let mut pieces = Vec::new();
    let mut plain = String::new();
    let mut lines = text.lines();
    let mut outside: Option<usize> = None;
    while let Some(line) = lines.next() {
        let opened = fence(line);
        if let (None, Some((ticks, info))) = (outside, opened)
            && let Some(what) = info
                .strip_prefix("clt")
                .filter(|rest| rest.is_empty() || rest.starts_with(' '))
        {
            if !plain.trim().is_empty() {
                pieces.push(Piece::Text(std::mem::take(&mut plain)));
            }
            plain.clear();
            pieces.push(Piece::Block {
                what: what.trim().to_string(),
                text: body(&mut lines, ticks),
            });
            continue;
        }
        if let Some((ticks, info)) = opened {
            outside = match outside {
                None => Some(ticks),
                Some(open) if ticks >= open && info.is_empty() => None,
                open => open,
            };
        }
        plain.push_str(line);
        plain.push('\n');
    }
    if !plain.trim().is_empty() {
        pieces.push(Piece::Text(plain));
    }
    pieces
}

/// Os blocos de uma resposta, o que havia fora deles e o que não se entende.
pub fn blocks(text: &str) -> Answer {
    let mut answer = Answer::default();
    for piece in pieces(text) {
        match piece {
            Piece::Text(text) => answer.rest.push_str(&text),
            Piece::Block { what, text } => match block(&what, text) {
                Ok(block) => answer.blocks.push(block),
                Err(problem) => answer.problems.push(problem),
            },
        }
    }
    answer.rest = answer.rest.trim().to_string();
    answer
}

/// Para quem vai um bloco, para a tela: `task Backend` é "Backend".
pub fn addressee(what: &str) -> String {
    match what.split_once(' ') {
        Some(("task", role)) => role.trim().to_string(),
        _ => match what {
            "start" => tr!("team", "equipe").to_string(),
            "user" => tr!("you", "você").to_string(),
            "done" => tr!("you · finished", "você · terminou").to_string(),
            other => other.to_string(),
        },
    }
}

/// O que há até o fim do bloco aberto com `ticks` crases (ou até o fim da
/// resposta, se ele não foi fechado).
fn body(lines: &mut std::str::Lines<'_>, ticks: usize) -> String {
    let mut body = Vec::new();
    let mut inner: Option<usize> = None;
    for line in lines.by_ref() {
        if let Some((found, info)) = fence(line) {
            match inner {
                Some(open) if found >= open && info.is_empty() => inner = None,
                Some(_) => {}
                None if info.is_empty() && found >= ticks => break,
                None => inner = Some(found),
            }
        }
        body.push(line);
    }
    body.join("\n").trim().to_string()
}

fn block(what: &str, text: String) -> Result<Block, String> {
    let (verb, rest) = what.split_once(' ').unwrap_or((what, ""));
    if text.is_empty() {
        return Err(trf!(
            "the block \"clt {what}\" is empty",
            "o bloco \"clt {what}\" está vazio"
        ));
    }
    match (verb, rest.trim()) {
        ("start", "") => Ok(Block::Start(text)),
        ("user", "") => Ok(Block::User(text)),
        ("done", "") => Ok(Block::Done(text)),
        ("task", role) if !role.is_empty() => Ok(Block::Task {
            role: role.trim_matches(['<', '>', '"']).trim().to_string(),
            text,
        }),
        _ => Err(trf!(
            "\"clt {what}\" is not a known block",
            "\"clt {what}\" não é um bloco conhecido"
        )),
    }
}

/// Alguém da equipe neste chat: a aba e o trabalho.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Seat {
    pub role: String,
    pub tab: Option<AgentRef>,
    /// A conversa dela já sabe como a equipe trabalha.
    pub told: bool,
    /// O que recebeu e ainda não terminou.
    pub task: Option<String>,
    /// O que espera a vez de ser entregue.
    pub inbox: Vec<String>,
    /// Tarefas recebidas desde a última palavra do usuário.
    pub given: u32,
    /// Há um turno dela em andamento.
    pub running: bool,
    /// O que o usuário disse direto a ela, no turno em andamento.
    pub said: Option<String>,
}

impl Seat {
    fn has_work(&self) -> bool {
        self.task.is_some() || !self.inbox.is_empty()
    }
}

/// O resultado de uma tarefa, à espera dos demais.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub role: String,
    pub said: Option<String>,
    pub text: String,
}

/// Como um turno terminou.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TurnEnd {
    Completed,
    /// Interrompido ou encerrado pelo usuário.
    Stopped,
    Failed(String),
}

/// O que o usuário deve saber.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Quem lidera fala com o usuário: vai para o chat principal.
    Post { from: String, text: String },
    /// A equipe parou, e por quê: vai para o chat principal.
    Halted(String),
    /// A equipe parou porque o usuário quis: basta um aviso.
    Paused,
}

/// Uma entrega a fazer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Delivery {
    pub role: String,
    /// De quem é, para a tela.
    pub from: String,
    pub text: String,
}

/// O trabalho em equipe de um chat.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Flow {
    /// O usuário desligou a equipe neste chat.
    pub off: bool,
    /// O chat principal: a primeira conversa em que o usuário escreveu.
    pub front: Option<AgentRef>,
    /// Ele já sabe que há uma equipe.
    pub front_told: bool,
    /// O pedido pronto, à espera da confirmação.
    pub brief: Option<String>,
    /// O último pedido confirmado.
    pub goal: Option<String>,
    pub seats: Vec<Seat>,
    pub results: Vec<Outcome>,
    /// Recados que o chat principal ainda não recebeu.
    pub heard: Vec<String>,
    pub paused: bool,
    /// Quem lidera deve ao usuário uma palavra sobre uma conversa direta.
    owed: bool,
}

impl Flow {
    pub fn seat(&self, role: &str) -> Option<&Seat> {
        self.seats.iter().find(|seat| same_name(&seat.role, role))
    }

    pub fn seat_at(&self, tab: AgentRef) -> Option<&Seat> {
        self.seats.iter().find(|seat| seat.tab == Some(tab))
    }

    pub fn seat_at_mut(&mut self, tab: AgentRef) -> Option<&mut Seat> {
        self.seats.iter_mut().find(|seat| seat.tab == Some(tab))
    }

    fn seat_mut(&mut self, role: &str) -> &mut Seat {
        let at = match self.seats.iter().position(|s| same_name(&s.role, role)) {
            Some(at) => at,
            None => {
                self.seats.push(Seat {
                    role: role.to_string(),
                    ..Seat::default()
                });
                self.seats.len() - 1
            }
        };
        &mut self.seats[at]
    }

    /// Há um turno da equipe em andamento?
    pub fn is_running(&self) -> bool {
        self.seats.iter().any(|seat| seat.running)
    }

    /// Há trabalho por terminar?
    pub fn has_work(&self) -> bool {
        !self.results.is_empty() || self.seats.iter().any(Seat::has_work)
    }

    /// Espera o usuário: um pedido por confirmar, ou trabalho em pausa.
    pub fn waits(&self) -> bool {
        !self.off && (self.brief.is_some() || self.paused && self.has_work())
    }

    fn reset_rounds(&mut self) {
        for seat in &mut self.seats {
            seat.given = 0;
        }
    }

    /// O chat principal respondeu. Devolve se há um pedido novo a confirmar.
    /// Uma resposta sem o bloco desfaz o anterior: a conversa andou.
    pub fn front_answered(&mut self, text: &str) -> bool {
        self.brief = blocks(text).blocks.into_iter().rev().find_map(|b| match b {
            Block::Start(text) => Some(text),
            _ => None,
        });
        self.brief.is_some()
    }

    /// O usuário mandou começar: o pedido confirmado vai para quem lidera ou,
    /// sem um, o que estava em pausa continua.
    pub fn start(&mut self, leader: &str) -> Result<(), String> {
        if let Some(brief) = self.brief.take() {
            let text = if self.goal.is_some() {
                trf!(
                    "The user confirmed a new request. It adds to the previous one, or changes it:\n\n{brief}",
                    "O usuário confirmou um novo pedido. Ele se soma ao anterior, ou o muda:\n\n{brief}"
                )
            } else {
                trf!(
                    "The user confirmed this request:\n\n{brief}",
                    "O usuário confirmou este pedido:\n\n{brief}"
                )
            };
            self.goal = Some(brief);
            self.seat_mut(leader).inbox.push(text);
        } else if !(self.paused && self.has_work()) {
            return Err(tr!(
                "nothing to start: say what you want in the main chat; when the request is ready, CLT asks you to confirm",
                "nada a iniciar: diga o que quer no chat principal; quando o pedido estiver pronto, o CLT pede a sua confirmação"
            )
            .to_string());
        }
        self.paused = false;
        self.reset_rounds();
        Ok(())
    }

    /// O usuário escreveu direto a alguém da equipe. A equipe volta a andar.
    pub fn user_said(&mut self, tab: AgentRef, text: &str) {
        let Some(seat) = self.seat_at_mut(tab) else {
            return;
        };
        seat.running = true;
        match &mut seat.said {
            Some(said) => {
                said.push_str("\n\n");
                said.push_str(text);
            }
            None => seat.said = Some(text.to_string()),
        }
        self.paused = false;
        self.reset_rounds();
    }

    /// O turno da aba `tab` terminou. `all`: tudo o que o agente disse nele;
    /// `last`: a última fala.
    pub fn ended(
        &mut self,
        tab: AgentRef,
        end: &TurnEnd,
        all: &str,
        last: &str,
        team: &Members,
    ) -> Vec<Effect> {
        let paused = self.paused;
        let Some(seat) = self.seat_at_mut(tab) else {
            return Vec::new();
        };
        let role = seat.role.clone();
        if !std::mem::replace(&mut seat.running, false) {
            // A conversa acabou (ou nem abriu) com algo por entregar nela.
            if let TurnEnd::Failed(why) = end
                && seat.has_work()
                && !paused
            {
                self.paused = true;
                return vec![Effect::Halted(format!("{role}: {why}"))];
            }
            return Vec::new();
        }
        match end {
            TurnEnd::Completed => {}
            // O que ele fazia continua por terminar.
            _ if seat.task.is_none() => {
                seat.said = None;
                return Vec::new();
            }
            _ if paused => return Vec::new(),
            TurnEnd::Stopped => {
                self.paused = true;
                return vec![Effect::Paused];
            }
            TurnEnd::Failed(why) => {
                self.paused = true;
                return vec![Effect::Halted(format!("{role}: {why}"))];
            }
        }
        let (task, said) = (seat.task.take(), seat.said.take());
        if same_name(&role, &team.leader) {
            return self.leader_answered(all, said.is_some(), team);
        }
        let text = clipped(last, MAX_ANSWER_CHARS);
        if task.is_some() {
            self.results.push(Outcome { role, said, text });
        } else if let Some(said) = said {
            self.seat_mut(&team.leader)
                .inbox
                .push(direct_text(&role, &said, &text));
            self.owed = true;
        }
        Vec::new()
    }

    fn leader_answered(&mut self, all: &str, by_user: bool, team: &Members) -> Vec<Effect> {
        let mut answer = blocks(all);
        let mut effects = Vec::new();
        let mut over = Vec::new();
        let mut gave = false;
        for block in answer.blocks {
            match block {
                Block::Task { role, text } => match team.with_role(&role) {
                    Some(member) if !same_name(&member.role, &team.leader) => {
                        let seat = self.seat_mut(&member.role);
                        seat.inbox.push(text);
                        seat.given += 1;
                        gave = true;
                        if seat.given > MAX_GIVEN && !over.contains(&member.role) {
                            over.push(member.role.clone());
                        }
                    }
                    Some(_) => answer.problems.push(
                        tr!(
                            "a task cannot be for yourself",
                            "uma tarefa não pode ser para você mesma"
                        )
                        .to_string(),
                    ),
                    None => {
                        let known: Vec<&str> = others(team).map(|m| m.role.as_str()).collect();
                        answer.problems.push(trf!(
                            "the team has no role \"{role}\" (roles: {})",
                            "a equipe não tem a role \"{role}\" (roles: {})",
                            known.join(", ")
                        ));
                    }
                },
                Block::User(text) | Block::Done(text) => effects.push(Effect::Post {
                    from: team.leader.clone(),
                    text,
                }),
                Block::Start(_) => answer.problems.push(
                    tr!(
                        "\"clt start\" is only for the main chat",
                        "\"clt start\" é só do chat principal"
                    )
                    .to_string(),
                ),
            }
        }
        if !answer.problems.is_empty() {
            let text = trf!(
                "CLT could not follow part of your answer: {}. Send only those blocks again.",
                "O CLT não entendeu parte da sua resposta: {}. Mande de novo só esses blocos.",
                answer.problems.join("; ")
            );
            let seat = self.seat_mut(&team.leader);
            seat.inbox.push(text);
            seat.given += 1;
            if seat.given > MAX_GIVEN {
                over.push(team.leader.clone());
            }
        }
        // Sem um recado, o usuário ainda assim fica sabendo do que importa a
        // ele: a resposta a uma conversa direta, e que o trabalho parou.
        let stopped = !gave && !by_user && !self.has_work();
        if effects.is_empty() && (self.owed || stopped) && !answer.rest.is_empty() {
            effects.push(Effect::Post {
                from: team.leader.clone(),
                text: clipped(&answer.rest, MAX_FALLBACK_CHARS),
            });
        }
        self.owed = false;
        if !over.is_empty() {
            self.paused = true;
            effects.push(Effect::Halted(trf!(
                "{} already got {} tasks without a word from you",
                "{} já recebeu {} tarefas sem uma palavra sua",
                over.join(", "),
                MAX_GIVEN
            )));
        }
        effects
    }

    /// A aba `tab` não existe mais.
    pub fn tab_closed(&mut self, tab: AgentRef) -> Vec<Effect> {
        if self.front == Some(tab) {
            self.front = None;
            self.front_told = false;
            self.brief = None;
        }
        let Some(seat) = self.seat_at_mut(tab) else {
            return Vec::new();
        };
        seat.tab = None;
        seat.told = false;
        seat.running = false;
        seat.said = None;
        if seat.task.is_some() && !self.paused {
            self.paused = true;
            return vec![Effect::Paused];
        }
        Vec::new()
    }

    /// A conversa da aba `tab` recomeçou do zero: o agente não sabe mais de
    /// nada.
    pub fn forgot(&mut self, tab: AgentRef) {
        if self.front == Some(tab) {
            self.front_told = false;
        }
        if let Some(seat) = self.seat_at_mut(tab) {
            seat.told = false;
            // O que o usuário escreveu segue; o que o CLT mandou é refeito.
            if seat.said.is_none() {
                seat.running = false;
            }
        }
    }

    /// A próxima entrega, se há uma. `ready` diz se a aba pode receber um
    /// prompt; `parallel`, quantos trabalham ao mesmo tempo, além de quem
    /// lidera. `about` descreve uma role.
    pub fn next(
        &mut self,
        team: &Members,
        parallel: usize,
        ready: impl Fn(AgentRef) -> bool,
        about: impl Fn(&str) -> String,
    ) -> Option<Delivery> {
        if self.paused || self.off {
            return None;
        }
        let leads = |seat: &Seat| same_name(&seat.role, &team.leader);
        // Os resultados voltam juntos, quando ninguém mais trabalha: cada
        // entrega a quem lidera custa um turno dela.
        if !self.results.is_empty() && !self.seats.iter().any(|s| !leads(s) && s.has_work()) {
            let text = results_text(&std::mem::take(&mut self.results));
            self.seat_mut(&team.leader).inbox.push(text);
        }
        let working = self.seats.iter().filter(|s| !leads(s) && s.running).count();
        let seat = self.seats.iter().find(|seat| {
            !seat.running
                && seat.has_work()
                && (leads(seat) || working < parallel)
                && seat.tab.is_none_or(&ready)
        })?;
        let lead = leads(seat);
        let mut parts = Vec::new();
        match &seat.task {
            Some(_) if seat.told => parts.push(
                tr!(
                    "You were interrupted. Continue what you were doing.",
                    "Você foi interrompido. Continue o que estava fazendo."
                )
                .to_string(),
            ),
            Some(task) => parts.push(trf!(
                "This was being done and was interrupted. See what is already done and finish it:\n\n{task}",
                "Isto estava sendo feito e foi interrompido. Veja o que já está pronto e termine:\n\n{task}"
            )),
            None => {}
        }
        if lead {
            parts.extend(seat.inbox.iter().cloned());
        } else if !seat.inbox.is_empty() {
            parts.push(trf!(
                "Task from {} for you ({}):\n\n{}",
                "Tarefa de {} para você ({}):\n\n{}",
                team.leader,
                seat.role,
                seat.inbox.join("\n\n")
            ));
        }
        if !seat.told {
            if lead
                && let Some(goal) = &self.goal
                && !parts.iter().any(|part| part.contains(goal.as_str()))
            {
                parts.push(trf!(
                    "The request, as the user confirmed it:\n\n{goal}",
                    "O pedido, como o usuário o confirmou:\n\n{goal}"
                ));
            }
            parts.push(if lead {
                leader_guide(team, about)
            } else {
                member_guide(&team.leader)
            });
        }
        Some(Delivery {
            role: seat.role.clone(),
            from: if lead { "CLT" } else { &team.leader }.to_string(),
            text: parts.join("\n\n"),
        })
    }

    /// A entrega foi feita, na aba `tab`.
    pub fn delivered(&mut self, delivery: &Delivery, tab: AgentRef) {
        let seat = self.seat_mut(&delivery.role);
        let mut work: Vec<String> = seat.task.take().into_iter().collect();
        work.append(&mut seat.inbox);
        seat.task = Some(work.join("\n\n"));
        seat.tab = Some(tab);
        seat.told = true;
        seat.running = true;
    }

    // -- guardar -------------------------------------------------------------

    /// O estado em texto. `record` dá o registro de uma aba no banco.
    pub fn encode(&self, record: impl Fn(AgentRef) -> Option<u64>) -> String {
        let tab = |tab: Option<AgentRef>| tab.and_then(&record);
        let seats: Vec<Value> = self
            .seats
            .iter()
            .map(|seat| {
                json!({"role": seat.role, "tab": tab(seat.tab), "told": seat.told,
                       "task": seat.task, "inbox": seat.inbox, "given": seat.given})
            })
            .collect();
        let results: Vec<Value> = self
            .results
            .iter()
            .map(|r| json!({"role": r.role, "said": r.said, "text": r.text}))
            .collect();
        json!({"off": self.off, "front": tab(self.front), "told": self.front_told,
               "brief": self.brief, "goal": self.goal, "seats": seats, "results": results,
               "heard": self.heard, "paused": self.paused, "owed": self.owed})
        .to_string()
    }

    /// O contrário de [`Self::encode`]. `tab` acha a aba de um registro. O
    /// trabalho que estava em andamento volta em pausa: abrir o CLT não faz
    /// ninguém trabalhar.
    pub fn decode(text: &str, tab: impl Fn(u64) -> Option<AgentRef>) -> Option<Self> {
        let value: Value = serde_json::from_str(text).ok()?;
        let text_of = |value: &Value| value.as_str().map(str::to_string);
        let texts = |value: &Value| -> Vec<String> {
            let items = value.as_array().map_or(&[][..], Vec::as_slice);
            items.iter().filter_map(text_of).collect()
        };
        let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
        let front = value["front"].as_u64().and_then(&tab);
        let mut flow = Self {
            off: value["off"] == true,
            front,
            front_told: front.is_some() && value["told"] == true,
            brief: text_of(&value["brief"]).filter(|_| front.is_some()),
            goal: text_of(&value["goal"]),
            seats: list(&value["seats"])
                .iter()
                .filter_map(|seat| {
                    let tab = seat["tab"].as_u64().and_then(&tab);
                    Some(Seat {
                        role: text_of(&seat["role"])?,
                        told: tab.is_some() && seat["told"] == true,
                        tab,
                        task: text_of(&seat["task"]),
                        inbox: texts(&seat["inbox"]),
                        given: seat["given"].as_u64().map_or(0, |n| n.min(99) as u32),
                        running: false,
                        said: None,
                    })
                })
                .collect(),
            results: list(&value["results"])
                .iter()
                .filter_map(|r| {
                    Some(Outcome {
                        role: text_of(&r["role"])?,
                        said: text_of(&r["said"]),
                        text: text_of(&r["text"])?,
                    })
                })
                .collect(),
            heard: texts(&value["heard"]),
            paused: value["paused"] == true,
            owed: value["owed"] == true,
        };
        flow.paused |= flow.has_work();
        Some(flow)
    }
}

/// `text` com no máximo `max` caracteres: o começo e o fim, que é onde está a
/// conclusão.
fn clipped(text: &str, max: usize) -> String {
    let text = text.trim();
    let count = text.chars().count();
    if count <= max {
        return text.to_string();
    }
    let half = max / 2;
    let head: String = text.chars().take(half).collect();
    let tail: String = text.chars().skip(count - half).collect();
    format!("{head}\n[…]\n{tail}")
}

/// Quem não lidera.
fn others(team: &Members) -> impl Iterator<Item = &super::members::Member> {
    team.list
        .iter()
        .filter(|member| !same_name(&member.role, &team.leader))
}

fn direct_text(role: &str, said: &str, answer: &str) -> String {
    trf!(
        "The user talked directly to {role}.\n\nThe user said:\n{said}\n\n{role} answered:\n{answer}\n\nSee whether this changes the work of the others and tell the user in a \"clt user\" block, in one or two sentences.",
        "O usuário falou direto com {role}.\n\nO usuário disse:\n{said}\n\n{role} respondeu:\n{answer}\n\nVeja se isso muda o trabalho dos demais e avise o usuário em um bloco \"clt user\", em uma ou duas frases."
    )
}

fn results_text(results: &[Outcome]) -> String {
    let mut text = tr!(
        "Everyone finished. What each one answered is below: check it before trusting it.",
        "Todos terminaram. Abaixo, o que cada um respondeu: confira antes de confiar."
    )
    .to_string();
    for result in results {
        text.push_str(&format!("\n\n## {}\n", result.role));
        if let Some(said) = &result.said {
            text.push_str(&trf!(
                "(during the task, the user told it directly: {said})\n",
                "(durante a tarefa, o usuário lhe disse direto: {said})\n"
            ));
        }
        text.push_str(&result.text);
    }
    text
}

/// O que o chat principal precisa saber da equipe.
pub fn front_guide(team: &Members) -> String {
    let roles: Vec<&str> = team.list.iter().map(|m| m.role.as_str()).collect();
    let (roles, leader) = (roles.join(", "), &team.leader);
    trf!(
        "[CLT] This project has a team of agents: {roles}. This is the main chat with the user, and work reaches the team through it.
- Talk normally: answer questions and help the user refine what they want. Ask only what changes the work.
- When there is work for the team and the user agrees with the scope, end your answer with the block below. CLT then asks the user to confirm and hands it to {leader}, who works out the technical part and divides it. Don't ask \"may I start?\": the block does that.
- Don't do in this conversation the work that goes to the team. Something small, or that the user asks you to do yourself, you do.
- The news from the team shows up here on its own.

````clt start
Goal, scope, what is out, acceptance criteria and decisions made. The team sees only this text, not the conversation.
````",
        "[CLT] Este projeto tem uma equipe de agentes: {roles}. Este é o chat principal com o usuário, e é por ele que o trabalho chega à equipe.
- Converse normalmente: responda perguntas e ajude o usuário a refinar o que ele quer. Pergunte só o que muda o trabalho.
- Quando houver trabalho para a equipe e o usuário concordar com o escopo, termine a resposta com o bloco abaixo. O CLT então pede a confirmação do usuário e entrega para {leader}, que levanta a parte técnica e divide. Não pergunte \"posso começar?\": o bloco faz isso.
- Não faça nesta conversa o trabalho que vai para a equipe. O que for pequeno, ou o usuário pedir que você mesmo faça, você faz.
- As notícias da equipe aparecem aqui sozinhas.

````clt start
Objetivo, escopo, o que fica de fora, critérios de aceite e decisões tomadas. A equipe só vê este texto, não a conversa.
````"
    )
}

fn leader_guide(team: &Members, about: impl Fn(&str) -> String) -> String {
    let roles: Vec<String> = others(team)
        .map(|member| match about(&member.role).trim() {
            "" => format!("- {}", member.role),
            about => format!("- {}: {about}", member.role),
        })
        .collect();
    let roles = roles.join("\n");
    let fixes = MAX_GIVEN - 1;
    trf!(
        "[CLT] How this team works. You lead it: work out the technical points of the request, divide it, check the results and answer for the whole. Don't implement it yourself.

The team:
{roles}

You talk to the others through blocks at the end of your answer; CLT delivers them. Use as many as you need:

````clt task <role>
What to do, where, how to know it is done, and everything needed to do it: it sees only this text.
````
````clt user
A message to the user, in the main chat: a decision, a question, a change of course.
````
````clt done
What was done and how it was checked, when everything is finished.
````

- The tasks of one answer are done at the same time, in the same folder. Don't let two of them change the same files; what depends on another task goes in a later answer.
- After giving tasks, finish your answer. The results come back to you together, in a new message.
- Check the results. If something is wrong, send the correction as a new task to that role: each one gets at most {fixes} corrections before the user is called.
- The user may talk directly to anyone in the team; you are told when that happens.
- Use only the roles the request needs.",
        "[CLT] Como esta equipe trabalha. Você a lidera: levante os pontos técnicos do pedido, divida-o, confira os resultados e responda pelo todo. Não implemente você mesma.

A equipe:
{roles}

Você fala com os demais por blocos no fim da resposta; quem entrega é o CLT. Use quantos precisar:

````clt task <role>
O que fazer, onde, como saber que está pronto, e tudo o que é preciso para fazer: ela só vê este texto.
````
````clt user
Um recado para o usuário, no chat principal: uma decisão, uma dúvida, uma mudança de rumo.
````
````clt done
O que foi feito e como foi conferido, quando tudo terminar.
````

- As tarefas de uma resposta são feitas ao mesmo tempo, na mesma pasta. Não deixe duas mudarem os mesmos arquivos; o que depende de outra tarefa vai em uma resposta seguinte.
- Depois de dar as tarefas, termine a resposta. Os resultados voltam juntos para você, em uma nova mensagem.
- Confira os resultados. Se algo está errado, mande a correção como uma nova tarefa para aquela role: cada uma recebe no máximo {fixes} correções antes de o usuário ser chamado.
- O usuário pode falar direto com qualquer um da equipe; você é avisada quando isso acontece.
- Use só as roles de que o pedido precisa."
    )
}

fn member_guide(leader: &str) -> String {
    trf!(
        "[CLT] You work in a team led by {leader}. Others may be changing this same folder right now: change only what your task asks for. Your last message is what {leader} gets: say what you did, which files changed, how you checked it, and what is missing or in doubt. If you cannot do it without an answer, ask it there.",
        "[CLT] Você trabalha em uma equipe liderada por {leader}. Outros podem estar mudando esta mesma pasta agora: mude só o que a sua tarefa pede. A sua última mensagem é o que {leader} recebe: diga o que fez, que arquivos mudaram, como conferiu e o que falta ou está em dúvida. Se não der para fazer sem uma resposta, pergunte nela."
    )
}

#[cfg(test)]
mod tests {
    use super::super::members::Member;
    use super::*;

    const LEAD: AgentRef = AgentRef(1);
    const API: AgentRef = AgentRef(2);
    const QA: AgentRef = AgentRef(3);

    fn team() -> Members {
        let member = |role: &str| Member {
            role: role.into(),
            agent: "Claude".into(),
        };
        Members {
            leader: "TechLead".into(),
            list: ["TechLead", "Backend", "QA"].map(member).into(),
        }
    }

    fn task(role: &str, text: &str) -> String {
        format!("````clt task {role}\n{text}\n````\n")
    }

    /// Faz tudo o que há para entregar e devolve para quem foi.
    fn pump(flow: &mut Flow, parallel: usize) -> Vec<Delivery> {
        let mut made = Vec::new();
        while let Some(next) = flow.next(&team(), parallel, |_| true, |_| String::new()) {
            let tab = match next.role.as_str() {
                "TechLead" => LEAD,
                "Backend" => API,
                _ => QA,
            };
            flow.delivered(&next, tab);
            made.push(next);
        }
        made
    }

    fn done(flow: &mut Flow, tab: AgentRef, text: &str) -> Vec<Effect> {
        flow.ended(tab, &TurnEnd::Completed, text, text, &team())
    }

    fn started() -> Flow {
        let mut flow = Flow::default();
        assert!(flow.front_answered("Certo.\n````clt start\nUm cadastro\n````"));
        flow.start("TechLead").unwrap();
        flow
    }

    #[test]
    fn blocks_are_read_with_code_inside_and_only_outside_code() {
        let text = "Vou dividir.\n\n````clt task Backend\nCrie:\n```rust\nfn a() {}\n```\nfim\n````\n\
                    depois\n```clt user\noi\n```\n```text\n```clt done\nexemplo\n```\n";
        let answer = blocks(text);
        assert_eq!(
            answer.blocks,
            [
                Block::Task {
                    role: "Backend".into(),
                    text: "Crie:\n```rust\nfn a() {}\n```\nfim".into()
                },
                Block::User("oi".into())
            ]
        );
        assert!(answer.rest.starts_with("Vou dividir."));
        assert!(answer.rest.contains("exemplo"), "{}", answer.rest);
        // Sem fechar, vai até o fim; o que não se entende é dito.
        assert_eq!(
            blocks("```clt done\npronto").blocks,
            [Block::Done("pronto".into())]
        );
        let bad = blocks("```clt task\nx\n```\n```clt voar\nx\n```\n```clt user\n```");
        assert!(bad.blocks.is_empty());
        assert_eq!(bad.problems.len(), 3, "{:?}", bad.problems);
        assert!(blocks("```cltx start\nx\n```").blocks.is_empty());
    }

    #[test]
    fn a_confirmed_request_goes_to_the_leader_and_the_results_come_back_together() {
        let mut flow = Flow::default();
        assert!(flow.start("TechLead").is_err());
        let mut flow = started();
        let made = pump(&mut flow, 2);
        assert_eq!(made.len(), 1);
        assert!(made[0].text.contains("Um cadastro"));
        assert!(made[0].text.contains("clt task"), "sem o guia");
        // Duas tarefas, uma de cada vez.
        let answer = task("backend", "a api") + &task("QA", "os testes");
        assert!(done(&mut flow, LEAD, &answer).is_empty());
        let made = pump(&mut flow, 1);
        assert_eq!(made.len(), 1);
        assert_eq!(
            (made[0].role.as_str(), made[0].from.as_str()),
            ("Backend", "TechLead")
        );
        assert!(done(&mut flow, API, "api feita").is_empty());
        let made = pump(&mut flow, 1);
        assert_eq!(made[0].role, "QA");
        assert_eq!(made.len(), 1, "os resultados esperam todos");
        done(&mut flow, QA, "passou");
        let made = pump(&mut flow, 1);
        assert_eq!(made[0].role, "TechLead");
        assert!(made[0].text.contains("## Backend\napi feita"));
        assert!(made[0].text.contains("## QA\npassou"));
        assert!(!made[0].text.contains("clt task"), "o guia vai uma vez só");
        let effects = done(&mut flow, LEAD, "```clt done\ntudo pronto\n```");
        assert_eq!(
            effects,
            [Effect::Post {
                from: "TechLead".into(),
                text: "tudo pronto".into()
            }]
        );
        assert!(pump(&mut flow, 1).is_empty());
        assert!(!flow.has_work());
    }

    #[test]
    fn talking_to_someone_directly_is_told_to_the_leader_who_tells_the_user() {
        let mut flow = started();
        pump(&mut flow, 2);
        done(&mut flow, LEAD, &task("Backend", "a api"));
        pump(&mut flow, 2);
        done(&mut flow, API, "feita");
        pump(&mut flow, 2);
        done(&mut flow, LEAD, "```clt done\nok\n```");

        flow.user_said(API, "use UUID");
        assert!(done(&mut flow, API, "troquei").is_empty());
        let made = pump(&mut flow, 2);
        assert_eq!(made[0].role, "TechLead");
        assert!(made[0].text.contains("use UUID") && made[0].text.contains("troquei"));
        // Mesmo sem o bloco, o usuário fica sabendo.
        let effects = done(&mut flow, LEAD, "Nada mais muda.");
        assert_eq!(
            effects,
            [Effect::Post {
                from: "TechLead".into(),
                text: "Nada mais muda.".into()
            }]
        );
        // O que ele pergunta à própria líder já foi visto na aba dela.
        flow.user_said(LEAD, "como vai?");
        assert!(done(&mut flow, LEAD, "bem").is_empty());
    }

    #[test]
    fn corrections_have_a_limit_until_the_user_says_something() {
        let mut flow = started();
        pump(&mut flow, 2);
        for round in 1..=MAX_GIVEN {
            assert!(done(&mut flow, LEAD, &task("Backend", "de novo")).is_empty());
            assert_eq!(pump(&mut flow, 2)[0].role, "Backend", "{round}");
            done(&mut flow, API, "feito");
            assert_eq!(pump(&mut flow, 2)[0].role, "TechLead");
        }
        let effects = done(&mut flow, LEAD, &task("Backend", "mais uma"));
        assert!(matches!(&effects[..], [Effect::Halted(why)] if why.contains("Backend")));
        assert!(pump(&mut flow, 2).is_empty());
        assert!(flow.waits());
        flow.start("TechLead").unwrap();
        let made = pump(&mut flow, 2);
        assert!(made[0].text.contains("mais uma"));
    }

    #[test]
    fn a_leader_that_keeps_getting_the_blocks_wrong_is_stopped_too() {
        let mut flow = started();
        pump(&mut flow, 2);
        for _ in 0..MAX_GIVEN {
            assert!(done(&mut flow, LEAD, &task("Design", "x")).is_empty());
            let made = pump(&mut flow, 2);
            assert!(made[0].text.contains("Design"), "{}", made[0].text);
        }
        let effects = done(&mut flow, LEAD, &task("TechLead", "x"));
        assert!(matches!(&effects[..], [Effect::Halted(_)]), "{effects:?}");
    }

    #[test]
    fn what_stops_a_turn_pauses_the_team_and_nothing_is_lost() {
        let mut flow = started();
        pump(&mut flow, 2);
        done(&mut flow, LEAD, &task("Backend", "a api"));
        pump(&mut flow, 2);
        assert_eq!(
            flow.ended(API, &TurnEnd::Stopped, "", "", &team()),
            [Effect::Paused]
        );
        assert!(pump(&mut flow, 2).is_empty());
        // Falar com ela a põe de volta a andar, e conta como o resultado.
        flow.user_said(API, "sem banco");
        done(&mut flow, API, "feita sem banco");
        let made = pump(&mut flow, 2);
        assert!(made[0].text.contains("sem banco"), "{}", made[0].text);

        done(&mut flow, LEAD, &task("Backend", "outra"));
        pump(&mut flow, 2);
        let effects = flow.ended(API, &TurnEnd::Failed("sem cota".into()), "", "", &team());
        assert_eq!(effects, [Effect::Halted("Backend: sem cota".into())]);
        flow.start("TechLead").unwrap();
        assert!(pump(&mut flow, 2)[0].text.contains("Continue"));
        // Com a aba fechada, a tarefa volta inteira.
        assert_eq!(flow.tab_closed(API), [Effect::Paused]);
        flow.start("TechLead").unwrap();
        let made = pump(&mut flow, 2);
        assert!(made[0].text.contains("outra") && made[0].text.contains("[CLT]"));
    }

    #[test]
    fn work_comes_back_paused_and_tied_to_the_same_tabs() {
        let mut flow = started();
        flow.front = Some(AgentRef(9));
        flow.front_told = true;
        flow.heard.push("x".into());
        pump(&mut flow, 2);
        done(&mut flow, LEAD, &task("Backend", "a api"));
        pump(&mut flow, 2);
        let text = flow.encode(|tab| Some(tab.0 + 100));
        let back = Flow::decode(&text, |record| {
            (record != 101).then(|| AgentRef(record - 100))
        })
        .unwrap();
        assert!(back.paused && back.waits() && !back.is_running());
        assert_eq!(back.front, Some(AgentRef(9)));
        assert!(back.front_told);
        let api = back.seat_at(API).unwrap();
        assert!(api.told && api.task.is_some());
        // A aba da líder ficou com outro CLT: aqui ela é outra pessoa.
        let lead = back.seat("TechLead").unwrap();
        assert!(!lead.told && lead.tab.is_none());
        assert!(Flow::decode("nada", |_| None).is_none());
    }

    #[test]
    fn an_answer_without_the_block_takes_the_request_back() {
        let mut flow = Flow::default();
        assert!(flow.front_answered("```clt start\nx\n```"));
        assert!(flow.waits());
        assert!(!flow.front_answered("Pensando melhor…"));
        assert!(!flow.waits());
    }
}
