//! Modelos e consumo na aplicação: o que cada aba de agente informa de si,
//! as perguntas feitas aos CLIs e a janela `/usage`.
//!
//! Nada aqui roda por relógio. O título de um terminal é lido quando muda; o
//! arquivo de sessão, quando a aba dá sinal de atividade (no máximo uma vez
//! a cada [`SESSION_READ_GAP`]) e quando a janela de uso é aberta; as
//! perguntas aos CLIs (modelos, limites) só a pedido do usuário, em uma
//! linha de execução à parte. Em repouso, nada é lido.
//!
//! Regra da interface: o que nenhuma fonte informa aparece como N/D, com o
//! motivo quando ele é conhecido — nunca como um número estimado.

use std::env;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use unicode_width::UnicodeWidthStr;

use super::palette::InfoLine;
use super::persist::HISTORY_SHOWN;
use super::{App, Overlay, Tab, unavailable};
use crate::acp::usage::{Level, Snapshot, Sources};
use crate::agents::catalog::ModelEntry;
use crate::agents::usage::{Limit, grouped, percent, span};
use crate::agents::{
    Channel, Cursor, InstanceRecord, LimitGroup, Provider, Seen, Source, Tracking, query,
};
use crate::config::display_path;
use crate::local_use;
use crate::sessions::Timestamp;
use crate::terminal::{Terminal, TerminalEvent, TerminalId};

/// Intervalo mínimo entre duas leituras do arquivo de sessão de uma aba.
pub const SESSION_READ_GAP: Duration = Duration::from_secs(2);
/// Por quanto tempo uma resposta sobre limites da conta é reaproveitada.
const LIMITS_FRESH: Duration = Duration::from_secs(60);
/// Por quanto tempo os limites da barra de contexto valem: ao fim de um
/// turno, só uma leitura mais velha do que isto é refeita.
const BAR_LIMITS_FRESH: Duration = Duration::from_secs(300);
/// Quantos limites cabem na barra de contexto.
const BAR_LIMITS: usize = 3;
/// Largura em que os textos da janela de uso são quebrados.
const TEXT_WIDTH: usize = 70;

/// De qual CLI é uma resposta: o provedor, o executável consultado e o
/// ambiente do perfil — dois perfis do mesmo CLI podem apontar para contas
/// ou pastas de dados diferentes, e a resposta de um não vale para o outro.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct QueryKey {
    provider: Provider,
    executable: PathBuf,
    env: Vec<(String, String)>,
}

/// Uma resposta que se pede a um CLI e chega depois.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Lookup<T> {
    /// A pergunta foi feita e a resposta ainda não chegou.
    Loading,
    Ready(T),
    /// A pergunta não teve resposta; o texto diz por quê.
    Failed(String),
}

/// A quem uma pergunta é feita: o CLI (com o ambiente dele) e o diretório
/// em que ele é executado.
struct Target {
    key: QueryKey,
    cwd: PathBuf,
}

/// A resposta de uma pergunta feita a um CLI, pronta para a aplicação.
#[derive(Debug)]
pub struct QueryDone {
    /// A quem a pergunta foi feita. `None`: a leitura das assinaturas, que
    /// não é de um CLI só.
    pub(super) key: Option<QueryKey>,
    pub(super) answer: Answer,
}

#[derive(Debug)]
pub(super) enum Answer {
    Voice(u64, crate::voice::VoiceEvent),
    Models(Result<Vec<ModelEntry>, String>),
    Limits(Result<Vec<LimitGroup>, String>),
    Subscriptions(Box<Snapshot>),
}

/// Faz a pergunta `ask`. Aconteça o que acontecer, há uma resposta: sem
/// ela a pergunta ficaria "em andamento" para sempre, e ninguém a repetiria.
fn guarded(limits: bool, ask: impl FnOnce() -> Answer) -> Answer {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(ask)).unwrap_or_else(|_| {
        let why = crate::tr!(
            "internal failure while asking the CLI",
            "falha interna ao perguntar ao CLI"
        )
        .to_string();
        if limits {
            Answer::Limits(Err(why))
        } else {
            Answer::Models(Err(why))
        }
    })
}

/// O que a aplicação guarda, por aba, para acompanhar o consumo.
#[derive(Clone, Debug, Default)]
pub struct Meter {
    /// Pasta em que o CLI desta aba guarda os dados dele.
    pub(super) data_dir: Option<PathBuf>,
    /// O executável e o ambiente com que o CLI foi aberto: as perguntas a
    /// ele usam os mesmos.
    pub(super) executable: Option<PathBuf>,
    pub(super) env: Vec<(String, String)>,
    /// Onde a leitura do arquivo de sessão parou.
    cursor: Cursor,
    read_at: Option<Instant>,
    /// Uma leitura ficou para depois, por ser cedo demais.
    pending: bool,
    /// Quando o processo terminou.
    pub(super) ended_at: Option<Timestamp>,
    /// O que já foi gravado no banco do que esta aba informou, e quando.
    pub(super) saved: Seen,
    pub(super) saved_at: Option<Instant>,
    /// Quando uma gravação falhou pela última vez: a seguinte espera.
    pub(super) save_failed_at: Option<Instant>,
}

impl Meter {
    /// O medidor de uma aba de agente recém-aberta.
    pub(super) fn opened(
        data_dir: Option<PathBuf>,
        executable: PathBuf,
        env: Vec<(String, String)>,
    ) -> Self {
        Self {
            data_dir,
            executable: Some(executable),
            env,
            ..Self::default()
        }
    }

    /// O medidor de uma aba guardada: nada é lido; fica o que o banco diz.
    pub(super) fn saved(record: &InstanceRecord) -> Self {
        Self {
            // Um fim que ninguém registrou não tem hora: não vira duração.
            ended_at: record.ended(),
            saved: record.seen.clone(),
            ..Self::default()
        }
    }

    /// O arquivo de sessão que está sendo lido, quando já foi localizado.
    pub fn session_file(&self) -> Option<&std::path::Path> {
        self.cursor.path.as_deref()
    }
}

impl App {
    /// A pasta em que o CLI de `provider` guarda os dados dele: a que o
    /// perfil ou o ambiente indicam, ou a padrão, no diretório pessoal.
    pub(super) fn agent_data_dir(
        &self,
        provider: Provider,
        profile_env: &[(String, String)],
    ) -> Option<PathBuf> {
        let (variable, default) = provider.adapter().data_dir()?;
        let in_profile = |wanted: &str| {
            profile_env
                .iter()
                .rev()
                .find(|(name, _)| name == wanted)
                .map(|(_, value)| PathBuf::from(value))
        };
        let from_profile = in_profile(variable);
        // Com uma pasta pessoal informada (nos testes), o ambiente de quem
        // executa o CLT não conta.
        let from_process = || match self.agent_home {
            Some(_) => None,
            None => env::var_os(variable).map(PathBuf::from),
        };
        match from_profile.or_else(from_process) {
            // Um caminho relativo dependeria do diretório do agente.
            Some(dir) => dir.is_absolute().then_some(dir),
            // O perfil pode dar outro diretório pessoal ao CLI: é nele que o
            // CLI procura a pasta padrão.
            None => in_profile("HOME")
                .or_else(|| self.agent_home.clone())
                .or_else(|| env::var_os("HOME").map(PathBuf::from))
                .filter(|home| home.is_absolute())
                .map(|home| home.join(default)),
        }
    }

