//! Simulador determinístico de agente.
//!
//! Os testes e os benchmarks não podem depender de um CLI de IA real (rede,
//! conta, custo, saída não reproduzível). Este módulo faz o próprio binário
//! do CLT se comportar como um "agente" previsível dentro de um PTY: imprime
//! um prompt, responde a linhas, pede aprovação, usa a tela alternativa,
//! consulta o terminal e gera saída em volume.
//!
//! É acionado pelo subcomando oculto `clt sim <cenário>`.

use std::io::{self, BufRead, Read, Write};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use clap::{Args, Subcommand};

#[derive(Debug, Args)]
pub struct SimArgs {
    #[command(subcommand)]
    pub scenario: Scenario,
}

#[derive(Debug, Subcommand)]
pub enum Scenario {
    /// Agente interativo fictício, orientado a linhas.
    Agent {
        /// Informa o próprio estado ao terminal (OSC 7501), como os agentes
        /// que seguem o protocolo: ocioso ao iniciar, trabalhando a cada
        /// prompt, bloqueado enquanto espera uma aprovação ou uma resposta,
        /// concluído ao terminar.
        #[arg(long)]
        status: bool,
    },
    /// Emite linhas coloridas numeradas e termina.
    Stream {
        #[arg(long, default_value_t = 1000)]
        lines: u64,
        /// Largura do texto de cada linha, sem contar as sequências de cor.
        #[arg(long, default_value_t = 80)]
        width: usize,
        /// Pausa entre linhas, em microssegundos.
        #[arg(long, default_value_t = 0)]
        delay_us: u64,
    },
    /// Compositor de prompts como o dos agentes reais: modo bruto, colagem
    /// delimitada, Enter envia. Sai com Ctrl+D.
    Composer,
    /// Ecoa a entrada em modo bruto até receber Ctrl+D.
    Echo,
    /// Consulta posição do cursor e atributos do terminal e imprime as respostas.
    Query,
    /// Pergunta ao terminal se ele entende o protocolo de estado (OSC 7501)
    /// e, logo em seguida, os atributos dele (DA1); imprime o que voltou, na
    /// ordem em que voltou.
    StatusQuery {
        /// Termina a consulta com ST (`ESC \`) em vez de BEL.
        #[arg(long)]
        st: bool,
    },
    /// Agente de equipe fictício: recebe o pedido de uma tarefa como os
    /// agentes reais (modo bruto, colagem delimitada, Enter envia), informa
    /// o próprio estado (OSC 7501) e escreve o arquivo de resultado que o
    /// pedido indica. Uma linha `sim: <diretiva>` no pedido muda o que ele
    /// faz: `falhar`, `calar`, `perguntar`, `aprovar`, `demorar`, `erro`.
    Worker,
    /// Imprime o tamanho do terminal sempre que ele muda.
    Size,
    /// Fica em execução sem escrever nada, até ser encerrado.
    Silent,
    /// Agente ACP fictício (JSON-RPC pela entrada e saída padrão): conta,
    /// cota e sessão com dados fixos.
    Acp {
        /// Rótulo do plano informado.
        #[arg(long, default_value = "Plano Fictício")]
        plan: String,
        /// Como a cota é informada.
        #[arg(long, value_enum, default_value = "always")]
        quota: crate::acp::fake::FakeQuota,
        /// Percentual usado do limite.
        #[arg(long, default_value_t = 42.0)]
        used: f64,
        /// Versão do protocolo que o agente diz falar.
        #[arg(long, default_value_t = 1)]
        protocol: u64,
        /// Responde como quem não fez login.
        #[arg(long)]
        logged_out: bool,
        /// Faz um pedido ao cliente ao abrir a sessão.
        #[arg(long)]
        asks: bool,
        /// Grava os nomes das variáveis de ambiente recebidas.
        #[arg(long, value_name = "ARQUIVO")]
        env_out: Option<std::path::PathBuf>,
        /// Fala como `codex app-server`, não como ACP.
        #[arg(long)]
        app_server: bool,
        /// No modo do Codex: login por chave de API.
        #[arg(long)]
        api_key: bool,
        /// Fala como o `claude` no modo de conversa por JSON, não como ACP.
        #[arg(long)]
        claude: bool,
        /// O que o CLI de verdade receberia a mais; é ignorado.
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, hide = true)]
        rest: Vec<String>,
    },
}

