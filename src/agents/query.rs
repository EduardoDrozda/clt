//! Perguntas feitas ao próprio CLI de um provedor: a lista de modelos, os
//! limites da assinatura.
//!
//! O comando roda sem terminal (entrada fechada, saídas capturadas), por um
//! tempo limitado e com um teto para o tamanho da resposta. É para ser
//! chamado fora do laço da interface: bloqueia até o comando terminar.

use std::io::{ErrorKind, Read};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process_group};

use super::usage::clean;

/// Quanto tempo um comando tem para responder.
pub const TIMEOUT: Duration = Duration::from_secs(20);
/// Maior resposta aceita.
const MAX_OUTPUT: u64 = 16 * 1024 * 1024;
/// Quanto do que o comando escreveu como erro é mostrado.
const MAX_ERROR: usize = 160;
/// De quanto em quanto tempo se confere se o comando terminou.
const POLL: Duration = Duration::from_millis(15);
/// Quanto se espera pelo resto da saída depois de o comando terminar.
const DRAIN: Duration = Duration::from_secs(2);

/// Executa `program args…` em `cwd` e devolve o que ele escreveu na saída
/// padrão. O erro é dito em palavras, para o usuário.
pub fn run(
    program: &Path,
    args: &[&str],
    env: &[(String, String)],
    cwd: &Path,
    timeout: Duration,
) -> Result<String, String> {
    let mut command = Command::new(program);
    command
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // Um grupo só do comando: no fim do prazo, os processos que ele
        // abriu são encerrados junto.
        .process_group(0);
    for (name, value) in env {
        command.env(name, value);
    }
    let mut child = command.spawn().map_err(|error| {
        crate::trf!(
            "could not run the CLI: {error}",
            "não foi possível executar o CLI: {error}"
        )
    })?;
    // As duas saídas são lidas em paralelo: um comando que enche uma delas
    // enquanto a outra espera ficaria parado.
    let stdout = Reading::of(child.stdout.take().map(|pipe| Box::new(pipe) as _));
    let stderr = Reading::of(child.stderr.take().map(|pipe| Box::new(pipe) as _));

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() >= deadline => {
                if let Some(group) = Pid::from_raw(child.id().cast_signed()) {
                    let _ = kill_process_group(group, Signal::KILL);
                }
                let _ = child.kill();
                let _ = child.wait();
                return Err(crate::trf!(
                    "the CLI did not answer within {} s",
                    "o CLI não respondeu em {} s",
                    timeout.as_secs().max(1)
                ));
            }
            Ok(None) => thread::sleep(POLL),
            Err(error) => {
                return Err(crate::trf!(
                    "could not wait for the CLI: {error}",
                    "não foi possível esperar o CLI: {error}"
                ));
            }
        }
    };
    // O comando terminou: o que ele escreveu já está a caminho. Um processo
    // que ele tenha deixado, com a saída aberta, não segura a resposta — a
    // espera tem prazo, e vale o que chegou até lá.
    let until = Instant::now() + DRAIN;
    let output = stdout.finish(until);
    let errors = stderr.finish(until);
    // Antes do código de saída: quem escreve demais é interrompido quando a
    // leitura para, e o motivo é o tamanho.
    if output.len() as u64 > MAX_OUTPUT {
        return Err(crate::tr!(
            "the CLI response is too large",
            "a resposta do CLI é grande demais"
        )
        .to_string());
    }
    if !status.success() {
        // O que o CLI disse do erro é texto dele: limpo, curto e entre aspas.
        let said = String::from_utf8_lossy(&errors);
        let said = said.lines().rev().find(|line| !line.trim().is_empty());
        let said = said.map_or_else(String::new, |line| {
            format!(
                ": “{}”",
                clean(line, MAX_ERROR).replace(['“', '”', '"'], "'")
            )
        });
        return Err(match status.code() {
            Some(code) => crate::trf!(
                "the CLI exited with code {code}{said}",
                "o CLI terminou com código {code}{said}"
            ),
            None => crate::trf!(
                "the CLI was interrupted{said}",
                "o CLI foi interrompido{said}"
            ),
        });
    }
    String::from_utf8(output).map_err(|_| {
        crate::tr!(
            "the CLI response is not text",
            "a resposta do CLI não é texto"
        )
        .to_string()
    })
}

/// Uma saída do comando sendo lida em outra linha de execução. O que já
/// chegou fica à vista de quem espera, para a espera poder ter prazo.
struct Reading {
    bytes: Arc<Mutex<Vec<u8>>>,
    done: mpsc::Receiver<()>,
}

