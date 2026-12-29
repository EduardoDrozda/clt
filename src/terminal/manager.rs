//! Conjunto de terminais do processo.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::mpsc;

use super::palette::Palette;
use super::session::{Closing, EventSink, SpawnSpec, Terminal};
use super::{TermSize, TerminalError, TerminalEvent, TerminalId};

/// Limites e parâmetros do motor.
#[derive(Clone, Debug)]
pub struct EngineConfig {
    /// Linhas de scrollback mantidas por terminal.
    pub scrollback_lines: usize,
    /// Capacidade, em mensagens, da fila de entrada de cada terminal.
    pub input_queue: usize,
    /// Capacidade do canal de eventos para o hospedeiro.
    pub event_queue: usize,
    /// Tempo concedido após `SIGHUP` antes de recorrer a `SIGKILL`.
    pub kill_grace: Duration,
    /// Pausa entre o texto de um prompt e o Enter que o envia
    /// ([`Terminal::submit`]).
    ///
    /// No Codex, um Enter que chega até 120 ms depois de uma rajada de
    /// caracteres é tratado como quebra de linha do texto colado, e não como
    /// envio (`PASTE_ENTER_SUPPRESS_WINDOW`, codex-rs 0.180). O padrão fica
    /// acima dessa janela, para o Enter valer como uma tecla do usuário mesmo
    /// quando o programa não usa colagem delimitada.
    pub submit_pause: Duration,
    /// Prazo para um programa com colagem delimitada reagir ao texto de um
    /// prompt (qualquer mudança visível na tela) antes do Enter. Sem reação,
    /// o Enter **não** é enviado: um diálogo de confirmação ignora o texto
    /// colado, e o Enter confirmaria a opção padrão dele em nome do usuário.
    /// `Duration::ZERO` desliga a verificação.
    pub submit_reaction_timeout: Duration,
    pub palette: Arc<Palette>,
    /// Diagnóstico: quando definido, a saída bruta de cada PTY é gravada em
    /// `<dir>/pty-<id>.raw`, exatamente como o programa a enviou.
    pub dump_dir: Option<PathBuf>,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            scrollback_lines: 2_000,
            input_queue: 256,
            event_queue: 1_024,
            kill_grace: Duration::from_millis(1_500),
            submit_pause: Duration::from_millis(150),
            submit_reaction_timeout: Duration::from_millis(1_000),
            palette: Arc::new(Palette::default()),
            dump_dir: None,
        }
    }
}

/// Cria, redimensiona e encerra terminais.
pub struct TerminalManager {
    config: EngineConfig,
    terminals: BTreeMap<TerminalId, Terminal>,
    /// Processos de terminais já fechados que ainda não terminaram.
    closing: Vec<Closing>,
    next_id: u64,
    events: EventSink,
}

impl TerminalManager {
    /// Cria o gerenciador e o receptor dos eventos dos terminais.
    pub fn new(config: EngineConfig) -> (Self, mpsc::Receiver<TerminalEvent>) {
        let (events, receiver) = mpsc::channel(config.event_queue);
        let manager = Self {
            config,
            terminals: BTreeMap::new(),
            closing: Vec::new(),
            next_id: 1,
            events: EventSink::new(events),
        };
        (manager, receiver)
    }

    pub fn config(&self) -> &EngineConfig {
        &self.config
    }

    /// Para mudar o que vale nos terminais abertos daqui em diante. Os que
    /// já estão abertos ficam como nasceram.
    pub fn config_mut(&mut self) -> &mut EngineConfig {
        &mut self.config
    }

    /// Reserva um identificador sem iniciar terminal nenhum. Serve a quem
    /// precisa nomear algo que ainda não tem processo (uma aba guardada de
    /// uma execução anterior): nenhum terminal terá esse número.
    pub fn reserve(&mut self) -> TerminalId {
        let id = TerminalId(self.next_id);
        self.next_id += 1;
        id
    }