/// Executa o cenário e devolve o código de saída do processo.
pub fn run(args: SimArgs) -> io::Result<i32> {
    match args.scenario {
        Scenario::Agent { status } => agent(status),
        Scenario::Stream {
            lines,
            width,
            delay_us,
        } => stream(lines, width, delay_us).map(|()| 0),
        Scenario::Composer => composer().map(|()| 0),
        Scenario::Worker => worker(),
        Scenario::Echo => echo().map(|()| 0),
        Scenario::Query => query(),
        Scenario::StatusQuery { st } => status_query(st),
        Scenario::Size => size_watch(),
        Scenario::Acp {
            plan,
            quota,
            used,
            protocol,
            logged_out,
            asks,
            env_out,
            app_server,
            api_key,
            claude,
            rest: _,
        } => crate::acp::fake::run(&crate::acp::fake::FakeOptions {
            plan,
            quota,
            used,
            protocol,
            logged_out,
            asks,
            env_out,
            app_server,
            api_key,
            claude,
        }),
        Scenario::Silent => loop {
            thread::sleep(Duration::from_secs(3600));
        },
    }
}

/// Linha `n` do cenário de fluxo: texto determinístico com cor ANSI.
pub fn stream_line(n: u64, width: usize) -> String {
    let label = format!("linha {n:08} ");
    let filler: String = (0..width.saturating_sub(label.len()))
        .map(|i| char::from(b'a' + ((n as usize + i) % 26) as u8))
        .collect();
    format!("\x1b[3{}m{label}\x1b[0m{filler}", 1 + n % 6)
}

fn stream(lines: u64, width: usize, delay_us: u64) -> io::Result<()> {
    let stdout = io::stdout();
    let mut out = io::BufWriter::with_capacity(64 * 1024, stdout.lock());
    for n in 0..lines {
        writeln!(out, "{}", stream_line(n, width))?;
        if delay_us > 0 {
            out.flush()?;
            thread::sleep(Duration::from_micros(delay_us));
        }
    }
    writeln!(out, "STREAM-END {lines}")?;
    out.flush()
}

/// Nome com que o agente simulado se apresenta nos relatos de estado.
pub const SIM_APP: &str = "sim";

/// Um relato de estado (OSC 7501), como os agentes reais o escrevem.
fn report(out: &mut impl Write, body: &str) -> io::Result<()> {
    write!(out, "\x1b]7501;{body}\x1b\\")?;
    out.flush()
}