impl Reading {
    fn of(pipe: Option<Box<dyn Read + Send>>) -> Self {
        let bytes = Arc::new(Mutex::new(Vec::new()));
        let (finished, done) = mpsc::channel();
        let shared = Arc::clone(&bytes);
        thread::spawn(move || {
            let mut chunk = [0u8; 16 * 1024];
            let mut pipe = pipe;
            while let Some(source) = pipe.as_mut() {
                let read = match source.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(read) => read,
                    Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                    Err(_) => break,
                };
                let mut all = shared.lock().unwrap_or_else(PoisonError::into_inner);
                // Um byte além do teto denuncia a resposta grande demais; daí
                // em diante nada mais é lido.
                let room = (MAX_OUTPUT as usize + 1).saturating_sub(all.len());
                all.extend_from_slice(&chunk[..read.min(room)]);
                if read >= room {
                    break;
                }
            }
            // Sem quem espere, a resposta já foi entregue ou abandonada.
            let _ = finished.send(());
        });
        Self { bytes, done }
    }

    /// O que foi lido: tudo, se a saída fechou até `until`; senão, o que
    /// chegou até esse momento.
    fn finish(self, until: Instant) -> Vec<u8> {
        let _ = self
            .done
            .recv_timeout(until.saturating_duration_since(Instant::now()));
        std::mem::take(&mut *self.bytes.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(script: &str, timeout: Duration) -> Result<String, String> {
        run(
            Path::new("/bin/sh"),
            &["-c", script],
            &[("CLT_CONSULTA".to_string(), "42".to_string())],
            Path::new("/"),
            timeout,
        )
    }

    #[test]
    fn the_answer_is_what_the_command_wrote_to_stdout() {
        let answer = sh(
            "echo aviso >&2; printf 'a=%s em %s' \"$CLT_CONSULTA\" \"$PWD\"",
            TIMEOUT,
        );
        assert_eq!(answer, Ok("a=42 em /".to_string()));
    }

    #[test]
    fn the_command_has_no_terminal_and_no_input() {
        // A entrada está fechada: quem tenta ler recebe o fim dela.
        let answer = sh("if read x; then echo leu; else echo fim; fi", TIMEOUT);
        assert_eq!(answer, Ok("fim\n".to_string()));
    }

    #[test]
    fn a_failure_is_told_with_the_commands_own_last_words() {
        let answer = sh(
            "echo primeiro >&2; printf 'não \\033[31mautenticado\"\\n\\n' >&2; exit 3",
            TIMEOUT,
        );
        assert_eq!(
            answer,
            Err("o CLI terminou com código 3: “não [31mautenticado'”".to_string())
        );
        assert_eq!(
            sh("exit 1", TIMEOUT),
            Err("o CLI terminou com código 1".to_string())
        );
        let missing = run(
            Path::new("/clt-testes/nao-existe"),
            &[],
            &[],
            Path::new("/"),
            TIMEOUT,
        );
        assert!(
            missing
                .unwrap_err()
                .starts_with("não foi possível executar o CLI")
        );
    }

    #[test]
    fn a_command_that_never_answers_is_stopped() {
        let started = Instant::now();
        let answer = sh("sleep 30", Duration::from_millis(150));
        assert_eq!(answer, Err("o CLI não respondeu em 1 s".to_string()));
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn a_process_left_behind_does_not_hold_the_answer() {
        // O comando responde e termina, mas deixa um processo com a saída
        // aberta: a resposta é a que ele escreveu, sem esperar o outro.
        let started = Instant::now();
        let answer = sh("echo resposta; sleep 6 &", TIMEOUT);
        assert_eq!(answer, Ok("resposta\n".to_string()));
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "esperou o processo deixado"
        );
    }

    #[test]
    fn an_answer_that_is_too_large_is_refused_for_its_size() {
        // Quem escreve além do teto é interrompido quando a leitura para; o
        // motivo dito é o tamanho, e não a interrupção.
        let answer = sh("head -c 17000000 /dev/zero", TIMEOUT);
        assert_eq!(answer, Err("a resposta do CLI é grande demais".to_string()));
        // No teto, ainda cabe.
        let answer = sh("head -c 1000000 /dev/zero | tr '\\0' 'a'", TIMEOUT);
        assert_eq!(answer.map(|text| text.len()), Ok(1_000_000));
    }

    #[test]
    fn an_answer_that_is_not_text_is_refused() {
        assert_eq!(
            sh("printf '\\377\\376'", TIMEOUT),
            Err("a resposta do CLI não é texto".to_string())
        );
    }
}