    /// O que um evento de terminal diz do consumo da aba: o título novo é
    /// lido, e a atividade é a deixa para reler o arquivo de sessão. Devolve
    /// se mudou algo que está à vista (a aba ativa).
    pub(super) fn meter_event(&mut self, event: &TerminalEvent) -> bool {
        let active = self.active_tab().map(|tab| tab.terminal);
        let (id, changed) = match *event {
            TerminalEvent::TitleChanged(id) => {
                // O aviso foi recebido: a próxima troca volta a avisar. Vem
                // antes de ler o título, para nenhuma troca se perder.
                if let Some(terminal) = self.manager.get(id) {
                    terminal.take_title_changed();
                }
                (id, self.read_title(id))
            }
            TerminalEvent::Output(id)
            | TerminalEvent::StatusChanged(id)
            | TerminalEvent::Notified(id) => (id, self.read_session(id, false)),
            TerminalEvent::Exited(id, _) => {
                let now = Timestamp::now();
                self.mark_tab(id, |tab| {
                    tab.meter.ended_at = Some(now);
                    false
                });
                // O que o CLI gravou até terminar é o total da conversa.
                (id, self.read_session(id, true))
            }
            TerminalEvent::Bell(_) | TerminalEvent::PromptHeld(..) => return false,
        };
        changed && Some(id) == active
    }

    // -- título do terminal ---------------------------------------------------

    /// O título do terminal `id` mudou: se a aba acompanha o consumo por
    /// ele, lê o que o CLI escreveu. Devolve se algo mudou.
    pub(super) fn read_title(&mut self, id: TerminalId) -> bool {
        let Some(title) = self.manager.get(id).map(Terminal::title) else {
            return false;
        };
        let changed = self.mark_tab(id, |tab| {
            let Some(agent) = tab.agent.as_mut() else {
                return false;
            };
            if agent.tracking.channel != Channel::Title {
                return false;
            }
            let reported = title
                .as_deref()
                .and_then(|title| agent.provider.adapter().read_title(title));
            if agent.tracking.reported == reported {
                return false;
            }
            agent.tracking.report(reported);
            true
        });
        if changed {
            // O que o CLI informou fica guardado para a próxima abertura.
            self.save_seen(id, false);
        }
        changed
    }

    /// O título de uma aba, como texto para ler: o nome que o CLI deu à
    /// conversa, quando o título é o que o CLT pediu (uma lista de números
    /// do consumo); senão, o título como está. É também o que dá nome ao
    /// chat.
    pub fn tab_title(&self, tab: &Tab) -> Option<String> {
        let reported = tab
            .agent
            .as_ref()
            .filter(|agent| agent.tracking.channel == Channel::Title)
            .and_then(|agent| agent.tracking.reported.as_ref());
        match reported {
            Some(reported) => reported.thread.clone(),
            // Um título fora do formato pedido é mostrado como veio.
            None => self.manager.get(tab.terminal).and_then(Terminal::title),
        }
    }

    // -- arquivo de sessão ----------------------------------------------------

    /// Lê o arquivo de sessão da aba `id`. Sem `force`, só as abas que
    /// acompanham o consumo por ele, e no máximo uma vez a cada
    /// [`SESSION_READ_GAP`] — o que ficar para depois é lido em
    /// [`Self::read_due_usage`]. Com `force` (a janela de uso foi aberta),
    /// lê também os detalhes das abas acompanhadas pelo título.
    pub(super) fn read_session(&mut self, id: TerminalId, force: bool) -> bool {
        let now = Instant::now();
        let mut wake = None;
        let changed = self.mark_tab(id, |tab| {
            let Some(agent) = tab.agent.as_mut() else {
                return false;
            };
            let wanted = match agent.tracking.channel {
                Channel::SessionFile => true,
                Channel::Title => force,
                Channel::None(_) => false,
            };
            let (true, Some(dir), Some(session)) = (
                wanted,
                tab.meter.data_dir.as_ref(),
                agent.tracking.session.as_ref(),
            ) else {
                return false;
            };
            // Uma leitura que parou no meio do arquivo continua sem esperar
            // o intervalo.
            let behind = tab.meter.cursor.behind;
            let early = tab
                .meter
                .read_at
                .filter(|at| !force && !behind && now.duration_since(*at) < SESSION_READ_GAP);
            if let Some(at) = early {
                tab.meter.pending = true;
                wake = Some(at + SESSION_READ_GAP);
                return false;
            }
            tab.meter.read_at = Some(now);
            tab.meter.pending = false;
            let adapter = agent.provider.adapter();
            let read = adapter.read_session(dir, session, &mut tab.meter.cursor);
            if read.is_err() {
                // Sem conseguir ler, não há o que continuar.
                tab.meter.cursor.behind = false;
            }
            if tab.meter.cursor.behind {
                // Falta arquivo por ler: o total ainda não é o da conversa.
                // Nada é mostrado até a leitura chegar ao fim, e ela
                // continua na próxima volta do laço.
                tab.meter.pending = true;
                wake = Some(now);
                return false;
            }
            match read {
                Ok(Some(usage)) => {
                    let changed = agent.tracking.usage.as_ref() != Some(&usage);
                    agent.tracking.usage = Some(usage);
                    changed
                }
                Ok(None) => false,
                Err(error) => {
                    tracing::debug!(%error, "arquivo de sessão não lido");
                    false
                }
            }
        });
        if let Some(at) = wake {
            self.usage_wake = Some(self.usage_wake.map_or(at, |known| known.min(at)));
        }
        if changed {
            self.save_seen(id, false);
        }
        changed
    }

    /// Quando ler os arquivos de sessão que ficaram para depois. `None`:
    /// nenhum ficou.
    pub fn usage_due(&self) -> Option<Instant> {
        self.usage_wake
    }

    /// Lê os arquivos de sessão que ficaram para depois. Devolve se algum
    /// valor mostrado mudou.
    pub fn read_due_usage(&mut self) -> bool {
        self.usage_wake = None;
        let pending: Vec<(TerminalId, bool)> = self
            .chats
            .iter()
            .flat_map(|chat| chat.tabs.iter())
            .filter(|tab| tab.meter.pending)
            .map(|tab| (tab.terminal, tab.meter.cursor.behind))
            .collect();
        let mut changed = false;
        let mut caught_up = false;
        for (id, was_behind) in pending {
            changed |= self.read_session(id, false);
            caught_up |= was_behind && !self.reading_behind(id);
        }
        if caught_up {
            // A janela de uso aberta durante a leitura dizia que os números
            // ainda não estavam completos: agora estão.
            self.refresh_usage_window();
            changed = true;
        }
        changed
    }