fn agent(status: bool) -> io::Result<i32> {
    let stdin = io::stdin();
    let mut out = io::stdout();
    // Com `--status`, cada mudança de estado é informada ao terminal.
    let state = |out: &mut io::Stdout, state: &str| {
        if status {
            report(out, &format!("state={state}:app={SIM_APP}"))
        } else {
            Ok(())
        }
    };
    writeln!(out, "\x1b[1;35m✦ agente simulado\x1b[0m pronto")?;
    state(&mut out, "idle")?;
    let mut line = String::new();
    loop {
        write!(out, "sim> ")?;
        out.flush()?;
        line.clear();
        if stdin.lock().read_line(&mut line)? == 0 {
            return Ok(0);
        }
        let input = line.trim();
        let (command, argument) = input.split_once(' ').unwrap_or((input, ""));
        match command {
            "" => {}
            "/exit" => {
                writeln!(out, "até logo")?;
                return Ok(argument.parse().unwrap_or(0));
            }
            "/size" => match terminal_size() {
                Some((cols, rows)) => writeln!(out, "SIZE {cols}x{rows}")?,
                None => writeln!(out, "SIZE desconhecido")?,
            },
            "/alt" => {
                write!(out, "\x1b[?1049h\x1b[2J\x1b[HALT-SCREEN (Enter volta)")?;
                out.flush()?;
                line.clear();
                stdin.lock().read_line(&mut line)?;
                write!(out, "\x1b[?1049l")?;
                writeln!(out, "de volta à tela principal")?;
            }
            "/approve" => {
                state(&mut out, "blocked:kind=permission")?;
                write!(out, "\x1b[33mPermitir `rm -rf build`?\x1b[0m [s/N] ")?;
                out.flush()?;
                line.clear();
                stdin.lock().read_line(&mut line)?;
                let approved = matches!(line.trim(), "s" | "S" | "y" | "Y");
                state(&mut out, "working")?;
                writeln!(out, "{}", if approved { "APROVADO" } else { "NEGADO" })?;
                state(&mut out, "done")?;
            }
            // Uma pergunta ao usuário: a resposta é a próxima linha.
            "/ask" => {
                state(&mut out, "blocked:kind=question")?;
                write!(out, "\x1b[33mQual branch usar?\x1b[0m ")?;
                out.flush()?;
                line.clear();
                stdin.lock().read_line(&mut line)?;
                state(&mut out, "working")?;
                writeln!(out, "RESPOSTA: {}", line.trim())?;
                state(&mut out, "done")?;
            }
            // Trabalho que só termina com a próxima linha.
            "/work" => {
                state(&mut out, "working")?;
                writeln!(out, "TRABALHANDO (Enter termina)")?;
                out.flush()?;
                line.clear();
                stdin.lock().read_line(&mut line)?;
                writeln!(out, "PRONTO")?;
                state(&mut out, "done")?;
            }
            "/fail" => {
                writeln!(out, "FALHOU")?;
                state(&mut out, "error")?;
            }
            // O corpo de um relato de estado, escrito como veio: para testar
            // o que o terminal faz com cada relato, inclusive os inválidos.
            "/report" => report(&mut out, argument)?,
            // Progresso (OSC 9;4): `/progress ESTADO[;PERCENTUAL]`.
            "/progress" => write!(out, "\x1b]9;4;{argument}\x07")?,
            // Notificação (OSC 9).
            "/notify" => write!(out, "\x1b]9;{argument}\x07")?,
            // Marca de prompt de shell (OSC 133;A) e reinício do terminal.
            "/prompt-mark" => write!(out, "\x1b]133;A\x07")?,
            "/reset" => write!(out, "\x1bc")?,
            "/title" => write!(out, "\x1b]0;{argument}\x07")?,
            "/bell" => write!(out, "\x07")?,
            "/stream" => {
                // `/stream LINHAS [LARGURA]`, com escrita em blocos grandes.
                let mut parts = argument.split_whitespace();
                let lines = parts.next().and_then(|v| v.parse().ok()).unwrap_or(10);
                let width = parts.next().and_then(|v| v.parse().ok()).unwrap_or(40);
                let mut block = io::BufWriter::with_capacity(64 * 1024, out.lock());
                for n in 0..lines {
                    writeln!(block, "{}", stream_line(n, width))?;
                }
                writeln!(block, "STREAM-END {lines}")?;
                block.flush()?;
            }
            _ => {
                state(&mut out, "working")?;
                writeln!(out, "\x1b[32m●\x1b[0m trabalhando…")?;
                writeln!(out, "resposta: {}", input.to_uppercase())?;
                state(&mut out, "done")?;
            }
        }
    }
}

const PASTE_START: &[u8] = b"\x1b[200~";
const PASTE_END: &[u8] = b"\x1b[201~";

/// O que o compositor simulado fez com a entrada recebida.
#[derive(Debug, PartialEq, Eq)]
enum ComposerEvent {
    /// Enter fora de uma colagem, com texto no rascunho.
    Submit(String),
    /// Enter fora de uma colagem, com o rascunho vazio.
    EmptyEnter,
    /// O comando `/dialogo` abriu um pedido de confirmação.
    DialogOpened,
    /// O pedido foi respondido: `true` com Enter (a opção padrão), `false`
    /// com `n`.
    DialogAnswered(bool),
    Quit,
}

/// Comando que faz o compositor simulado abrir um pedido de confirmação.
const DIALOG_COMMAND: &str = "/dialogo";

/// Rascunho de um compositor de prompts. Reproduz a regra que importa nos
/// agentes reais: dentro de uma colagem delimitada, quebras de linha são
/// texto; fora dela, Enter envia.
///
/// Também reproduz o que torna um diálogo perigoso para quem envia prompts:
/// enquanto ele está aberto, texto colado é ignorado em silêncio e um Enter
/// confirma a opção padrão.
#[derive(Default)]
struct Composer {
    draft: Vec<u8>,
    /// Bytes que ainda podem ser o começo de um delimitador de colagem.
    pending: Vec<u8>,
    pasting: bool,
    dialog: bool,
}

