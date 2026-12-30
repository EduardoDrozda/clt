//! Estado da aplicação e as ações que o modificam.
//!
//! [`App`] não sabe desenhar nem ler teclado: recebe [`Action`]s (produzidas
//! pela camada de entrada), [`TerminalEvent`]s (produzidos pelo motor) e
//! resultados de operações demoradas ([`JobDone`]), e mantém o estado que a
//! camada de renderização consulta.
//!
//! Sessões e chats são registros persistidos ([`crate::storage`]). Abas,
//! rascunhos e histórico de prompts existem só enquanto o CLT está aberto.
//! O que diz respeito a sessões e chats (seleção, criação, renomeação e
//! remoção) fica no submódulo `workspace`; perfis de agentes e a abertura de
//! terminais, no submódulo `profiles`; os comandos (`/comando`), em
//! `commands`, e a janela em que são digitados, em `palette`; os estados dos
//! agentes e os avisos que eles disparam, em `states`.

pub mod attach;
pub mod commands;
mod copy;
mod editor;
mod side;
pub use editor::{Editor, Token};
pub use side::SidePanel;
mod flow;
pub mod form;
mod home;
pub mod memory;
pub mod palette;
mod persist;
pub mod profile_form;
mod profiles;
mod project_team;
pub mod prompt;
mod role_form;
mod roles;
mod run;
mod settings;
mod states;
pub mod talk;
pub mod team;
pub mod team_form;
mod usage;
mod voice;
mod workspace;

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use tokio::sync::mpsc::{Receiver, UnboundedReceiver, UnboundedSender};

use crate::agents::{
    AgentInstance, AgentState, InstanceRecord, LimitGroup, ModelEntry, Owner, Profile, ProfileId,
    Provider,
};
use crate::chats::{Chat as ChatRecord, ChatId, DEFAULT_CHAT_NAME};
use crate::commands::parser::{self, Input};
use crate::config::settings::Settings;
use crate::sessions::{Session, SessionId};
use crate::storage::{Store, StoreError};
use crate::terminal::{
    EngineConfig, HeldPrompt, InputModes, Key, KeyInput, MouseButton, MouseInput, MouseKind,
    MouseTracking, ProcessStatus, ScrollTarget, SpawnSpec, TermSize, Terminal, TerminalError,
    TerminalEvent, TerminalId, TerminalManager,
};
use form::Form;
use palette::{Info, Palette};
use prompt::{EditOp, History, Outcome, PromptEditor};

pub use persist::{HISTORY_SHOWN, Restored, SEEN_SAVE_GAP, SavedHint};
pub use run::run;
pub use usage::{Lookup, Meter, QueryDone, SESSION_READ_GAP, plain_effort};
pub use voice::VoiceStatus;
pub use workspace::JobDone;

/// Linhas roladas por passo da roda do mouse.
const WHEEL_LINES: i32 = 3;
/// Tempo de exibição de um aviso na barra inferior.
const NOTICE_TTL: Duration = Duration::from_secs(4);

/// Tempo mínimo que uma confirmação fica na tela antes de aceitar o "sim".
/// Quem digita uma frase no modo errado emenda as letras em menos que isso:
/// sem a espera, "words" abriria a remoção com o `d` e a confirmaria com o
/// `s`.
pub const CONFIRM_GUARD: Duration = Duration::from_millis(400);

/// Depois de o programa em foco encerrar sozinho, as teclas são descartadas
/// até o usuário parar de digitar por este tempo: o que ele estava
/// escrevendo para o programa não pode virar comando do CLT.
pub const TYPEAHEAD_GAP: Duration = Duration::from_millis(700);

/// Colunas da área de entrada ocupadas pelo marcador do prompt.
pub const PROMPT_PREFIX_COLS: u16 = 2;
/// Colunas da área de entrada ocupadas pela borda da caixa e pela folga
/// entre a borda e o texto, dos dois lados.
pub const PROMPT_FRAME_COLS: u16 = 4;
/// Largura máxima da caixa do prompt na tela inicial de um chat sem abas.
pub const HOME_BOX_COLS: u16 = 78;

/// Largura da caixa do prompt na tela inicial, em um painel de
/// `panel_cols` colunas.
pub fn home_box_cols(panel_cols: u16) -> u16 {
    panel_cols.min(HOME_BOX_COLS)
}

/// Valor exibido quando uma informação não está disponível. Nunca é
/// substituído por estimativa.
pub fn unavailable() -> &'static str {
    crate::tr!("N/A", "N/D")
}

/// Modo de interação: define para onde vão as teclas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// As teclas controlam o CLT (chats, abas, rolagem, comandos).
    Navigation,
    /// As teclas vão para o terminal da aba ativa.
    Terminal,
    /// As teclas editam o prompt na área de entrada do CLT.
    Input,
}

/// O que uma aba executa.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TabKind {
    Agent(Provider),
    Shell,
    Command,
}

/// Uma aba: um terminal e seus indicadores.
#[derive(Clone, Debug)]
pub struct Tab {
    pub terminal: TerminalId,
    pub kind: TabKind,
    pub label: String,
    /// Houve saída desde a última vez em que a aba esteve visível.
    pub unseen: bool,
    /// O programa tocou a campainha e a aba ainda não foi vista.
    pub bell: bool,
    /// Para abas de agente: o perfil usado e o que foi pedido ao CLI.
    pub agent: Option<AgentInstance>,
    /// O usuário pediu o encerramento do processo (`/stop-agent`): o fim
    /// dele é o esperado, não uma falha.
    pub stopped: bool,
    /// O que a aplicação guarda para acompanhar o consumo desta aba.
    pub meter: Meter,
    /// Último estado visto, para perceber as mudanças. O estado vigente sai
    /// de [`App::tab_state`].
    state: AgentState,
    /// Aba guardada: o que ficou registrado de uma execução anterior do
    /// CLT. Não há processo nem terminal; `Enter` retoma a conversa.
    pub saved: Option<Box<InstanceRecord>>,
}

impl Tab {
    pub fn icon(&self) -> &str {
        match (&self.agent, &self.kind) {
            (Some(agent), _) => &agent.icon,
            (None, TabKind::Agent(provider)) => provider.adapter().icon(),
            (None, TabKind::Shell | TabKind::Command) => ">",
        }
    }

    /// O estado de que a aplicação já tomou conhecimento, e sobre o qual já
    /// avisou. O vigente, lido do terminal, sai de [`App::tab_state`]: os
    /// dois diferem entre o programa mudar de estado e o evento ser tratado.
    pub fn noted_state(&self) -> AgentState {
        self.state
    }
}

/// Um chat aberto: o registro persistido e o estado que só existe enquanto
/// o CLT está em execução (abas, rascunho e histórico de prompts).
#[derive(Clone, Debug)]
pub struct Chat {
    record: ChatRecord,
    tabs: Vec<Tab>,
    active: usize,
    draft: PromptEditor,
    /// Prompts enviados neste chat. Some com o chat.
    history: History,
    /// O histórico de execuções anteriores já foi trazido do banco.
    history_loaded: bool,
    /// O rascunho que o banco tem deste chat, quando isso é sabido (foi
    /// lido ao abrir, ou gravado por aqui). Na saída só é gravado o que
    /// mudou: outro CLT aberto pode ter mexido no rascunho de um chat em
    /// que este nem tocou.
    stored_draft: Option<String>,
    /// O nome automático em memória ainda não foi gravado no banco.
    name_unsaved: bool,
    /// Quando o nome automático foi gravado pela última vez.
    name_saved_at: Option<Instant>,
}

impl Chat {
    fn new(record: ChatRecord) -> Self {
        Self {
            record,
            tabs: Vec::new(),
            active: 0,
            draft: PromptEditor::default(),
            history: History::default(),
            history_loaded: false,
            stored_draft: None,
            name_unsaved: false,
            name_saved_at: None,
        }
    }

    /// Número do chat: sequencial, exclusivo do CLT e nunca reutilizado.
    pub fn id(&self) -> ChatId {
        self.record.id
    }

    pub fn name(&self) -> &str {
        // O nome de fábrica é guardado em português e traduzido só aqui.
        if self.record.auto_name && self.record.name == DEFAULT_CHAT_NAME {
            return crate::tr!("New chat", DEFAULT_CHAT_NAME);
        }
        &self.record.name
    }

    /// O nome não foi escolhido pelo usuário: acompanha o título da primeira
    /// aba, até o chat ser renomeado.
    pub fn has_auto_name(&self) -> bool {
        self.record.auto_name
    }

    pub fn session(&self) -> SessionId {
        self.record.session
    }

    /// Onde os terminais do chat são iniciados.
    pub fn work_dir(&self) -> &Path {
        &self.record.work_dir
    }

    /// O registro persistido.
    pub fn record(&self) -> &ChatRecord {
        &self.record
    }

    pub fn tabs(&self) -> &[Tab] {
        &self.tabs
    }

    pub fn active_index(&self) -> usize {
        self.active
    }

    pub fn active_tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active)
    }

    pub fn draft(&self) -> &PromptEditor {
        &self.draft
    }

    /// Abas de agente, na ordem em que foram abertas.
    pub fn agents(&self) -> impl Iterator<Item = &Tab> {
        self.tabs
            .iter()
            .filter(|tab| matches!(tab.kind, TabKind::Agent(_)))
    }

    /// Quantidade de terminais comuns (shells e comandos).
    pub fn plain_terminals(&self) -> usize {
        self.tabs.len() - self.agents().count()
    }

    /// Alguma aba tocou a campainha e ainda não foi vista.
    pub fn has_bell(&self) -> bool {
        self.tabs.iter().any(|tab| tab.bell)
    }

    /// Alguma aba produziu saída que ainda não foi vista.
    pub fn has_unseen(&self) -> bool {
        self.tabs.iter().any(|tab| tab.unseen)
    }
}

