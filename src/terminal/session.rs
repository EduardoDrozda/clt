//! Um terminal: processo + PTY + emulador + threads de E/S.
//!
//! Cada terminal usa três threads do sistema, todas bloqueadas na maior parte
//! do tempo:
//!
//! - **leitora**: lê o PTY e alimenta o emulador;
//! - **escritora**: drena a fila de entrada para o PTY, de modo que um
//!   processo que parou de ler nunca bloqueie a interface;
//! - **vigia**: aguarda o término do processo e publica o código de saída.
//!
//! Nenhuma delas conhece a TUI; a comunicação com o hospedeiro é feita por
//! [`TerminalEvent`]s em um canal limitado.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use alacritty_terminal::sync::FairMutex;
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use rustix::process::{Pid, Signal, kill_process, kill_process_group};
use tokio::sync::mpsc;

use super::emulator::{Emulator, EmulatorHost, ScrollTarget, Snapshot};
use super::input::{
    InputModes, Key, KeyInput, MouseInput, encode_focus, encode_key, encode_mouse, encode_paste,
};
use super::manager::EngineConfig;
use super::program_status::{
    BlockKind, ProgramStatus, ReportedState, Scanner, Signal as StatusSignal, StatusSummary,
    query_reply,
};
use super::{HeldPrompt, TermSize, TerminalError, TerminalEvent, TerminalId};

/// Variáveis que identificam o terminal *hospedeiro* e que não valem para o
/// PTY interno. Se fossem herdadas, os programas ajustariam o comportamento
/// para um emulador que não é o que está, de fato, interpretando a saída.
const HOST_TERMINAL_ENV: &[&str] = &[
    "TMUX",
    "TMUX_PANE",
    "STY",
    "ZELLIJ",
    "ZELLIJ_SESSION_NAME",
    "WT_SESSION",
    "WT_PROFILE_ID",
    "VTE_VERSION",
    "KITTY_WINDOW_ID",
    "KITTY_PID",
    "WEZTERM_VERSION",
    "WEZTERM_PANE",
    "KONSOLE_VERSION",
    "GNOME_TERMINAL_SCREEN",
    "ALACRITTY_SOCKET",
    "ALACRITTY_WINDOW_ID",
    "GHOSTTY_RESOURCES_DIR",
    "ITERM_SESSION_ID",
    "ITERM_PROFILE",
    "TERM_SESSION_ID",
];

/// Descrição do comando a executar em um terminal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpawnSpec {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    /// Variáveis adicionais (sobrepõem as herdadas).
    pub env: Vec<(String, String)>,
}

impl SpawnSpec {
    pub fn new(program: impl Into<String>) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            cwd: None,
            env: Vec::new(),
        }
    }

    /// Comando interpretado por `sh -c`.
    pub fn shell_command(command_line: impl Into<String>) -> Self {
        Self::new("sh").arg("-c").arg(command_line)
    }

    pub fn arg(mut self, arg: impl Into<String>) -> Self {
        self.args.push(arg.into());
        self
    }

    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }

    pub fn cwd(mut self, dir: impl Into<PathBuf>) -> Self {
        self.cwd = Some(dir.into());
        self
    }

    pub fn env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }
}

/// Como o processo principal de um terminal terminou.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExitInfo {
    pub code: u32,
    /// Nome do sinal, quando o processo foi encerrado por um.
    pub signal: Option<String>,
}

impl ExitInfo {
    pub fn success(&self) -> bool {
        self.signal.is_none() && self.code == 0
    }
}

/// Situação do processo principal. Estar em execução **não** significa que o
/// agente esteja trabalhando: esse estado é tratado em outra camada.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProcessStatus {
    Running,
    Exited(ExitInfo),
}

/// Quanto de um título é guardado. O título é texto do programa e não tem
/// tamanho máximo no protocolo; o que passa disto não cabe em tela nenhuma, e
/// o hospedeiro não deve pagar para copiar ou examinar o resto.
pub const MAX_TITLE_BYTES: usize = 1024;

/// O título, cortado em [`MAX_TITLE_BYTES`] sem partir um caractere.
fn bounded_title(mut title: String) -> String {
    if title.len() > MAX_TITLE_BYTES {
        let mut end = MAX_TITLE_BYTES;
        while !title.is_char_boundary(end) {
            end -= 1;
        }
        title.truncate(end);
    }
    title
}

/// Estado compartilhado entre o terminal e suas threads.
struct Shared {
    /// Há saída ainda não coletada pelo hospedeiro (ver `TerminalEvent::Output`).
    dirty: AtomicBool,
    bell: AtomicBool,
    exit: Mutex<Option<ExitInfo>>,
    exited: Condvar,
    title: Mutex<Option<String>>,
    /// Há uma troca de título ainda não vista pelo hospedeiro (ver
    /// `TerminalEvent::TitleChanged`).
    title_dirty: AtomicBool,
    /// O que o programa informou sobre o próprio estado (OSC 7501 e afins).
    status: Mutex<ProgramStatus>,
    /// Há uma mudança de estado ainda não vista pelo hospedeiro (ver
    /// `TerminalEvent::StatusChanged`).
    status_dirty: AtomicBool,
    /// A última notificação do programa (OSC 9) ainda não coletada.
    notification: Mutex<Option<String>>,
    /// Há uma notificação ainda não vista pelo hospedeiro (ver
    /// `TerminalEvent::Notified`).
    notification_dirty: AtomicBool,
    /// O programa já escreveu alguma coisa. Vale desde antes de a tela
    /// mostrar o que ele escreveu.
    spoke: AtomicBool,
    /// Uma resposta ao programa já foi descartada por falta de espaço na
    /// fila de entrada (ver `Shared::reply_dropped`).
    reply_dropped: AtomicBool,
    /// Quantos prompts já foram entregues à fila (ver [`Terminal::submit`]).
    submits: AtomicU64,
    /// O último prompt cujo Enter foi escrito, e quantas vezes o programa
    /// tinha informado o estado até ali (ver [`Terminal::delivered`]).
    delivered: Mutex<(u64, u64)>,
    /// Total de bytes lidos do PTY e já aplicados à tela.
    bytes_read: AtomicU64,
    /// Instante da última leitura, em ms desde `epoch`.
    last_output_ms: AtomicU64,
    epoch: Instant,
}

impl Shared {
    fn new() -> Self {
        Self {
            dirty: AtomicBool::new(false),
            bell: AtomicBool::new(false),
            exit: Mutex::new(None),
            exited: Condvar::new(),
            title: Mutex::new(None),
            title_dirty: AtomicBool::new(false),
            status: Mutex::new(ProgramStatus::default()),
            status_dirty: AtomicBool::new(false),
            notification: Mutex::new(None),
            notification_dirty: AtomicBool::new(false),
            spoke: AtomicBool::new(false),
            reply_dropped: AtomicBool::new(false),
            submits: AtomicU64::new(0),
            delivered: Mutex::new((0, 0)),
            bytes_read: AtomicU64::new(0),
            last_output_ms: AtomicU64::new(0),
            epoch: Instant::now(),
        }
    }

    fn exit_info(&self) -> Option<ExitInfo> {
        lock(&self.exit).clone()
    }

    /// O programa informou que espera o usuário (uma aprovação, uma
    /// resposta) e ainda não informou outra coisa.
    fn awaits_user(&self) -> bool {
        lock(&self.status).blocked()
    }