impl Composer {
    fn feed(&mut self, bytes: &[u8]) -> Vec<ComposerEvent> {
        let mut events = Vec::new();
        for &byte in bytes {
            self.pending.push(byte);
            let marker = if self.pasting { PASTE_END } else { PASTE_START };
            if marker.starts_with(&self.pending) {
                if self.pending.len() == marker.len() {
                    self.pasting = !self.pasting;
                    self.pending.clear();
                }
                continue;
            }
            for byte in std::mem::take(&mut self.pending) {
                if self.dialog {
                    match byte {
                        _ if self.pasting => {}
                        b'\r' | b'\n' => {
                            self.dialog = false;
                            events.push(ComposerEvent::DialogAnswered(true));
                        }
                        b'n' => {
                            self.dialog = false;
                            events.push(ComposerEvent::DialogAnswered(false));
                        }
                        0x04 => events.push(ComposerEvent::Quit),
                        _ => {}
                    }
                    continue;
                }
                match byte {
                    _ if self.pasting => self.draft.push(byte),
                    b'\r' | b'\n' if self.draft.is_empty() => {
                        events.push(ComposerEvent::EmptyEnter);
                    }
                    b'\r' | b'\n' => {
                        let text = String::from_utf8_lossy(&self.draft).into_owned();
                        self.draft.clear();
                        if text == DIALOG_COMMAND {
                            self.dialog = true;
                            events.push(ComposerEvent::DialogOpened);
                        } else {
                            events.push(ComposerEvent::Submit(text));
                        }
                    }
                    0x04 => events.push(ComposerEvent::Quit),
                    byte => self.draft.push(byte),
                }
            }
        }
        events
    }
}

fn composer() -> io::Result<()> {
    crossterm::terminal::enable_raw_mode()?;
    let result = (|| {
        let mut stdin = io::stdin().lock();
        let mut out = io::stdout().lock();
        // Pede colagem delimitada, como fazem Codex, Claude Code e Antigravity.
        write!(out, "\x1b[?2004hcompositor> ")?;
        out.flush()?;
        let mut state = Composer::default();
        let mut sent = 0u32;
        // Quanto do rascunho já foi mostrado na tela.
        let mut echoed = 0usize;
        let mut buffer = [0u8; 4096];
        loop {
            let n = stdin.read(&mut buffer)?;
            if n == 0 {
                return Ok(());
            }
            for event in state.feed(&buffer[..n]) {
                // Todo evento esvazia o rascunho.
                echoed = 0;
                match event {
                    ComposerEvent::DialogOpened => {
                        write!(out, "\r\nPermitir a ação? [Enter confirma / n recusa]")?;
                        continue;
                    }
                    ComposerEvent::DialogAnswered(true) => write!(out, "\r\nDIALOGO CONFIRMADO")?,
                    ComposerEvent::DialogAnswered(false) => write!(out, "\r\nDIALOGO RECUSADO")?,
                    ComposerEvent::Submit(text) => {
                        sent += 1;
                        let lines = text.split(['\n', '\r']).count();
                        let shown = text.replace(['\n', '\r'], "⏎");
                        write!(out, "\r\nENVIADO {sent} [{lines} linha(s)]: {shown}")?;
                    }
                    ComposerEvent::EmptyEnter => write!(out, "\r\nENTER sem texto")?,
                    ComposerEvent::Quit => {
                        write!(out, "\x1b[?2004l\r\n")?;
                        return out.flush();
                    }
                }
                write!(out, "\r\ncompositor> ")?;
            }
            echo_draft(&mut out, &state.draft, &mut echoed)?;
            out.flush()?;
        }
    })();
    crossterm::terminal::disable_raw_mode()?;
    result
}

/// Mostra na tela o que entrou no rascunho desde a última vez, como um
/// compositor de verdade (só sequências UTF-8 completas).
fn echo_draft(out: &mut impl Write, draft: &[u8], echoed: &mut usize) -> io::Result<()> {
    let fresh = &draft[(*echoed).min(draft.len())..];
    let valid = match std::str::from_utf8(fresh) {
        Ok(text) => text,
        Err(error) => std::str::from_utf8(&fresh[..error.valid_up_to()]).unwrap_or(""),
    };
    if !valid.is_empty() {
        write!(out, "{}", valid.replace(['\n', '\r'], "⏎"))?;
        *echoed += valid.len();
    }
    Ok(())
}