    /// A leitura do arquivo de sessão da aba `id` ainda não chegou ao fim.
    fn reading_behind(&self, id: TerminalId) -> bool {
        self.chats
            .iter()
            .flat_map(|chat| chat.tabs.iter())
            .any(|tab| tab.terminal == id && tab.meter.cursor.behind)
    }

    // -- perguntas aos CLIs -----------------------------------------------------

    /// De qual CLI são as respostas que valem para a aba de agente ativa.
    fn query_key(&self) -> Option<QueryKey> {
        Self::query_key_of(self.active_tab()?)
    }

    fn query_key_of(tab: &Tab) -> Option<QueryKey> {
        Some(QueryKey {
            provider: tab.agent.as_ref()?.provider,
            executable: tab.meter.executable.clone()?,
            env: tab.meter.env.clone(),
        })
    }

    /// O CLI a quem as perguntas são feitas: o da aba de agente ativa, com
    /// o ambiente e o diretório em que ele foi aberto.
    fn query_target(&self) -> Option<Target> {
        Some(Target {
            key: self.query_key()?,
            cwd: self.selected_chat()?.work_dir().to_path_buf(),
        })
    }

    /// O catálogo de modelos do CLI da aba ativa, como está agora. `None`:
    /// o CLI não lista modelos, ou ninguém perguntou ainda.
    pub(super) fn models(&self) -> Option<&Lookup<Vec<ModelEntry>>> {
        self.catalogs.get(&self.query_key()?)
    }

    /// Pede ao CLI da aba ativa a lista de modelos, se ele tem como dá-la e
    /// ninguém pediu ainda. Com `retry`, pede de novo depois de uma falha.
    pub(super) fn want_models(&mut self, retry: bool) {
        let Some(target) = self.query_target() else {
            return;
        };
        if target.key.provider.adapter().models_query().is_none() {
            return;
        }
        match self.catalogs.get(&target.key) {
            None => {}
            Some(Lookup::Failed(_)) if retry => {}
            Some(_) => return,
        }
        self.catalogs.insert(target.key.clone(), Lookup::Loading);
        self.start_query(target, false);
    }

    /// Dá ao formulário de perfil aberto a lista de modelos do CLI escolhido
    /// nele, perguntando-a se ninguém perguntou. Nenhum prompt é enviado.
    pub(super) fn feed_profile_form(&mut self) {
        let Overlay::Form(form) = &mut self.overlay else {
            return;
        };
        let Some(form) = form.profile_mut() else {
            return;
        };
        form.set_roles(self.roles.iter().map(|role| role.name.clone()).collect());
        let settings = form.settings();
        let wanted = form.wants_models();
        let adapter = settings.provider.adapter();
        if adapter.models_query().is_none() {
            return;
        }
        let path = self.agent_search_path();
        let home = std::env::var_os("HOME");
        let Ok(executable) = settings.resolve_executable(path.as_deref(), home.as_deref()) else {
            return;
        };
        let key = QueryKey {
            provider: settings.provider,
            executable,
            env: settings.env_vars().unwrap_or_default(),
        };
        if wanted && !self.catalogs.contains_key(&key) {
            self.catalogs.insert(key.clone(), Lookup::Loading);
            let target = Target {
                key: key.clone(),
                cwd: self.start_dir.clone(),
            };
            self.start_query(target, false);
        }
        let (models, status) = match self.catalogs.get(&key) {
            Some(Lookup::Ready(models)) => (models.clone(), None),
            Some(Lookup::Loading) => (
                Vec::new(),
                Some(crate::tr!("reading the models…", "lendo os modelos…").to_string()),
            ),
            Some(Lookup::Failed(_)) => (
                Vec::new(),
                Some(crate::tr!("the CLI did not list them", "o CLI não listou").to_string()),
            ),
            None => (Vec::new(), None),
        };
        if let Overlay::Form(form) = &mut self.overlay
            && let Some(form) = form.profile_mut()
        {
            form.set_models(models, status);
        }
    }

    /// Pede ao CLI da aba ativa os limites da conta, se ele tem um comando
    /// para isso e a última resposta já não é recente.
    fn want_limits(&mut self) {
        let Some(target) = self.query_target() else {
            return;
        };
        if target.key.provider.adapter().limits_query().is_none() {
            return;
        }
        match self.limits.get(&target.key) {
            Some((Lookup::Loading, _)) => return,
            Some((_, at)) if at.elapsed() < LIMITS_FRESH => return,
            _ => {}
        }
        self.limits
            .insert(target.key.clone(), (Lookup::Loading, Instant::now()));
        self.start_query(target, true);
    }