    /// Registra que uma resposta ao programa foi descartada — **uma vez por
    /// terminal**. Quem provoca o descarte é o programa hospedado (pedindo
    /// respostas sem ler a entrada), e ele pode fazer isso milhões de vezes
    /// por segundo: uma linha de log por descarte encheria o disco.
    fn reply_dropped(&self, id: TerminalId, what: &str) {
        if !self.reply_dropped.swap(true, Ordering::Relaxed) {
            tracing::warn!(
                terminal = %id,
                "{what} descartada: fila de entrada cheia (as próximas deste terminal não são registradas)"
            );
        }
    }

    /// Bloqueia até o processo terminar ou o prazo expirar.
    fn wait_exit(&self, timeout: Duration) -> Option<ExitInfo> {
        let guard = lock(&self.exit);
        let (guard, _) = self
            .exited
            .wait_timeout_while(guard, timeout, |exit| exit.is_none())
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.clone()
    }
}

/// Trava um mutex ignorando envenenamento: os dados protegidos aqui são
/// valores simples, que continuam válidos mesmo se outra thread entrou em pânico.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// O que a thread escritora envia ao PTY.
enum Outgoing {
    Bytes(Vec<u8>),
    /// Duas escritas separadas por uma pausa (ver [`Terminal::submit`]). É um
    /// item só da fila: nada se intromete entre o texto e o Enter.
    Paced {
        /// O número do prompt (ver [`Terminal::submit`]).
        seq: u64,
        first: Vec<u8>,
        pause: Duration,
        then: Vec<u8>,
        /// Prazo para o programa reagir a `first`; sem reação, `then` não é
        /// enviado. `None` envia sempre.
        reaction: Option<Duration>,
    },
}

/// Intervalo entre as consultas à tela enquanto se espera a reação do
/// programa ao texto de um prompt.
const REACTION_POLL: Duration = Duration::from_millis(10);

/// O que aconteceu depois que o texto de um prompt foi escrito no PTY.
#[derive(Debug, PartialEq, Eq)]
enum Reaction {
    /// A tela mudou (ou a verificação não se aplica).
    Seen,
    /// O prazo acabou sem nenhuma mudança visível.
    Missing,
    /// O processo terminou durante a espera.
    Exited,
}

/// Espera a tela do programa ficar diferente de `before`.
fn await_reaction(
    shared: &Shared,
    limit: Duration,
    before: u64,
    screen: &dyn Fn() -> u64,
) -> Reaction {
    let deadline = Instant::now() + limit;
    loop {
        if screen() != before {
            return Reaction::Seen;
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Reaction::Missing;
        }
        if shared.wait_exit(left.min(REACTION_POLL)).is_some() {
            return Reaction::Exited;
        }
    }
}

/// Por onde os avisos de um terminal chegam ao hospedeiro.
#[derive(Clone)]
pub(super) struct EventSink {
    sender: mpsc::Sender<TerminalEvent>,
    /// Algum aviso não coube na fila (ver
    /// [`TerminalManager::take_lost_events`](super::TerminalManager::take_lost_events)).
    lost: Arc<AtomicBool>,
}