/// O que o agente de equipe simulado faz com um pedido.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WorkerPlan {
    /// Escreve o resultado e termina a tarefa.
    Deliver,
    /// Sai com erro, sem escrever o resultado.
    Fail,
    /// Para sem escrever o resultado.
    Quiet,
    /// Faz uma pergunta e só continua depois da resposta.
    Ask,
    /// Pede uma aprovação e só continua com um "s".
    Approve,
    /// Fica trabalhando até ser encerrado.
    Linger,
    /// Informa um erro e para.
    Error,
    /// Recebe o pedido e não informa mais nada: nem que trabalha, nem que
    /// parou. Não escreve o resultado.
    Mute,
}

/// O que um pedido manda o agente de equipe simulado fazer: a diretiva
/// (`sim: …`, em uma linha só dela), o arquivo de resultado e os arquivos
/// das tarefas de que esta depende.
fn worker_reads(request: &str) -> (WorkerPlan, Option<String>, Vec<String>) {
    let plan = request
        .lines()
        .find_map(|line| line.trim().strip_prefix("sim:"))
        .map_or(WorkerPlan::Deliver, |directive| match directive.trim() {
            "falhar" => WorkerPlan::Fail,
            "calar" => WorkerPlan::Quiet,
            "perguntar" => WorkerPlan::Ask,
            "aprovar" => WorkerPlan::Approve,
            "demorar" => WorkerPlan::Linger,
            "erro" => WorkerPlan::Error,
            "mudo" => WorkerPlan::Mute,
            _ => WorkerPlan::Deliver,
        });
    let path_in = |text: &str| -> Option<String> {
        let path: String = text.chars().take_while(|c| !c.is_whitespace()).collect();
        (!path.is_empty()).then_some(path)
    };
    // Outro processo, que só vê o ambiente: aceita o pedido nos dois idiomas.
    let cue = crate::team::text::RESULT_CUE;
    let result = [cue.en, cue.pt]
        .iter()
        .find_map(|cue| request.split_once(cue))
        .and_then(|(_, after)| path_in(after));
    // As dependências: linhas `- "id": caminho`.
    let needs = request
        .lines()
        .filter_map(|line| line.strip_prefix("- \""))
        .filter_map(|line| line.split_once("\": "))
        .filter_map(|(_, path)| path_in(path))
        .filter(|path| path.ends_with(".md"))
        .collect();
    (plan, result, needs)
}

/// Escreve o resultado de uma tarefa: o que foi pedido e a primeira linha
/// de cada resultado de que ela depende — a prova de que foram lidos.
fn worker_delivers(result: &str, needs: &[String], note: &str) -> io::Result<()> {
    let mut text = String::from("# Resultado simulado\n\nfeito pelo agente simulado\n");
    if !note.is_empty() {
        text.push_str(&format!("resposta recebida: {note}\n"));
    }
    for need in needs {
        let first = std::fs::read_to_string(need)
            .ok()
            .and_then(|text| text.lines().next().map(str::to_string));
        match first {
            Some(line) => text.push_str(&format!("li {need}: {line}\n")),
            None => text.push_str(&format!("não li {need}\n")),
        }
    }
    std::fs::write(result, text)
}