    /// Pede a leitura do uso das assinaturas, se a última já não é recente.
    /// Nenhum prompt é enviado; a resposta chega por [`Self::on_query`] e
    /// também vai para `usage.json`, ao lado do banco.
    fn want_subscriptions(&mut self) {
        match &self.subscriptions {
            Some((Lookup::Loading, _)) => return,
            Some((_, at)) if at.elapsed() < LIMITS_FRESH => return,
            _ => {}
        }
        let path = self.agent_path.clone().or_else(|| std::env::var_os("PATH"));
        // A pasta do CLT: a dos worktrees fica dentro dela.
        let home = self.worktrees_dir.parent().map(Path::to_path_buf);
        let sources = Sources::detect(
            path.as_deref(),
            home.as_ref().map(|home| home.join("usage-probe")),
        );
        if sources.codex.is_none() && sources.claude.is_none() && sources.antigravity.is_none() {
            let why = crate::tr!(
                "neither an ACP adapter nor agy was found in PATH",
                "nenhum adaptador ACP nem o agy foram encontrados no PATH"
            )
            .to_string();
            self.subscriptions = Some((Lookup::Failed(why), Instant::now()));
            return;
        }
        self.subscriptions = Some((Lookup::Loading, Instant::now()));
        let sender = self.queries.clone();
        let spawned = thread::Builder::new()
            .name("clt-assinaturas".to_string())
            .spawn(move || {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |since| {
                        i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
                    });
                let snapshot = crate::acp::usage::read_all(&sources, now);
                if let Some(home) = home
                    && let Err(error) = snapshot.write(&home.join("usage.json"))
                {
                    tracing::warn!(%error, "o uso das assinaturas não foi gravado");
                }
                let _ = sender.send(QueryDone {
                    key: None,
                    answer: Answer::Subscriptions(Box::new(snapshot)),
                });
            });
        if let Err(error) = spawned {
            let why = crate::trf!(
                "could not read the subscriptions: {error}",
                "não foi possível ler as assinaturas: {error}"
            );
            self.subscriptions = Some((Lookup::Failed(why), Instant::now()));
        }
    }

    /// Pede os limites das assinaturas para a barra de contexto, se a
    /// última leitura já tem alguns minutos. É chamado quando uma conversa
    /// de chat abre e quando um turno termina — nunca por relógio.
    pub(super) fn want_plan_limits(&mut self) {
        if self
            .subscriptions
            .as_ref()
            .is_some_and(|(_, at)| at.elapsed() < BAR_LIMITS_FRESH)
        {
            return;
        }
        self.want_subscriptions();
    }

    /// Os limites da assinatura de `provider` na última leitura, para a
    /// barra de contexto: um nome curto, quanto foi usado (em milésimos) e
    /// o nível. Vazio: nada foi lido, ou o agente não informou.
    pub fn plan_limits(&self, provider: Provider) -> Vec<(String, u16, Level)> {
        let Some(agent) = self.plan_limits.as_ref().and_then(|snapshot| {
            snapshot
                .agents
                .iter()
                .find(|agent| agent.provider == provider)
        }) else {
            return Vec::new();
        };
        agent
            .windows
            .iter()
            .filter_map(|window| {
                let used = window.used_permille?;
                let kind = if window.label.contains("5 h") {
                    "5h".to_string()
                } else if window.label.contains("semanal") || window.label.contains("weekly") {
                    crate::tr!("wk", "sem").to_string()
                } else {
                    window.label.chars().take(12).collect()
                };
                // O grupo só entra quando distingue (o limite de um modelo).
                let group = window.group.trim();
                let general = group.is_empty()
                    || group == "Plano"
                    || group == "Plan"
                    || group.eq_ignore_ascii_case(provider.key());
                let name = if general {
                    kind
                } else {
                    let group: String = group.chars().take(10).collect();
                    format!("{group} {kind}")
                };
                Some((name, used, Level::of(Some(used))))
            })
            .take(BAR_LIMITS)
            .collect()
    }

    /// As assinaturas na janela de uso: uma barra por limite.
    fn subscription_lines(&self, lines: &mut Vec<InfoLine>) {
        lines.push(InfoLine::Heading(
            crate::tr!("Subscriptions", "Assinaturas").to_string(),
        ));
        let snapshot = match &self.subscriptions {
            Some((Lookup::Ready(snapshot), _)) => snapshot,
            Some((Lookup::Failed(why), _)) => {
                note(lines, &format!("{nd}: {why}", nd = unavailable()));
                return;
            }
            _ => {
                note(
                    lines,
                    crate::tr!(
                        "reading subscription usage…",
                        "lendo o uso das assinaturas…"
                    ),
                );
                return;
            }
        };
        for agent in &snapshot.agents {
            lines.push(row(
                crate::acp::usage::name(agent.provider),
                agent
                    .plan
                    .clone()
                    .unwrap_or_else(|| unavailable().to_string()),
            ));
            for window in &agent.windows {
                // O aviso vem primeiro: numa janela estreita, é o fim da
                // linha que se perde.
                let mut said: Vec<String> = Level::of(window.used_permille)
                    .warning()
                    .map(str::to_string)
                    .into_iter()
                    .collect();
                if let Some(at) = window.resets_at {
                    said.push(crate::trf!(
                        "resets in {}",
                        "volta em {}",
                        span(at - snapshot.read_at)
                    ));
                }
                lines.push(InfoLine::Meter {
                    label: format!("  {}", window.name()),
                    used_permille: window.used_permille,
                    note: said.join(" · "),
                });
            }
            if let Some(credits) = &agent.credits {
                lines.push(muted(
                    crate::tr!("  credits", "  créditos"),
                    credits.clone(),
                ));
            }
            if let Some(extra) = &agent.extra_usage {
                lines.push(muted(
                    crate::tr!("  extra usage", "  uso extra"),
                    extra.clone(),
                ));
            }
            if let Some(why) = &agent.note {
                note(lines, &format!("{nd}: {why}", nd = unavailable()));
            }
        }
    }

    /// Faz a pergunta em outra linha de execução; a resposta chega por
    /// [`Self::on_query`].
    fn start_query(&mut self, target: Target, limits: bool) {
        let Target { key, cwd } = target;
        let adapter = key.provider.adapter();
        let args = if limits {
            adapter.limits_query()
        } else {
            adapter.models_query()
        };
        let Some(args) = args else {
            return;
        };
        tracing::info!(provider = key.provider.key(), ?args, "perguntando ao CLI");
        let sender = self.queries.clone();
        let asked = key.clone();
        let spawned = thread::Builder::new()
            .name("clt-consulta".to_string())
            .spawn(move || {
                let answer = guarded(limits, || {
                    let output =
                        query::run(&asked.executable, args, &asked.env, &cwd, query::TIMEOUT);
                    if limits {
                        Answer::Limits(output.and_then(|text| adapter.parse_limits(&text)))
                    } else {
                        Answer::Models(output.and_then(|text| adapter.parse_models(&text)))
                    }
                });
                // Sem quem receba, a aplicação já terminou.
                let _ = sender.send(QueryDone {
                    key: Some(asked),
                    answer,
                });
            });
        if let Err(error) = spawned {
            let why = crate::trf!(
                "could not ask the CLI: {error}",
                "não foi possível perguntar ao CLI: {error}"
            );
            if limits {
                self.limits
                    .insert(key, (Lookup::Failed(why), Instant::now()));
            } else {
                self.catalogs.insert(key, Lookup::Failed(why));
            }
        }
    }

    /// Chegou a resposta de um CLI. Devolve `true`: há o que redesenhar.
    pub fn on_query(&mut self, done: QueryDone) -> bool {
        let QueryDone { key, answer } = done;
        // A opção que o usuário já marcou na lista, antes de ela mudar.
        let picked = self.palette_picked();
        let key = match (key, answer) {
            (_, Answer::Voice(id, event)) => return self.on_voice(id, event),
            (_, Answer::Subscriptions(snapshot)) => {
                self.plan_limits = Some((*snapshot).clone());
                self.subscriptions = Some((Lookup::Ready(*snapshot), Instant::now()));
                self.refresh_usage_window();
                return true;
            }
            (Some(key), answer) => (key, answer),
            (None, _) => return false,
        };
        let (key, answer) = key;
        let provider = key.provider.key();
        match answer {
            Answer::Subscriptions(_) | Answer::Voice(..) => {}
            Answer::Models(result) => {
                if let Err(error) = &result {
                    tracing::warn!(provider, %error, "o CLI não listou os modelos");
                }
                let state = result.map_or_else(Lookup::Failed, Lookup::Ready);
                self.catalogs.insert(key, state);
            }
            Answer::Limits(result) => {
                if let Err(error) = &result {
                    tracing::warn!(provider, %error, "o CLI não informou os limites");
                }
                let state = result.map_or_else(Lookup::Failed, Lookup::Ready);
                self.limits.insert(key, (state, Instant::now()));
            }
        }
        // Quem estava esperando a resposta: a lista da biblioteca de
        // comandos e a janela de uso.
        self.palette_refreshed(picked);
        self.refresh_usage_window();
        self.feed_profile_form();
        true
    }

    // -- janela de uso ----------------------------------------------------------

    /// `/usage`: mostra o uso da aba ativa e um resumo de todos os agentes
    /// abertos. Lê o que houver para ler e pergunta ao CLI o que só ele
    /// sabe; a resposta, quando chega, atualiza a janela.
    pub(super) fn show_usage(&mut self) {
        let active = self
            .active_tab()
            .filter(|tab| tab.agent.is_some())
            .map(|tab| (tab.terminal, tab.label.clone()));
        // Os números dos outros agentes também entram no resumo.
        let agents: Vec<TerminalId> = self
            .chats
            .iter()
            .flat_map(|chat| chat.tabs.iter())
            .filter(|tab| tab.agent.is_some())
            .map(|tab| tab.terminal)
            .collect();
        for id in agents {
            self.read_title(id);
            self.read_session(id, true);
        }
        self.want_limits();
        self.want_subscriptions();
        let title = match &active {
            Some((_, label)) => crate::trf!("Usage — {label}", "Uso — {label}"),
            None => crate::tr!("Usage", "Uso").to_string(),
        };
        let lines = self.usage_lines(active.as_ref().map(|(id, _)| *id));
        self.show_info(title, lines);
        if let Overlay::Info(info) = &mut self.overlay {
            info.usage_of = Some(active.map(|(id, _)| id));
        }
    }

    /// Refaz a janela de uso, se ela está aberta, sem tirá-la do lugar.
    fn refresh_usage_window(&mut self) {
        let Overlay::Info(info) = &self.overlay else {
            return;
        };
        let Some(of) = info.usage_of else {
            return;
        };
        let lines = self.usage_lines(of);
        if let Overlay::Info(info) = &mut self.overlay {
            info.scroll = info.scroll.min(lines.len().saturating_sub(1));
            info.lines = lines;
        }
    }

    /// As linhas da janela de uso: o detalhe da aba `of` (se houver) e o
    /// resumo dos agentes abertos.
    fn usage_lines(&self, of: Option<TerminalId>) -> Vec<InfoLine> {
        let mut lines = Vec::new();
        match of.and_then(|id| self.find_tab(id)) {
            Some((_, tab)) => self.tab_usage(tab, &mut lines),
            None => paragraph(
                &mut lines,
                crate::tr!(
                    "Select an agent tab to see its usage in detail.",
                    "Selecione uma aba de agente para ver o uso dela em detalhe."
                ),
            ),
        }
        if let Some(id) = of {
            lines.push(InfoLine::Blank);
            lines.extend(self.asked_lines(id));
        }
        lines.push(InfoLine::Blank);
        self.subscription_lines(&mut lines);
        lines.push(InfoLine::Blank);
        lines.push(InfoLine::Heading(
            crate::tr!("Open agents", "Agentes abertos").to_string(),
        ));
        let mut any = false;
        for chat in &self.chats {
            for tab in chat.tabs.iter().filter(|tab| tab.agent.is_some()) {
                any = true;
                let Some(agent) = tab.agent.as_ref() else {
                    continue;
                };
                let model = agent
                    .model_shown()
                    .map_or_else(|| unavailable().to_string(), |(model, _)| model);
                let brief =
                    |text: Option<String>| text.unwrap_or_else(|| unavailable().to_string());
                // Uma aba guardada não tem processo: os números dela estão
                // nas execuções anteriores do chat.
                let saved = if tab.saved.is_some() {
                    crate::tr!(" (saved)", " (guardada)")
                } else {
                    ""
                };
                lines.push(row(
                    format!("chat {:02} · {}{saved}", chat.id(), tab.label),
                    model,
                ));
                lines.push(row(
                    String::new(),
                    crate::trf!(
                        "context {} · {}",
                        "contexto {} · {}",
                        brief(agent.tracking.context_brief()),
                        brief(agent.tracking.tokens_brief())
                    ),
                ));
            }
        }
        if !any {
            paragraph(
                &mut lines,
                crate::tr!("No open agent.", "Nenhum agente aberto."),
            );
        }
        self.history_lines(&mut lines);
        lines.push(InfoLine::Blank);
        paragraph(
            &mut lines,
            crate::tr!(
                "Values from when this window was opened. Each earlier run carries what the CLI reported until it ended; nothing is summed across runs or providers.",
                "Valores de quando esta janela foi aberta. Cada execução anterior traz o que o \
             CLI informou até ela terminar; nada é somado entre execuções nem entre provedores."
            ),
        );
        lines
    }

    /// As execuções que o chat selecionado já teve e que terminaram, da
    /// mais recente para a mais antiga: é o histórico de uso que o CLT
    /// guarda.
    fn history_lines(&self, lines: &mut Vec<InfoLine>) {
        let Some(chat) = self.selected_chat() else {
            return;
        };
        // As que estão em uma aba aqui aparecem acima, com valores atuais.
        let running: Vec<_> = chat
            .tabs
            .iter()
            .filter(|tab| tab.saved.is_none())
            .filter_map(Tab::record)
            .collect();
        // Uma a mais diz se há mais do que as mostradas; as que estão em
        // abas daqui saem da lista, e por isso são pedidas a mais.
        let wanted = HISTORY_SHOWN + 1 + running.len();
        let records = match self.store.instance_history(chat.id(), wanted) {
            Ok(records) => records,
            Err(error) => {
                tracing::warn!(%error, "histórico de execuções não lido");
                return;
            }
        };
        let ended: Vec<_> = records
            .iter()
            .filter(|record| !running.contains(&record.id))
            .collect();
        lines.push(InfoLine::Blank);
        lines.push(InfoLine::Heading(crate::trf!(
            "Earlier runs — chat {:02}",
            "Execuções anteriores — chat {:02}",
            chat.id()
        )));
        if ended.is_empty() {
            paragraph(
                lines,
                crate::tr!(
                    "No agent run has ended in this chat.",
                    "Nenhuma execução de agente terminou neste chat."
                ),
            );
            return;
        }
        let now = Timestamp::now();
        for record in ended.iter().take(HISTORY_SHOWN) {
            let model = match record.model_shown() {
                Some((model, true)) => model.to_string(),
                Some((model, false)) => crate::trf!("{model} (profile)", "{model} (perfil)"),
                None => crate::trf!("model {nd}", "modelo {nd}", nd = unavailable()),
            };
            let tokens = record.seen.tokens.as_ref().map_or_else(
                || format!("tokens {nd}", nd = unavailable()),
                |tokens| tokens.brief(),
            );
            lines.push(row(record.label.clone(), format!("{model} · {tokens}")));
            // Duas linhas curtas: a janela não quebra linhas sozinha, e uma
            // só não caberia ao lado de um rótulo comprido.
            let mut about = vec![record.started_at.ago(now)];
            if let Some(seconds) = record.seconds() {
                about.push(crate::trf!("lasted {}", "durou {}", span(seconds)));
            }
            if let Some(session) = record.session_short() {
                about.push(crate::trf!("conversation {session}", "conversa {session}"));
            }
            lines.push(muted("", about.join(" · ")));
            if let Some(ending) = &record.ending {
                lines.push(muted("", ending.describe()));
            }
        }
        if ended.len() > HISTORY_SHOWN {
            paragraph(
                lines,
                &crate::trf!(
                    "The {HISTORY_SHOWN} most recent runs are shown.",
                    "São mostradas as {HISTORY_SHOWN} execuções mais recentes."
                ),
            );
        }
    }

    /// O uso de uma aba de agente, bloco a bloco. Cada bloco responde a uma
    /// pergunta diferente — e nenhum é somado a outro.
    fn tab_usage(&self, tab: &Tab, lines: &mut Vec<InfoLine>) {
        let Some(agent) = tab.agent.as_ref() else {
            return;
        };
        let adapter = agent.provider.adapter();
        let tracking = &agent.tracking;
        let terminal = self.manager.get(tab.terminal);
        let running = terminal.is_some_and(Terminal::is_running);
        let now = Timestamp::now();
        let nd = || unavailable().to_string();
        let sourced = |shown: Option<(String, Source)>| match shown {
            Some((value, source)) => format!("{} ({})", plain_effort(&value), source.label()),
            None => unavailable().to_string(),
        };

        // -- o agente
        lines.push(InfoLine::Heading(crate::tr!("Agent", "Agente").to_string()));
        lines.push(row(
            crate::tr!("Profile", "Perfil"),
            format!("{} · {}", agent.profile_name, adapter.display_name()),
        ));
        lines.push(row(
            crate::tr!("Model", "Modelo"),
            sourced(agent.model_shown()),
        ));
        // O identificador exato do modelo, quando o título só traz o nome.
        let exact = tracking
            .usage
            .as_ref()
            .and_then(|usage| usage.model.as_ref());
        if let (Some(exact), Some(_)) = (exact, tracking.reported.as_ref()) {
            lines.push(row(
                "",
                format!("{exact} ({})", Source::SessionFile.label()),
            ));
        }
        lines.push(row(
            crate::tr!("Effort", "Esforço"),
            sourced(agent.effort_shown()),
        ));
        let session = match (&tracking.session, tracking.session_whole) {
            (Some(id), true) => id.clone(),
            (Some(id), false) => crate::trf!("{id}… (start only)", "{id}… (só o começo)"),
            (None, _) => nd(),
        };
        lines.push(row(crate::tr!("Native session", "Sessão nativa"), session));
        let since = |from: Timestamp, to: Timestamp| span(to.0.saturating_sub(from.0) / 1000);
        let time = match (running, tab.meter.ended_at) {
            (true, _) => crate::trf!(
                "running for {}",
                "em execução há {}",
                since(agent.started_at, now)
            ),
            (false, Some(ended)) => crate::trf!(
                "ran for {}; ended {} ago",
                "executou por {}; encerrou há {}",
                since(agent.started_at, ended),
                since(ended, now)
            ),
            (false, None) => crate::trf!(
                "opened {} ago; ended",
                "aberto há {}; encerrado",
                since(agent.started_at, now)
            ),
        };
        lines.push(row(crate::tr!("Time", "Tempo"), time));

        // -- tokens
        lines.push(InfoLine::Blank);
        lines.push(InfoLine::Heading(
            crate::tr!("Token consumption", "Consumo de tokens").to_string(),
        ));
        paragraph(
            lines,
            crate::tr!(
                "Counts made by the CLI itself. They are not, by themselves, a charged amount: on a subscription, they count toward its limits.",
                "Contagens feitas pelo próprio CLI. Não são, por si, um valor cobrado: \
             em uma assinatura, contam para os limites dela."
            ),
        );
        let usage = tracking.usage.as_ref().filter(|usage| usage.counted);
        let reported = tracking.reported.as_ref();
        if let Some(usage) = usage {
            let tokens = &usage.tokens;
            lines.push(row(crate::tr!("Input", "Entrada"), grouped(tokens.input)));
            if let Some(read) = tokens.cache_read {
                lines.push(row(
                    crate::tr!("  read from cache", "  lidos do cache"),
                    grouped(read),
                ));
            }
            if let Some(written) = tokens.cache_write {
                lines.push(row(
                    crate::tr!("  written to cache", "  gravados no cache"),
                    grouped(written),
                ));
            }
            lines.push(row(crate::tr!("Output", "Saída"), grouped(tokens.output)));
            if let Some(reasoning) = tokens.reasoning {
                lines.push(row(
                    crate::tr!("  reasoning", "  de raciocínio"),
                    grouped(reasoning),
                ));
            }
            if usage.responses > 0 {
                lines.push(row(
                    crate::tr!("Responses counted", "Respostas contadas"),
                    grouped(usage.responses),
                ));
            }
        } else if let Some((input, output)) =
            reported.and_then(|r| Some((r.tokens_in.as_ref()?, r.tokens_out.as_ref()?)))
        {
            let rounded = |text: &str| {
                crate::trf!(
                    "{text} (rounded by the CLI)",
                    "{text} (arredondado pelo CLI)"
                )
            };
            lines.push(row(crate::tr!("Input", "Entrada"), rounded(input)));
            lines.push(row(crate::tr!("Output", "Saída"), rounded(output)));
            // O total que o Codex chama de "usado": entrada que não veio do
            // cache, mais a saída.
            if let Some(used) = reported.and_then(|r| r.tokens_used.as_ref()) {
                lines.push(row(
                    crate::tr!("Uncached input + output", "Entrada sem cache + saída"),
                    rounded(used),
                ));
            }
        } else {
            lines.push(muted(crate::tr!("Input", "Entrada"), nd()));
            lines.push(muted(crate::tr!("Output", "Saída"), nd()));
        }
        context_rows(tracking, lines);
        if let Some(why) = self.why_no_numbers(tab) {
            paragraph(lines, &format!("{nd}: {why}.", nd = unavailable()));
        } else if tab.meter.cursor.behind {
            paragraph(
                lines,
                crate::tr!(
                    "This session's file grew and is still being read: the numbers above are from the previous read.",
                    "O arquivo desta sessão cresceu e ainda está sendo lido: os números acima \
                 são da leitura anterior."
                ),
            );
        }

        // -- limites
        lines.push(InfoLine::Blank);
        lines.push(InfoLine::Heading(
            crate::tr!("Subscription limits", "Limites da assinatura").to_string(),
        ));
        self.limit_lines(tab, lines, now);

        // -- cobrança e estimativas
        lines.push(InfoLine::Blank);
        lines.push(InfoLine::Heading(
            crate::tr!("API-billed consumption", "Consumo faturado por API").to_string(),
        ));
        paragraph(
            lines,
            &crate::trf!(
                "{nd}: no source CLT reads reports charged amounts. With an API key, the provider is the one that reports billing.",
                "{nd}: nenhuma fonte lida pelo CLT informa valores cobrados. Com \
                 uma chave de API, quem informa a cobrança é o provedor.",
                nd = unavailable()
            ),
        );
        lines.push(InfoLine::Blank);
        lines.push(InfoLine::Heading(
            crate::tr!("Cost estimate", "Estimativa de custo").to_string(),
        ));
        paragraph(
            lines,
            &crate::trf!(
                "{nd}: CLT does not estimate cost. No source it reads reports prices, and consumed tokens are not necessarily a charged amount.",
                "{nd}: o CLT não estima custo. Nenhuma fonte que ele lê informa \
                 preços, e tokens consumidos não são necessariamente um valor cobrado.",
                nd = unavailable()
            ),
        );

        // -- esta máquina
        lines.push(InfoLine::Blank);
        lines.push(InfoLine::Heading(
            crate::tr!(
                "Local usage (measured on this machine)",
                "Uso local (medido nesta máquina)"
            )
            .to_string(),
        ));
        let local = terminal
            .filter(|_| running)
            .and_then(Terminal::pid)
            .and_then(local_use::tree_use);
        match local {
            Some(local) => {
                lines.push(row(
                    crate::tr!("Processes", "Processos"),
                    local.processes.to_string(),
                ));
                lines.push(row(
                    crate::tr!("Resident memory", "Memória residente"),
                    format!("{} MiB", tenths(local.rss_bytes, 1024 * 1024)),
                ));
                lines.push(row(
                    crate::tr!("Processor", "Processador"),
                    crate::trf!(
                        "{} s since opening",
                        "{} s desde a abertura",
                        tenths(local.cpu_millis, 1000)
                    ),
                ));
            }
            None if running => paragraph(
                lines,
                &crate::trf!(
                    "{nd}: could not read this tab's processes.",
                    "{nd}: não foi possível ler os processos desta aba.",
                    nd = unavailable()
                ),
            ),
            None => paragraph(
                lines,
                &crate::trf!(
                    "{nd}: the process has ended.",
                    "{nd}: o processo encerrou.",
                    nd = unavailable()
                ),
            ),
        }

        // -- de onde veio
        lines.push(InfoLine::Blank);
        lines.push(InfoLine::Heading(
            crate::tr!("Sources", "Fontes").to_string(),
        ));
        match &tracking.channel {
            Channel::Title => paragraph(
                lines,
                crate::tr!(
                    "Terminal title, which CLT requests when opening the CLI: model, effort, context, rounded tokens and limits.",
                    "Título do terminal, que o CLT pede ao abrir o CLI: modelo, esforço, \
                 contexto, tokens arredondados e limites."
                ),
            ),
            Channel::SessionFile => paragraph(
                lines,
                crate::tr!(
                    "CLI session file, located by the session identifier CLT chose when opening it.",
                    "Arquivo de sessão do CLI, localizado pelo identificador de sessão que \
                 o CLT escolheu ao abri-lo."
                ),
            ),
            Channel::None(why) => paragraph(
                lines,
                &crate::trf!("None for this tab: {why}.", "Nenhuma para esta aba: {why}."),
            ),
        }
        if let Some(path) = tab.meter.session_file() {
            if tracking.channel == Channel::Title {
                paragraph(
                    lines,
                    crate::tr!(
                        "CLI session file, read when this window opened: exact totals, cache, context window and when the limits reset.",
                        "Arquivo de sessão do CLI, lido ao abrir esta janela: totais exatos, \
                     cache, janela de contexto e quando os limites voltam."
                    ),
                );
            }
            // A pasta e o nome em linhas separadas: juntos não cabem.
            lines.push(InfoLine::Text(
                crate::tr!(
                    "File read (folder and name):",
                    "Arquivo lido (pasta e nome):"
                )
                .to_string(),
            ));
            if let Some(folder) = path.parent() {
                lines.push(InfoLine::Text(display_path(folder)));
            }
            if let Some(name) = path.file_name() {
                lines.push(InfoLine::Text(name.to_string_lossy().into_owned()));
            }
        }
        if let Some(args) = adapter.limits_query() {
            let command = adapter
                .executables()
                .first()
                .copied()
                .unwrap_or(crate::tr!("the CLI", "o CLI"));
            paragraph(
                lines,
                &crate::trf!(
                    "Account limits: output of `{command} {}`, requested when this window opened.",
                    "Limites da conta: resposta de `{command} {}`, pedida ao abrir esta janela.",
                    args.join(" ")
                ),
            );
        }
        paragraph(
            lines,
            crate::tr!(
                "Local usage: /proc, for this tab's processes.",
                "Uso local: /proc, para os processos desta aba."
            ),
        );
    }

    /// Por que os números de consumo de `tab` não estão disponíveis. `None`
    /// quando estão.
    fn why_no_numbers(&self, tab: &Tab) -> Option<String> {
        let tracking = &tab.agent.as_ref()?.tracking;
        match &tracking.channel {
            Channel::None(why) => Some(why.clone()),
            Channel::Title if tracking.reported.is_none() => {
                Some(crate::tr!("the CLI did not write the title in the requested format", "o CLI não escreveu o título no formato pedido").to_string())
            }
            Channel::SessionFile if tab.meter.data_dir.is_none() => {
                Some(crate::tr!("the CLI data folder is unknown", "a pasta de dados do CLI não é conhecida").to_string())
            }
            Channel::SessionFile if tracking.usage.is_none() && tab.meter.cursor.behind => Some(
                crate::tr!("this session's file is large and still being read; the numbers appear when the read finishes", "o arquivo desta sessão é grande e ainda está sendo lido; os números \
                 aparecem ao fim da leitura")
                    .to_string(),
            ),
            Channel::SessionFile if tracking.usage.is_none() => Some(
                crate::tr!("the CLI has not written this session's file yet (it does so after the first message)", "o CLI ainda não gravou o arquivo desta sessão (ele o faz depois da \
                 primeira mensagem)")
                    .to_string(),
            ),
            Channel::Title | Channel::SessionFile => None,
        }
    }

    /// As linhas do bloco de limites da assinatura de `tab`.
    fn limit_lines(&self, tab: &Tab, lines: &mut Vec<InfoLine>, now: Timestamp) {
        let Some(agent) = tab.agent.as_ref() else {
            return;
        };
        let tracking = &agent.tracking;
        let shown = |limit: &Limit| {
            let left = limit.left_permille.map_or_else(
                || unavailable().to_string(),
                |left| crate::trf!("{} left", "{} restante", percent(left)),
            );
            match limit.resets_at {
                Some(at) if at > now.0 / 1000 => {
                    crate::trf!(
                        "{left} · resets in {}",
                        "{left} · volta em {}",
                        span(at - now.0 / 1000)
                    )
                }
                _ => left,
            }
        };
        let mut any = false;
        // Do arquivo de sessão: com a janela e a hora em que o limite volta.
        if let Some(usage) = tracking.usage.as_ref() {
            for limit in &usage.limits {
                any = true;
                lines.push(row(capitalized(&limit.label), shown(limit)));
            }
            if let Some(plan) = &usage.plan {
                lines.push(row(crate::tr!("Plan", "Plano"), plan.clone()));
            }
            if let Some(credits) = &usage.credits {
                lines.push(row(
                    crate::tr!("Account credits", "Créditos da conta"),
                    credits.clone(),
                ));
            }
        }
        // Do título: o rótulo e o percentual que o CLI escreve.
        if let (false, Some(reported)) = (any, tracking.reported.as_ref()) {
            for (label, left) in &reported.limits {
                any = true;
                lines.push(row(
                    label.clone(),
                    crate::trf!("{left}% left", "{left} % restante"),
                ));
            }
        }
        // Da conta, perguntados ao CLI.
        let key = Self::query_key_of(tab);
        let asked = agent.provider.adapter().limits_query().is_some();
        match key.and_then(|key| self.limits.get(&key)) {
            Some((Lookup::Ready(groups), _)) => {
                for group in groups {
                    any = true;
                    paragraph(lines, &group.name);
                    for limit in &group.limits {
                        lines.push(row(format!("  {}", limit.label), shown(limit)));
                    }
                }
                paragraph(
                    lines,
                    crate::tr!(
                        "These are account limits, not this conversation's.",
                        "São limites da conta, e não desta conversa."
                    ),
                );
            }
            Some((Lookup::Loading, _)) => {
                any = true;
                paragraph(lines, crate::tr!("Asking the CLI…", "Perguntando ao CLI…"));
            }
            Some((Lookup::Failed(error), _)) => {
                any = true;
                paragraph(lines, &format!("{nd}: {error}.", nd = unavailable()));
            }
            None if asked && !any => {
                any = true;
                paragraph(
                    lines,
                    &crate::trf!(
                        "{nd}: this tab's CLI could not be queried.",
                        "{nd}: o CLI desta aba não pôde ser consultado.",
                        nd = unavailable()
                    ),
                );
            }
            None => {}
        }
        if !any {
            let why = match &tracking.channel {
                Channel::Title => crate::tr!(
                    "the CLI has not reported the limits yet",
                    "o CLI ainda não informou os limites"
                ),
                _ => crate::tr!(
                    "this CLI does not report limits in any source CLT reads",
                    "este CLI não informa limites em nenhuma fonte que o CLT lê"
                ),
            };
            paragraph(lines, &format!("{nd}: {why}.", nd = unavailable()));
        }
    }
}

