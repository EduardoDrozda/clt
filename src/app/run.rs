//! Laço de eventos da aplicação.
//!
//! Um único laço assíncrono reage a quatro fontes: entrada do usuário,
//! eventos dos terminais, resultados de operações em segundo plano e sinais
//! do sistema. A tela só é redesenhada quando algo
//! mudou, e no máximo uma vez por [`FRAME_INTERVAL`]; em repouso o processo
//! não acorda.

use std::time::{Duration, Instant};

use anyhow::Context;
use crossterm::event::EventStream;
use futures_util::StreamExt;
use tokio::signal::unix::{SignalKind, signal};
use tokio::time::sleep_until;

use super::{Action, App, Events};
use crate::tui::Ui;
use crate::tui::layout::Side;

/// Intervalo mínimo entre quadros (≈60 quadros por segundo).
pub const FRAME_INTERVAL: Duration = Duration::from_millis(16);

/// Quantos eventos dos terminais são tratados de uma vez antes de o laço
/// voltar a olhar o teclado, os sinais e a hora do próximo quadro.
const EVENT_BURST: usize = 256;

/// Executa a aplicação até o usuário sair ou o processo receber um sinal de
/// encerramento. Não encerra os terminais: isso cabe a quem chamou.
pub async fn run(app: &mut App, ui: &mut Ui, events: Events) -> anyhow::Result<()> {
    let Events {
        terminals: mut terminal_events,
        mut jobs,
        mut queries,
        mut talks,
    } = events;
    let mut input = EventStream::new();
    let mut sigterm = signal(SignalKind::terminate()).context(crate::tr!(
        "installing the SIGTERM handler",
        "instalar tratador de SIGTERM"
    ))?;
    let mut sighup = signal(SignalKind::hangup()).context(crate::tr!(
        "installing the SIGHUP handler",
        "instalar tratador de SIGHUP"
    ))?;

    // Na primeira abertura, a escolha do tema.
    if !app.offer_theme() {
        app.offer_team();
    }
    let mut redraw = true;
    let mut last_frame: Option<Instant> = None;
    // Quando redesenhar mesmo sem eventos (ex.: um aviso expira).
    let mut wake_at: Option<Instant> = None;
    // Quando conferir de novo a branch exibida, sem desenhar.
    let mut branch_at: Option<Instant> = None;

    loop {
        let frame_due = last_frame.is_none_or(|t| t.elapsed() >= FRAME_INTERVAL);
        if redraw && frame_due {
            // O layout é a única fonte do tamanho do painel: mudanças que não
            // vêm de um redimensionamento da janela (mostrar ou ocultar a
            // barra lateral) são aplicadas aqui, antes de desenhar.
            let panel = ui.panel_size(Side::of(app)).context(crate::tr!(
                "getting the terminal size",
                "obter o tamanho do terminal"
            ))?;
            if panel != app.panel() {
                app.apply(Action::PanelResized(panel));
            }
            // A branch exibida pode ter sido trocada por qualquer programa:
            // se a última leitura é recente demais para repetir agora, uma
            // conferência fica agendada para depois deste quadro.
            branch_at = app.refresh_branch();
            wake_at = ui
                .draw(app)
                .context(crate::tr!("drawing the interface", "desenhar a interface"))?;
            last_frame = Some(Instant::now());
            redraw = false;
        }
        if let Some(sequence) = app.take_clipboard() {
            ui.send(&sequence).context(crate::tr!(
                "copying to the terminal",
                "copiar para o terminal"
            ))?;
        }
        if app.take_ring() {
            ui.ring()
                .context(crate::tr!("notifying the terminal", "avisar o terminal"))?;
        }
        if app.should_quit() {
            return Ok(());
        }

        let frame_at = if redraw {
            last_frame.map(|t| t + FRAME_INTERVAL)
        } else {
            wake_at
        };
        // Um arquivo de sessão lido há pouco tem uma leitura à espera.
        let usage_at = app.usage_due();
        // Um plano de equipe em andamento confere as tarefas de tempo em
        // tempo; sem plano, nada acorda o CLT por isso.
        let team_at = app.team_due();
        // Um prompt escrito na tela inicial espera o agente dele abrir.
        let first_at = app.first_due();
        // Uma aba guardada à vista é retomada sozinha, pouco depois.
        let resume_at = app.resume_due();
        let deadline = [frame_at, branch_at, usage_at, team_at, first_at, resume_at]
            .into_iter()
            .flatten()
            .min();

        tokio::select! {
            biased;

            _ = sigterm.recv() => return Ok(()),
            _ = sighup.recv() => return Ok(()),

            event = input.next() => match event {
                Some(Ok(event)) => {
                    if let Some(action) = ui.map_event(event, app) {
                        redraw |= app.apply(action);
                    }
                }
                Some(Err(error)) => return Err(error).context(crate::tr!("reading terminal events", "ler eventos do terminal")),
                // A entrada foi fechada: não há mais como interagir.
                None => return Ok(()),
            },

            Some(event) = terminal_events.recv() => {
                redraw |= app.on_terminal_event(event);
                // Esvazia o que já chegou para tratar rajadas em um só
                // quadro — até um limite: um programa que gere eventos mais
                // depressa do que eles são tratados não pode prender o laço
                // aqui, sem teclado, sem sinais e sem desenho.
                for _ in 0..EVENT_BURST {
                    let Ok(event) = terminal_events.try_recv() else {
                        break;
                    };
                    redraw |= app.on_terminal_event(event);
                }
            }

            Some(done) = jobs.recv() => {
                redraw |= app.on_job(done);
                // O `git` e os hooks dele rodaram com acesso ao terminal e
                // podem ter escrito por cima da interface.
                ui.repaint();
            }

            // A resposta de um CLI a uma pergunta do CLT (modelos, limites).
            // O comando rodou sem acesso ao terminal: nada a repintar.
            Some(done) = queries.recv() => {
                redraw |= app.on_query(done);
            }

            // O que um agente disse numa aba de chat. Como os eventos dos
            // terminais: o que já chegou é tratado em um só quadro.
            Some(event) = talks.recv() => {
                redraw |= app.on_talk_event(event);
                for _ in 0..EVENT_BURST {
                    let Ok(event) = talks.try_recv() else {
                        break;
                    };
                    redraw |= app.on_talk_event(event);
                }
            }

            _ = sleep_until(deadline.unwrap_or_else(Instant::now).into()), if deadline.is_some() => {
                let now = Instant::now();
                // Conferir a branch não ocupa um quadro: um quadro sem nada
                // de novo atrasaria, pelo limite de quadros, a próxima tecla.
                if branch_at.is_some_and(|at| now >= at) {
                    branch_at = None;
                    redraw |= app.recheck_branch();
                }
                if usage_at.is_some_and(|at| now >= at) {
                    redraw |= app.read_due_usage();
                }
                if team_at.is_some_and(|at| now >= at) {
                    redraw |= app.team_tick();
                }
                if first_at.is_some_and(|at| now >= at) {
                    redraw |= app.first_tick();
                }
                if resume_at.is_some_and(|at| now >= at) {
                    redraw |= app.resume_tick();
                }
                if frame_at.is_some_and(|at| now >= at) {
                    redraw = true;
                    wake_at = None;
                }
            }
        }
    }
}