fn worker() -> io::Result<i32> {
    crossterm::terminal::enable_raw_mode()?;
    let result = (|| {
        let mut stdin = io::stdin().lock();
        let mut out = io::stdout().lock();
        let state = |out: &mut io::StdoutLock, state: &str| {
            report(out, &format!("state={state}:app={SIM_APP}"))
        };
        write!(
            out,
            "\x1b[?2004h\x1b[1;35m✦ agente de equipe simulado\x1b[0m pronto\r\nequipe> "
        )?;
        state(&mut out, "idle")?;
        let mut composer = Composer::default();
        let mut echoed = 0usize;
        // O pedido que espera uma resposta do usuário para continuar.
        let mut waiting: Option<(WorkerPlan, Option<String>, Vec<String>)> = None;
        let mut buffer = [0u8; 4096];
        loop {
            let n = stdin.read(&mut buffer)?;
            if n == 0 {
                return Ok(0);
            }
            for event in composer.feed(&buffer[..n]) {
                echoed = 0;
                let text = match event {
                    ComposerEvent::Quit => {
                        write!(out, "\x1b[?2004l\r\n")?;
                        out.flush()?;
                        return Ok(0);
                    }
                    ComposerEvent::Submit(text) => text,
                    _ => {
                        write!(out, "\r\nequipe> ")?;
                        continue;
                    }
                };
                // A resposta a uma pergunta ou a um pedido de aprovação.
                if let Some((plan, result, needs)) = waiting.take() {
                    let answer = text.trim().to_string();
                    let refused = plan == WorkerPlan::Approve && !answer.eq_ignore_ascii_case("s");
                    state(&mut out, "working")?;
                    if refused {
                        write!(out, "\r\nRECUSADO: nada foi escrito")?;
                    } else if let Some(result) = &result {
                        worker_delivers(result, &needs, &answer)?;
                        write!(out, "\r\nRESULTADO escrito em {result}")?;
                    }
                    state(&mut out, "done")?;
                    write!(out, "\r\nequipe> ")?;
                    continue;
                }
                let (plan, result, needs) = worker_reads(&text);
                if plan == WorkerPlan::Mute {
                    write!(out, "\r\nPEDIDO recebido, sem dizer mais nada")?;
                    out.flush()?;
                    continue;
                }
                state(&mut out, "working")?;
                write!(out, "\r\nPEDIDO recebido ({} bytes)", text.len())?;
                match plan {
                    WorkerPlan::Fail => {
                        write!(out, "\r\nFALHA simulada\r\n")?;
                        out.flush()?;
                        return Ok(3);
                    }
                    WorkerPlan::Quiet => {
                        write!(out, "\r\nPAREI sem escrever o resultado")?;
                        state(&mut out, "done")?;
                    }
                    WorkerPlan::Error => {
                        write!(out, "\r\nERRO simulado")?;
                        state(&mut out, "error")?;
                    }
                    WorkerPlan::Linger => {
                        write!(out, "\r\nTRABALHANDO sem prazo")?;
                        out.flush()?;
                        continue;
                    }
                    WorkerPlan::Ask => {
                        write!(out, "\r\nPERGUNTA: qual o nome? ")?;
                        report(
                            &mut out,
                            &format!("state=blocked:kind=question:app={SIM_APP}"),
                        )?;
                        waiting = Some((plan, result, needs));
                        continue;
                    }
                    WorkerPlan::Approve => {
                        write!(out, "\r\nPermitir a escrita? [s/n] ")?;
                        report(
                            &mut out,
                            &format!("state=blocked:kind=permission:app={SIM_APP}"),
                        )?;
                        waiting = Some((plan, result, needs));
                        continue;
                    }
                    // Tratado acima, antes de informar qualquer coisa.
                    WorkerPlan::Mute => continue,
                    WorkerPlan::Deliver => match &result {
                        Some(result) => match worker_delivers(result, &needs, "") {
                            Ok(()) => {
                                write!(out, "\r\nRESULTADO escrito em {result}")?;
                                state(&mut out, "done")?;
                            }
                            Err(error) => {
                                write!(out, "\r\nNÃO ESCREVI {result}: {error}")?;
                                state(&mut out, "error")?;
                            }
                        },
                        None => {
                            // Um prompt comum, sem arquivo de resultado.
                            write!(out, "\r\nresposta: {}", text.to_uppercase())?;
                            state(&mut out, "done")?;
                        }
                    },
                }
                write!(out, "\r\nequipe> ")?;
            }
            echo_draft(&mut out, &composer.draft, &mut echoed)?;
            out.flush()?;
        }
    })();
    crossterm::terminal::disable_raw_mode()?;
    result
}

/// O que `sim echo` escreve quando está pronto para receber teclas.
pub const ECHO_READY: &str = "eco pronto";

fn echo() -> io::Result<()> {
    crossterm::terminal::enable_raw_mode()?;
    let result = (|| {
        let mut stdin = io::stdin().lock();
        let mut out = io::stdout().lock();
        // Só agora o terminal está em modo bruto. Quem digita antes disso
        // fala com o modo de linha do sistema, que ecoa por conta própria e
        // engole o Ctrl+D: os testes esperam este aviso antes de digitar.
        out.write_all(ECHO_READY.as_bytes())?;
        out.write_all(b"\r\n")?;
        out.flush()?;
        let mut buffer = [0u8; 4096];
        loop {
            let n = stdin.read(&mut buffer)?;
            if n == 0 || buffer[..n].contains(&0x04) {
                return Ok(());
            }
            out.write_all(&buffer[..n])?;
            out.flush()?;
        }
    })();
    crossterm::terminal::disable_raw_mode()?;
    result
}