impl EventSink {
    pub(super) fn new(sender: mpsc::Sender<TerminalEvent>) -> Self {
        Self {
            sender,
            lost: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Emite um aviso coalescido: no máximo um fica pendente por marca, de
    /// modo que um programa que repita a mesma coisa sem parar (saída,
    /// título, campainha, estado) não enche a fila nem ocupa o hospedeiro
    /// com um aviso por repetição. A marca é desarmada por quem recolhe o
    /// que ela anuncia (`take_dirty`, `take_bell`…).
    ///
    /// Se a fila estiver cheia, a marca **continua armada** e a perda fica
    /// registrada: o hospedeiro refaz os avisos a partir das marcas. Desarmar
    /// a marca para "tentar na próxima vez" perderia o aviso de vez quando
    /// não há próxima vez — um agente que abriu um pedido de aprovação e
    /// ficou esperando não escreve mais nada.
    fn announce(&self, pending: &AtomicBool, event: TerminalEvent) {
        if pending.swap(true, Ordering::AcqRel) {
            return;
        }
        let Err(refused) = self.sender.try_send(event) else {
            return;
        };
        self.lost.store(true, Ordering::Release);
        // Entre a recusa e o registro da perda o hospedeiro pode ter
        // esvaziado a fila e voltado a dormir sem ver o registro. Uma
        // segunda tentativa fecha a brecha: se couber, ele acorda e vê; se
        // não couber, a fila ainda tem avisos que ele vai receber, e ao
        // receber qualquer um deles encontra o registro.
        let _ = self.sender.try_send(refused.into_inner());
    }

    /// Emite um aviso que não pode se perder nem ser coalescido, esperando
    /// lugar na fila. Só para threads que podem esperar.
    fn deliver(&self, event: TerminalEvent) {
        // O hospedeiro pode já ter saído; nesse caso não há a quem avisar.
        let _ = self.sender.blocking_send(event);
    }

    pub(super) fn take_lost(&self) -> bool {
        self.lost.swap(false, Ordering::AcqRel)
    }
}

/// Hospedeiro do emulador: devolve respostas ao PTY e publica eventos.
struct PtyHost {
    id: TerminalId,
    input: SyncSender<Outgoing>,
    shared: Arc<Shared>,
    events: EventSink,
}

impl EmulatorHost for PtyHost {
    fn pty_write(&self, bytes: Vec<u8>) {
        // Se a fila estiver cheia a resposta é descartada: bloquear aqui
        // travaria a thread leitora com a trava do emulador em mãos.
        if self.input.try_send(Outgoing::Bytes(bytes)).is_err() {
            self.shared.reply_dropped(self.id, "resposta do emulador");
        }
    }

    fn title_changed(&self, title: Option<String>) {
        *lock(&self.shared.title) = title.map(bounded_title);
        // O aviso volta depois de `take_title_changed`.
        self.events.announce(
            &self.shared.title_dirty,
            TerminalEvent::TitleChanged(self.id),
        );
    }

    fn bell(&self) {
        // O aviso volta depois de `take_bell`.
        self.events
            .announce(&self.shared.bell, TerminalEvent::Bell(self.id));
    }
}

/// Um terminal em execução (ou já encerrado, mas ainda com a tela disponível).
pub struct Terminal {
    id: TerminalId,
    spec: SpawnSpec,
    pid: Option<u32>,
    size: TermSize,
    started_at: Instant,
    kill_grace: Duration,
    submit_pause: Duration,
    submit_reaction_timeout: Duration,
    emulator: Arc<FairMutex<Emulator>>,
    master: Box<dyn MasterPty + Send>,
    input: SyncSender<Outgoing>,
    shared: Arc<Shared>,
}

impl Terminal {
    /// Abre um PTY, inicia o processo e as threads de E/S.
    pub(super) fn spawn(
        id: TerminalId,
        spec: SpawnSpec,
        size: TermSize,
        config: &EngineConfig,
        events: EventSink,
    ) -> Result<Self, TerminalError> {
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: size.rows,
                cols: size.cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| TerminalError::OpenPty(e.to_string()))?;

        let mut command = CommandBuilder::new(&spec.program);
        command.args(&spec.args);
        if let Some(cwd) = &spec.cwd {
            command.cwd(cwd);
        }
        for name in HOST_TERMINAL_ENV {
            command.env_remove(name);
        }
        command.env("TERM", "xterm-256color");
        command.env("COLORTERM", "truecolor");
        command.env("TERM_PROGRAM", "clt");
        command.env("TERM_PROGRAM_VERSION", env!("CARGO_PKG_VERSION"));
        for (key, value) in &spec.env {
            command.env(key, value);
        }

        let mut child = pair
            .slave
            .spawn_command(command)
            .map_err(|e| TerminalError::Spawn {
                program: spec.program.clone(),
                reason: e.to_string(),
            })?;
        // O lado escravo pertence ao processo filho; mantê-lo aberto aqui
        // impediria a leitora de perceber o fim da saída.
        drop(pair.slave);
        let pid = child.process_id();

        let setup = (|| {
            let reader = pair
                .master
                .try_clone_reader()
                .map_err(|e| TerminalError::Setup(e.to_string()))?;
            let writer = pair
                .master
                .take_writer()
                .map_err(|e| TerminalError::Setup(e.to_string()))?;
            Ok::<_, TerminalError>((reader, writer))
        })();
        let (reader, writer) = match setup {
            Ok(io) => io,
            Err(error) => {
                let _ = child.kill();
                return Err(error);
            }
        };

        let (input, input_rx) = sync_channel::<Outgoing>(config.input_queue);
        let shared = Arc::new(Shared::new());
        let host = PtyHost {
            id,
            input: input.clone(),
            shared: Arc::clone(&shared),
            events: events.clone(),
        };
        let emulator = Arc::new(FairMutex::new(Emulator::new(
            size,
            config.scrollback_lines,
            Arc::clone(&config.palette),
            Box::new(host),
        )));

        let threads = (|| {
            let reader_emulator = Arc::clone(&emulator);
            let reader_shared = Arc::clone(&shared);
            let reader_events = events.clone();
            let reader_input = input.clone();
            let dump = open_dump(id, config);
            spawn_thread(id, "leitora", move || {
                let host = StatusHost {
                    id,
                    shared: &reader_shared,
                    input: &reader_input,
                    events: &reader_events,
                };
                read_loop(id, reader, &reader_emulator, &host, dump);
            })?;

            let writer_shared = Arc::clone(&shared);
            // Referência fraca: o emulador guarda (em `PtyHost`) um remetente
            // da fila desta thread, e ela só termina quando todos os
            // remetentes somem. Uma referência forte aqui fecharia um ciclo, e
            // nem a thread nem o emulador seriam liberados.
            let writer_emulator = Arc::downgrade(&emulator);
            let writer_events = events.clone();
            let grace = config.kill_grace;
            spawn_thread(id, "escritora", move || {
                let screen = || {
                    writer_emulator
                        .upgrade()
                        .map_or(0, |emulator| emulator.lock().screen_signature())
                };
                let held = |why: HeldPrompt, seq: u64| {
                    tracing::warn!(terminal = %id, ?why, seq, "Enter de um prompt retido");
                    writer_events.deliver(TerminalEvent::PromptHeld(id, why, seq));
                };
                write_loop(writer, &input_rx, &writer_shared, grace, &screen, &held);
            })?;
            Ok::<_, TerminalError>(())
        })();
        if let Err(error) = threads {
            let _ = child.kill();
            return Err(error);
        }

        let waiter_shared = Arc::clone(&shared);
        let mut killer = child.clone_killer();
        let waiter = spawn_thread(id, "vigia", move || {
            wait_loop(id, child, &waiter_shared, &events);
        });
        if let Err(error) = waiter {
            let _ = killer.kill();
            return Err(error);
        }

        tracing::info!(terminal = %id, ?pid, program = %spec.program, cols = size.cols, rows = size.rows, "terminal iniciado");
        Ok(Self {
            id,
            spec,
            pid,
            size,
            started_at: Instant::now(),
            kill_grace: config.kill_grace,
            submit_pause: config.submit_pause,
            submit_reaction_timeout: config.submit_reaction_timeout,
            emulator,
            master: pair.master,
            input,
            shared,
        })
    }

    pub fn id(&self) -> TerminalId {
        self.id
    }

    pub fn spec(&self) -> &SpawnSpec {
        &self.spec
    }

    pub fn pid(&self) -> Option<u32> {
        self.pid
    }

    pub fn size(&self) -> TermSize {
        self.size
    }

    /// Tempo desde a criação do terminal.
    pub fn uptime(&self) -> Duration {
        self.started_at.elapsed()
    }

    pub fn status(&self) -> ProcessStatus {
        match self.shared.exit_info() {
            Some(info) => ProcessStatus::Exited(info),
            None => ProcessStatus::Running,
        }
    }

    pub fn is_running(&self) -> bool {
        self.shared.exit_info().is_none()
    }

    /// Título definido pelo programa (OSC 0/2), se houver, limitado a
    /// [`MAX_TITLE_BYTES`].
    pub fn title(&self) -> Option<String> {
        lock(&self.shared.title).clone()
    }

    /// Marca a troca de título como vista e informa se havia alguma. Depois
    /// disso, a próxima troca volta a gerar `TerminalEvent::TitleChanged`.
    /// Chame antes de ler o título, para não perder uma troca que chegue
    /// entre as duas coisas.
    pub fn take_title_changed(&self) -> bool {
        self.shared.title_dirty.swap(false, Ordering::AcqRel)
    }

    /// O que o programa informa sobre o próprio estado (OSC 7501 e, na falta
    /// dele, o progresso do OSC 9;4), resumido em um registro. `None`: o
    /// programa não informou nada — o que **não** quer dizer que esteja
    /// ocioso.
    ///
    /// Depois que o processo termina, só restam os resultados (concluído e
    /// erro): ninguém mais está trabalhando nem esperando ali.
    pub fn program_status(&self) -> Option<StatusSummary> {
        let ended = !self.is_running();
        let mut status = lock(&self.shared.status);
        if ended {
            status.program_ended();
        }
        status.summary()
    }

    /// O usuário viu o resultado: o que estava concluído ou com erro passa a
    /// ocioso. Devolve se algo mudou.
    pub fn acknowledge_status(&self) -> bool {
        lock(&self.shared.status).acknowledge()
    }

    /// Marca a mudança de estado como vista e informa se havia alguma.
    /// Depois disso, a próxima mudança volta a gerar
    /// `TerminalEvent::StatusChanged`. Chame antes de ler o estado.
    pub fn take_status_changed(&self) -> bool {
        self.shared.status_dirty.swap(false, Ordering::AcqRel)
    }

    /// Coleta a última notificação do programa (OSC 9), se houver, e rearma
    /// a emissão de `TerminalEvent::Notified`. O texto é do programa: já vem
    /// sem caracteres de controle e com tamanho limitado, mas continua sendo
    /// dado não confiável.
    pub fn take_notification(&self) -> Option<String> {
        self.shared
            .notification_dirty
            .store(false, Ordering::Release);
        lock(&self.shared.notification).take()
    }

    /// Total de bytes lidos do PTY e já aplicados à tela: quem vê a
    /// contagem mudar encontra na tela o que a fez mudar.
    pub fn bytes_read(&self) -> u64 {
        self.shared.bytes_read.load(Ordering::Relaxed)
    }

    /// O programa já escreveu alguma coisa? Na ordem inversa da contagem:
    /// quem vê na tela o texto do programa já encontra aqui um "sim".
    pub fn has_spoken(&self) -> bool {
        self.shared.spoke.load(Ordering::Relaxed)
    }

    /// Tempo desde a última saída do programa. É um fato observável, não uma
    /// inferência de que o agente esteja "ocioso" ou "trabalhando".
    pub fn since_last_output(&self) -> Duration {
        let last = Duration::from_millis(self.shared.last_output_ms.load(Ordering::Relaxed));
        self.shared.epoch.elapsed().saturating_sub(last)
    }

    /// Coleta o aviso de saída nova e rearma a emissão de
    /// [`TerminalEvent::Output`]. Deve ser chamado logo antes de desenhar.
    pub fn take_dirty(&self) -> bool {
        self.shared.dirty.swap(false, Ordering::AcqRel)
    }

    /// Coleta o aviso de campainha.
    pub fn take_bell(&self) -> bool {
        self.shared.bell.swap(false, Ordering::AcqRel)
    }

    /// Os avisos coalescidos que estão pendentes para este terminal, sem
    /// recolher nenhum (ver [`TerminalManager::take_lost_events`](super::TerminalManager::take_lost_events)).
    pub(super) fn pending_events(&self) -> Vec<TerminalEvent> {
        let id = self.id;
        let shared = &self.shared;
        [
            (&shared.status_dirty, TerminalEvent::StatusChanged(id)),
            (&shared.notification_dirty, TerminalEvent::Notified(id)),
            (&shared.title_dirty, TerminalEvent::TitleChanged(id)),
            (&shared.bell, TerminalEvent::Bell(id)),
            (&shared.dirty, TerminalEvent::Output(id)),
        ]
        .into_iter()
        .filter(|(pending, _)| pending.load(Ordering::Acquire))
        .map(|(_, event)| event)
        .collect()
    }

    /// Enfileira bytes para o PTY sem bloquear.
    pub fn write_bytes(&self, bytes: Vec<u8>) -> Result<(), TerminalError> {
        if bytes.is_empty() {
            return Ok(());
        }
        self.enqueue(Outgoing::Bytes(bytes))
    }

    fn enqueue(&self, item: Outgoing) -> Result<(), TerminalError> {
        if !self.is_running() {
            return Err(TerminalError::Closed);
        }
        self.input.try_send(item).map_err(|error| match error {
            TrySendError::Full(_) => TerminalError::InputQueueFull,
            TrySendError::Disconnected(_) => TerminalError::Closed,
        })
    }

    pub fn input_modes(&self) -> InputModes {
        self.emulator.lock().input_modes()
    }

    /// Envia uma tecla, codificada conforme os modos ativos. Retorna `false`
    /// quando o evento não gera bytes (ex.: soltar tecla em modo legado).
    pub fn send_key(&self, key: &KeyInput) -> Result<bool, TerminalError> {
        let modes = {
            let mut emulator = self.emulator.lock();
            // Digitar volta a acompanhar a saída, como em qualquer terminal.
            if emulator.display_offset() != 0 {
                emulator.scroll(ScrollTarget::Bottom);
            }
            emulator.input_modes()
        };
        match encode_key(key, &modes) {
            Some(bytes) => self.write_bytes(bytes).map(|()| true),
            None => Ok(false),
        }
    }

    /// Envia texto colado.
    pub fn send_paste(&self, text: &str) -> Result<(), TerminalError> {
        let modes = self.input_modes();
        self.write_bytes(encode_paste(text, &modes))
    }

    /// Envia `text` como um prompt: o texto entra como colagem (delimitada,
    /// se o programa pediu) e, depois de uma pausa, segue um Enter em escrita
    /// separada — como um usuário que cola o texto e então confirma.
    ///
    /// A pausa existe porque os compositores dos agentes distinguem digitação
    /// de colagem pelo ritmo das teclas, e um Enter colado ao texto pode ser
    /// lido como quebra de linha em vez de envio (ver
    /// [`EngineConfig::submit_pause`]).
    ///
    /// Com colagem delimitada, o Enter só segue se o programa reagir ao texto
    /// — isto é, se a tela mudar. Um diálogo de confirmação ignora texto
    /// colado; ali o Enter confirmaria a opção padrão, o que o CLT não deve
    /// fazer pelo usuário. Sem reação dentro de
    /// [`EngineConfig::submit_reaction_timeout`], o Enter é descartado e o
    /// motor emite [`TerminalEvent::PromptHeld`]. É uma proteção por indício,
    /// não uma garantia: uma tela que muda por outro motivo (uma animação, a
    /// saída de uma tarefa em andamento) conta como reação.
    ///
    /// Devolve o número deste prompt neste terminal (o primeiro é 1). É o
    /// que [`TerminalEvent::PromptHeld`] e [`Terminal::delivered`] citam:
    /// quem enviou sabe de qual prompt se fala.
    pub fn submit(&self, text: &str) -> Result<u64, TerminalError> {
        let (first, then, reaction) = {
            let mut emulator = self.emulator.lock();
            if emulator.display_offset() != 0 {
                emulator.scroll(ScrollTarget::Bottom);
            }
            let modes = emulator.input_modes();
            let enter =
                encode_key(&KeyInput::plain(Key::Enter), &modes).unwrap_or_else(|| b"\r".to_vec());
            // Sem colagem delimitada as linhas já seguem com seus próprios
            // Enter, e programas orientados a linha podem não ecoar nada.
            let reaction = (modes.bracketed_paste && !self.submit_reaction_timeout.is_zero())
                .then_some(self.submit_reaction_timeout);
            (encode_paste(text, &modes), enter, reaction)
        };
        // O número só é gasto se o prompt entrar na fila; quem chama é uma
        // thread só (a da aplicação).
        let seq = self.shared.submits.load(Ordering::Acquire) + 1;
        self.enqueue(Outgoing::Paced {
            seq,
            first,
            pause: self.submit_pause,
            then,
            reaction,
        })?;
        self.shared.submits.store(seq, Ordering::Release);
        Ok(seq)
    }

    /// O último prompt cujo Enter foi escrito no PTY (0: nenhum) e quantas
    /// vezes o programa tinha informado o estado até esse momento (ver
    /// [`Terminal::status_changes`]). Um relato de estado só é reação a um
    /// prompt se veio depois do Enter dele.
    pub fn delivered(&self) -> (u64, u64) {
        *lock(&self.shared.delivered)
    }

    /// Quantas vezes o programa informou o próprio estado desde que o
    /// terminal abriu. Só cresce.
    pub fn status_changes(&self) -> u64 {
        lock(&self.shared.status).changes()
    }

    /// O estado do programa para quem espera um trabalho terminar: o que
    /// ele disse, tenha o usuário visto ou não, e com "trabalhando" à frente
    /// de "concluído" (ver `ProgramStatus::work`). `None`: não informou nada.
    pub fn work_status(&self) -> Option<(ReportedState, Option<BlockKind>)> {
        let ended = !self.is_running();
        let mut status = lock(&self.shared.status);
        if ended {
            status.program_ended();
        }
        status.work()
    }

    /// Envia um evento de mouse, se o programa pediu esse tipo de relatório.
    pub fn send_mouse(&self, mouse: &MouseInput) -> Result<bool, TerminalError> {
        let modes = self.input_modes();
        match encode_mouse(mouse, &modes) {
            Some(bytes) => self.write_bytes(bytes).map(|()| true),
            None => Ok(false),
        }
    }

    /// Informa ganho/perda de foco, se o programa pediu esse relatório.
    pub fn send_focus(&self, focused: bool) -> Result<(), TerminalError> {
        match encode_focus(focused, &self.input_modes()) {
            Some(bytes) if self.is_running() => self.write_bytes(bytes.to_vec()),
            _ => Ok(()),
        }
    }

    /// Redimensiona emulador e PTY. O kernel avisa o programa com `SIGWINCH`.
    pub fn resize(&mut self, size: TermSize) -> Result<(), TerminalError> {
        if size == self.size {
            return Ok(());
        }
        // A trava é mantida até o PTY ser ajustado para que a leitora não
        // intercale saída formatada para o tamanho novo numa grade antiga.
        let mut emulator = self.emulator.lock();
        emulator.resize(size);
        self.master
            .resize(PtySize {
                rows: size.rows,
                cols: size.cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| TerminalError::Setup(e.to_string()))?;
        drop(emulator);
        self.size = size;
        Ok(())
    }

    /// Copia a área visível para `out`.
    pub fn snapshot(&self, out: &mut Snapshot) {
        let mut emulator = self.emulator.lock();
        emulator.end_expired_sync();
        emulator.snapshot(out);
    }

    /// Prazo de uma atualização sincronizada ainda aberta (ver [`Emulator::sync_deadline`]).
    pub fn sync_deadline(&self) -> Option<Instant> {
        self.emulator.lock().sync_deadline()
    }

    pub fn scroll(&self, target: ScrollTarget) {
        self.emulator.lock().scroll(target);
    }

    /// Acesso direto ao emulador, para diagnósticos e testes.
    pub fn with_emulator<R>(&self, f: impl FnOnce(&mut Emulator) -> R) -> R {
        f(&mut self.emulator.lock())
    }

    /// Pede o encerramento: `SIGHUP` para o grupo de processos, como faz um
    /// terminal ao ser fechado.
    pub fn terminate(&self) {
        self.signal(Signal::HUP);
    }

    /// Encerra à força com `SIGKILL`.
    pub fn kill(&self) {
        self.signal(Signal::KILL);
    }

    /// Encerra o processo e mantém o terminal: pede o encerramento e, se o
    /// processo ignorar o pedido, uma thread auxiliar o mata após a
    /// carência. A tela continua disponível para leitura.
    pub fn stop(&self) {
        if !self.is_running() {
            return;
        }
        self.terminate();
        let (Some(pid), shared, grace) = (self.pid, Arc::clone(&self.shared), self.kill_grace)
        else {
            return;
        };
        let id = self.id;
        let _ = spawn_thread(id, "ceifadora", move || {
            if shared.wait_exit(grace).is_none() {
                tracing::warn!(terminal = %id, pid, "processo ignorou SIGHUP; enviando SIGKILL");
                send_signal(pid, Signal::KILL);
            }
        });
    }

    /// Bloqueia até o processo terminar ou o prazo expirar.
    pub fn wait_exit(&self, timeout: Duration) -> Option<ExitInfo> {
        self.shared.wait_exit(timeout)
    }

    fn signal(&self, signal: Signal) {
        if !self.is_running() {
            return;
        }
        if let Some(pid) = self.pid {
            send_signal(pid, signal);
        }
    }
}

/// O que resta de um terminal fechado enquanto o processo dele não termina:
/// o bastante para esperar pelo fim e, se preciso, forçá-lo.
pub(super) struct Closing {
    pid: u32,
    shared: Arc<Shared>,
}

impl Closing {
    pub(super) fn is_running(&self) -> bool {
        self.shared.exit_info().is_none()
    }

    /// Espera o processo terminar; `true` se terminou dentro do prazo.
    pub(super) fn wait_exit(&self, timeout: Duration) -> bool {
        self.shared.wait_exit(timeout).is_some()
    }

    pub(super) fn kill(&self) {
        if self.is_running() {
            send_signal(self.pid, Signal::KILL);
        }
    }
}

impl Terminal {
    /// Para o gerenciador acompanhar o processo depois de fechar o terminal.
    /// `None` se o processo já terminou.
    pub(super) fn closing(&self) -> Option<Closing> {
        let pid = self.pid.filter(|_| self.is_running())?;
        Some(Closing {
            pid,
            shared: Arc::clone(&self.shared),
        })
    }
}

impl Drop for Terminal {
    /// Garante que nenhum processo fique órfão (ver [`Terminal::stop`]).
    fn drop(&mut self) {
        self.stop();
    }
}

fn spawn_thread(
    id: TerminalId,
    role: &str,
    body: impl FnOnce() + Send + 'static,
) -> Result<(), TerminalError> {
    thread::Builder::new()
        .name(format!("clt-pty-{id}-{role}"))
        .spawn(body)
        .map(drop)
        .map_err(|e| {
            TerminalError::Setup(crate::trf!(
                "could not create thread {role}: {e}",
                "não foi possível criar a thread {role}: {e}"
            ))
        })
}

/// Envia um sinal ao grupo do processo (o filho é líder de sessão e de grupo,
/// pois o PTY é o seu terminal controlador).
fn send_signal(pid: u32, signal: Signal) {
    let Some(pid) = i32::try_from(pid).ok().and_then(Pid::from_raw) else {
        return;
    };
    if kill_process_group(pid, signal).is_err() {
        // Sem grupo (processo já colhido ou sem `setsid`): tenta o processo.
        let _ = kill_process(pid, signal);
    }
}

/// Abre o arquivo de diagnóstico da saída bruta, se o recurso estiver ligado.
fn open_dump(id: TerminalId, config: &EngineConfig) -> Option<File> {
    let dir = config.dump_dir.as_ref()?;
    fs::create_dir_all(dir).ok()?;
    File::create(dir.join(format!("pty-{id}.raw"))).ok()
}

/// O que a thread leitora faz com o que o programa informa sobre o próprio
/// estado.
struct StatusHost<'a> {
    id: TerminalId,
    shared: &'a Shared,
    input: &'a SyncSender<Outgoing>,
    events: &'a EventSink,
}

impl StatusHost<'_> {
    /// Responde à consulta de suporte ao protocolo de estado. É a única
    /// coisa que o motor escreve de volta por causa de uma destas
    /// sequências, e o conteúdo é fixo: nada do que o programa enviou volta
    /// para ele.
    fn answer_query(&self, bel: bool) {
        // Como nas respostas do emulador: com a fila cheia, descarta.
        if self
            .input
            .try_send(Outgoing::Bytes(query_reply(bel)))
            .is_err()
        {
            self.shared
                .reply_dropped(self.id, "resposta à consulta de estado");
        }
    }