/// O esforço como é dito ao usuário: `default` é como o Codex chama a falta
/// de um nível escolhido.
pub fn plain_effort(effort: &str) -> &str {
    if effort == "default" {
        crate::tr!("model default", "padrão do modelo")
    } else {
        effort
    }
}

/// O que o CLI informa do contexto de um agente: a parcela em uso e os
/// tokens da última resposta. O que ele não informa fica N/D.
pub(super) fn context_rows(tracking: &Tracking, lines: &mut Vec<InfoLine>) {
    let in_context = tracking.usage.as_ref().and_then(|usage| {
        let tokens = grouped(usage.context_tokens?);
        Some(match usage.context_window {
            Some(window) => crate::trf!(
                "{tokens} of {} tokens",
                "{tokens} de {} tokens",
                grouped(window)
            ),
            None => format!("{tokens} tokens"),
        })
    });
    let reported = tracking.reported.as_ref();
    match reported.and_then(|reported| reported.context_used) {
        Some(used) => lines.push(row(
            crate::tr!("Context", "Contexto"),
            crate::trf!(
                "{used}% in use (CLI's count)",
                "{used} % em uso (conta do CLI)"
            ),
        )),
        None if in_context.is_none() => {
            lines.push(muted(crate::tr!("Context", "Contexto"), unavailable()))
        }
        None => lines.push(muted(
            crate::tr!("Context in use (%)", "Contexto em uso (%)"),
            unavailable(),
        )),
    }
    if let Some(in_context) = in_context {
        lines.push(row(
            crate::tr!("  in the last response", "  na última resposta"),
            in_context,
        ));
    }
}