/// Envia DSR 6 (posição do cursor) e DA1 e imprime o que o terminal respondeu.
/// Sai com código 2 se não houver resposta — é o que acontece num "terminal"
/// que apenas repassa bytes sem emular.
fn query() -> io::Result<i32> {
    crossterm::terminal::enable_raw_mode()?;
    let (tx, rx) = mpsc::channel::<u8>();
    thread::spawn(move || {
        let mut stdin = io::stdin().lock();
        let mut byte = [0u8; 1];
        while matches!(stdin.read(&mut byte), Ok(1)) {
            if tx.send(byte[0]).is_err() {
                break;
            }
        }
    });

    let mut out = io::stdout();
    write!(out, "ab\x1b[6n\x1b[c")?;
    out.flush()?;

    let mut reply = Vec::new();
    let complete = loop {
        match rx.recv_timeout(Duration::from_secs(3)) {
            Ok(byte) => {
                reply.push(byte);
                // A resposta de DA1 termina em 'c' e é a última esperada.
                if byte == b'c' {
                    break true;
                }
            }
            Err(_) => break false,
        }
    };
    crossterm::terminal::disable_raw_mode()?;

    let printable: String = reply
        .iter()
        .map(|b| match b {
            0x1b => "ESC".to_string(),
            b => char::from(*b).to_string(),
        })
        .collect();
    writeln!(out)?;
    if complete {
        writeln!(out, "REPLY {printable}")?;
        Ok(0)
    } else {
        writeln!(out, "TIMEOUT {printable}")?;
        Ok(2)
    }
}

/// A resposta ao DA1 (`ESC [ ? … c`) já chegou inteira.
fn da1_complete(reply: &[u8]) -> bool {
    reply
        .windows(3)
        .position(|window| window == b"\x1b[?")
        .is_some_and(|at| reply[at..].contains(&b'c'))
}

/// Envia a consulta do protocolo de estado seguida de DA1 — o que um
/// programa faz para saber se o terminal entende o protocolo: se a resposta
/// do DA1 chegar antes, conclui que não. Sai com código 2 se nem o DA1 for
/// respondido.
fn status_query(st: bool) -> io::Result<i32> {
    crossterm::terminal::enable_raw_mode()?;
    let (tx, rx) = mpsc::channel::<u8>();
    thread::spawn(move || {
        let mut stdin = io::stdin().lock();
        let mut byte = [0u8; 1];
        while matches!(stdin.read(&mut byte), Ok(1)) {
            if tx.send(byte[0]).is_err() {
                break;
            }
        }
    });

    let mut out = io::stdout();
    let terminator = if st { "\x1b\\" } else { "\x07" };
    write!(out, "\x1b]7501;?{terminator}\x1b[c")?;
    out.flush()?;

    let mut reply = Vec::new();
    let complete = loop {
        match rx.recv_timeout(Duration::from_secs(3)) {
            Ok(byte) => {
                reply.push(byte);
                if da1_complete(&reply) {
                    break true;
                }
            }
            Err(_) => break false,
        }
    };
    crossterm::terminal::disable_raw_mode()?;

    let printable: String = reply
        .iter()
        .map(|byte| match byte {
            0x1b => "ESC".to_string(),
            0x07 => "BEL".to_string(),
            byte => char::from(*byte).to_string(),
        })
        .collect();
    writeln!(out)?;
    if complete {
        writeln!(out, "STATUS-REPLY {printable}")?;
        Ok(0)
    } else {
        writeln!(out, "STATUS-TIMEOUT {printable}")?;
        Ok(2)
    }
}