/// O que o seletor de "novo terminal" pode abrir.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaunchTarget {
    /// Um agente, com as configurações de um perfil.
    Profile(ProfileId),
    Shell,
}

/// Uma linha do seletor de "novo terminal".
#[derive(Clone, Debug)]
pub struct LauncherEntry {
    pub target: LaunchTarget,
    pub icon: String,
    pub label: String,
    /// O que o perfil pede ao CLI, ou o motivo da indisponibilidade.
    pub detail: String,
    /// Opções do perfil que reduzem as confirmações do agente.
    pub unattended: Vec<String>,
    executable: Option<PathBuf>,
}

impl LauncherEntry {
    pub fn is_available(&self) -> bool {
        self.executable.is_some()
    }
}

/// Uma linha da barra lateral: o título de uma sessão ou um dos chats dela.
/// Só os chats se selecionam.
#[derive(Clone, Copy, Debug)]
pub enum Row<'a> {
    Session(&'a Session),
    Chat(&'a Chat),
}

/// Ação destrutiva aguardando confirmação.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Confirm {
    CloseTab(TerminalId),
    RemoveChat(ChatId),
    RemoveSession(SessionId),
    RemoveProfile(ProfileId),
    RemoveRole(crate::roles::RoleId),
    /// Salvar o perfil do formulário, que reduz confirmações do agente.
    SaveProfile,
    /// Encerrar o processo de um agente, mantendo a aba.
    StopAgent(TerminalId),
    /// `/clear`: encerrar o agente e abrir outro na mesma aba, com uma
    /// conversa nova.
    ClearAgent(TerminalId),
    /// Um projeto novo: trabalhar em equipe?
    TeamMode(SessionId),
    /// O pedido do chat principal está pronto: entregar à equipe?
    TeamStart(ChatId),
    /// `/team run`: iniciar o plano de equipe do chat.
    TeamRun(ChatId),
    /// `/team cancel`: encerrar a execução do plano e os agentes dela.
    TeamCancel(ChatId),
    Quit,
    /// Baixar o modelo de voz.
    VoiceModel,
}

/// Janela sobreposta ao conteúdo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Overlay {
    None,
    Launcher {
        selected: usize,
    },
    /// A escolha do tema de cores; o marcado já aparece na tela.
    Themes {
        selected: usize,
    },
    Help,
    Confirm(Confirm),
    Form(Box<Form>),
    /// A biblioteca de comandos, com a linha em edição.
    Commands(Palette),
    /// Texto para ler: a lista de comandos, os agentes abertos.
    Info(Box<Info>),
    /// O painel à direita: as mudanças ou os arquivos.
    Side(Box<SidePanel>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeLevel {
    Info,
    /// Algo espera o usuário (um agente pede aprovação ou resposta).
    Attention,
    Error,
}

/// Aviso temporário exibido na barra inferior.
#[derive(Clone, Debug)]
pub struct Notice {
    pub text: String,
    pub level: NoticeLevel,
    pub until: Instant,
    /// O terminal de cujo estado o aviso fala. Quando esse estado muda, o
    /// aviso deixa de ser verdade e sai da tela antes do prazo.
    about: Option<TerminalId>,
}

/// Intenções do usuário (ou do terminal hospedeiro) sobre a aplicação.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// `F2`: começa ou para o ditado.
    ToggleDictation,
    /// Próximo chat da barra lateral.
    NextRow,
    PrevRow,
    /// Seleciona uma linha da barra lateral e leva o foco à navegação.
    SelectRow(usize),
    /// Abre o formulário de um chat novo na sessão selecionada.
    NewChat,
    /// Abre o formulário de uma sessão nova.
    NewSession,
    /// Conversa solta: um chat que não é de nenhum projeto.
    NewTalk,
    /// Grava o arquivo aberto no editor do painel.
    SaveFile,
    /// Desfaz a última mudança no editor.
    UndoEdit,
    /// Um clique no texto do editor.
    PlaceCursor {
        line: usize,
        col: usize,
    },
    /// Abre o formulário de renomeação do chat selecionado.
    Rename,
    /// Pede a remoção do chat selecionado.
    Remove,
    /// O mesmo, para a sessão do chat selecionado.
    RenameSession,
    RemoveSession,
    NextTab,
    PrevTab,
    SelectTab(usize),
    FocusTerminal,
    FocusNavigation,
    FocusInput,
    /// Próximo foco no ciclo navegação → entrada → terminal.
    FocusNext,
    /// Foco anterior no mesmo ciclo.
    FocusPrev,
    /// Vai à próxima aba que precisa do usuário: a de um agente que espera
    /// aprovação ou resposta ou, sem nenhuma, a de um resultado não visto.
    NextAttention,
    /// Edição do rascunho de prompt do chat selecionado ou, com um
    /// formulário aberto, do campo em foco.
    Edit(EditOp),
    /// Responde ao pedido de aprovação da aba de chat ativa.
    Approve(crate::acp::chat::Choice),
    /// Interrompe o turno da aba de chat ativa.
    CancelTurn,
    /// Copia o que o agente respondeu (ver `/copy`).
    CopyAnswer,
    /// A roda do mouse sobre a barra lateral, em linhas.
    ScrollSidebar(isize),
    /// Abre ou recolhe as saídas e os diffs da aba de chat ativa.
    ToggleDetails,
    /// Envia o rascunho ao terminal da aba ativa.
    SubmitPrompt,
    ToggleSidebar,
    OpenLauncher,
    /// No seletor: abre o perfil escolhido continuando a conversa mais
    /// recente que o CLI guardou.
    LauncherContinue,
    /// No seletor: formulário de um perfil novo.
    ProfileNew,
    /// No seletor: formulário de edição do perfil escolhido.
    ProfileEdit,
    /// No seletor: pede a remoção do perfil escolhido.
    ProfileRemove,
    ToggleHelp,
    /// Abre a biblioteca de comandos.
    OpenCommands,
    /// Na biblioteca de comandos: completa com a opção marcada.
    Complete,
    OverlayUp,
    OverlayDown,
    OverlayPick(usize),
    OverlayAccept,
    OverlayCancel,
    CloseTab,
    Quit,
    /// `Ctrl+C` fora de um agente: sair, mas sempre com confirmação — é uma
    /// tecla que se aperta por hábito para interromper.
    AskQuit,
    /// Tecla destinada ao terminal ativo.
    Key(KeyInput),
    /// Texto colado destinado ao terminal ativo.
    Paste(String),
    /// Evento de mouse em coordenadas do painel do terminal.
    Mouse(MouseInput),
    Scroll(ScrollTarget),
    /// O painel do terminal mudou de tamanho.
    PanelResized(TermSize),
    /// A janela do terminal hospedeiro ganhou ou perdeu foco.
    HostFocus(bool),
    /// Tecla descartada: sobra do que o usuário digitava para um programa
    /// que encerrou (ver [`TYPEAHEAD_GAP`]).
    TypeAhead,
}

/// O que a aplicação precisa para iniciar.
pub struct Setup {
    pub engine: EngineConfig,
    pub store: Store,
    /// Diretório em que o CLT foi chamado, em forma canônica.
    pub start_dir: PathBuf,
    /// Pasta em que ficam os worktrees criados pelo CLT.
    pub worktrees_dir: PathBuf,
    /// Onde procurar os executáveis dos perfis de agentes. `None`: o `PATH`
    /// do processo. Os testes informam um caminho sem nenhum CLI de agente,
    /// para que nunca executem um agente de verdade.
    pub agent_path: Option<OsString>,
    /// Diretório pessoal em que os CLIs guardam os dados deles (arquivos de
    /// sessão). `None`: o do usuário, com as variáveis de ambiente que o
    /// mudam. Os testes informam uma pasta temporária, para nunca lerem os
    /// dados de verdade.
    pub agent_home: Option<PathBuf>,
    /// As configurações em uso (padrões, `config.toml`, banco e linha de
    /// comando).
    pub settings: Settings,
    /// O `config.toml` procurado, para mostrar onde ele fica.
    pub config_file: Option<PathBuf>,
    pub panel: TermSize,
}

/// Fontes de eventos que o laço principal acompanha.
pub struct Events {
    pub terminals: Receiver<TerminalEvent>,
    pub jobs: UnboundedReceiver<JobDone>,
    /// Respostas das perguntas feitas aos CLIs (modelos, limites).
    pub queries: UnboundedReceiver<QueryDone>,
    /// O que acontece nas conversas das abas de chat.
    pub talks: UnboundedReceiver<talk::TalkEvent>,
}

/// Branch do diretório em exibição. É relida de tempos em tempos, porque
/// qualquer programa pode trocá-la.
struct BranchView {
    dir: Option<PathBuf>,
    name: Option<String>,
    checked: Instant,
}