    /// Inicia um novo terminal.
    pub fn spawn(&mut self, spec: SpawnSpec, size: TermSize) -> Result<TerminalId, TerminalError> {
        let id = TerminalId(self.next_id);
        let terminal = Terminal::spawn(id, spec, size, &self.config, self.events.clone())?;
        self.next_id += 1;
        self.terminals.insert(id, terminal);
        Ok(id)
    }

    /// Os avisos que não couberam na fila de eventos desde a última chamada
    /// — refeitos a partir das marcas pendentes de cada terminal.
    ///
    /// Um aviso coalescido que não cabe na fila deixa a marca dele armada, e
    /// nenhum outro é emitido até o hospedeiro recolhê-la. Quem trata os
    /// eventos chama isto depois de cada um: com a fila cheia há sempre um
    /// evento a caminho, de modo que a perda é vista em seguida. Um aviso que
    /// ainda esteja na fila pode aparecer aqui também; tratá-lo duas vezes
    /// não muda nada.
    pub fn take_lost_events(&self) -> Vec<TerminalEvent> {
        if !self.events.take_lost() {
            return Vec::new();
        }
        self.terminals
            .values()
            .flat_map(Terminal::pending_events)
            .collect()
    }

    pub fn get(&self, id: TerminalId) -> Option<&Terminal> {
        self.terminals.get(&id)
    }

    pub fn get_mut(&mut self, id: TerminalId) -> Option<&mut Terminal> {
        self.terminals.get_mut(&id)
    }

    pub fn iter(&self) -> impl Iterator<Item = &Terminal> {
        self.terminals.values()
    }

    pub fn len(&self) -> usize {
        self.terminals.len()
    }

    pub fn is_empty(&self) -> bool {
        self.terminals.is_empty()
    }

    /// Quantos processos ainda estão em execução.
    pub fn running_count(&self) -> usize {
        self.terminals.values().filter(|t| t.is_running()).count()
    }

    /// Fecha um terminal. O processo recebe `SIGHUP` e, se não sair dentro da
    /// carência, `SIGKILL` (ver `Drop` de [`Terminal`]). Não bloqueia.
    pub fn close(&mut self, id: TerminalId) -> bool {
        self.closing.retain(Closing::is_running);
        let Some(terminal) = self.terminals.remove(&id) else {
            return false;
        };
        // A thread que escala para `SIGKILL` morre junto com o CLT: se ele
        // sair antes da carência, é o `shutdown` que termina o serviço.
        self.closing.extend(terminal.closing());
        true
    }

    /// Aplica o mesmo tamanho a todos os terminais.
    pub fn resize_all(&mut self, size: TermSize) {
        for terminal in self.terminals.values_mut() {
            if let Err(error) = terminal.resize(size) {
                tracing::warn!(terminal = %terminal.id(), %error, "falha ao redimensionar");
            }
        }
    }

    /// Encerra todos os processos e aguarda, bloqueando no máximo a carência
    /// configurada (mais uma pequena margem para a coleta após `SIGKILL`).
    pub fn shutdown(&mut self) {
        self.closing.retain(Closing::is_running);
        if self.terminals.is_empty() && self.closing.is_empty() {
            return;
        }
        for terminal in self.terminals.values() {
            terminal.terminate();
        }
        let deadline = Instant::now() + self.config.kill_grace;
        let mut stubborn = Vec::new();
        for terminal in self.terminals.values() {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if terminal.wait_exit(remaining).is_none() {
                terminal.kill();
                stubborn.push(terminal.id());
            }
        }
        // Terminais fechados há pouco (uma aba, um chat removido) já
        // receberam `SIGHUP`; os que o ignoraram são encerrados aqui.
        let closing = std::mem::take(&mut self.closing);
        let mut killed = Vec::new();
        for process in closing {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if !process.wait_exit(remaining) {
                process.kill();
                killed.push(process);
            }
        }
        for id in stubborn {
            if let Some(terminal) = self.terminals.get(&id) {
                let _ = terminal.wait_exit(Duration::from_millis(500));
            }
        }
        for process in killed {
            process.wait_exit(Duration::from_millis(500));
        }
        self.terminals.clear();
    }
}

impl Drop for TerminalManager {
    fn drop(&mut self) {
        self.shutdown();
    }
}