fn size_watch() -> io::Result<i32> {
    let mut out = io::stdout();
    let mut last = None;
    loop {
        let current = terminal_size();
        if current != last {
            if let Some((cols, rows)) = current {
                writeln!(out, "SIZE {cols}x{rows}")?;
                out.flush()?;
            }
            last = current;
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn terminal_size() -> Option<(u16, u16)> {
    let size = rustix::termios::tcgetwinsize(io::stdout()).ok()?;
    Some((size.ws_col, size.ws_row))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composer_submits_on_enter_but_not_inside_a_paste() {
        use ComposerEvent::{EmptyEnter, Quit, Submit};
        let mut c = Composer::default();
        // Digitação: cada Enter envia.
        assert_eq!(c.feed(b"um\r"), [Submit("um".into())]);
        assert_eq!(c.feed(b"\r"), [EmptyEnter]);
        // Colagem delimitada: as quebras de linha ficam no texto, e só o
        // Enter que vem depois envia tudo de uma vez.
        assert_eq!(c.feed(b"\x1b[200~a\nb\rc\x1b[201~"), []);
        assert_eq!(c.feed(b"\r"), [Submit("a\nb\rc".into())]);
        // O delimitador pode chegar partido entre leituras.
        assert_eq!(c.feed(b"\x1b[20"), []);
        assert_eq!(c.feed(b"0~x\ny\x1b[2"), []);
        assert_eq!(c.feed(b"01~\r"), [Submit("x\ny".into())]);
        // Uma sequência de escape qualquer não é confundida com colagem.
        assert_eq!(c.feed(b"\x1b[Az\r"), [Submit("\x1b[Az".into())]);
        assert_eq!(c.feed(b"\x04"), [Quit]);
    }

    #[test]
    fn composer_dialog_ignores_pastes_and_enter_confirms_it() {
        use ComposerEvent::{DialogAnswered, DialogOpened, Submit};
        let mut c = Composer::default();
        assert_eq!(c.feed(b"/dialogo\r"), [DialogOpened]);
        // Texto colado não muda nada e não fica guardado para depois.
        assert_eq!(c.feed(b"\x1b[200~um prompt\ncom n e Enter\r\x1b[201~"), []);
        assert!(c.draft.is_empty());
        // Teclas comuns também são ignoradas; `n` recusa.
        assert_eq!(c.feed(b"xyz"), []);
        assert_eq!(c.feed(b"n"), [DialogAnswered(false)]);
        // Enter confirma a opção padrão — é isso que o CLT não pode causar.
        assert_eq!(c.feed(b"/dialogo\r"), [DialogOpened]);
        assert_eq!(c.feed(b"\r"), [DialogAnswered(true)]);
        // Fechado o diálogo, o compositor volta ao normal.
        assert_eq!(c.feed(b"ok\r"), [Submit("ok".into())]);
    }

    #[test]
    fn the_end_of_the_attributes_reply_is_not_confused_with_other_letters() {
        // A resposta do protocolo de estado tem a letra `c` ("blocked").
        let status = b"\x1b]7501;?:states=idle,working,done,blocked,error\x07";
        assert!(!da1_complete(status));
        assert!(!da1_complete(b"\x1b[?6"));
        assert!(da1_complete(b"\x1b[?6c"));
        let mut both = status.to_vec();
        both.extend_from_slice(b"\x1b[?6c");
        assert!(da1_complete(&both));
    }

    #[test]
    fn the_worker_finds_the_directive_the_result_and_the_dependencies() {
        let request = "Tarefa \"revisao\" do plano de equipe deste chat (execução 3).\n\n\
                       Revise tudo.\nsim: perguntar\n\n\
                       Resultados das tarefas de que esta depende.\n\
                       - \"api\": .clt/chats/02/run-3/api.md\n\
                       - \"ui\": dada por concluída pelo usuário; pode não haver arquivo\n\n\
                       Ao terminar, escreva o resultado em .clt/chats/02/run-3/revisao.md — o que";
        let (plan, result, needs) = worker_reads(request);
        assert_eq!(plan, WorkerPlan::Ask);
        assert_eq!(result.as_deref(), Some(".clt/chats/02/run-3/revisao.md"));
        assert_eq!(needs, [".clt/chats/02/run-3/api.md"]);
        // Um prompt comum: sem diretiva e sem arquivo.
        assert_eq!(worker_reads("olá"), (WorkerPlan::Deliver, None, Vec::new()));
        // Cada diretiva, e uma que não existe.
        for (directive, plan) in [
            ("falhar", WorkerPlan::Fail),
            ("calar", WorkerPlan::Quiet),
            ("aprovar", WorkerPlan::Approve),
            ("demorar", WorkerPlan::Linger),
            ("erro", WorkerPlan::Error),
            ("mudo", WorkerPlan::Mute),
            ("outra", WorkerPlan::Deliver),
        ] {
            assert_eq!(worker_reads(&format!("x\nsim: {directive}\n")).0, plan);
        }
    }

    #[test]
    fn stream_lines_are_deterministic() {
        assert_eq!(stream_line(7, 30), stream_line(7, 30));
        assert_ne!(stream_line(7, 30), stream_line(8, 30));
        // Sem as sequências de cor, o texto tem exatamente a largura pedida.
        let plain = stream_line(3, 30)
            .replace("\x1b[34m", "")
            .replace("\x1b[0m", "");
        assert_eq!(plain.chars().count(), 30);
    }
}