    fn on_signal(&self, signal: StatusSignal) {
        match signal {
            StatusSignal::Query { bel } => self.answer_query(bel),
            StatusSignal::Notification(text) => {
                *lock(&self.shared.notification) = Some(text);
                self.events.announce(
                    &self.shared.notification_dirty,
                    TerminalEvent::Notified(self.id),
                );
            }
            signal => {
                if lock(&self.shared.status).apply(&signal) {
                    self.events.announce(
                        &self.shared.status_dirty,
                        TerminalEvent::StatusChanged(self.id),
                    );
                }
            }
        }
    }
}

fn read_loop(
    id: TerminalId,
    mut reader: Box<dyn Read + Send>,
    emulator: &FairMutex<Emulator>,
    host: &StatusHost<'_>,
    mut dump: Option<File>,
) {
    let (shared, events) = (host.shared, host.events);
    let mut buffer = vec![0u8; 64 * 1024];
    let mut scanner = Scanner::default();
    let mut signals = Vec::new();
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => {
                let chunk = &buffer[..n];
                if let Some(file) = &mut dump {
                    // Falha de gravação desliga só o diagnóstico.
                    if file.write_all(chunk).is_err() {
                        dump = None;
                    }
                }
                // Antes da tela: quem vê o texto novo já vê também que o
                // programa escreveu.
                shared.spoke.store(true, Ordering::Relaxed);
                // O emulador descarta as sequências de estado; elas são
                // lidas aqui, em paralelo, do mesmo fluxo.
                scanner.feed(chunk, |at, signal| signals.push((at, signal)));
                let mut done = 0;
                for (at, signal) in signals.drain(..) {
                    if matches!(signal, StatusSignal::Query { .. }) {
                        // Quem consulta costuma mandar em seguida um pedido
                        // que todo terminal responde (DA1) e concluir que
                        // não há suporte se essa resposta chegar primeiro.
                        // Por isso a resposta à consulta entra na fila na
                        // ordem em que a consulta apareceu: o emulador trata
                        // o que veio antes, e só depois o que vem depois.
                        emulator.lock().advance(&chunk[done..at]);
                        done = at;
                    }
                    host.on_signal(signal);
                }
                emulator.lock().advance(&chunk[done..]);
                // A contagem vem depois da tela: quem a vê mudar encontra
                // na tela o que a fez mudar.
                shared.bytes_read.fetch_add(n as u64, Ordering::Relaxed);
                shared
                    .last_output_ms
                    .store(shared.epoch.elapsed().as_millis() as u64, Ordering::Relaxed);
                // Um único aviso fica pendente por terminal: os próximos só
                // voltam a ser emitidos depois de `take_dirty`.
                events.announce(&shared.dirty, TerminalEvent::Output(id));
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            // EIO é o fim normal: todos os descritores do lado escravo fecharam.
            Err(_) => break,
        }
    }
    tracing::debug!(terminal = %id, "leitura do PTY encerrada");
}