/// Estado da aplicação.
pub struct App {
    manager: TerminalManager,
    store: Store,
    /// Sessões, da mais antiga para a mais nova.
    sessions: Vec<Session>,
    /// Chats de todas as sessões, em ordem de número.
    chats: Vec<Chat>,
    selection: Option<ChatId>,
    start_dir: PathBuf,
    /// Pasta em que trabalham as conversas soltas, e que identifica a sessão
    /// que as guarda.
    talks_dir: PathBuf,
    worktrees_dir: PathBuf,
    jobs: UnboundedSender<JobDone>,
    /// Operação do Git em andamento (no máximo uma).
    job: Option<workspace::Job>,
    sidebar: bool,
    mode: Mode,
    overlay: Overlay,
    launcher: Vec<LauncherEntry>,
    /// Perfis de agentes, do mais antigo para o mais novo.
    profiles: Vec<Profile>,
    roles: Vec<crate::roles::Role>,
    /// Perfil à espera da confirmação de salvar, com o formulário de que
    /// veio (para voltar a ele se a confirmação for negada).
    pending_profile: Option<profiles::PendingProfile>,
    /// Item do seletor a que se volta ao fechar um formulário ou uma
    /// confirmação que saiu dele.
    launcher_return: Option<LaunchTarget>,
    /// O formulário ou a confirmação de perfil em andamento veio de um
    /// comando, e não do seletor: ao terminar, não se volta ao seletor.
    profile_by_command: bool,
    agent_path: Option<OsString>,
    agent_home: Option<PathBuf>,
    /// As execuções de planos de equipe, por chat. Só em memória.
    teams: team::Teams,
    /// As equipes ligadas, por projeto.
    project_teams: project_team::ProjectTeams,
    /// O trabalho em equipe de cada chat.
    flows: flow::Flows,
    /// Um projeto recém-criado, em que falta perguntar pela equipe.
    new_project: Option<SessionId>,
    /// A janela da equipe, à espera de um prompt ser editado.
    team_draft: Option<Box<Form>>,
    /// O plano conferido que espera a confirmação de `/team run`.
    pending_team: Option<team::PendingTeam>,
    /// Quando o agendador da equipe confere as tarefas de novo.
    team_wake: Option<Instant>,
    /// O perfil escolhido na tela inicial, no lugar do agente padrão.
    home_choice: Option<ProfileId>,
    /// Prompts escritos na tela inicial, à espera de o agente abrir.
    first_prompts: Vec<home::FirstPrompt>,
    first_wake: Option<Instant>,
    /// A aba guardada que está à vista, e quando retomá-la sozinha.
    resume_watch: Option<(TerminalId, Instant)>,
    /// Abas guardadas cuja retomada sozinha falhou: não se tenta de novo.
    resume_failed: Vec<TerminalId>,
    /// O tema marcado na janela de temas, enquanto ela está aberta.
    theme_preview: Option<&'static str>,
    settings: Settings,
    config_file: Option<PathBuf>,
    /// Este processo do CLT, para marcar as execuções que ele mantém.
    owner: Option<Owner>,
    /// Por onde chegam as respostas dos CLIs.
    queries: UnboundedSender<QueryDone>,
    /// As conversas das abas de chat, e por onde chegam os acontecimentos
    /// delas.
    talks: talk::Talks,
    talk_events: UnboundedSender<talk::TalkEvent>,
    /// Modelos que cada CLI diz oferecer, por (provedor, executável).
    catalogs: HashMap<usage::QueryKey, Lookup<Vec<ModelEntry>>>,
    /// Limites da conta informados por cada CLI, e quando foram pedidos.
    limits: HashMap<usage::QueryKey, (Lookup<Vec<LimitGroup>>, Instant)>,
    /// O uso das assinaturas ([`crate::acp::usage`]), e quando foi pedido.
    subscriptions: Option<(Lookup<crate::acp::usage::Snapshot>, Instant)>,
    /// A última leitura das assinaturas que chegou: é a que a barra de
    /// contexto mostra, mesmo enquanto outra está em andamento.
    plan_limits: Option<crate::acp::usage::Snapshot>,
    voice_engine: std::sync::Arc<dyn crate::voice::Engine>,
    dictation: Option<voice::Dictation>,
    /// Quantos ditados já começaram: separa o que um deles ainda diz.
    voice_count: u64,
    voice_download: Option<u8>,
    /// Um comando à espera de a conversa da aba abrir.
    after_ready: Option<(TerminalId, String)>,
    /// O modelo e o esforço que cada perfil usou por último.
    seen_settings: std::collections::HashMap<String, String>,
    /// Quando ler os arquivos de sessão que ficaram para depois.
    usage_wake: Option<Instant>,
    /// Linha com que a biblioteca de comandos reabre depois do comando em
    /// execução: um comando que pede para escolher o argumento na lista.
    palette_reopen: Option<String>,
    /// Os resultados da última busca na memória, para `/memory cite`.
    memory_found: memory::Search,
    panel: TermSize,
    branch: BranchView,
    notice: Option<Notice>,
    host_focused: bool,
    /// Um agente chamou e o usuário não está olhando: falta tocar a campainha.
    ring: bool,
    /// Texto a mandar para a área de transferência do terminal.
    clipboard: Option<String>,
    /// Quanto a roda do mouse já andou sobre a barra lateral.
    sidebar_wheel: isize,
    /// Terminal que recebeu o último aviso de "foco ganho".
    focused: Option<TerminalId>,
    /// Quando a janela sobreposta atual foi aberta.
    overlay_since: Instant,
    /// Até quando as teclas do modo Navegação são descartadas.
    typeahead_until: Option<Instant>,
    /// O clique em andamento só trouxe o foco para o terminal: o resto dele
    /// (arrastar, soltar) não segue para o programa (ver `on_mouse`).
    click_held_back: bool,
    quit: bool,
}

impl App {
    /// Cria a aplicação a partir do que está guardado e seleciona a sessão
    /// do diretório de partida (criando-a, com um primeiro chat, se ainda
    /// não existir).
    pub fn new(setup: Setup) -> Result<(Self, Events), StoreError> {
        let (manager, terminals) = TerminalManager::new(setup.engine);
        let (jobs, finished) = tokio::sync::mpsc::unbounded_channel();
        let (queries, answered) = tokio::sync::mpsc::unbounded_channel();
        let (talk_events, talked) = tokio::sync::mpsc::unbounded_channel();
        let sessions = setup.store.sessions()?;
        let chats = setup.store.chats()?.into_iter().map(Chat::new).collect();
        let (profiles, unreadable) = setup.store.load_profiles()?;
        let (roles, _) = setup.store.load_roles()?;
        let project_teams = project_team::load_all(&sessions, &setup.store.team_projects()?);
        let seen_settings = setup.store.seen().unwrap_or_default().into_iter().collect();
        let voice_home = setup
            .worktrees_dir
            .parent()
            .map_or_else(|| setup.worktrees_dir.clone(), std::path::Path::to_path_buf);
        let voice_engine: std::sync::Arc<dyn crate::voice::Engine> =
            std::sync::Arc::new(crate::voice::LocalEngine::new(&voice_home));
        let mut app = Self {
            manager,
            store: setup.store,
            sessions,
            chats,
            selection: None,
            start_dir: setup.start_dir,
            talks_dir: workspace::talks_dir(&setup.worktrees_dir),
            worktrees_dir: setup.worktrees_dir,
            agent_path: setup.agent_path,
            agent_home: setup.agent_home,
            teams: team::Teams::new(),
            project_teams,
            flows: flow::Flows::default(),
            new_project: None,
            team_draft: None,
            pending_team: None,
            team_wake: None,
            home_choice: None,
            first_prompts: Vec::new(),
            first_wake: None,
            resume_watch: None,
            resume_failed: Vec::new(),
            theme_preview: None,
            sidebar: setup.settings.sidebar(),
            settings: setup.settings,
            config_file: setup.config_file,
            owner: Self::this_process(),
            queries,
            talks: talk::Talks::new(),
            talk_events,
            catalogs: HashMap::new(),
            limits: HashMap::new(),
            subscriptions: None,
            plan_limits: None,
            voice_engine,
            dictation: None,
            voice_count: 0,
            voice_download: None,
            after_ready: None,
            seen_settings,
            usage_wake: None,
            palette_reopen: None,
            memory_found: memory::Search::default(),
            jobs,
            job: None,
            mode: Mode::Navigation,
            overlay: Overlay::None,
            launcher: Vec::new(),
            profiles,
            roles,
            pending_profile: None,
            launcher_return: None,
            profile_by_command: false,
            panel: setup.panel,
            branch: BranchView {
                dir: None,
                name: None,
                checked: Instant::now(),
            },
            notice: None,
            host_focused: true,
            ring: false,
            clipboard: None,
            sidebar_wheel: 0,
            focused: None,
            overlay_since: Instant::now(),
            typeahead_until: None,
            click_held_back: false,
            quit: false,
        };
        app.apply_language();
        let restored = app.restore();
        app.restore_flows();
        app.select_start()?;
        // O que voltou da última vez. Um problema, se houver, é dito depois
        // e fica por cima: só um aviso cabe na tela.
        if let Some(said) = restored.describe() {
            app.notify(said, NoticeLevel::Info);
        }
        if restored.unreadable > 0 {
            app.notify(
                crate::trf!("{} saved tab(s) could not be read and were ignored (details in the log)", "{} aba(s) guardada(s) não puderam ser lidas e foram ignoradas (detalhes no log)",
                    restored.unreadable
                ),
                NoticeLevel::Error,
            );
        }
        // O que não pôde ser lido do banco: o CLT abre sem isso.
        if let Some(problem) = &restored.problem {
            app.notify(
                crate::trf!(
                    "{problem} (details in the log)",
                    "{problem} (detalhes no log)"
                ),
                NoticeLevel::Error,
            );
        }
        // O que não pôde ser lido das configurações: o CLT abre com o resto.
        if let Some(first) = app.settings.problems().first() {
            let more = match app.settings.problems().len() - 1 {
                0 => String::new(),
                count => crate::trf!(" (and {count} more)", " (e mais {count})"),
            };
            app.notify(
                crate::trf!(
                    "{first}{more} — see /settings",
                    "{first}{more} — veja /settings"
                ),
                NoticeLevel::Error,
            );
        }
        // Perfis gravados que esta versão não entende ficam de fora, e o
        // usuário é avisado; o motivo de cada um vai para o log.
        match unreadable.len() {
            0 => {}
            1 => app.notify(
                crate::tr!("1 saved profile could not be read and was ignored (details in the log)", "1 perfil gravado não pôde ser lido e foi ignorado (detalhes no log)"),
                NoticeLevel::Error,
            ),
            count => app.notify(
                crate::trf!("{count} saved profiles could not be read and were ignored (details in the log)", "{count} perfis gravados não puderam ser lidos e foram ignorados (detalhes no log)"
                ),
                NoticeLevel::Error,
            ),
        }
        let events = Events {
            terminals,
            jobs: finished,
            queries: answered,
            talks: talked,
        };
        Ok((app, events))
    }