pub(super) fn row(left: impl Into<String>, right: impl Into<String>) -> InfoLine {
    InfoLine::Row {
        left: left.into(),
        right: right.into(),
        muted: false,
    }
}

pub(super) fn muted(left: impl Into<String>, right: impl Into<String>) -> InfoLine {
    InfoLine::Row {
        left: left.into(),
        right: right.into(),
        muted: true,
    }
}

/// Acrescenta `text` como linhas de texto de até [`TEXT_WIDTH`] colunas: a
/// janela não quebra linhas sozinha.
pub(super) fn paragraph(lines: &mut Vec<InfoLine>, text: &str) {
    lines.extend(wrapped(text, TEXT_WIDTH).into_iter().map(InfoLine::Text));
}

/// Acrescenta `text` como observações sobre a linha de cima: recuadas, e
/// por isso duas colunas mais estreitas que um parágrafo.
pub(super) fn note(lines: &mut Vec<InfoLine>, text: &str) {
    lines.extend(
        wrapped(text, TEXT_WIDTH - 2)
            .into_iter()
            .map(InfoLine::Note),
    );
}

/// `text` em linhas de até `width` colunas, quebradas entre palavras.
fn wrapped(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        if !current.is_empty() && current.width() + 1 + word.width() > width {
            lines.push(std::mem::take(&mut current));
        }
        if !current.is_empty() {
            current.push(' ');
        }
        current.push_str(word);
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}