/// Laço da thread escritora. `screen` resume a tela do programa (ver
/// [`Emulator::screen_signature`]) e `held` avisa que um Enter foi retido.
///
/// Um prompt (`Outgoing::Paced`) nunca é escrito para um programa que
/// informou estar esperando o usuário, e isso é conferido **aqui**, no
/// instante de cada escrita — o texto e, depois da pausa, o Enter. Quem
/// enfileira o prompt também confere, mas entre enfileirar e escrever o Enter
/// passa pelo menos a pausa, tempo de sobra para um agente abrir um pedido de
/// aprovação; o Enter o confirmaria.
fn write_loop(
    mut writer: Box<dyn Write + Send>,
    input: &Receiver<Outgoing>,
    shared: &Shared,
    grace: Duration,
    screen: &dyn Fn() -> u64,
    held: &dyn Fn(HeldPrompt, u64),
) {
    let mut write = |bytes: &[u8]| {
        let written = writer.write_all(bytes).is_ok();
        let _ = writer.flush();
        written
    };
    // Quando o Enter do prompt anterior foi escrito.
    let mut last_enter: Option<Instant> = None;
    while let Ok(item) = input.recv() {
        let alive = match item {
            Outgoing::Bytes(bytes) => write(&bytes),
            Outgoing::Paced {
                seq,
                first,
                pause,
                then,
                reaction,
            } => 'prompt: {
                // Um prompt logo atrás de outro: o programa precisa de tempo
                // para dizer o que o anterior provocou (um pedido de
                // aprovação, por exemplo) antes de receber mais texto.
                if let Some(at) = last_enter {
                    let rest = pause.saturating_sub(at.elapsed());
                    if shared.wait_exit(rest).is_some() {
                        break 'prompt false;
                    }
                }
                if shared.awaits_user() {
                    held(HeldPrompt::NotSent, seq);
                    break 'prompt true;
                }
                let before = reaction.map(|limit| (limit, screen()));
                if !write(&first) {
                    break 'prompt false;
                }
                let sent_at = Instant::now();
                let outcome = match before {
                    Some((limit, before)) => await_reaction(shared, limit, before, screen),
                    None => Reaction::Seen,
                };
                match outcome {
                    // A pausa conta a partir do texto; se o processo terminar
                    // antes do fim dela, o restante não é enviado.
                    Reaction::Seen => {
                        let rest = pause.saturating_sub(sent_at.elapsed());
                        if shared.wait_exit(rest).is_some() {
                            false
                        } else if shared.awaits_user() {
                            // A reação ao texto pode ter sido justamente o
                            // pedido aparecendo na tela.
                            held(HeldPrompt::AwaitingUser, seq);
                            true
                        } else {
                            last_enter = Some(Instant::now());
                            // Anotado antes de escrever: o que o programa
                            // disser a partir daqui pode ser reação ao Enter.
                            let changes = lock(&shared.status).changes();
                            let written = write(&then);
                            if written {
                                *lock(&shared.delivered) = (seq, changes);
                            }
                            written
                        }
                    }
                    Reaction::Missing => {
                        held(HeldPrompt::NoReaction, seq);
                        true
                    }
                    Reaction::Exited => false,
                }
            }
        };
        if !alive {
            break;
        }
    }
    // `portable-pty` escreve "\n" + EOF ao destruir o escritor. Para que isso
    // nunca chegue a um agente ainda vivo (onde poderia ser lido como entrada),
    // o escritor só é destruído depois que o processo terminou.
    shared.wait_exit(grace + Duration::from_secs(1));
    drop(writer);
}