    // -- consultas usadas pela renderização ---------------------------------

    /// Posição do chat selecionado em `self.chats`.
    fn chat_index(&self) -> Option<usize> {
        let id = self.selection?;
        self.chats.iter().position(|chat| chat.id() == id)
    }

    fn chat_mut(&mut self) -> Option<&mut Chat> {
        self.chat_index().map(|index| &mut self.chats[index])
    }

    /// Abas do chat selecionado (nenhuma, se a seleção não é um chat).
    pub fn tabs(&self) -> &[Tab] {
        self.selected_chat().map_or(&[], Chat::tabs)
    }

    pub fn active_index(&self) -> usize {
        self.selected_chat().map_or(0, Chat::active_index)
    }

    pub fn active_tab(&self) -> Option<&Tab> {
        self.selected_chat().and_then(Chat::active_tab)
    }

    /// Rótulo da aba que hospeda o terminal `id`, em qualquer chat.
    pub fn tab_label(&self, id: TerminalId) -> Option<&str> {
        self.find_tab(id).map(|(_, tab)| tab.label.as_str())
    }

    fn find_tab(&self, id: TerminalId) -> Option<(&Chat, &Tab)> {
        self.chats.iter().find_map(|chat| {
            chat.tabs
                .iter()
                .find(|tab| tab.terminal == id)
                .map(|tab| (chat, tab))
        })
    }

    /// Rótulo da aba para avisos: quando ela está em outro chat, diz qual.
    fn qualified_label(&self, id: TerminalId) -> Option<String> {
        let (chat, tab) = self.find_tab(id)?;
        let here = self
            .selected_chat()
            .is_some_and(|selected| selected.id() == chat.id());
        Some(if here {
            tab.label.clone()
        } else {
            format!("chat {:02} · {}", chat.id(), tab.label)
        })
    }

    /// Rascunho de prompt do chat selecionado.
    pub fn draft(&self) -> Option<&PromptEditor> {
        self.selected_chat().map(Chat::draft)
    }

    /// Colunas úteis da área de entrada (a mesma largura do painel, menos a
    /// borda da caixa e o marcador do prompt). É a largura em que o rascunho
    /// quebra de linha.
    pub fn prompt_width(&self) -> usize {
        let taken = PROMPT_FRAME_COLS + PROMPT_PREFIX_COLS;
        // Na tela inicial a caixa do prompt é mais estreita que o painel.
        let cols = if self.is_home() {
            home_box_cols(self.panel.cols)
        } else {
            self.panel.cols
        };
        usize::from(cols.saturating_sub(taken)).max(1)
    }

    /// O usuário quer a barra lateral (ela ainda pode não caber na janela).
    pub fn sidebar_enabled(&self) -> bool {
        self.sidebar
    }

    /// As configurações em uso.
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Onde o `config.toml` é procurado.
    pub fn config_file(&self) -> Option<&Path> {
        self.config_file.as_deref()
    }

    pub fn active_terminal(&self) -> Option<&Terminal> {
        self.active_tab()
            .and_then(|tab| self.manager.get(tab.terminal))
    }