/// `value / unit` com uma casa decimal, com vírgula.
fn tenths(value: u64, unit: u64) -> String {
    let scaled = value.saturating_mul(10) / unit.max(1);
    crate::trf!("{}.{}", "{},{}", scaled / 10, scaled % 10)
}

/// A primeira letra em maiúscula, para começar uma linha.
fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_that_breaks_inside_still_gets_an_answer() {
        // Sem resposta, a pergunta ficaria "em andamento" para sempre.
        let broken = guarded(true, || std::panic::resume_unwind(Box::new("quebrou")));
        assert!(matches!(broken, Answer::Limits(Err(_))), "{broken:?}");
        let broken = guarded(false, || std::panic::resume_unwind(Box::new(())));
        assert!(matches!(broken, Answer::Models(Err(_))), "{broken:?}");
        let fine = guarded(false, || Answer::Models(Ok(Vec::new())));
        assert!(matches!(fine, Answer::Models(Ok(_))), "{fine:?}");
    }

    #[test]
    fn long_text_is_broken_into_lines_that_fit_the_window() {
        let mut lines = Vec::new();
        paragraph(
            &mut lines,
            "Contagens feitas pelo próprio CLI. Não são, por si, um valor cobrado: \
             em uma assinatura, contam para os limites dela.",
        );
        assert_eq!(lines.len(), 2);
        for line in &lines {
            let InfoLine::Text(text) = line else {
                panic!("linha que não é texto: {line:?}");
            };
            assert!(text.width() <= TEXT_WIDTH, "{text}");
            assert_eq!(text.trim(), text);
        }
        // Uma palavra maior que a linha fica inteira, sozinha.
        let mut lines = Vec::new();
        let long = "x".repeat(TEXT_WIDTH + 5);
        paragraph(&mut lines, &format!("a {long} b"));
        assert_eq!(lines.len(), 3);
        let mut lines = Vec::new();
        paragraph(&mut lines, "   ");
        assert!(lines.is_empty());
    }

    #[test]
    fn small_helpers_format_what_they_are_given() {
        assert_eq!(tenths(0, 1000), "0,0");
        assert_eq!(tenths(4_250, 1000), "4,2");
        // Trunca, não arredonda: 123,39… MiB não chegou a 123,4.
        assert_eq!(tenths(129_394_278, 1024 * 1024), "123,3");
        assert_eq!(tenths(5, 0), "5,0");
        assert_eq!(capitalized("janela de 5 h"), "Janela de 5 h");
        assert_eq!(capitalized(""), "");
        assert_eq!(plain_effort("default"), "padrão do modelo");
        assert_eq!(plain_effort("high"), "high");
    }
}