fn wait_loop(
    id: TerminalId,
    mut child: Box<dyn Child + Send + Sync>,
    shared: &Shared,
    events: &EventSink,
) {
    let info = match child.wait() {
        Ok(status) => ExitInfo {
            code: status.exit_code(),
            signal: status.signal().map(str::to_owned),
        },
        Err(error) => {
            tracing::error!(terminal = %id, %error, "falha ao aguardar o processo");
            ExitInfo {
                code: 1,
                signal: None,
            }
        }
    };
    tracing::info!(terminal = %id, code = info.code, signal = ?info.signal, "processo encerrado");
    *lock(&shared.exit) = Some(info.clone());
    shared.exited.notify_all();
    events.deliver(TerminalEvent::Exited(id, info));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Uma escrita e o instante em que aconteceu.
    type Recorded = (Instant, Vec<u8>);

    /// Escritor que registra quando cada escrita aconteceu.
    #[derive(Clone, Default)]
    struct Recorder(Arc<Mutex<Vec<Recorded>>>);

    impl Write for Recorder {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            lock(&self.0).push((Instant::now(), bytes.to_vec()));
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// Resultado de uma execução do laço de escrita.
    struct Run {
        writes: Vec<Recorded>,
        /// Quantas vezes um Enter foi retido.
        held: usize,
        /// Por quê, na ordem.
        reasons: Vec<HeldPrompt>,
        /// De quais prompts, na ordem.
        held_seqs: Vec<u64>,
        /// O que [`Terminal::delivered`] diria no fim.
        delivered: (u64, u64),
    }

    impl Run {
        fn bytes(&self) -> Vec<&[u8]> {
            self.writes.iter().map(|(_, b)| b.as_slice()).collect()
        }

        /// Tempo entre a primeira escrita e a de índice `index`.
        fn delay(&self, index: usize) -> Duration {
            self.writes[index].0.duration_since(self.writes[0].0)
        }
    }

    /// Escritor que, depois de cada escrita, deixa o "programa" reagir:
    /// `react` recebe o estado compartilhado e o índice da escrita.
    struct Reacting<F> {
        recorder: Recorder,
        shared: Arc<Shared>,
        react: F,
    }

    impl<F: Fn(&Arc<Shared>, usize)> Write for Reacting<F> {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            let index = {
                let mut writes = lock(&self.recorder.0);
                writes.push((Instant::now(), bytes.to_vec()));
                writes.len() - 1
            };
            (self.react)(&self.shared, index);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// O programa informa que espera uma aprovação, como chegaria pelo PTY.
    fn report_blocked(shared: &Shared) {
        let mut scanner = Scanner::default();
        scanner.feed(
            b"\x1b]7501;state=blocked:kind=permission\x1b\\",
            |_, signal| {
                lock(&shared.status).apply(&signal);
            },
        );
        assert!(shared.awaits_user());
    }

    /// Executa o laço de escrita. `screen` recebe o tempo desde a primeira
    /// escrita (`None` antes dela) e devolve o resumo da tela do "programa".
    fn run_writer(
        items: Vec<Outgoing>,
        exit_before: bool,
        screen: impl Fn(Option<Duration>) -> u64 + Send + 'static,
    ) -> Run {
        run_reacting_writer(items, exit_before, screen, |_, _| {})
    }

    /// Como [`run_writer`], com um programa que reage a cada escrita (ver
    /// [`Reacting`]). `react` com índice `usize::MAX` roda antes de tudo.
    fn run_reacting_writer(
        items: Vec<Outgoing>,
        exit_before: bool,
        screen: impl Fn(Option<Duration>) -> u64 + Send + 'static,
        react: impl Fn(&Arc<Shared>, usize) + Send + 'static,
    ) -> Run {
        let recorder = Recorder::default();
        let shared = Arc::new(Shared::new());
        react(&shared, usize::MAX);
        let held = Arc::new(Mutex::new(Vec::new()));
        let (tx, rx) = sync_channel(8);
        let exit = || {
            *lock(&shared.exit) = Some(ExitInfo {
                code: 0,
                signal: None,
            });
            shared.exited.notify_all();
        };
        if exit_before {
            exit();
        }
        let writer_shared = Arc::clone(&shared);
        let writer = Box::new(Reacting {
            recorder: recorder.clone(),
            shared: Arc::clone(&shared),
            react,
        });
        let seen = recorder.clone();
        let counter = Arc::clone(&held);
        let thread = thread::spawn(move || {
            let screen = || screen(lock(&seen.0).first().map(|(at, _)| at.elapsed()));
            let held = |why: HeldPrompt, seq: u64| lock(&counter).push((why, seq));
            write_loop(writer, &rx, &writer_shared, Duration::ZERO, &screen, &held);
        });
        for item in items {
            tx.send(item).expect("enfileirar");
        }
        drop(tx);
        // O laço só destrói o escritor depois que o processo terminou.
        thread::sleep(Duration::from_millis(400));
        exit();
        thread.join().expect("thread escritora");
        let held = lock(&held).clone();
        let delivered = *lock(&shared.delivered);
        Run {
            writes: lock(&recorder.0).clone(),
            held: held.len(),
            reasons: held.iter().map(|&(why, _)| why).collect(),
            held_seqs: held.iter().map(|&(_, seq)| seq).collect(),
            delivered,
        }
    }

    fn prompt(pause: u64, reaction: Option<u64>) -> Outgoing {
        numbered(1, pause, reaction)
    }

    fn numbered(seq: u64, pause: u64, reaction: Option<u64>) -> Outgoing {
        Outgoing::Paced {
            seq,
            first: b"texto".to_vec(),
            pause: Duration::from_millis(pause),
            then: b"\r".to_vec(),
            reaction: reaction.map(Duration::from_millis),
        }
    }

    #[test]
    fn dropping_a_terminal_releases_the_emulator_and_its_threads() {
        // Regressão: a thread escritora não pode manter o emulador vivo. Ele
        // guarda um remetente da fila dela; com uma referência forte no
        // sentido contrário, nenhum dos dois terminaria (um histórico inteiro
        // e três threads vazados por terminal fechado).
        let (events, _receiver) = mpsc::channel(16);
        let events = EventSink::new(events);
        let config = EngineConfig::default();
        let spec = SpawnSpec::new("/bin/sh").args(["-c", "sleep 30"]);
        let terminal = Terminal::spawn(
            TerminalId(4242),
            spec,
            TermSize::new(80, 24),
            &config,
            events,
        )
        .expect("iniciar processo");
        let emulator = Arc::downgrade(&terminal.emulator);
        let shared = Arc::downgrade(&terminal.shared);
        terminal.kill();
        assert!(terminal.wait_exit(Duration::from_secs(10)).is_some());
        drop(terminal);

        // As três threads devolvem suas referências ao terminar.
        let deadline = Instant::now() + Duration::from_secs(10);
        while emulator.strong_count() > 0 || shared.strong_count() > 0 {
            assert!(
                Instant::now() < deadline,
                "referências restantes: emulador {}, estado {}",
                emulator.strong_count(),
                shared.strong_count()
            );
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn paced_item_writes_twice_with_the_pause_in_between() {
        let run = run_writer(
            vec![prompt(120, None), Outgoing::Bytes(b"depois".to_vec())],
            false,
            |_| 0,
        );
        assert_eq!(run.bytes(), [&b"texto"[..], b"\r", b"depois"]);
        // O Enter sai em uma escrita própria, nunca antes da pausa.
        assert!(run.delay(1) >= Duration::from_millis(120));
        assert_eq!(run.held, 0);
    }

    #[test]
    fn enter_waits_for_the_program_to_react() {
        // A tela muda 80 ms depois do texto; a pausa (20 ms) já passou.
        let reacts_at = Duration::from_millis(80);
        let run = run_writer(vec![prompt(20, Some(300))], false, move |since| {
            u64::from(since.is_some_and(|since| since >= reacts_at))
        });
        assert_eq!(run.bytes(), [&b"texto"[..], b"\r"]);
        assert!(run.delay(1) >= reacts_at, "{:?}", run.delay(1));
        assert!(
            run.delay(1) < Duration::from_millis(300),
            "{:?}",
            run.delay(1)
        );
        assert_eq!(run.held, 0);
    }

    #[test]
    fn pause_still_applies_when_the_reaction_is_immediate() {
        let run = run_writer(vec![prompt(120, Some(300))], false, |since| {
            u64::from(since.is_some())
        });
        assert_eq!(run.bytes(), [&b"texto"[..], b"\r"]);
        assert!(run.delay(1) >= Duration::from_millis(120));
        assert_eq!(run.held, 0);
    }

    #[test]
    fn enter_is_held_when_the_program_does_not_react() {
        // A tela nunca muda: é o que acontece quando um diálogo ignora o
        // texto colado. O Enter não pode ser enviado.
        let run = run_writer(
            vec![prompt(20, Some(100)), Outgoing::Bytes(b"depois".to_vec())],
            false,
            |_| 7,
        );
        assert_eq!(run.bytes(), [&b"texto"[..], b"depois"]);
        assert_eq!(run.held, 1);
        // O restante da fila só anda depois do prazo, e continua andando.
        assert!(run.delay(1) >= Duration::from_millis(100));
    }

    #[test]
    fn each_prompt_is_known_by_its_number_when_held_and_when_delivered() {
        // O primeiro prompt é retido (a tela não reage ao texto dele); o
        // segundo segue. Quem enviou sabe de qual dos dois se fala.
        let run = run_writer(
            vec![numbered(4, 20, Some(60)), numbered(5, 20, None)],
            false,
            |_| 7,
        );
        assert_eq!(run.reasons, [HeldPrompt::NoReaction]);
        assert_eq!(run.held_seqs, [4]);
        assert_eq!(run.delivered.0, 5, "só o Enter do segundo saiu");
    }

    #[test]
    fn a_report_only_counts_as_a_reaction_after_the_enter() {
        // O programa informa o estado duas vezes antes do Enter (uma antes
        // de tudo, outra ao receber o texto) e uma depois dele. A marca da
        // entrega guarda quantos relatos havia quando o Enter saiu.
        let report = |shared: &Shared| {
            let mut scanner = Scanner::default();
            scanner.feed(b"\x1b]7501;state=idle\x1b\\", |_, signal| {
                lock(&shared.status).apply(&signal);
            });
        };
        let run = run_reacting_writer(
            vec![numbered(1, 20, None)],
            false,
            |_| 0,
            move |shared, _| report(shared),
        );
        assert_eq!(run.bytes(), [&b"texto"[..], b"\r"]);
        assert_eq!(run.delivered, (1, 2), "dois relatos antes do Enter");
    }

    #[test]
    fn a_prompt_is_not_written_to_a_program_that_awaits_the_user() {
        // O programa já disse que espera uma aprovação: nem o texto segue.
        // O que vem depois na fila (as teclas do próprio usuário) segue.
        let run = run_reacting_writer(
            vec![prompt(20, None), Outgoing::Bytes(b"depois".to_vec())],
            false,
            |_| 0,
            |shared, index| {
                if index == usize::MAX {
                    report_blocked(shared);
                }
            },
        );
        assert_eq!(run.bytes(), [&b"depois"[..]]);
        assert_eq!(run.reasons, [HeldPrompt::NotSent]);
    }

    #[test]
    fn the_enter_is_held_when_the_request_opens_after_the_text() {
        // O pedido de aprovação aparece entre o texto e o Enter — inclusive
        // como reação ao próprio texto, que é o que a verificação da tela
        // tomaria por sinal verde.
        for reaction in [None, Some(300)] {
            let run = run_reacting_writer(
                vec![prompt(60, reaction), Outgoing::Bytes(b"depois".to_vec())],
                false,
                |since| u64::from(since.is_some()),
                |shared, index| {
                    if index == 0 {
                        report_blocked(shared);
                    }
                },
            );
            assert_eq!(run.bytes(), [&b"texto"[..], b"depois"], "{reaction:?}");
            assert_eq!(run.reasons, [HeldPrompt::AwaitingUser], "{reaction:?}");
        }
    }

    #[test]
    fn a_second_prompt_waits_for_what_the_first_one_caused() {
        // O Enter do primeiro prompt abre um pedido de aprovação, que o
        // programa leva um instante para informar. O segundo prompt, já na
        // fila, não pode chegar antes disso: nem o texto dele é escrito.
        let run = run_reacting_writer(
            vec![prompt(120, None), prompt(120, None)],
            false,
            |_| 0,
            |shared, index| {
                if index == 1 {
                    let shared = Arc::clone(shared);
                    thread::spawn(move || {
                        thread::sleep(Duration::from_millis(40));
                        report_blocked(&shared);
                    });
                }
            },
        );
        assert_eq!(run.bytes(), [&b"texto"[..], b"\r"]);
        assert_eq!(run.reasons, [HeldPrompt::NotSent]);
    }

    #[test]
    fn prompts_flow_again_once_the_program_stops_waiting() {
        // Bloqueado antes do primeiro; a resposta do usuário (aqui, o que o
        // programa informa depois dela) libera os seguintes.
        let run = run_reacting_writer(
            vec![
                prompt(20, None),
                Outgoing::Bytes(b"s".to_vec()),
                prompt(20, None),
            ],
            false,
            |_| 0,
            |shared, index| {
                if index == usize::MAX {
                    report_blocked(shared);
                } else if index == 0 {
                    let mut scanner = Scanner::default();
                    scanner.feed(b"\x1b]7501;state=working\x1b\\", |_, signal| {
                        lock(&shared.status).apply(&signal);
                    });
                }
            },
        );
        assert_eq!(run.bytes(), [&b"s"[..], b"texto", b"\r"]);
        assert_eq!(run.reasons, [HeldPrompt::NotSent]);
    }

    #[test]
    fn a_dropped_reply_is_logged_once_per_terminal() {
        // O que conta é a marca: a segunda chamada não passa por ela.
        let shared = Shared::new();
        assert!(!shared.reply_dropped.load(Ordering::Relaxed));
        shared.reply_dropped(TerminalId(1), "resposta");
        assert!(shared.reply_dropped.load(Ordering::Relaxed));
        shared.reply_dropped(TerminalId(1), "resposta");
        assert!(shared.reply_dropped.swap(false, Ordering::Relaxed));
    }

    #[test]
    fn an_event_that_does_not_fit_keeps_its_mark_and_is_reported_as_lost() {
        let (sender, mut receiver) = mpsc::channel(1);
        let sink = EventSink::new(sender);
        let (first, second) = (AtomicBool::new(false), AtomicBool::new(false));
        sink.announce(&first, TerminalEvent::Output(TerminalId(1)));
        assert!(!sink.take_lost());
        // Não cabe: a marca fica armada e a perda, registrada.
        sink.announce(&second, TerminalEvent::Bell(TerminalId(1)));
        assert!(second.load(Ordering::Acquire));
        assert!(sink.take_lost());
        assert!(!sink.take_lost(), "a perda é recolhida uma vez");
        // Uma marca armada não emite de novo.
        sink.announce(&first, TerminalEvent::Output(TerminalId(1)));
        assert_eq!(
            receiver.try_recv(),
            Ok(TerminalEvent::Output(TerminalId(1)))
        );
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn nothing_is_sent_after_the_pause_if_the_process_exited() {
        for reaction in [None, Some(200)] {
            let run = run_writer(vec![prompt(50, reaction)], true, |_| 0);
            assert_eq!(run.bytes(), [&b"texto"[..]]);
            assert_eq!(run.held, 0, "processo encerrado não é falta de reação");
        }
    }
}