    pub fn terminal(&self, id: TerminalId) -> Option<&Terminal> {
        self.manager.get(id)
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn overlay(&self) -> &Overlay {
        &self.overlay
    }

    pub fn launcher(&self) -> &[LauncherEntry] {
        &self.launcher
    }

    pub fn panel(&self) -> TermSize {
        self.panel
    }

    /// Aviso vigente, se ainda não expirou.
    pub fn notice(&self) -> Option<&Notice> {
        self.notice.as_ref().filter(|n| n.until > Instant::now())
    }

    pub fn should_quit(&self) -> bool {
        self.quit
    }

    /// A confirmação aberta já está na tela há tempo bastante para o "sim"
    /// ser uma resposta, e não o resto de uma palavra.
    pub fn confirm_ready(&self) -> bool {
        self.overlay_since.elapsed() >= CONFIRM_GUARD
    }

    /// As teclas do modo Navegação estão sendo descartadas (ver
    /// [`TYPEAHEAD_GAP`]).
    pub fn swallows_keys(&self) -> bool {
        self.typeahead_until
            .is_some_and(|until| Instant::now() < until)
    }

    pub fn running_count(&self) -> usize {
        self.manager.running_count()
    }

    /// Processos que sair do CLT encerra: os dos terminais e os agentes das
    /// abas de chat.
    pub fn closing_count(&self) -> usize {
        self.manager.running_count() + self.live_talks()
    }

    // -- abertura de terminais ----------------------------------------------

    /// Diretório em que um terminal novo do chat selecionado começa.
    fn spawn_dir(&self) -> Result<PathBuf, String> {
        let Some(chat) = self.selected_chat() else {
            return Err(crate::tr!(
                "select or create a chat (c) to open a terminal",
                "selecione ou crie um chat (c) para abrir um terminal"
            )
            .to_string());
        };
        let dir = chat.work_dir();
        if !dir.is_dir() {
            return Err(crate::trf!(
                "the chat's working directory no longer exists: {}",
                "o diretório de trabalho do chat não existe mais: {}",
                crate::config::display_path(dir)
            ));
        }
        Ok(dir.to_path_buf())
    }

    /// Abre uma aba executando `command_line` via `sh -c`.
    pub fn open_command(&mut self, command_line: &str) -> Result<(), String> {
        let cwd = self.spawn_dir()?;
        let label = command_line
            .split_whitespace()
            .next()
            .map(|word| file_name(Path::new(word)))
            .unwrap_or_else(|| "sh".to_string());
        let spec = SpawnSpec::shell_command(command_line).cwd(&cwd);
        self.spawn_tab(TabKind::Command, label, spec, None, Meter::default())
            .map_err(|e| e.to_string())
    }

    fn spawn_tab(
        &mut self,
        kind: TabKind,
        base_label: String,
        spec: SpawnSpec,
        agent: Option<AgentInstance>,
        meter: Meter,
    ) -> Result<(), TerminalError> {
        let Some(index) = self.chat_index() else {
            return Ok(());
        };
        self.spawn_tab_in(index, kind, base_label, spec, agent, meter, true)
            .map(drop)
    }

    /// Abre uma aba no chat de posição `index`. Com `focus`, ela passa a
    /// ser a ativa e a receber as teclas; sem, abre ao fundo: a aba ativa,
    /// o modo e a janela aberta ficam como estão.
    #[allow(clippy::too_many_arguments)]
    fn spawn_tab_in(
        &mut self,
        index: usize,
        kind: TabKind,
        base_label: String,
        spec: SpawnSpec,
        agent: Option<AgentInstance>,
        meter: Meter,
        focus: bool,
    ) -> Result<TerminalId, TerminalError> {
        let terminal = self.manager.spawn(spec, self.panel)?;
        let label = self.unique_label(index, &base_label);
        if focus {
            // A aba que deixa de ser a ativa foi vista.
            self.clear_attention();
        }
        let chat = &mut self.chats[index];
        chat.tabs.push(Tab {
            terminal,
            kind,
            label,
            unseen: false,
            bell: false,
            agent,
            stopped: false,
            meter,
            state: AgentState::Starting,
            saved: None,
        });
        if focus {
            chat.active = chat.tabs.len() - 1;
            self.mode = Mode::Terminal;
            self.overlay = Overlay::None;
            self.touch_selected_chat();
        }
        // Mesmo ao fundo: em um chat sem abas, a nova é a que aparece.
        self.sync_focus();
        Ok(terminal)
    }

    /// Numera rótulos repetidos dentro do chat: "Codex", "Codex 2", "Codex 3"…
    fn unique_label(&self, index: usize, base: &str) -> String {
        let tabs = &self.chats[index].tabs;
        let taken = |label: &str| tabs.iter().any(|t| t.label == label);
        if !taken(base) {
            return base.to_string();
        }
        (2..)
            .map(|n| format!("{base} {n}"))
            .find(|label| !taken(label))
            .unwrap_or_else(|| base.to_string())
    }

    // -- ações ---------------------------------------------------------------

    /// Aplica uma ação. Retorna `true` quando a tela precisa ser redesenhada.
    pub fn apply(&mut self, action: Action) -> bool {
        // Nomes automáticos que esperavam a vez de serem gravados.
        let renamed = self.save_auto_names(false);
        let changed = self.apply_action(action);
        self.feed_profile_form();
        changed || renamed
    }

    fn apply_action(&mut self, action: Action) -> bool {
        // Com o Git trabalhando, o formulário espera o resultado: nada que
        // mude a seleção, o modo ou as janelas pode passar por baixo dele,
        // venha de onde vier (teclado, mouse ou, mais adiante, comandos).
        if self.job_running()
            && !matches!(
                action,
                Action::OverlayCancel
                    | Action::PanelResized(_)
                    | Action::HostFocus(_)
                    | Action::TypeAhead
            )
        {
            return false;
        }
        match action {
            Action::NextRow => self.step_row(1),
            Action::PrevRow => self.step_row(-1),
            Action::SelectRow(index) => {
                let selected = self.select_row(index);
                self.set_mode(Mode::Navigation) | selected
            }
            Action::NewChat => self.open_chat_form(),
            Action::NewSession => self.open_session_form(None),
            Action::NewTalk => {
                if let Err(message) = self.new_talk(None) {
                    self.notify(message, NoticeLevel::Error);
                }
                true
            }
            Action::Rename => self.open_rename_form(),
            Action::Remove => self.request_remove(),
            Action::RenameSession => self.run_key("/rename-session"),
            Action::RemoveSession => self.run_key("/remove-session"),
            Action::NextTab => self.step_tab(1),
            Action::PrevTab => self.step_tab(-1),
            Action::SelectTab(index) => self.select_tab(index),
            Action::FocusTerminal => {
                if self.selected_chat().is_none() {
                    return self.open_session_form(None);
                }
                if self.active_tab().is_none() {
                    return self.apply(Action::OpenLauncher);
                }
                // Uma aba guardada não tem terminal: Enter retoma a conversa.
                if self.active_is_saved() {
                    if let Err(message) = self.resume_in_place() {
                        self.notify(message, NoticeLevel::Error);
                    }
                    return true;
                }
                // Numa aba de chat escreve-se na área de entrada.
                if self.active_talk().is_some() {
                    return self.set_mode(Mode::Input);
                }
                self.set_mode(Mode::Terminal)
            }
            Action::Approve(choice) => self.approve(choice),
            Action::CancelTurn => self.cancel_turn(),
            Action::ScrollSidebar(lines) => {
                self.sidebar_wheel = self.sidebar_wheel.saturating_add(lines);
                true
            }
            Action::CopyAnswer => {
                if let Err(message) = self.copy_answer(None) {
                    self.notify(message, NoticeLevel::Info);
                }
                true
            }
            Action::ToggleDetails => self.toggle_details(),
            Action::FocusNavigation => self.set_mode(Mode::Navigation),
            Action::FocusInput => self.set_mode(Mode::Input),
            Action::FocusNext => {
                if let Overlay::Form(form) = &mut self.overlay {
                    form.focus_next();
                    return true;
                }
                // Na tela inicial, Tab troca o agente que o prompt vai abrir.
                if self.mode == Mode::Input && self.overlay == Overlay::None && self.is_home() {
                    return self.cycle_home_agent(1);
                }
                let next = match self.mode {
                    Mode::Navigation => Mode::Input,
                    Mode::Input if self.can_focus_terminal() => Mode::Terminal,
                    Mode::Input | Mode::Terminal => Mode::Navigation,
                };
                self.set_mode(next)
            }
            Action::FocusPrev => {
                if let Overlay::Form(form) = &mut self.overlay {
                    form.focus_prev();
                    return true;
                }
                if self.mode == Mode::Input && self.overlay == Overlay::None && self.is_home() {
                    return self.cycle_home_agent(-1);
                }
                let prev = match self.mode {
                    Mode::Input | Mode::Terminal => Mode::Navigation,
                    Mode::Navigation if self.can_focus_terminal() => Mode::Terminal,
                    Mode::Navigation => Mode::Input,
                };
                self.set_mode(prev)
            }
            Action::NextAttention => self.next_attention(),
            Action::SaveFile => self.save_file(),
            Action::UndoEdit => self.undo_file(),
            Action::PlaceCursor { line, col } => self.place_cursor(line, col),
            Action::Edit(op) if matches!(self.overlay, Overlay::Side(_)) => self.edit_file(&op),
            Action::Edit(op) => match &mut self.overlay {
                Overlay::Form(form) if form.is_team() => match self.team_form_key(&op) {
                    Some(changed) => changed,
                    None => match &mut self.overlay {
                        Overlay::Form(form) => form.edit(&op),
                        _ => false,
                    },
                },
                Overlay::Form(form) => form.edit(&op),
                Overlay::Commands(_) => self.edit_palette(&op),
                _ => self.edit(&op),
            },
            Action::SubmitPrompt if self.dictation.is_some() => {
                self.notify(
                    crate::tr!(
                        "stop dictation (F2) and wait for the text before sending",
                        "pare o ditado (F2) e espere o texto antes de enviar"
                    ),
                    NoticeLevel::Attention,
                );
                true
            }
            Action::SubmitPrompt => self.submit_prompt(),
            Action::ToggleDictation => self.toggle_dictation(),
            Action::ToggleSidebar => {
                self.sidebar = !self.sidebar;
                true
            }
            Action::OpenLauncher => {
                if let Err(message) = self.spawn_dir() {
                    self.notify(message, NoticeLevel::Info);
                    return true;
                }
                self.show_launcher(None)
            }
            Action::OpenCommands => self.open_palette(None),
            Action::Complete => self.complete_palette(),
            Action::LauncherContinue => self.continue_selected(),
            Action::ProfileNew => self.open_profile_form(false),
            Action::ProfileEdit => self.open_profile_form(true),
            Action::ProfileRemove => self.request_remove_profile(),
            Action::ToggleHelp => {
                let next = if self.overlay == Overlay::Help {
                    Overlay::None
                } else {
                    Overlay::Help
                };
                self.set_overlay(next)
            }
            Action::OverlayUp => match &mut self.overlay {
                Overlay::Form(form) => {
                    form.up();
                    true
                }
                Overlay::Commands(_) => self.move_palette(-1),
                Overlay::Info(_) => self.scroll_info(ScrollTarget::Lines(1)),
                Overlay::Side(_) => self.move_side(-1),
                Overlay::Themes { .. } => self.move_themes(-1),
                _ => self.move_launcher(-1),
            },
            Action::OverlayDown => match &mut self.overlay {
                Overlay::Form(form) => {
                    form.down();
                    true
                }
                Overlay::Commands(_) => self.move_palette(1),
                Overlay::Info(_) => self.scroll_info(ScrollTarget::Lines(-1)),
                Overlay::Side(_) => self.move_side(1),
                Overlay::Themes { .. } => self.move_themes(1),
                _ => self.move_launcher(1),
            },
            Action::OverlayPick(index) => {
                if matches!(self.overlay, Overlay::Side(_)) {
                    return self.open_side_entry(Some(index));
                }
                if matches!(self.overlay, Overlay::Themes { .. }) {
                    return self.pick_theme(index);
                }
                if matches!(self.overlay, Overlay::Launcher { .. }) && index < self.launcher.len() {
                    self.overlay = Overlay::Launcher { selected: index };
                    return self.apply(Action::OverlayAccept);
                }
                false
            }
            Action::OverlayAccept => self.accept_overlay(),
            Action::OverlayCancel => {
                // Com o Git trabalhando, o formulário não é abandonado: ou
                // espera o resultado, ou interrompe a operação.
                if self.job_running() {
                    return self.stop_job();
                }
                self.cancel_overlay()
            }
            Action::CloseTab => self.request_close_tab(),
            Action::AskQuit => self.set_overlay(Overlay::Confirm(Confirm::Quit)),
            Action::Quit => {
                // Um plano parado à espera do usuário pode não ter nenhum
                // processo em execução, e sair o interrompe de vez.
                if self.closing_count() == 0 && self.team_live_count() == 0 {
                    self.quit = true;
                    true
                } else {
                    self.set_overlay(Overlay::Confirm(Confirm::Quit))
                }
            }
            Action::TypeAhead => {
                // Enquanto as teclas continuam chegando, a espera se renova.
                self.typeahead_until = Some(Instant::now() + TYPEAHEAD_GAP);
                false
            }
            Action::Key(key) => self.send_key(&key),
            Action::Paste(text) => {
                // Antes de enviar: ver adiante, em `send_key`.
                self.acknowledge_active();
                let result = self.active_terminal().map(|t| t.send_paste(&text));
                self.report(result)
            }
            Action::Mouse(mouse) => self.on_mouse(&mouse),
            Action::Scroll(target) => {
                if matches!(self.overlay, Overlay::Side(_)) {
                    return self.scroll_side(target);
                }
                if matches!(self.overlay, Overlay::Info(_)) {
                    return self.scroll_info(target);
                }
                if let Some(changed) = self.scroll_talk(target) {
                    return changed;
                }
                if let Some(terminal) = self.active_terminal() {
                    terminal.scroll(target);
                    return true;
                }
                false
            }
            Action::PanelResized(size) => {
                if size != self.panel {
                    self.panel = size;
                    self.manager.resize_all(size);
                }
                true
            }
            Action::HostFocus(focused) => {
                self.host_focused = focused;
                self.sync_focus();
                false
            }
        }
    }

    /// Trata um evento do motor. Retorna `true` quando há algo a redesenhar.
    pub fn on_terminal_event(&mut self, event: TerminalEvent) -> bool {
        // Nomes automáticos que esperavam a vez de serem gravados.
        let renamed = self.save_auto_names(false);
        // Um agente de uma tarefa mudou de estado ou saiu: o agendador da
        // equipe confere na hora, sem esperar a próxima conferência.
        let of_team = match &event {
            TerminalEvent::StatusChanged(id) | TerminalEvent::Exited(id, _) => {
                self.team_task_of(*id).is_some()
            }
            _ => false,
        };
        let mut redraw = self.handle_terminal_event(event) || renamed;
        if of_team {
            redraw |= self.team_step(Instant::now());
        }
        // A fila de eventos encheu e algum aviso ficou de fora: o motor os
        // refaz a partir do que está pendente em cada terminal. Sem isso, um
        // pedido de aprovação anunciado nessa hora só apareceria quando outra
        // coisa mexesse na tela.
        for lost in self.manager.take_lost_events() {
            redraw |= self.handle_terminal_event(lost);
        }
        redraw
    }

    fn handle_terminal_event(&mut self, event: TerminalEvent) -> bool {
        // O que o evento diz do consumo vem antes: o nome que o CLI deu à
        // conversa, lido do título, é o que dá nome ao chat logo abaixo.
        let metered = self.meter_event(&event);
        self.route_terminal_event(event) || metered
    }

    fn route_terminal_event(&mut self, event: TerminalEvent) -> bool {
        let active = self.active_tab().map(|t| t.terminal);
        match event {
            TerminalEvent::StatusChanged(id) => self.on_status_changed(id),
            TerminalEvent::Notified(id) => self.on_notified(id),
            TerminalEvent::Output(id) => {
                // A primeira saída de um programa tira a aba de "iniciando".
                self.refresh_state(id);
                if Some(id) == active {
                    return true;
                }
                // Para abas ocultas o aviso fica pendente no motor (não é
                // coletado), de modo que não geram mais eventos até serem vistas.
                self.mark_tab(id, |tab| !std::mem::replace(&mut tab.unseen, true))
            }
            TerminalEvent::TitleChanged(id) => {
                // O aviso foi recebido: a próxima troca volta a avisar. Vem
                // antes de ler o título, para nenhuma troca se perder.
                if let Some(terminal) = self.manager.get(id) {
                    terminal.take_title_changed();
                }
                // O chat pode passar a se chamar como a primeira aba dele.
                let renamed = self.follow_title(id);
                renamed || Some(id) == active
            }
            TerminalEvent::Bell(id) => {
                // Quem está usando o terminal, ou escrevendo um prompt para
                // ele, já está olhando para a aba: não há o que sinalizar.
                let watching =
                    Some(id) == active && matches!(self.mode, Mode::Terminal | Mode::Input);
                if watching {
                    if let Some(terminal) = self.manager.get(id) {
                        terminal.take_bell();
                    }
                    return false;
                }
                self.call_user(Some(id) == active);
                self.mark_tab(id, |tab| !std::mem::replace(&mut tab.bell, true))
            }
            TerminalEvent::PromptHeld(id, why, seq) => {
                // O pedido de uma tarefa: quem avisa, e decide o que fazer
                // dela, é a equipe. Um prompt que o usuário digitou para o
                // agente de uma tarefa não é o pedido dela.
                if self.team_prompt_held(id, why, seq) {
                    return true;
                }
                let Some(label) = self.qualified_label(id) else {
                    return false;
                };
                let what = match why {
                    // O texto foi entregue, mas nada mudou na tela do
                    // programa: quase sempre há um diálogo aberto, e o Enter
                    // o confirmaria.
                    HeldPrompt::NoReaction => {
                        crate::tr!(
                            "no reaction to the text — Enter not sent. Check the terminal",
                            "sem reação ao texto — Enter não enviado. Veja o terminal"
                        )
                    }
                    // O agente abriu um pedido entre o envio do prompt e o
                    // Enter: quem responde é o usuário.
                    HeldPrompt::AwaitingUser => {
                        crate::tr!(
                            "is now waiting for you — Enter not sent; the text stayed in its input. Reply in the terminal",
                            "passou a esperar você — Enter não enviado; o texto ficou \
                         na entrada dele. Responda no terminal"
                        )
                    }
                    HeldPrompt::NotSent => {
                        crate::tr!(
                            "is now waiting for you — prompt not sent. Reply in the terminal",
                            "passou a esperar você — prompt não enviado. Responda no terminal"
                        )
                    }
                };
                self.notify(
                    crate::trf!(
                        "{label}: {what}; ↑ recovers the prompt",
                        "{label}: {what}; ↑ recupera o prompt"
                    ),
                    NoticeLevel::Error,
                );
                true
            }
            TerminalEvent::Exited(id, info) => {
                // Sem aba, o terminal foi fechado pelo próprio usuário: a
                // saída do processo é a consequência esperada, não um aviso.
                let Some(label) = self.qualified_label(id) else {
                    return false;
                };
                let asked = self.find_tab(id).is_some_and(|(_, tab)| tab.stopped);
                let (text, level) = match &info.signal {
                    _ if asked => (
                        crate::trf!("{label}: stopped on request", "{label}: encerrado a pedido"),
                        NoticeLevel::Info,
                    ),
                    Some(signal) => (
                        crate::trf!(
                            "{label}: terminated by signal {signal}",
                            "{label}: encerrado pelo sinal {signal}"
                        ),
                        NoticeLevel::Error,
                    ),
                    None if info.success() => (
                        crate::trf!("{label}: process exited", "{label}: processo encerrado"),
                        NoticeLevel::Info,
                    ),
                    None => (
                        crate::trf!(
                            "{label}: exited with code {}",
                            "{label}: encerrado com código {}",
                            info.code
                        ),
                        NoticeLevel::Error,
                    ),
                };
                self.notify(text, level);
                // O total da conversa e o fim dela ficam guardados.
                self.record_exit(id, &info);
                // O aviso acima já diz como o processo terminou.
                self.refresh_state(id);
                if Some(id) == active && self.mode == Mode::Terminal {
                    // O usuário não pediu esta troca de modo e pode estar no
                    // meio de uma frase para o programa: as teclas seguintes
                    // não podem ser lidas como comandos de navegação.
                    self.mode = Mode::Navigation;
                    self.typeahead_until = Some(Instant::now() + TYPEAHEAD_GAP);
                    self.sync_focus();
                }
                true
            }
        }
    }

    /// Encerra todos os processos (bloqueia no máximo a carência do motor).
    pub fn shutdown(&mut self) {
        self.save_auto_names(true);
        // Antes de encerrar os processos: o que cada CLI informou por
        // último ainda pode ser lido.
        self.save_exit();
        // As execuções de equipe terminam como estão, com o relatório.
        self.team_interrupt_all();
        self.manager.shutdown();
        // Soltar as conversas encerra os processos dos agentes do chat.
        self.talks.clear();
        for chat in &mut self.chats {
            chat.tabs.clear();
            chat.active = 0;
        }
    }

    // -- internos ------------------------------------------------------------

    fn mark_tab(&mut self, id: TerminalId, change: impl FnOnce(&mut Tab) -> bool) -> bool {
        self.chats
            .iter_mut()
            .flat_map(|chat| chat.tabs.iter_mut())
            .find(|t| t.terminal == id)
            .is_some_and(change)
    }

    /// Há um terminal em execução na aba ativa para receber o teclado?
    fn can_focus_terminal(&self) -> bool {
        self.active_terminal().is_some_and(Terminal::is_running)
    }

    /// Aplica uma edição ao rascunho do chat selecionado. As setas verticais,
    /// na primeira ou na última linha, percorrem o histórico de prompts.
    fn edit(&mut self, op: &EditOp) -> bool {
        // O caminho de uma imagem colado (ou arrastado para o terminal) em
        // uma aba de chat vira um anexo. Numa aba de terminal fica como
        // veio: quem lê é o CLI.
        let terminal_tab = self
            .selected_chat()
            .and_then(Chat::active_tab)
            .is_some_and(|tab| !self.talks.contains_key(&tab.terminal));
        let attached = match op {
            EditOp::Insert(text) if self.mode == Mode::Input && !terminal_tab => {
                attach::pasted_image(text)
                    .map(|path| EditOp::Insert(format!("{} ", attach::marker(&path))))
            }
            _ => None,
        };
        let op = attached.as_ref().unwrap_or(op);
        // Uma barra no início de um prompt vazio abre a biblioteca de
        // comandos; o que se digita a seguir é o comando.
        if self.mode == Mode::Input
            && matches!(op, EditOp::Insert(text) if text == "/")
            && let Some(chat) = self.selected_chat()
            && chat.draft.is_empty()
        {
            let origin = chat.id();
            return self.open_palette(Some(origin));
        }
        let width = self.prompt_width();
        let Some(index) = self.chat_index() else {
            return false;
        };
        // Com a área vazia, a seta para cima traz de volta o que está na
        // fila, antes de chegar ao histórico.
        if matches!(op, EditOp::Up)
            && self.chats[index].draft.is_empty()
            && let Some(id) = self.chats[index].active_tab().map(|tab| tab.terminal)
            && self.take_back_waiting(id)
        {
            return true;
        }
        // As setas verticais podem chegar ao histórico: o que foi enviado
        // em execuções anteriores entra na primeira vez em que ele é usado.
        if matches!(op, EditOp::Up | EditOp::Down) {
            self.load_history(index);
        }
        let Chat { draft, history, .. } = &mut self.chats[index];
        let outcome = draft.apply(op, width);
        let redraw = match outcome {
            Outcome::Unchanged => false,
            Outcome::Moved => true,
            Outcome::Edited | Outcome::Truncated => {
                history.reset();
                true
            }
            Outcome::AtTop => match history.older(draft.text()) {
                Some(entry) => {
                    draft.set_text(entry);
                    true
                }
                None => false,
            },
            Outcome::AtBottom => match history.newer() {
                Some(entry) => {
                    draft.set_text(&entry);
                    true
                }
                None => false,
            },
        };
        if outcome == Outcome::Truncated {
            self.notify(
                crate::trf!(
                    "the prompt reached the {} KiB limit; the excess was discarded",
                    "o prompt atingiu o limite de {} KiB; o excedente foi descartado",
                    prompt::MAX_PROMPT_BYTES / 1024
                ),
                NoticeLevel::Error,
            );
        }
        redraw
    }

    /// Envia o rascunho ao terminal da aba ativa. O rascunho só é apagado se
    /// o envio foi aceito; um rascunho em branco não envia nada — nem mesmo
    /// um Enter, que poderia confirmar um diálogo do agente.
    fn submit_prompt(&mut self) -> bool {
        let Some(chat) = self.selected_chat() else {
            return false;
        };
        if chat.draft.is_blank() {
            return false;
        }
        // Uma linha que começa com `/` é um comando do CLT; com `//`, é para
        // o agente, sem a primeira barra (os comandos do próprio CLI).
        let typed = chat.draft.text().trim_end().to_string();
        let text = match parser::classify(&typed) {
            Input::Command => return self.submit_command(chat.id(), &typed),
            Input::Passthrough("/") => {
                self.notify(
                    crate::tr!(
                        "after //, write what goes to the agent",
                        "escreva depois de // o que vai para o agente"
                    ),
                    NoticeLevel::Info,
                );
                return true;
            }
            Input::Passthrough(rest) => rest.to_string(),
            Input::Prompt => typed.clone(),
        };
        let Some(tab) = chat.active_tab() else {
            // Sem abas, o prompt abre o agente da tela inicial.
            return match self.chat_index() {
                Some(index) => self.submit_home(index, text, &typed),
                None => false,
            };
        };
        if self.talks.contains_key(&tab.terminal) {
            return self.submit_talk(&text, &typed);
        }
        let label = tab.label.clone();
        let saved = tab.saved.is_some();
        let Some(terminal) = self.manager.get(tab.terminal).filter(|t| t.is_running()) else {
            let why = if saved {
                crate::tr!(
                    "saved conversation — resume it first (Esc, Enter); the prompt was not sent",
                    "conversa guardada — retome-a antes (Esc, Enter); o prompt não foi enviado"
                )
            } else {
                crate::tr!(
                    "the process has already exited; the prompt was not sent",
                    "o processo já encerrou; o prompt não foi enviado"
                )
            };
            self.notify(format!("{label}: {why}"), NoticeLevel::Error);
            return true;
        };
        // O agente espera uma aprovação ou uma resposta: quem responde é o
        // usuário, no terminal dele. O rascunho fica como está.
        if let Some(refusal) = self.prompt_refusal() {
            self.notify_state(terminal.id(), refusal, NoticeLevel::Attention);
            return true;
        }
        // O que estava concluído foi visto por quem escreve o próximo prompt
        // — e isso vale antes do envio, não depois (ver `send_key`).
        let id = terminal.id();
        self.acknowledge(id);
        let Some(terminal) = self.manager.get(id) else {
            return true;
        };
        match terminal.submit(&text) {
            Ok(_) => {
                // O histórico guarda o que foi digitado, não o que foi
                // enviado: recuperado e enviado de novo, dá no mesmo.
                if let Some(index) = self.chat_index() {
                    self.load_history(index);
                    let chat = &mut self.chats[index];
                    let (origin, kept) = (chat.id(), chat.history.push(&typed));
                    chat.draft.take();
                    self.draft_sent(index);
                    if kept {
                        self.store_prompt(origin, &typed);
                    }
                }
                self.touch_selected_chat();
            }
            Err(error) => self.notify(
                crate::trf!(
                    "{label}: prompt not sent — {error}",
                    "{label}: prompt não enviado — {error}"
                ),
                NoticeLevel::Error,
            ),
        }
        true
    }

    /// Executa o comando escrito na área de entrada do chat `origin`. O
    /// rascunho só é apagado se o comando foi aceito.
    fn submit_command(&mut self, origin: ChatId, line: &str) -> bool {
        match self.run_command_line(line) {
            Ok(()) => {
                // O comando pode ter trocado a seleção: o rascunho é o do
                // chat em que ele foi escrito.
                if let Some(index) = self.chats.iter().position(|chat| chat.id() == origin) {
                    self.load_history(index);
                    let chat = &mut self.chats[index];
                    let kept = chat.history.push(line);
                    // O comando pode ter deixado um texto na área de entrada
                    // (uma referência à memória): aí é ele que fica.
                    if chat.draft.text().trim_end() == line {
                        chat.draft.take();
                    }
                    self.draft_sent(index);
                    if kept {
                        self.store_prompt(origin, line);
                    }
                }
                // O comando pediu para o argumento ser escolhido na lista.
                if let Some(next) = self.palette_reopen.take() {
                    self.open_palette_with(Some(origin), &next);
                }
            }
            Err(message) => self.notify(message, NoticeLevel::Error),
        }
        true
    }

    fn set_mode(&mut self, mode: Mode) -> bool {
        if mode == Mode::Input && self.selected_chat().is_none() {
            self.notify(
                crate::tr!(
                    "select a chat to write a prompt",
                    "selecione um chat para escrever um prompt"
                ),
                NoticeLevel::Info,
            );
            return true;
        }
        if mode == Mode::Terminal {
            match self.active_terminal() {
                None if self.active_is_saved() => {
                    self.notify(
                        crate::tr!("saved tab: in Navigation, Enter resumes the conversation (x closes the tab)", "aba guardada: em Navegação, Enter retoma a conversa (x fecha a aba)"),
                        NoticeLevel::Info,
                    );
                    return true;
                }
                None => return false,
                Some(terminal) if !terminal.is_running() => {
                    let text = if self.active_tab().is_some_and(|tab| tab.agent.is_some()) {
                        crate::tr!(
                            "this tab's process has exited (/resume-agent resumes the conversation; x closes the tab)",
                            "o processo desta aba já encerrou (/resume-agent retoma a conversa; x fecha a aba)"
                        )
                    } else {
                        crate::tr!(
                            "this tab's process has exited (x closes the tab)",
                            "o processo desta aba já encerrou (x fecha a aba)"
                        )
                    };
                    self.notify(text, NoticeLevel::Info);
                    return true;
                }
                Some(_) => {}
            }
        }
        let changed = self.mode != mode;
        self.mode = mode;
        self.overlay = Overlay::None;
        self.sync_focus();
        self.clear_attention();
        changed
    }

    fn set_overlay(&mut self, overlay: Overlay) -> bool {
        let changed = self.overlay != overlay;
        if changed {
            self.overlay_since = Instant::now();
        }
        self.overlay = overlay;
        self.sync_focus();
        changed
    }

    fn step_tab(&mut self, delta: isize) -> bool {
        let count = self.tabs().len() as isize;
        if count < 2 {
            return false;
        }
        let next = (self.active_index() as isize + delta).rem_euclid(count) as usize;
        self.select_tab(next)
    }

    fn select_tab(&mut self, index: usize) -> bool {
        if index >= self.tabs().len() || index == self.active_index() {
            return false;
        }
        // A aba que fica para trás foi vista, e a que chega também.
        self.clear_attention();
        if let Some(chat) = self.chat_mut() {
            chat.active = index;
        }
        if self.mode == Mode::Terminal && !self.can_focus_terminal() {
            self.mode = Mode::Navigation;
        }
        self.clear_attention();
        self.sync_focus();
        true
    }

    /// A aba ativa foi vista: limpa os indicadores, rearma os avisos e dá
    /// por visto o resultado que o agente dela tinha a mostrar.
    fn clear_attention(&mut self) {
        let Some(index) = self.chat_index() else {
            return;
        };
        let chat = &mut self.chats[index];
        let Some(tab) = chat.tabs.get_mut(chat.active) else {
            return;
        };
        tab.unseen = false;
        tab.bell = false;
        let id = tab.terminal;
        if let Some(terminal) = self.manager.get(id) {
            terminal.take_bell();
        }
        self.talk_seen(id);
        self.acknowledge(id);
        // Enquanto a aba esteve oculta, o consumo dela não foi acompanhado.
        self.read_session(id, false);
    }

    /// O usuário escreveu para o terminal da aba ativa.
    fn acknowledge_active(&mut self) {
        if let Some(id) = self.active_tab().map(|tab| tab.terminal) {
            self.acknowledge(id);
        }
    }

    fn move_launcher(&mut self, delta: isize) -> bool {
        let Overlay::Launcher { selected } = self.overlay else {
            return false;
        };
        let count = self.launcher.len() as isize;
        if count == 0 {
            return false;
        }
        let next = (selected as isize + delta).rem_euclid(count) as usize;
        self.overlay = Overlay::Launcher { selected: next };
        true
    }

    fn accept_overlay(&mut self) -> bool {
        match self.overlay.clone() {
            Overlay::None => false,
            Overlay::Help => self.set_overlay(Overlay::None),
            Overlay::Themes { selected } => self.accept_theme(selected),
            Overlay::Launcher { selected } => {
                let Some(target) = self.launcher.get(selected).map(|e| e.target) else {
                    return false;
                };
                if let Err(message) = self.open(target) {
                    self.notify(message, NoticeLevel::Error);
                }
                true
            }
            Overlay::Confirm(Confirm::CloseTab(id)) => {
                self.overlay = Overlay::None;
                self.close_tab(id);
                true
            }
            Overlay::Confirm(Confirm::RemoveChat(id)) => {
                self.overlay = Overlay::None;
                self.remove_chat(id);
                true
            }
            Overlay::Confirm(Confirm::RemoveSession(id)) => {
                self.overlay = Overlay::None;
                self.remove_session(id);
                true
            }
            Overlay::Confirm(Confirm::RemoveProfile(id)) => {
                self.remove_profile(id);
                true
            }
            Overlay::Confirm(Confirm::RemoveRole(id)) => {
                self.remove_role(id);
                true
            }
            Overlay::Confirm(Confirm::SaveProfile) => {
                self.save_pending_profile();
                true
            }
            Overlay::Confirm(Confirm::StopAgent(id)) => {
                self.overlay = Overlay::None;
                self.stop_agent(id);
                true
            }
            Overlay::Confirm(Confirm::ClearAgent(id)) => {
                self.overlay = Overlay::None;
                if let Err(message) = self.clear_agent(id) {
                    self.notify(message, NoticeLevel::Error);
                }
                true
            }
            Overlay::Confirm(Confirm::TeamMode(session)) => {
                self.accept_team_mode(session);
                true
            }
            Overlay::Confirm(Confirm::TeamStart(chat)) => {
                self.overlay = Overlay::None;
                if let Err(message) = self.flow_begin(chat) {
                    self.notify(message, NoticeLevel::Error);
                }
                true
            }
            Overlay::Confirm(Confirm::TeamRun(chat)) => {
                self.overlay = Overlay::None;
                if let Err(message) = self.team_run(chat) {
                    self.notify(message, NoticeLevel::Error);
                }
                true
            }
            Overlay::Confirm(Confirm::TeamCancel(chat)) => {
                self.overlay = Overlay::None;
                self.team_cancel(chat);
                true
            }
            Overlay::Confirm(Confirm::VoiceModel) => {
                self.overlay = Overlay::None;
                self.download_voice_model();
                true
            }
            Overlay::Confirm(Confirm::Quit) => {
                self.quit = true;
                true
            }
            Overlay::Form(_) => self.submit_form(),
            Overlay::Commands(_) => self.run_palette(),
            Overlay::Info(_) => self.set_overlay(Overlay::None),
            Overlay::Side(_) => self.open_side_entry(None),
        }
    }

    /// Fechar uma aba com processo vivo é destrutivo e pede confirmação.
    fn request_close_tab(&mut self) -> bool {
        let Some(tab) = self.active_tab() else {
            return false;
        };
        let id = tab.terminal;
        let talking = self.talks.get(&id).is_some_and(talk::Talk::is_live);
        if talking || self.manager.get(id).is_some_and(Terminal::is_running) {
            self.set_overlay(Overlay::Confirm(Confirm::CloseTab(id)))
        } else {
            self.close_tab(id);
            true
        }
    }

    fn close_tab(&mut self, id: TerminalId) {
        let Some((at, index)) = self.chats.iter().enumerate().find_map(|(at, chat)| {
            let index = chat.tabs.iter().position(|t| t.terminal == id)?;
            Some((at, index))
        }) else {
            return;
        };
        // A execução sai das abas guardadas e fica na história do chat.
        self.record_closed(id);
        self.take_back_waiting(id);
        // Soltar a conversa encerra o processo do agente.
        self.talks.remove(&id);
        let chat = &mut self.chats[at];
        let closed_in = chat.id();
        chat.tabs.remove(index);
        if chat.active > index || chat.active >= chat.tabs.len() {
            chat.active = chat.active.saturating_sub(1);
        }
        if index == 0 {
            // Outra aba passou a ser a primeira: é o título dela que conta.
            self.name_after_first_tab(at);
        }
        if self.focused == Some(id) {
            self.focused = None;
        }
        self.manager.close(id);
        if self.mode == Mode::Terminal && !self.can_focus_terminal() {
            self.mode = Mode::Navigation;
        }
        self.clear_attention();
        self.sync_focus();
        self.flow_tab_closed(closed_in, id);
    }

    fn send_key(&mut self, key: &KeyInput) -> bool {
        // O resultado anterior é dado por visto **antes** de a tecla seguir:
        // ela pode produzir um resultado novo (um Enter, um programa
        // rápido), e esse não foi visto por ninguém.
        self.acknowledge_active();
        let result = self.active_terminal().map(|t| t.send_key(key).map(drop));
        self.report(result)
    }

    fn on_mouse(&mut self, mouse: &MouseInput) -> bool {
        // O resto de um clique que só trouxe o foco não chega ao programa.
        if self.click_held_back {
            match mouse.kind {
                MouseKind::Press => self.click_held_back = false,
                MouseKind::Release => {
                    self.click_held_back = false;
                    return false;
                }
                MouseKind::Drag | MouseKind::Move => return false,
            }
        }
        let Some(terminal) = self.active_terminal() else {
            return false;
        };
        let modes = terminal.input_modes();
        let running = terminal.is_running();
        let wheel = match mouse.button {
            Some(MouseButton::WheelUp) => Some(1),
            Some(MouseButton::WheelDown) => Some(-1),
            _ => None,
        };
        // O agente da aba espera uma aprovação ou uma resposta e o usuário
        // ainda não está no terminal dele: o mouse não pode ser a resposta.
        // Um clique em um programa que lê o mouse acionaria o que estivesse
        // embaixo dele, e a roda mudaria a opção marcada. Aqui o clique só
        // traz o foco; a partir daí, tudo é do programa.
        let guarded = self.mode != Mode::Terminal
            && self
                .active_tab()
                .is_some_and(|tab| self.tab_state(tab).needs_user());

        // O programa pediu o mouse: ele decide o que fazer com o evento.
        if modes.mouse != MouseTracking::Off && running {
            if guarded {
                if mouse.kind == MouseKind::Press && wheel.is_none() {
                    self.click_held_back = true;
                    return self.set_mode(Mode::Terminal);
                }
                return false;
            }
            // Antes de enviar, como em `send_key`.
            if mouse.kind == MouseKind::Press {
                self.acknowledge_active();
            }
            let result = self
                .active_terminal()
                .map(|t| t.send_mouse(mouse).map(drop));
            let mut redraw = self.report(result);
            if mouse.kind == MouseKind::Press && wheel.is_none() {
                redraw |= self.set_mode(Mode::Terminal);
            }
            return redraw;
        }

        if let Some(direction) = wheel {
            return self.wheel(direction, &modes, guarded);
        }
        if mouse.kind == MouseKind::Press && mouse.button == Some(MouseButton::Left) {
            return self.set_mode(Mode::Terminal);
        }
        false
    }

    /// Roda do mouse sem relatório de mouse ativo: rola o scrollback ou, na
    /// tela alternativa com rolagem alternativa, vira setas para o programa.
    /// A roda sobre o painel. `guarded`: o agente espera o usuário, que
    /// ainda não está no terminal dele (ver `on_mouse`).
    fn wheel(&mut self, direction: i32, modes: &InputModes, guarded: bool) -> bool {
        let Some(terminal) = self.active_terminal() else {
            return false;
        };
        if modes.alt_screen && modes.alternate_scroll && terminal.is_running() {
            // Em um programa de tela cheia a roda vira setas — teclas, que
            // em um pedido aberto mudam a opção marcada.
            if guarded {
                return false;
            }
            let key = KeyInput::plain(if direction > 0 { Key::Up } else { Key::Down });
            let mut result = Ok(());
            for _ in 0..WHEEL_LINES {
                result = terminal.send_key(&key).map(drop);
            }
            return self.report(Some(result));
        }
        terminal.scroll(ScrollTarget::Lines(direction * WHEEL_LINES));
        true
    }

    /// Converte uma falha de envio em aviso para o usuário.
    fn report(&mut self, result: Option<Result<(), TerminalError>>) -> bool {
        match result {
            Some(Err(error)) => {
                self.notify(error.to_string(), NoticeLevel::Error);
                true
            }
            _ => false,
        }
    }

    /// Mostra na interface o que não pôde ser aberto a pedido da linha de
    /// comando (`--open`, `--exec`). O mesmo texto vai para a saída de erro
    /// quando o CLT termina.
    pub fn report_startup_failure(&mut self, text: &str) {
        self.notify(text, NoticeLevel::Error);
    }

    /// Um agente precisa do usuário. A campainha do terminal (que faz a aba
    /// dele piscar) só toca se o usuário não está vendo: outra aba do CLT, ou
    /// outra janela.
    fn call_user(&mut self, shown: bool) {
        self.ring |= !shown || !self.host_focused;
    }

    pub fn sidebar_wheel(&self) -> isize {
        self.sidebar_wheel
    }

    /// Há uma campainha por tocar? Perguntar a dá por tocada.
    pub fn take_ring(&mut self) -> bool {
        std::mem::take(&mut self.ring)
    }

    fn notify(&mut self, text: impl Into<String>, level: NoticeLevel) {
        self.notice = Some(Notice {
            text: text.into(),
            level,
            until: Instant::now() + NOTICE_TTL,
            about: None,
        });
    }

    /// Um aviso que descreve o estado do terminal `id`: vale enquanto esse
    /// estado for o mesmo.
    fn notify_state(&mut self, id: TerminalId, text: impl Into<String>, level: NoticeLevel) {
        self.notify(text, level);
        if let Some(notice) = &mut self.notice {
            notice.about = Some(id);
        }
    }

    /// Mantém os programas informados sobre quem tem o foco do teclado: só o
    /// terminal ativo, em modo Terminal, sem janela sobreposta e com a janela
    /// do hospedeiro em foco. Vários CLIs usam isso para decidir se notificam.
    fn sync_focus(&mut self) {
        let wanted =
            (self.mode == Mode::Terminal && self.overlay == Overlay::None && self.host_focused)
                .then(|| self.active_tab().map(|t| t.terminal))
                .flatten();
        if wanted == self.focused {
            return;
        }
        for (id, focused) in [(self.focused, false), (wanted, true)] {
            if let Some(terminal) = id.and_then(|id| self.manager.get(id)) {
                let _ = terminal.send_focus(focused);
            }
        }
        self.focused = wanted;
    }
}

/// Situação do processo de uma aba, para exibição.
pub fn status_text(terminal: &Terminal) -> String {
    match terminal.status() {
        ProcessStatus::Running => crate::tr!("running", "em execução").to_string(),
        ProcessStatus::Exited(info) => match info.signal {
            Some(signal) => crate::trf!("terminated by {signal}", "encerrado por {signal}"),
            None => crate::trf!("exited · code {}", "encerrado · código {}", info.code),
        },
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// Shell do usuário: `$SHELL`, ou o primeiro shell comum encontrado.
fn user_shell() -> Option<PathBuf> {
    let from_env = std::env::var_os("SHELL")
        .map(PathBuf::from)
        .filter(|path| path.is_file());
    from_env.or_else(|| {
        ["/bin/bash", "/usr/bin/zsh", "/bin/zsh", "/bin/sh"]
            .into_iter()
            .map(PathBuf::from)
            .find(|path| path.is_file())
    })
}
