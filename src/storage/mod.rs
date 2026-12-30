//! Persistência local em SQLite (`~/.clt/clt.db`).
//!
//! Guarda o que precisa sobreviver a um reinício: sessões, chats, a
//! numeração dos chats, os perfis de agentes e, desde o esquema 5, as
//! execuções dos agentes (com o identificador da conversa que o CLI
//! guardou), o histórico de prompts e o rascunho de cada chat, e as
//! configurações mudadas de dentro do CLT. Processos e telas não são
//! guardados — um processo não sobrevive ao fechamento do CLT.
//!
//! Só este módulo conhece o `rusqlite`; o restante do sistema recebe os tipos
//! de [`crate::sessions`], [`crate::chats`] e [`crate::agents`].
//!
//! O banco é texto puro: nada que seja credencial entra aqui (a validação
//! dos perfis recusa variáveis de ambiente com nome de segredo, e quem grava
//! prompts e rascunhos deixa de fora os que têm formato de credencial).
//!
//! Nenhuma gravação acontece por quadro nem por saída de terminal: todas
//! respondem a um acontecimento (uma aba aberta ou fechada, um prompt
//! enviado, um processo que terminou, a saída do CLT).

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};

use crate::agents::usage::Tokens;
use crate::agents::{
    Ending, InstanceId, InstanceRecord, Interface, LaunchMode, NewInstance, Owner, Profile,
    ProfileId, ProfileSettings, Provider, Seen,
};
use crate::chats::{Chat, ChatId};
use crate::roles::{BUILTIN, Builtin, Role, RoleId, RoleSettings, same_name};
use crate::sessions::{Session, SessionId, Timestamp};

/// Versão do esquema que este código conhece (`PRAGMA user_version`).
const SCHEMA_VERSION: i32 = 10;

/// `AUTOINCREMENT` garante que um número nunca volta a ser usado, mesmo
/// depois de a linha de maior número ser apagada. Os instantes são guardados
/// em milissegundos desde 1970-01-01 UTC.
const SCHEMA_V1: &str = "
CREATE TABLE sessions (
    id               INTEGER PRIMARY KEY AUTOINCREMENT,
    name             TEXT    NOT NULL,
    project_dir      TEXT    NOT NULL UNIQUE,
    created_at       INTEGER NOT NULL,
    last_activity_at INTEGER NOT NULL
);
CREATE TABLE chats (
    id               INTEGER PRIMARY KEY AUTOINCREMENT,
    session_id       INTEGER NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    name             TEXT    NOT NULL,
    work_dir         TEXT    NOT NULL,
    branch           TEXT,
    worktree         INTEGER NOT NULL DEFAULT 0,
    created_at       INTEGER NOT NULL,
    last_activity_at INTEGER NOT NULL
);
CREATE INDEX chats_by_session ON chats(session_id);
";

/// Perfis de agentes (esquema 2). Os campos de texto guardam o que o usuário
/// digitou; vazio significa "o padrão do CLI". As permissões são linhas
/// `chave=valor` do adaptador do provedor.
const SCHEMA_V2: &str = "
CREATE TABLE profiles (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    name         TEXT    NOT NULL,
    provider     TEXT    NOT NULL,
    icon         TEXT    NOT NULL DEFAULT '',
    executable   TEXT    NOT NULL DEFAULT '',
    model        TEXT    NOT NULL DEFAULT '',
    effort       TEXT    NOT NULL DEFAULT '',
    role         TEXT    NOT NULL DEFAULT '',
    instructions TEXT    NOT NULL DEFAULT '',
    permissions  TEXT    NOT NULL DEFAULT '',
    args         TEXT    NOT NULL DEFAULT '',
    env          TEXT    NOT NULL DEFAULT '',
    created_at   INTEGER NOT NULL,
    updated_at   INTEGER NOT NULL
);
CREATE UNIQUE INDEX profiles_name ON profiles (name COLLATE NOCASE);
";

/// Esquema 3: o chat sabe se o nome é automático (acompanha o título da
/// primeira aba) ou foi escolhido pelo usuário. Nos chats que já existiam,
/// só o nome padrão é automático: qualquer outro foi digitado por alguém.
const SCHEMA_V3: &str = "
ALTER TABLE chats ADD COLUMN auto_name INTEGER NOT NULL DEFAULT 0;
UPDATE chats SET auto_name = 1 WHERE name = 'Novo chat';
";

/// Esquema 4: um diretório pode ter mais de uma sessão. A coluna
/// `project_dir` nasceu `UNIQUE`, e o SQLite só tira uma restrição
/// reconstruindo a tabela: cria-se a nova, copiam-se as linhas, apaga-se a
/// antiga e a nova assume o nome. O contador de `AUTOINCREMENT` vai junto,
/// para que um número de sessão já usado continue sem voltar.
///
/// **Só pode rodar com `foreign_keys` desligado** (ver [`Store::prepare`]):
/// com ele ligado, `DROP TABLE sessions` apagaria os chats em cascata.
const SCHEMA_V4: &str = "
CREATE TABLE sessions_v4 (
    id               INTEGER PRIMARY KEY AUTOINCREMENT,
    name             TEXT    NOT NULL,
    project_dir      TEXT    NOT NULL,
    created_at       INTEGER NOT NULL,
    last_activity_at INTEGER NOT NULL
);
INSERT INTO sessions_v4 (id, name, project_dir, created_at, last_activity_at)
    SELECT id, name, project_dir, created_at, last_activity_at FROM sessions;
DELETE FROM sqlite_sequence WHERE name = 'sessions_v4';
INSERT INTO sqlite_sequence (name, seq)
    SELECT 'sessions_v4', seq FROM sqlite_sequence WHERE name = 'sessions';
DROP TABLE sessions;
ALTER TABLE sessions_v4 RENAME TO sessions;
CREATE INDEX sessions_by_dir ON sessions(project_dir);
";

/// Esquema 5: o que a persistência da Fase 8 acrescenta.
///
/// - `instances`: uma linha por execução de um agente em uma aba. `open` diz
///   se a aba continuava aberta (é o que volta ao reabrir o CLT); `owner`, o
///   processo do CLT que a mantém aberta agora. O perfil não é chave
///   estrangeira: ele pode ser removido, e a execução continua na história.
/// - `prompts`: o histórico de prompts de cada chat.
/// - `settings`: configurações mudadas de dentro do CLT (`/settings`).
/// - em `chats`: o rascunho do prompt e a aba que estava ativa.
///
/// As execuções e os prompts somem com o chat (`ON DELETE CASCADE`).
const SCHEMA_V5: &str = "
CREATE TABLE instances (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    chat_id       INTEGER NOT NULL REFERENCES chats(id) ON DELETE CASCADE,
    profile_id    INTEGER NOT NULL,
    profile_name  TEXT    NOT NULL,
    provider      TEXT    NOT NULL,
    icon          TEXT    NOT NULL DEFAULT '',
    label         TEXT    NOT NULL,
    position      INTEGER NOT NULL DEFAULT 0,
    mode          TEXT    NOT NULL,
    model_asked   TEXT,
    effort_asked  TEXT,
    session       TEXT,
    session_whole INTEGER NOT NULL DEFAULT 0,
    model_seen    TEXT,
    effort_seen   TEXT,
    tokens_in     INTEGER,
    tokens_out    INTEGER,
    cache_read    INTEGER,
    cache_write   INTEGER,
    reasoning     INTEGER,
    started_at    INTEGER NOT NULL,
    ended_at      INTEGER,
    exit_code     INTEGER,
    exit_signal   TEXT,
    open          INTEGER NOT NULL DEFAULT 1,
    owner         TEXT
);
CREATE INDEX instances_by_chat ON instances(chat_id, id);
CREATE TABLE prompts (
    id      INTEGER PRIMARY KEY AUTOINCREMENT,
    chat_id INTEGER NOT NULL REFERENCES chats(id) ON DELETE CASCADE,
    text    TEXT    NOT NULL,
    sent_at INTEGER NOT NULL
);
CREATE INDEX prompts_by_chat ON prompts(chat_id, id);
CREATE TABLE settings (
    key        TEXT    PRIMARY KEY,
    value      TEXT    NOT NULL,
    updated_at INTEGER NOT NULL
) WITHOUT ROWID;
ALTER TABLE chats ADD COLUMN draft TEXT NOT NULL DEFAULT '';
ALTER TABLE chats ADD COLUMN active_instance INTEGER;
";

const INSTANCE_COLUMNS: &str = "id, chat_id, profile_id, profile_name, provider, icon, label, mode, \
                                model_asked, effort_asked, session, session_whole, model_seen, \
                                effort_seen, tokens_in, tokens_out, cache_read, cache_write, \
                                reasoning, started_at, ended_at, exit_code, exit_signal, open, owner";

const PROFILE_COLUMNS: &str = "id, name, provider, icon, executable, model, effort, role, \
                               instructions, permissions, args, env, interface";

/// Esquema 6: o perfil diz como o agente aparece — no terminal do CLI ou no
/// chat do CLT. Os perfis que já existiam continuam no terminal.
const SCHEMA_V6: &str = "
ALTER TABLE profiles ADD COLUMN interface TEXT NOT NULL DEFAULT 'terminal';
";

/// Esquema 7: o chat do CLT passa a ser o padrão — os perfis que existiam
/// passam para ele; o terminal fica para quem o escolher depois
/// ([ADR-119](../../docs/DECISIONS.md#adr-119)).
const SCHEMA_V7: &str = "
UPDATE profiles SET interface = 'chat';
";

/// Esquema 8: a conversa de uma aba de chat, como o CLT a mostrou, para
/// voltar à tela ao reabrir ([ADR-127](../../docs/DECISIONS.md#adr-127)).
/// Ter uma linha aqui é o que diz que a execução é de uma aba de chat. A
/// conversa some com a execução (`ON DELETE CASCADE`).
const SCHEMA_V8: &str = "
CREATE TABLE talks (
    instance_id INTEGER PRIMARY KEY REFERENCES instances(id) ON DELETE CASCADE,
    entries     TEXT    NOT NULL,
    updated_at  INTEGER NOT NULL
);
";

/// Esquema 9: as roles — nome e instruções, sem modelo
/// ([ADR-131](../../docs/DECISIONS.md#adr-131)). Numa que vem com o CLT
/// (`builtin`), `instructions` nulo quer dizer "o texto que vem com ele".
const SCHEMA_V9: &str = "
CREATE TABLE roles (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    name         TEXT    NOT NULL,
    instructions TEXT,
    builtin      TEXT,
    created_at   INTEGER NOT NULL,
    updated_at   INTEGER NOT NULL
);
";

/// Esquema 10: o modo de trabalho que o usuário escolheu na conversa, para
/// ela voltar nele ([ADR-134](../../docs/DECISIONS.md#adr-134)). Nulo: ele
/// não escolheu nenhum.
const SCHEMA_V10: &str = "ALTER TABLE talks ADD COLUMN mode TEXT;";

/// Tempo de espera por outra instância do CLT que esteja gravando.
const BUSY_TIMEOUT: Duration = Duration::from_secs(2);
/// Intervalo entre tentativas quando o SQLite não espera por conta própria.
const BUSY_RETRY: Duration = Duration::from_millis(10);

/// O banco está em uso por outra conexão?
fn is_busy(error: &rusqlite::Error) -> bool {
    matches!(
        error.sqlite_error_code(),
        Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
    )
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    Sqlite(#[from] rusqlite::Error),
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    NewerSchema {
        found: i32,
    },
    DuplicateSession(String),
    UnsafeMigration(&'static str),
    InvalidPath(PathBuf),
    InvalidId(i64),
    /// O registro a alterar não está mais no banco — outra instância do CLT
    /// pode tê-lo removido.
    Missing(&'static str),
    DuplicateProfile(String),
    DuplicateRole(String),
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let text = match self {
            Self::Sqlite(error) => crate::trf!(
                "CLT database failure: {error}",
                "falha no banco de dados do CLT: {error}"
            ),
            Self::Io { path, source } => crate::trf!(
                "could not prepare {}: {source}",
                "não foi possível preparar {}: {source}",
                path.display()
            ),
            Self::NewerSchema { found } => crate::trf!(
                "the database is from a newer CLT version \
                 (schema {found}; this version knows up to {SCHEMA_VERSION})",
                "o banco de dados é de uma versão mais nova do CLT \
                 (esquema {found}; esta versão conhece até o {SCHEMA_VERSION})"
            ),
            Self::DuplicateSession(name) => crate::trf!(
                "session \"{name}\" already exists in this directory: choose another name",
                "já existe a sessão \"{name}\" neste diretório: escolha outro nome"
            ),
            Self::UnsafeMigration(why) => crate::trf!(
                "the database migration was stopped to avoid losing data: {why}",
                "a migração do banco de dados foi interrompida para não perder dados: {why}"
            ),
            Self::InvalidPath(path) => crate::trf!(
                "the path is not valid UTF-8 text: {}",
                "o caminho não é texto UTF-8 válido: {}",
                path.display()
            ),
            Self::InvalidId(id) => crate::trf!(
                "the database holds an out-of-range identifier: {id}",
                "o banco de dados contém um identificador fora do intervalo: {id}"
            ),
            Self::Missing(what) => {
                // O valor guardado é o texto em português.
                let what = match *what {
                    "o perfil" => crate::tr!("the profile", "o perfil"),
                    "a sessão" => crate::tr!("the session", "a sessão"),
                    "o chat" => crate::tr!("the chat", "o chat"),
                    "a role" => crate::tr!("the role", "a role"),
                    other => other,
                };
                crate::trf!(
                    "{what} no longer exists in the database",
                    "{what} não existe mais no banco de dados"
                )
            }
            Self::DuplicateProfile(name) => crate::trf!(
                "a profile named \"{name}\" already exists",
                "já existe um perfil chamado \"{name}\""
            ),
            Self::DuplicateRole(name) => crate::trf!(
                "a role named \"{name}\" already exists",
                "já existe uma role chamada \"{name}\""
            ),
        };
        f.write_str(&text)
    }
}

/// Dados de um chat a criar. O número é atribuído pelo banco.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewChat {
    pub session: SessionId,
    pub name: String,
    /// O nome não foi escolhido pelo usuário (ver [`Chat::auto_name`]).
    pub auto_name: bool,
    pub work_dir: PathBuf,
    pub branch: Option<String>,
    pub worktree: bool,
}

/// O banco de dados do CLT.
pub struct Store {
    conn: Connection,
}

impl Store {
    /// Abre (ou cria) o banco em `path`, criando o diretório se preciso.
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|source| StoreError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        let is_new = !path.exists();
        let conn = Connection::open(path)?;
        if is_new {
            // Nomes de chats e caminhos de projetos dizem respeito só ao
            // dono: o arquivo nasce sem leitura para outros usuários (os
            // arquivos auxiliares do SQLite herdam a mesma permissão).
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).map_err(
                |source| StoreError::Io {
                    path: path.to_path_buf(),
                    source,
                },
            )?;
        }
        // A espera por outra instância vem antes de tudo: a troca para WAL
        // já precisa do banco só para si, e duas instâncias abrindo ao mesmo
        // tempo falhariam com "database is locked" em vez de esperar.
        conn.busy_timeout(BUSY_TIMEOUT)?;
        // WAL deixa duas instâncias do CLT lerem enquanto uma grava. O modo é
        // devolvido como uma linha de resultado, por isso `query_row`.
        //
        // Na primeira troca o SQLite precisa do banco só para si, e, quando
        // duas conexões pedem isso ao mesmo tempo, ele devolve "ocupado" na
        // hora, sem esperar (esperar seria um impasse). A espera é feita
        // aqui, pelo mesmo prazo.
        let deadline = Instant::now() + BUSY_TIMEOUT;
        loop {
            match conn.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(())) {
                Err(error) if is_busy(&error) && Instant::now() < deadline => {
                    std::thread::sleep(BUSY_RETRY);
                }
                other => break other?,
            }
        }
        Self::prepare(conn)
    }

    /// Banco temporário, que some com o processo. Usado nos testes.
    pub fn open_in_memory() -> Result<Self, StoreError> {
        Self::prepare(Connection::open_in_memory()?)
    }

    fn prepare(mut conn: Connection) -> Result<Self, StoreError> {
        conn.busy_timeout(BUSY_TIMEOUT)?;
        let found: i32 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if found > SCHEMA_VERSION {
            return Err(StoreError::NewerSchema { found });
        }
        if found < SCHEMA_VERSION {
            // A migração roda com as chaves estrangeiras desligadas: o
            // esquema 4 reconstrói a tabela de sessões, e apagar a antiga
            // com elas ligadas levaria os chats em cascata. O SQLite só
            // aceita essa troca fora de uma transação, por isso ela vem
            // antes; elas voltam a valer logo depois (abaixo).
            conn.pragma_update(None, "foreign_keys", false)?;
            // Duas instâncias do CLT podem abrir juntas um banco antigo. A
            // migração inteira roda em uma transação que reserva a escrita
            // desde o começo, e a versão é lida de novo dentro dela: a
            // segunda instância espera e encontra o banco já migrado.
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let found: i32 = tx.pragma_query_value(None, "user_version", |row| row.get(0))?;
            if found > SCHEMA_VERSION {
                return Err(StoreError::NewerSchema { found });
            }
            if found < 1 {
                tx.execute_batch(SCHEMA_V1)?;
            }
            if found < 2 {
                // Um perfil padrão por provedor — o CLI como ele vem — para
                // que abrir um agente continue a um passo de distância. Eles
                // só são criados aqui: se o usuário os remover, não voltam.
                let now = Timestamp::now();
                tx.execute_batch(SCHEMA_V2)?;
                for provider in Provider::ALL {
                    insert_profile(&tx, &ProfileSettings::default_for(provider), now)?;
                }
            }
            if found < 3 {
                tx.execute_batch(SCHEMA_V3)?;
            }
            if found < 4 {
                // Conferido, e não suposto: se as chaves estrangeiras
                // estiverem ligadas, nada é reconstruído.
                let enforced: i32 =
                    tx.pragma_query_value(None, "foreign_keys", |row| row.get(0))?;
                if enforced != 0 {
                    return Err(StoreError::UnsafeMigration(crate::tr!(
                        "foreign keys are still enabled",
                        "as chaves estrangeiras continuam ligadas"
                    )));
                }
                let chats_before: i64 =
                    tx.query_row("SELECT count(*) FROM chats", [], |row| row.get(0))?;
                tx.execute_batch(SCHEMA_V4)?;
                // Nenhum chat pode ter ficado sem sessão, nem sumido.
                let orphans = tx
                    .prepare("PRAGMA foreign_key_check")?
                    .query([])?
                    .next()?
                    .is_some();
                let chats_after: i64 =
                    tx.query_row("SELECT count(*) FROM chats", [], |row| row.get(0))?;
                if orphans || chats_after != chats_before {
                    return Err(StoreError::UnsafeMigration(crate::tr!(
                        "the chats did not stay as they were",
                        "os chats não ficaram como estavam"
                    )));
                }
            }
            if found < 5 {
                tx.execute_batch(SCHEMA_V5)?;
            }
            if found < 6 {
                tx.execute_batch(SCHEMA_V6)?;
            }
            if found < 7 {
                tx.execute_batch(SCHEMA_V7)?;
            }
            if found < 8 {
                tx.execute_batch(SCHEMA_V8)?;
            }
            if found < 9 {
                // Como os perfis: criadas aqui e só aqui. Uma que o usuário
                // remova não volta.
                let now = Timestamp::now();
                tx.execute_batch(SCHEMA_V9)?;
                for builtin in BUILTIN {
                    tx.execute(
                        "INSERT INTO roles (name, builtin, created_at, updated_at)
                         VALUES (?1, ?2, ?3, ?3)",
                        params![builtin.name, builtin.key, now.0],
                    )?;
                }
            }
            if found < 10 {
                tx.execute_batch(SCHEMA_V10)?;
            }
            if found < SCHEMA_VERSION {
                tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
            }
            tx.commit()?;
        }
        conn.pragma_update(None, "foreign_keys", true)?;
        let enforced: i32 = conn.pragma_query_value(None, "foreign_keys", |row| row.get(0))?;
        if enforced != 1 {
            return Err(StoreError::UnsafeMigration(crate::tr!(
                "foreign keys could not be enabled",
                "as chaves estrangeiras não puderam ser ligadas"
            )));
        }
        Ok(Self { conn })
    }

    /// O modo de sincronização em uso (`PRAGMA synchronous`), pelo nome.
    pub fn synchronous(&self) -> Result<&'static str, StoreError> {
        let mode: i64 = self
            .conn
            .pragma_query_value(None, "synchronous", |row| row.get(0))?;
        Ok(match mode {
            0 => "OFF",
            1 => "NORMAL",
            2 => "FULL",
            3 => "EXTRA",
            _ => crate::tr!("unknown", "desconhecido"),
        })
    }

    /// Todos os perfis, do mais antigo para o mais novo. Linhas que não
    /// puderam ser lidas ficam de fora (ver [`Self::load_profiles`]).
    pub fn profiles(&self) -> Result<Vec<Profile>, StoreError> {
        self.load_profiles().map(|(profiles, _)| profiles)
    }

    /// Os perfis e, à parte, o motivo de cada linha deixada de fora.
    ///
    /// Uma linha que esta versão não entende — provedor desconhecido, tipo
    /// de coluna errado, valores que a validação recusa — não derruba a
    /// lista nem é apagada: pode ter sido escrita por uma versão mais nova,
    /// ou alterada por fora. Ela também não é usada: o que vai para a linha
    /// de comando de um agente passa sempre pela mesma validação do
    /// formulário.
    pub fn load_profiles(&self) -> Result<(Vec<Profile>, Vec<String>), StoreError> {
        let mut statement = self.conn.prepare(&format!(
            "SELECT {PROFILE_COLUMNS} FROM profiles ORDER BY id"
        ))?;
        let rows = statement.query_map([], |row| Ok(profile_from_row(row)))?;
        let (mut profiles, mut skipped) = (Vec::new(), Vec::new());
        for row in rows {
            match row? {
                Ok(profile) => profiles.push(profile),
                Err(reason) => {
                    tracing::warn!(%reason, "perfil gravado ignorado");
                    skipped.push(reason);
                }
            }
        }
        Ok((profiles, skipped))
    }

    /// Guarda um perfil novo. Os nomes são únicos, sem diferenciar
    /// maiúsculas de minúsculas.
    pub fn create_profile(
        &mut self,
        settings: &ProfileSettings,
        now: Timestamp,
    ) -> Result<Profile, StoreError> {
        // A conferência do nome e a gravação valem como uma coisa só, mesmo
        // com outra instância do CLT gravando.
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        ensure_free_name(&tx, &settings.name, None)?;
        let id = insert_profile(&tx, settings, now)?;
        // À parte: `insert_profile` também roda na migração do esquema 2,
        // quando esta coluna ainda não existe.
        tx.execute(
            "UPDATE profiles SET interface = ?2 WHERE id = ?1",
            params![id, settings.interface.key()],
        )?;
        tx.commit()?;
        Ok(Profile {
            id: ProfileId(id_from(id)?),
            settings: settings.clone(),
        })
    }

    /// Substitui as configurações de um perfil.
    pub fn update_profile(
        &mut self,
        id: ProfileId,
        settings: &ProfileSettings,
        now: Timestamp,
    ) -> Result<(), StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        ensure_free_name(&tx, &settings.name, Some(id))?;
        let changed = tx.execute(
            "UPDATE profiles SET name = ?2, provider = ?3, icon = ?4, executable = ?5,
                    model = ?6, effort = ?7, role = ?8, instructions = ?9,
                    permissions = ?10, args = ?11, env = ?12, updated_at = ?13,
                    interface = ?14
             WHERE id = ?1",
            params![
                id.0,
                settings.name,
                settings.provider.key(),
                settings.icon,
                settings.executable,
                settings.model,
                settings.effort,
                settings.role,
                settings.instructions,
                settings.permissions_text(),
                settings.args,
                settings.env,
                now.0,
                settings.interface.key(),
            ],
        )?;
        if changed == 0 {
            return Err(StoreError::Missing("o perfil"));
        }
        tx.commit()?;
        Ok(())
    }

    /// Remove um perfil. Nada é apagado nos CLIs.
    pub fn delete_profile(&mut self, id: ProfileId) -> Result<(), StoreError> {
        self.conn
            .execute("DELETE FROM profiles WHERE id = ?1", params![id.0])?;
        Ok(())
    }

    /// As roles, da mais antiga para a mais nova, e o motivo de cada linha
    /// deixada de fora (como em [`Self::load_profiles`]).
    pub fn load_roles(&self) -> Result<(Vec<Role>, Vec<String>), StoreError> {
        let mut statement = self
            .conn
            .prepare("SELECT id, name, instructions, builtin FROM roles ORDER BY id")?;
        let rows = statement.query_map([], |row| Ok(role_from_row(row)))?;
        let (mut roles, mut skipped) = (Vec::new(), Vec::new());
        for row in rows {
            match row? {
                Ok(role) => roles.push(role),
                Err(reason) => {
                    tracing::warn!(%reason, "role gravada ignorada");
                    skipped.push(reason);
                }
            }
        }
        Ok((roles, skipped))
    }

    /// Guarda uma role nova. Os nomes são únicos, sem diferenciar maiúsculas.
    pub fn create_role(
        &mut self,
        settings: &RoleSettings,
        now: Timestamp,
    ) -> Result<Role, StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        ensure_free_role_name(&tx, &settings.name, None)?;
        tx.execute(
            "INSERT INTO roles (name, instructions, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?3)",
            params![settings.name, settings.own.as_deref().unwrap_or(""), now.0],
        )?;
        let id = id_from(tx.last_insert_rowid())?;
        tx.commit()?;
        Ok(Role {
            id: RoleId(id),
            name: settings.name.clone(),
            own: Some(settings.own.clone().unwrap_or_default()),
            builtin: None,
        })
    }

    /// Muda uma role. Os perfis a citam pelo nome: com um nome novo, os que
    /// a usavam passam a citá-lo, na mesma transação.
    pub fn update_role(
        &mut self,
        id: RoleId,
        settings: &RoleSettings,
        now: Timestamp,
    ) -> Result<(), StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        ensure_free_role_name(&tx, &settings.name, Some(id))?;
        let before: String = tx
            .query_row(
                "SELECT name FROM roles WHERE id = ?1",
                params![id.0],
                |row| row.get(0),
            )
            .optional()?
            .ok_or(StoreError::Missing("a role"))?;
        tx.execute(
            "UPDATE roles SET name = ?2, instructions = ?3, updated_at = ?4 WHERE id = ?1",
            params![id.0, settings.name, settings.own, now.0],
        )?;
        if before != settings.name {
            let users: Vec<i64> = tx
                .prepare("SELECT id, role FROM profiles")?
                .query_map([], |row| Ok((row.get(0)?, row.get::<_, String>(1)?)))?
                .collect::<Result<Vec<(i64, String)>, _>>()?
                .into_iter()
                .filter(|(_, role)| same_name(role, &before))
                .map(|(profile, _)| profile)
                .collect();
            for profile in users {
                tx.execute(
                    "UPDATE profiles SET role = ?2, updated_at = ?3 WHERE id = ?1",
                    params![profile, settings.name, now.0],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Remove uma role. Os perfis que a citam ficam só com o nome.
    pub fn delete_role(&mut self, id: RoleId) -> Result<(), StoreError> {
        self.conn
            .execute("DELETE FROM roles WHERE id = ?1", params![id.0])?;
        Ok(())
    }

    /// Todas as sessões, da mais antiga para a mais nova.
    pub fn sessions(&self) -> Result<Vec<Session>, StoreError> {
        let mut statement = self.conn.prepare(
            "SELECT id, name, project_dir, created_at, last_activity_at
             FROM sessions ORDER BY id",
        )?;
        let rows = statement.query_map([], session_from_row)?;
        rows.map(|row| row?).collect()
    }

    /// Todos os chats, em ordem de número.
    pub fn chats(&self) -> Result<Vec<Chat>, StoreError> {
        let mut statement = self.conn.prepare(
            "SELECT id, session_id, name, work_dir, branch, worktree,
                    created_at, last_activity_at, auto_name
             FROM chats ORDER BY id",
        )?;
        let rows = statement.query_map([], chat_from_row)?;
        rows.map(|row| row?).collect()
    }

    /// Sessões de um diretório (em forma canônica), da mais antiga para a
    /// mais nova.
    pub fn sessions_in_dir(&self, project_dir: &Path) -> Result<Vec<Session>, StoreError> {
        let dir = path_text(project_dir)?;
        let mut statement = self.conn.prepare(
            "SELECT id, name, project_dir, created_at, last_activity_at
             FROM sessions WHERE project_dir = ?1 ORDER BY id",
        )?;
        let rows = statement.query_map(params![dir], session_from_row)?;
        rows.map(|row| row?).collect()
    }

    /// Cria uma sessão. Um diretório pode ter várias, desde que os nomes
    /// sejam diferentes: a recusa pega quem cria a mesma sessão duas vezes
    /// sem querer (renomear depois não passa por ela).
    pub fn create_session(
        &mut self,
        name: &str,
        project_dir: &Path,
        now: Timestamp,
    ) -> Result<Session, StoreError> {
        if self
            .sessions_in_dir(project_dir)?
            .iter()
            .any(|existing| existing.name == name)
        {
            return Err(StoreError::DuplicateSession(name.to_string()));
        }
        self.conn.execute(
            "INSERT INTO sessions (name, project_dir, created_at, last_activity_at)
             VALUES (?1, ?2, ?3, ?3)",
            params![name, path_text(project_dir)?, now.0],
        )?;
        Ok(Session {
            id: SessionId(id_from(self.conn.last_insert_rowid())?),
            name: name.to_string(),
            project_dir: project_dir.to_path_buf(),
            created_at: now,
            last_activity_at: now,
        })
    }

    /// Cria um chat e devolve-o com o número atribuído. Criar um chat conta
    /// como atividade na sessão.
    pub fn create_chat(&mut self, new: &NewChat, now: Timestamp) -> Result<Chat, StoreError> {
        let work_dir = path_text(&new.work_dir)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO chats (session_id, name, work_dir, branch, worktree,
                                created_at, last_activity_at, auto_name)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6, ?7)",
            params![
                new.session.0,
                new.name,
                work_dir,
                new.branch,
                new.worktree,
                now.0,
                new.auto_name
            ],
        )?;
        let id = tx.last_insert_rowid();
        tx.execute(
            "UPDATE sessions SET last_activity_at = ?2 WHERE id = ?1",
            params![new.session.0, now.0],
        )?;
        tx.commit()?;
        Ok(Chat {
            id: ChatId(id_from(id)?),
            session: new.session,
            name: new.name.clone(),
            auto_name: new.auto_name,
            work_dir: new.work_dir.clone(),
            branch: new.branch.clone(),
            worktree: new.worktree,
            created_at: now,
            last_activity_at: now,
        })
    }

    pub fn rename_session(&mut self, id: SessionId, name: &str) -> Result<(), StoreError> {
        let changed = self.conn.execute(
            "UPDATE sessions SET name = ?2 WHERE id = ?1",
            params![id.0, name],
        )?;
        if changed == 0 {
            return Err(StoreError::Missing("a sessão"));
        }
        Ok(())
    }

    /// Troca o nome de um chat. `auto_name` diz se o nome continua
    /// automático (veio do título de uma aba) ou foi escolhido pelo usuário.
    pub fn rename_chat(
        &mut self,
        id: ChatId,
        name: &str,
        auto_name: bool,
    ) -> Result<(), StoreError> {
        let changed = self.conn.execute(
            "UPDATE chats SET name = ?2, auto_name = ?3 WHERE id = ?1",
            params![id.0, name, auto_name],
        )?;
        if changed == 0 {
            return Err(StoreError::Missing("o chat"));
        }
        Ok(())
    }

    /// Grava o nome que a primeira aba deu ao chat — só se o nome do chat
    /// ainda for automático no banco. Com duas instâncias do CLT abertas, a
    /// outra pode ter gravado um nome escolhido pelo usuário, e um título
    /// não passa por cima dele: nesse caso nada é gravado, e o nome escolhido
    /// é devolvido. Um chat que não existe mais também não é gravado.
    pub fn save_auto_name(&mut self, id: ChatId, name: &str) -> Result<Option<String>, StoreError> {
        let changed = self.conn.execute(
            "UPDATE chats SET name = ?2 WHERE id = ?1 AND auto_name = 1",
            params![id.0, name],
        )?;
        if changed > 0 {
            return Ok(None);
        }
        let chosen = self
            .conn
            .query_row(
                "SELECT name FROM chats WHERE id = ?1 AND auto_name = 0",
                params![id.0],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        Ok(chosen)
    }

    /// Remove o registro de um chat. Não toca em arquivos, branches nem
    /// worktrees.
    pub fn delete_chat(&mut self, id: ChatId) -> Result<(), StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute("DELETE FROM chats WHERE id = ?1", params![id.0])?;
        tx.execute(
            "DELETE FROM settings WHERE key = ?1",
            params![format!("flow:{}", id.0)],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Remove o registro de uma sessão e dos chats dela, de uma vez. Não toca
    /// em nenhum arquivo do projeto.
    pub fn delete_session(&mut self, id: SessionId) -> Result<(), StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "DELETE FROM settings WHERE key IN
             (SELECT 'flow:' || id FROM chats WHERE session_id = ?1)",
            params![id.0],
        )?;
        tx.execute("DELETE FROM chats WHERE session_id = ?1", params![id.0])?;
        tx.execute("DELETE FROM sessions WHERE id = ?1", params![id.0])?;
        tx.execute(
            "DELETE FROM settings WHERE key = ?1",
            params![format!("team:{}", id.0)],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Registra atividade em um chat e na sessão dele.
    pub fn touch_chat(&mut self, id: ChatId, now: Timestamp) -> Result<(), StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "UPDATE chats SET last_activity_at = ?2 WHERE id = ?1",
            params![id.0, now.0],
        )?;
        tx.execute(
            "UPDATE sessions SET last_activity_at = ?2
             WHERE id = (SELECT session_id FROM chats WHERE id = ?1)",
            params![id.0, now.0],
        )?;
        tx.commit()?;
        Ok(())
    }
}

/// O que gravar quando o CLT termina, de uma vez só.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExitState {
    /// O que cada execução informou por último; `true` se o processo ainda
    /// estava em execução (ela termina com o CLT).
    pub instances: Vec<(InstanceId, Seen, bool)>,
    /// A ordem das abas guardadas de cada chat e a que estava ativa.
    pub tabs: Vec<(ChatId, Vec<InstanceId>, Option<InstanceId>)>,
    /// O rascunho dos chats em que ele mudou (vazio apaga o que estava
    /// guardado). Um chat que não está aqui fica com o que tinha.
    pub drafts: Vec<(ChatId, String)>,
    /// Este CLT: as abas que eram dele (em execução, encerradas ou
    /// guardadas) deixam de ser de alguém.
    pub owner: Option<Owner>,
}

/// O que voltou de [`Store::claim_instances`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Claimed {
    /// As execuções que passam a ser deste CLT, por chat e na ordem das abas.
    pub records: Vec<InstanceRecord>,
    /// Quantas ficaram com outro CLT aberto, que as tem na tela.
    pub elsewhere: usize,
    /// O motivo de cada linha deixada de fora por não ser entendida.
    pub skipped: Vec<String>,
}

impl Store {
    // -- execuções de agentes ---------------------------------------------------

    /// Registra uma execução que acaba de começar, como a última aba do
    /// chat. `owner` é o processo do CLT que a abriu.
    pub fn create_instance(
        &mut self,
        new: &NewInstance,
        owner: Option<Owner>,
    ) -> Result<InstanceId, StoreError> {
        // A posição é lida antes de gravar: a trava de escrita vem primeiro,
        // ou outra instância gravando no meio faria esta falhar sem esperar.
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let id = insert_instance(&tx, new, owner)?;
        tx.commit()?;
        Ok(id)
    }

    /// A conversa da execução `old` foi retomada na mesma aba: `old` fica só
    /// na história e `new` toma o lugar dela — as duas coisas ou nenhuma. Se
    /// falhar, `old` continua guardada e volta na próxima abertura.
    pub fn reopen_instance(
        &mut self,
        old: InstanceId,
        new: &NewInstance,
        owner: Option<Owner>,
        at: Timestamp,
    ) -> Result<InstanceId, StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        close(&tx, old, at)?;
        let id = insert_instance(&tx, new, owner)?;
        tx.commit()?;
        Ok(id)
    }

    /// Guarda o que o CLI informou de uma execução.
    pub fn update_instance(&mut self, id: InstanceId, seen: &Seen) -> Result<(), StoreError> {
        save_seen(&self.conn, id, seen)
    }

    /// Registra o fim do processo de uma execução. O primeiro fim registrado
    /// é o que vale: fechar o CLT depois não troca o código de saída de um
    /// processo que já tinha terminado.
    pub fn end_instance(
        &mut self,
        id: InstanceId,
        at: Timestamp,
        ending: &Ending,
    ) -> Result<(), StoreError> {
        save_ending(&self.conn, id, at, ending)
    }

    /// A aba da execução foi fechada: ela deixa de voltar ao reabrir o CLT
    /// e fica só na história do chat.
    pub fn close_instance(&mut self, id: InstanceId, at: Timestamp) -> Result<(), StoreError> {
        close(&self.conn, id, at)
    }

    /// Guarda a conversa da aba de chat da execução `id`, e o modo escolhido
    /// nela, no lugar da que houver. Com `from`, a conversa era a da execução `from` (retomada na
    /// mesma aba): a cópia antiga é apagada na mesma gravação.
    pub fn save_talk(
        &mut self,
        id: InstanceId,
        entries: &str,
        mode: Option<&str>,
        from: Option<InstanceId>,
        at: Timestamp,
    ) -> Result<(), StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(old) = from.filter(|old| *old != id) {
            tx.execute("DELETE FROM talks WHERE instance_id = ?1", params![old.0])?;
        }
        tx.execute(
            "INSERT INTO talks (instance_id, entries, updated_at, mode) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(instance_id) DO UPDATE SET entries = ?2, updated_at = ?3, mode = ?4",
            params![id.0, entries, at.0, mode],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Apaga a conversa guardada da execução `id` (a aba foi fechada).
    pub fn drop_talk(&mut self, id: InstanceId) -> Result<(), StoreError> {
        self.conn
            .execute("DELETE FROM talks WHERE instance_id = ?1", params![id.0])?;
        Ok(())
    }

    /// A conversa guardada da execução `id` e o modo escolhido nela. `None`:
    /// ela não é de uma aba de chat.
    pub fn talk(&self, id: InstanceId) -> Result<Option<(String, Option<String>)>, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT entries, mode FROM talks WHERE instance_id = ?1",
                params![id.0],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?)
    }

    /// A aba da execução continua guardada (ninguém a fechou nem retomou)?
    pub fn instance_open(&self, id: InstanceId) -> Result<bool, StoreError> {
        let open: Option<bool> = self
            .conn
            .query_row(
                "SELECT open FROM instances WHERE id = ?1",
                params![id.0],
                |row| row.get(0),
            )
            .optional()?;
        Ok(open.unwrap_or(false))
    }

    /// Guarda a ordem das abas de um chat e qual delas estava ativa.
    pub fn arrange_instances(
        &mut self,
        chat: ChatId,
        order: &[InstanceId],
        active: Option<InstanceId>,
    ) -> Result<(), StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        save_arrangement(&tx, chat, order, active)?;
        tx.commit()?;
        Ok(())
    }

    /// As execuções cujas abas continuavam abertas, por chat e na ordem das
    /// abas, e o motivo de cada linha deixada de fora (como nos perfis: uma
    /// linha que esta versão não entende não é usada nem apagada).
    pub fn open_instances(&self) -> Result<(Vec<InstanceRecord>, Vec<String>), StoreError> {
        let mut statement = self.conn.prepare(&format!(
            "SELECT {INSTANCE_COLUMNS} FROM instances WHERE open = 1
             ORDER BY chat_id, position, id"
        ))?;
        let rows = statement.query_map([], |row| Ok(instance_from_row(row)))?;
        let (mut records, mut skipped) = (Vec::new(), Vec::new());
        for row in rows {
            match row? {
                Ok(record) => records.push(record),
                Err(reason) => {
                    tracing::warn!(%reason, "execução guardada ignorada");
                    skipped.push(reason);
                }
            }
        }
        Ok((records, skipped))
    }

    /// Toma para o CLT `me` as abas guardadas que não são de outro CLT
    /// aberto, e as devolve. Uma aba — em execução, encerrada ou guardada —
    /// é do CLT que a tem na tela: o que `alive` diz estar vivo fica com
    /// ela. Uma execução sem fim registrado cujo dono não vive mais foi
    /// interrompida: fica marcada assim ([`Ending::Lost`]), sem uma hora de
    /// término inventada.
    ///
    /// Tudo em uma transação que começa pela trava de escrita: dois CLTs
    /// abertos ao mesmo tempo não ficam com a mesma aba.
    pub fn claim_instances(
        &mut self,
        me: Option<Owner>,
        now: Timestamp,
        alive: &dyn Fn(Owner) -> bool,
    ) -> Result<Claimed, StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut claimed = Claimed::default();
        let mut open = Vec::new();
        {
            let mut statement = tx.prepare(&format!(
                "SELECT {INSTANCE_COLUMNS} FROM instances WHERE open = 1
                 ORDER BY chat_id, position, id"
            ))?;
            let rows = statement.query_map([], |row| Ok(instance_from_row(row)))?;
            for row in rows {
                match row? {
                    Ok(record) => open.push(record),
                    Err(reason) => {
                        tracing::warn!(%reason, "execução guardada ignorada");
                        claimed.skipped.push(reason);
                    }
                }
            }
        }
        {
            // Uma instrução preparada para todas: são muitas linhas iguais.
            let mut take = tx.prepare("UPDATE instances SET owner = ?2 WHERE id = ?1")?;
            let mine = me.map(Owner::to_text);
            for mut record in open {
                if record
                    .owner
                    .is_some_and(|owner| Some(owner) != me && alive(owner))
                {
                    claimed.elsewhere += 1;
                    continue;
                }
                if record.ended_at.is_none() {
                    save_ending(&tx, record.id, now, &Ending::Lost)?;
                    record.ended_at = Some(now);
                    record.ending = Some(Ending::Lost);
                }
                if record.owner != me {
                    take.execute(params![record.id.0, mine])?;
                    record.owner = me;
                }
                claimed.records.push(record);
            }
        }
        tx.commit()?;
        Ok(claimed)
    }

    /// A aba que estava ativa em cada chat, quando isso foi guardado.
    pub fn active_instances(&self) -> Result<Vec<(ChatId, InstanceId)>, StoreError> {
        let mut statement = self
            .conn
            .prepare("SELECT id, active_instance FROM chats WHERE active_instance IS NOT NULL")?;
        let mut rows = statement.query([])?;
        let mut found = Vec::new();
        while let Some(row) = rows.next()? {
            // Um valor que não é um número, ou fora do intervalo, não é a
            // aba de ninguém: a linha é deixada de lado, não o resto.
            let (Ok(chat), Ok(instance)) = (row.get::<_, i64>(0), row.get::<_, i64>(1)) else {
                continue;
            };
            if let (Ok(chat), Ok(instance)) = (id_from(chat), id_from(instance)) {
                found.push((ChatId(chat), InstanceId(instance)));
            }
        }
        Ok(found)
    }

    /// As execuções mais recentes de um chat que já terminaram, da mais
    /// nova para a mais antiga, com a aba aberta ou não. É a história de
    /// uso do chat. O limite vale depois do filtro: quem pede 20 recebe 20
    /// terminadas, se houver.
    pub fn instance_history(
        &self,
        chat: ChatId,
        limit: usize,
    ) -> Result<Vec<InstanceRecord>, StoreError> {
        let mut statement = self.conn.prepare(&format!(
            "SELECT {INSTANCE_COLUMNS} FROM instances
             WHERE chat_id = ?1 AND ended_at IS NOT NULL
             ORDER BY id DESC LIMIT ?2"
        ))?;
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let rows = statement.query_map(params![chat.0, limit], |row| Ok(instance_from_row(row)))?;
        let mut records = Vec::new();
        for row in rows {
            if let Ok(record) = row? {
                records.push(record);
            }
        }
        Ok(records)
    }

    /// Quantas execuções o chat tem guardadas.
    pub fn instance_count(&self, chat: ChatId) -> Result<usize, StoreError> {
        let count: i64 = self.conn.query_row(
            "SELECT count(*) FROM instances WHERE chat_id = ?1",
            params![chat.0],
            |row| row.get(0),
        )?;
        Ok(usize::try_from(count).unwrap_or(0))
    }

    // -- histórico de prompts e rascunhos -----------------------------------------

    /// Os últimos `limit` prompts de um chat, do mais antigo para o mais
    /// recente.
    pub fn prompts(&self, chat: ChatId, limit: usize) -> Result<Vec<String>, StoreError> {
        let mut statement = self.conn.prepare(
            "SELECT text FROM (SELECT id, text FROM prompts WHERE chat_id = ?1
                               ORDER BY id DESC LIMIT ?2)
             ORDER BY id",
        )?;
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let rows = statement.query_map(params![chat.0, limit], |row| row.get::<_, String>(0))?;
        rows.map(|row| Ok(row?)).collect()
    }

    /// O primeiro prompt guardado do chat — o "prompt inicial" dele. Uma
    /// linha de comando (`/usage`, ou `//comando` para o agente) não conta:
    /// vale o primeiro texto escrito para o agente. Ele fica mesmo depois
    /// de o histórico ser aparado. É o primeiro **guardado**: um prompt que
    /// não foi para o disco (formato de credencial, histórico desligado)
    /// não tem como ser este.
    pub fn first_prompt(&self, chat: ChatId) -> Result<Option<String>, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT text FROM prompts WHERE chat_id = ?1 AND text NOT LIKE '/%'
                 ORDER BY id LIMIT 1",
                params![chat.0],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// Guarda um prompt enviado e mantém só os `keep` mais recentes do chat
    /// — e o primeiro de todos, que é o prompt inicial dele.
    pub fn add_prompt(
        &mut self,
        chat: ChatId,
        text: &str,
        at: Timestamp,
        keep: usize,
    ) -> Result<(), StoreError> {
        let keep = i64::try_from(keep).unwrap_or(i64::MAX);
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO prompts (chat_id, text, sent_at) VALUES (?1, ?2, ?3)",
            params![chat.0, text, at.0],
        )?;
        tx.execute(
            "DELETE FROM prompts WHERE chat_id = ?1
                AND id NOT IN
                    (SELECT id FROM prompts WHERE chat_id = ?1 ORDER BY id DESC LIMIT ?2)
                AND id IS NOT (SELECT MIN(id) FROM prompts
                               WHERE chat_id = ?1 AND text NOT LIKE '/%')",
            params![chat.0, keep],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Os rascunhos guardados (só os chats que têm um).
    pub fn drafts(&self) -> Result<Vec<(ChatId, String)>, StoreError> {
        let mut statement = self
            .conn
            .prepare("SELECT id, draft FROM chats WHERE draft <> '' ORDER BY id")?;
        let mut rows = statement.query([])?;
        let mut drafts = Vec::new();
        while let Some(row) = rows.next()? {
            // Um rascunho que não é texto fica de lado; os outros voltam.
            let (Ok(chat), Ok(draft)) = (row.get::<_, i64>(0), row.get::<_, String>(1)) else {
                continue;
            };
            if let Ok(chat) = id_from(chat) {
                drafts.push((ChatId(chat), draft));
            }
        }
        Ok(drafts)
    }

    /// Guarda o rascunho de um chat (vazio apaga o que havia).
    pub fn save_draft(&mut self, chat: ChatId, draft: &str) -> Result<(), StoreError> {
        self.conn.execute(
            "UPDATE chats SET draft = ?2 WHERE id = ?1",
            params![chat.0, draft],
        )?;
        Ok(())
    }

    /// Grava, em uma transação só, o que fica para a próxima abertura do
    /// CLT: o último estado das execuções, a ordem das abas e os rascunhos.
    pub fn save_exit(&mut self, state: &ExitState, at: Timestamp) -> Result<(), StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        for (id, seen, running) in &state.instances {
            save_seen(&tx, *id, seen)?;
            if *running {
                save_ending(&tx, *id, at, &Ending::Closed)?;
            }
            // Com o CLT fechado, a execução não é mais de processo nenhum.
            tx.execute(
                "UPDATE instances SET owner = NULL WHERE id = ?1",
                params![id.0],
            )?;
        }
        // As abas guardadas que este CLT tinha na tela também ficam livres.
        if let Some(owner) = state.owner {
            tx.execute(
                "UPDATE instances SET owner = NULL WHERE owner = ?1",
                params![owner.to_text()],
            )?;
        }
        for (chat, order, active) in &state.tabs {
            save_arrangement(&tx, *chat, order, *active)?;
        }
        for (chat, draft) in &state.drafts {
            tx.execute(
                "UPDATE chats SET draft = ?2 WHERE id = ?1",
                params![chat.0, draft],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    // -- configurações ------------------------------------------------------------

    /// As configurações mudadas de dentro do CLT: (chave, valor).
    pub fn settings(&self) -> Result<Vec<(String, String)>, StoreError> {
        let mut statement = self.conn.prepare(
            "SELECT key, value FROM settings 
                      WHERE key NOT LIKE 'seen:%' AND key NOT LIKE 'team:%'
                      AND key NOT LIKE 'flow:%' ORDER BY key",
        )?;
        let mut rows = statement.query([])?;
        let mut found = Vec::new();
        while let Some(row) = rows.next()? {
            // Um valor que não é texto não é uma configuração: fica de lado.
            if let (Ok(key), Ok(value)) = (row.get::<_, String>(0), row.get::<_, String>(1)) {
                found.push((key, value));
            }
        }
        Ok(found)
    }

    /// O que os agentes informaram (chaves `seen:`), que não são
    /// configurações.
    pub fn seen(&self) -> Result<Vec<(String, String)>, StoreError> {
        let mut statement = self
            .conn
            .prepare("SELECT key, value FROM settings WHERE key LIKE 'seen:%'")?;
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Os projetos em que o usuário ligou o modo de equipe (chaves `team:`,
    /// que não são configurações).
    pub fn team_projects(&self) -> Result<Vec<SessionId>, StoreError> {
        let mut statement = self
            .conn
            .prepare("SELECT key FROM settings WHERE key LIKE 'team:%'")?;
        let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
        let keys: Vec<String> = rows.collect::<Result<_, _>>()?;
        Ok(keys
            .iter()
            .filter_map(|key| key.strip_prefix("team:")?.parse().ok())
            .map(SessionId)
            .collect())
    }

    /// O trabalho em equipe de cada chat (chaves `flow:`), como texto.
    pub fn flows(&self) -> Result<Vec<(ChatId, String)>, StoreError> {
        let mut statement = self
            .conn
            .prepare("SELECT key, value FROM settings WHERE key LIKE 'flow:%'")?;
        let rows = statement.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let found: Vec<(String, String)> = rows.collect::<Result<_, _>>()?;
        Ok(found
            .into_iter()
            .filter_map(|(key, text)| {
                Some((ChatId(key.strip_prefix("flow:")?.parse().ok()?), text))
            })
            .collect())
    }

    /// Guarda o trabalho em equipe de um chat.
    pub fn save_flow(
        &mut self,
        chat: ChatId,
        text: &str,
        now: Timestamp,
    ) -> Result<(), StoreError> {
        self.set_setting(&format!("flow:{}", chat.0), text, now)
    }

    /// Liga ou desliga o modo de equipe em um projeto.
    pub fn set_team(&mut self, id: SessionId, on: bool, now: Timestamp) -> Result<(), StoreError> {
        let key = format!("team:{}", id.0);
        if on {
            self.set_setting(&key, "on", now)
        } else {
            self.unset_setting(&key)
        }
    }

    pub fn set_setting(
        &mut self,
        key: &str,
        value: &str,
        now: Timestamp,
    ) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value = ?2, updated_at = ?3",
            params![key, value, now.0],
        )?;
        Ok(())
    }

    /// Apaga uma configuração: volta a valer o arquivo ou o padrão.
    pub fn unset_setting(&mut self, key: &str) -> Result<(), StoreError> {
        self.conn
            .execute("DELETE FROM settings WHERE key = ?1", params![key])?;
        Ok(())
    }
}

/// As cinco contagens de tokens na forma guardada: entrada, saída, lido do
/// cache, gravado no cache e raciocínio. Sem contagem, tudo fica vazio; um
/// número que não cabe na coluna também (vazio é N/D, nunca um valor errado).
fn stored_tokens(tokens: Option<&Tokens>) -> [Option<i64>; 5] {
    let fit = |value: u64| i64::try_from(value).ok();
    match tokens {
        None => [None; 5],
        Some(tokens) => [
            fit(tokens.input),
            fit(tokens.output),
            tokens.cache_read.and_then(fit),
            tokens.cache_write.and_then(fit),
            tokens.reasoning.and_then(fit),
        ],
    }
}

fn save_seen(conn: &Connection, id: InstanceId, seen: &Seen) -> Result<(), StoreError> {
    let tokens = stored_tokens(seen.tokens.as_ref());
    conn.execute(
        "UPDATE instances SET session = ?2, session_whole = ?3, model_seen = ?4,
                effort_seen = ?5, tokens_in = ?6, tokens_out = ?7, cache_read = ?8,
                cache_write = ?9, reasoning = ?10
         WHERE id = ?1",
        params![
            id.0,
            seen.session,
            seen.session_whole,
            seen.model,
            seen.effort,
            tokens[0],
            tokens[1],
            tokens[2],
            tokens[3],
            tokens[4],
        ],
    )?;
    Ok(())
}

fn save_ending(
    conn: &Connection,
    id: InstanceId,
    at: Timestamp,
    ending: &Ending,
) -> Result<(), StoreError> {
    let (code, signal) = match ending {
        Ending::Exited(code) => (Some(i64::from(*code)), None),
        Ending::Signaled(signal) => (None, Some(signal.as_str())),
        Ending::Closed => (None, None),
        Ending::Lost => (None, Some(Ending::LOST_KEY)),
    };
    // O dono continua: a aba de um processo que terminou segue na tela do
    // CLT que a abriu, e é dele até ser fechada ou até ele sair.
    conn.execute(
        "UPDATE instances SET ended_at = ?2, exit_code = ?3, exit_signal = ?4
         WHERE id = ?1 AND ended_at IS NULL",
        params![id.0, at.0, code, signal],
    )?;
    Ok(())
}

fn close(conn: &Connection, id: InstanceId, at: Timestamp) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE instances SET open = 0, owner = NULL, ended_at = COALESCE(ended_at, ?2)
         WHERE id = ?1",
        params![id.0, at.0],
    )?;
    Ok(())
}

/// Insere uma execução como a última aba aberta do chat dela.
fn insert_instance(
    conn: &Connection,
    new: &NewInstance,
    owner: Option<Owner>,
) -> Result<InstanceId, StoreError> {
    let position: i64 = conn.query_row(
        "SELECT COALESCE(MAX(position) + 1, 0) FROM instances
         WHERE chat_id = ?1 AND open = 1",
        params![new.chat.0],
        |row| row.get(0),
    )?;
    let tokens = stored_tokens(new.seen.tokens.as_ref());
    conn.execute(
        "INSERT INTO instances (chat_id, profile_id, profile_name, provider, icon, label,
                                position, mode, model_asked, effort_asked, session,
                                session_whole, model_seen, effort_seen, tokens_in,
                                tokens_out, cache_read, cache_write, reasoning,
                                started_at, owner)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16,
                 ?17, ?18, ?19, ?20, ?21)",
        params![
            new.chat.0,
            new.profile.0,
            new.profile_name,
            new.provider.key(),
            new.icon,
            new.label,
            position,
            new.mode.key(),
            new.model,
            new.effort,
            new.seen.session,
            new.seen.session_whole,
            new.seen.model,
            new.seen.effort,
            tokens[0],
            tokens[1],
            tokens[2],
            tokens[3],
            tokens[4],
            new.started_at.0,
            owner.map(Owner::to_text),
        ],
    )?;
    Ok(InstanceId(id_from(conn.last_insert_rowid())?))
}

fn save_arrangement(
    conn: &Connection,
    chat: ChatId,
    order: &[InstanceId],
    active: Option<InstanceId>,
) -> Result<(), StoreError> {
    for (position, id) in order.iter().enumerate() {
        let position = i64::try_from(position).unwrap_or(i64::MAX);
        conn.execute(
            "UPDATE instances SET position = ?3 WHERE id = ?1 AND chat_id = ?2",
            params![id.0, chat.0, position],
        )?;
    }
    conn.execute(
        "UPDATE chats SET active_instance = ?2 WHERE id = ?1",
        params![chat.0, active.map(|id| id.0)],
    )?;
    Ok(())
}

/// Uma execução a partir de uma linha da tabela, ou o motivo de ela não
/// servir. Os textos vieram de um CLI ou de um perfil e são só exibidos; o
/// identificador da sessão volta a ser conferido por quem o usa em uma linha
/// de comando.
fn instance_from_row(row: &Row<'_>) -> Result<InstanceRecord, String> {
    let unreadable =
        |error: rusqlite::Error| crate::trf!("unreadable row: {error}", "linha ilegível: {error}");
    let id: i64 = row.get(0).map_err(unreadable)?;
    let bad = |what: &str| crate::trf!("run {id}: {what}", "execução {id}: {what}");
    let column = |error: rusqlite::Error| {
        crate::trf!(
            "run {id}: unreadable column: {error}",
            "execução {id}: coluna ilegível: {error}"
        )
    };
    let number = |raw: i64| id_from(raw).map_err(|error| bad(&error.to_string()));
    let provider: String = row.get(4).map_err(column)?;
    let provider = Provider::from_key(&provider)
        .ok_or_else(|| bad(crate::tr!("unknown provider", "provedor desconhecido")))?;
    let mode: String = row.get(7).map_err(column)?;
    let mode = LaunchMode::from_key(&mode).ok_or_else(|| {
        bad(crate::tr!(
            "unknown launch mode",
            "modo de abertura desconhecido"
        ))
    })?;
    let count = |index: usize| -> Result<Option<u64>, String> {
        let raw: Option<i64> = row.get(index).map_err(column)?;
        Ok(raw.and_then(|value| u64::try_from(value).ok()))
    };
    // Sem as contagens de entrada e de saída, não há contagem.
    let tokens = match (count(14)?, count(15)?) {
        (Some(input), Some(output)) => Some(Tokens {
            input,
            output,
            cache_read: count(16)?,
            cache_write: count(17)?,
            reasoning: count(18)?,
        }),
        _ => None,
    };
    let ended_at: Option<i64> = row.get(20).map_err(column)?;
    let exit_code: Option<i64> = row.get(21).map_err(column)?;
    let exit_signal: Option<String> = row.get(22).map_err(column)?;
    let ending = ended_at.map(|_| match (exit_signal, exit_code) {
        (Some(signal), _) if signal == Ending::LOST_KEY => Ending::Lost,
        (Some(signal), _) => Ending::Signaled(signal),
        (None, Some(code)) => Ending::Exited(u32::try_from(code).unwrap_or(u32::MAX)),
        (None, None) => Ending::Closed,
    });
    let owner: Option<String> = row.get(24).map_err(column)?;
    Ok(InstanceRecord {
        id: InstanceId(number(id)?),
        chat: ChatId(number(row.get(1).map_err(column)?)?),
        profile: ProfileId(number(row.get(2).map_err(column)?)?),
        profile_name: row.get(3).map_err(column)?,
        provider,
        icon: row.get(5).map_err(column)?,
        label: row.get(6).map_err(column)?,
        mode,
        model: row.get(8).map_err(column)?,
        effort: row.get(9).map_err(column)?,
        seen: Seen {
            session: row.get(10).map_err(column)?,
            session_whole: row.get(11).map_err(column)?,
            model: row.get(12).map_err(column)?,
            effort: row.get(13).map_err(column)?,
            tokens,
        },
        started_at: Timestamp(row.get(19).map_err(column)?),
        ended_at: ended_at.map(Timestamp),
        ending,
        open: row.get(23).map_err(column)?,
        owner: owner.as_deref().and_then(Owner::from_text),
    })
}

fn insert_profile(
    conn: &Connection,
    settings: &ProfileSettings,
    now: Timestamp,
) -> Result<i64, StoreError> {
    conn.execute(
        "INSERT INTO profiles (name, provider, icon, executable, model, effort, role,
                               instructions, permissions, args, env, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?12)",
        params![
            settings.name,
            settings.provider.key(),
            settings.icon,
            settings.executable,
            settings.model,
            settings.effort,
            settings.role,
            settings.instructions,
            settings.permissions_text(),
            settings.args,
            settings.env,
            now.0
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Recusa um nome que outro perfil (que não `except`) já usa.
fn ensure_free_name(
    conn: &Connection,
    name: &str,
    except: Option<ProfileId>,
) -> Result<(), StoreError> {
    let wanted = name.to_lowercase();
    let mut statement = conn.prepare("SELECT id, name FROM profiles")?;
    let rows = statement.query_map([], |row| {
        Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
    })?;
    for row in rows {
        let (id, existing) = row?;
        let same_profile = except.is_some_and(|except| i64::from(except.0) == id);
        if !same_profile && existing.to_lowercase() == wanted {
            return Err(StoreError::DuplicateProfile(existing));
        }
    }
    Ok(())
}

/// Recusa um nome que outra role (que não `except`) já usa.
fn ensure_free_role_name(
    conn: &Connection,
    name: &str,
    except: Option<RoleId>,
) -> Result<(), StoreError> {
    let mut statement = conn.prepare("SELECT id, name FROM roles")?;
    let rows = statement.query_map([], |row| {
        Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
    })?;
    for row in rows {
        let (id, existing) = row?;
        let itself = except.is_some_and(|except| i64::from(except.0) == id);
        if !itself && same_name(&existing, name) {
            return Err(StoreError::DuplicateRole(existing));
        }
    }
    Ok(())
}

/// Uma role a partir de uma linha da tabela, ou o motivo de ela não servir.
fn role_from_row(row: &Row<'_>) -> Result<Role, String> {
    let unreadable =
        |error: rusqlite::Error| crate::trf!("unreadable role: {error}", "role ilegível: {error}");
    let id: i64 = row.get(0).map_err(unreadable)?;
    let name: String = row.get(1).map_err(unreadable)?;
    let own: Option<String> = row.get(2).map_err(unreadable)?;
    let builtin: Option<String> = row.get(3).map_err(unreadable)?;
    let builtin = builtin.as_deref().and_then(Builtin::from_key);
    // O que vai para um agente passa pela mesma validação do formulário.
    let settings = RoleSettings::checked(&name, own.as_deref().unwrap_or(""), builtin)
        .map_err(|error| crate::trf!("role {id}: {error}", "role {id}: {error}"))?;
    Ok(Role {
        id: RoleId(id_from(id).map_err(|error| error.to_string())?),
        name: settings.name,
        own: settings.own,
        builtin,
    })
}

/// Um perfil a partir de uma linha da tabela, ou o motivo de ela não servir.
fn profile_from_row(row: &Row<'_>) -> Result<Profile, String> {
    let unreadable =
        |error: rusqlite::Error| crate::trf!("unreadable row: {error}", "linha ilegível: {error}");
    let id: i64 = row.get(0).map_err(unreadable)?;
    let text = |index: usize| -> Result<String, String> {
        row.get(index).map_err(|error| {
            crate::trf!(
                "profile {id}: column {index} unreadable: {error}",
                "perfil {id}: coluna {index} ilegível: {error}"
            )
        })
    };
    let provider = text(2)?;
    let provider = Provider::from_key(&provider).ok_or_else(|| {
        crate::trf!(
            "profile {id}: unknown provider ({provider})",
            "perfil {id}: provedor desconhecido ({provider})"
        )
    })?;
    let interface = text(12)?;
    let interface = Interface::from_key(&interface).ok_or_else(|| {
        crate::trf!(
            "profile {id}: unknown interface ({interface})",
            "perfil {id}: interface desconhecida ({interface})"
        )
    })?;
    let settings = ProfileSettings {
        name: text(1)?,
        provider,
        interface,
        icon: text(3)?,
        executable: text(4)?,
        model: text(5)?,
        effort: text(6)?,
        role: text(7)?,
        instructions: text(8)?,
        permissions: ProfileSettings::parse_permissions(&text(9)?),
        args: text(10)?,
        env: text(11)?,
    };
    // O motivo não cita os valores: podem ser exatamente o problema.
    let settings = settings
        .validated()
        .map_err(|error| crate::trf!("profile {id}: {error}", "perfil {id}: {error}"))?;
    let id = id_from(id).map_err(|error| error.to_string())?;
    Ok(Profile {
        id: ProfileId(id),
        settings,
    })
}

fn path_text(path: &Path) -> Result<&str, StoreError> {
    path.to_str()
        .ok_or_else(|| StoreError::InvalidPath(path.to_path_buf()))
}

fn id_from(raw: i64) -> Result<u32, StoreError> {
    u32::try_from(raw).map_err(|_| StoreError::InvalidId(raw))
}

fn session_from_row(row: &Row<'_>) -> rusqlite::Result<Result<Session, StoreError>> {
    let id: i64 = row.get(0)?;
    let name: String = row.get(1)?;
    let project_dir: String = row.get(2)?;
    let created_at: i64 = row.get(3)?;
    let last_activity_at: i64 = row.get(4)?;
    Ok(id_from(id).map(|id| Session {
        id: SessionId(id),
        name,
        project_dir: PathBuf::from(project_dir),
        created_at: Timestamp(created_at),
        last_activity_at: Timestamp(last_activity_at),
    }))
}

fn chat_from_row(row: &Row<'_>) -> rusqlite::Result<Result<Chat, StoreError>> {
    let id: i64 = row.get(0)?;
    let session: i64 = row.get(1)?;
    let name: String = row.get(2)?;
    let work_dir: String = row.get(3)?;
    let branch: Option<String> = row.get(4)?;
    let worktree: bool = row.get(5)?;
    let created_at: i64 = row.get(6)?;
    let last_activity_at: i64 = row.get(7)?;
    let auto_name: bool = row.get(8)?;
    Ok(id_from(id).and_then(|id| {
        Ok(Chat {
            id: ChatId(id),
            session: SessionId(id_from(session)?),
            name,
            auto_name,
            work_dir: PathBuf::from(work_dir),
            branch,
            worktree,
            created_at: Timestamp(created_at),
            last_activity_at: Timestamp(last_activity_at),
        })
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> Store {
        Store::open_in_memory().expect("abrir banco em memória")
    }

    fn chat(store: &mut Store, session: SessionId, name: &str) -> Chat {
        let new = NewChat {
            session,
            name: name.to_string(),
            auto_name: false,
            work_dir: PathBuf::from("/projetos/app"),
            branch: None,
            worktree: false,
        };
        store.create_chat(&new, Timestamp(100)).expect("criar chat")
    }

    #[test]
    fn sessions_and_chats_round_trip() {
        let mut store = store();
        let session = store
            .create_session("App", Path::new("/projetos/app"), Timestamp(10))
            .unwrap();
        assert_eq!(session.id, SessionId(1));
        let new = NewChat {
            session: session.id,
            name: "Login".to_string(),
            auto_name: true,
            work_dir: PathBuf::from("/home/u/.clt/worktrees/app-1/feature-login"),
            branch: Some("feature/login".to_string()),
            worktree: true,
        };
        let created = store.create_chat(&new, Timestamp(20)).unwrap();
        assert_eq!(created.id, ChatId(1));

        // Criar um chat conta como atividade na sessão.
        let session = Session {
            last_activity_at: Timestamp(20),
            ..session
        };
        assert_eq!(store.sessions().unwrap(), std::slice::from_ref(&session));
        assert_eq!(store.chats().unwrap(), [created]);
        assert_eq!(
            store.sessions_in_dir(Path::new("/projetos/app")).unwrap(),
            [session]
        );
        assert_eq!(store.sessions_in_dir(Path::new("/outro")).unwrap(), []);
    }

    #[test]
    fn chat_numbers_are_sequential_and_never_reused() {
        let mut store = store();
        let a = store
            .create_session("A", Path::new("/a"), Timestamp(1))
            .unwrap();
        let b = store
            .create_session("B", Path::new("/b"), Timestamp(1))
            .unwrap();
        // A numeração é única no CLT, não por sessão.
        assert_eq!(chat(&mut store, a.id, "um").id, ChatId(1));
        assert_eq!(chat(&mut store, b.id, "dois").id, ChatId(2));
        assert_eq!(chat(&mut store, a.id, "três").id, ChatId(3));

        // Apagar o de maior número não libera o número.
        store.delete_chat(ChatId(3)).unwrap();
        assert_eq!(chat(&mut store, a.id, "quatro").id, ChatId(4));
        // Nem apagar todos.
        for id in [1, 2, 4] {
            store.delete_chat(ChatId(id)).unwrap();
        }
        assert!(store.chats().unwrap().is_empty());
        assert_eq!(chat(&mut store, b.id, "cinco").id, ChatId(5));
    }

    #[test]
    fn deleting_a_session_removes_only_its_chats() {
        let mut store = store();
        let a = store
            .create_session("A", Path::new("/a"), Timestamp(1))
            .unwrap();
        let b = store
            .create_session("B", Path::new("/b"), Timestamp(1))
            .unwrap();
        chat(&mut store, a.id, "a1");
        chat(&mut store, b.id, "b1");
        chat(&mut store, a.id, "a2");

        store.delete_session(a.id).unwrap();
        let names: Vec<String> = store.chats().unwrap().into_iter().map(|c| c.name).collect();
        assert_eq!(names, ["b1"]);
        let left: Vec<SessionId> = store.sessions().unwrap().iter().map(|s| s.id).collect();
        assert_eq!(left, [b.id]);
        // O número da sessão removida também não volta.
        let c = store
            .create_session("C", Path::new("/a"), Timestamp(2))
            .unwrap();
        assert_eq!(c.id, SessionId(3));
    }

    #[test]
    fn a_directory_may_have_several_sessions_with_different_names() {
        let mut store = store();
        let first = store
            .create_session("Primeira", Path::new("/a"), Timestamp(1))
            .unwrap();
        let second = store
            .create_session("Segunda", Path::new("/a"), Timestamp(2))
            .unwrap();
        assert_ne!(first.id, second.id);
        assert_eq!(
            store.sessions_in_dir(Path::new("/a")).unwrap(),
            [first, second]
        );
        // A mesma sessão duas vezes — mesmo nome, mesmo diretório — é quase
        // sempre um Enter a mais: recusada, com o que fazer.
        let error = store
            .create_session("Primeira", Path::new("/a"), Timestamp(3))
            .unwrap_err();
        assert!(
            matches!(&error, StoreError::DuplicateSession(name) if name == "Primeira"),
            "{error}"
        );
        assert_eq!(
            error.to_string(),
            "já existe a sessão \"Primeira\" neste diretório: escolha outro nome"
        );
        // O mesmo nome em outro diretório é outra sessão.
        store
            .create_session("Primeira", Path::new("/b"), Timestamp(4))
            .unwrap();
        assert_eq!(store.sessions().unwrap().len(), 3);
    }

    #[test]
    fn chats_need_an_existing_session() {
        let mut store = store();
        let new = NewChat {
            session: SessionId(99),
            name: "órfão".to_string(),
            auto_name: false,
            work_dir: PathBuf::from("/a"),
            branch: None,
            worktree: false,
        };
        assert!(store.create_chat(&new, Timestamp(1)).is_err());
        assert!(store.chats().unwrap().is_empty());
    }

    #[test]
    fn renaming_and_activity_are_saved() {
        let mut store = store();
        let session = store
            .create_session("A", Path::new("/a"), Timestamp(1))
            .unwrap();
        let created = chat(&mut store, session.id, "antes");
        // Um nome tirado do título de uma aba continua automático…
        store.rename_chat(created.id, "do título", true).unwrap();
        let saved = &store.chats().unwrap()[0];
        assert_eq!((saved.name.as_str(), saved.auto_name), ("do título", true));
        let saved = store.save_auto_name(created.id, "outro título").unwrap();
        assert_eq!(saved, None);
        assert_eq!(store.chats().unwrap()[0].name, "outro título");
        // …e um escolhido pelo usuário deixa de ser.
        store.rename_chat(created.id, "depois", false).unwrap();
        store.rename_session(session.id, "Projeto A").unwrap();
        store.touch_chat(created.id, Timestamp(500)).unwrap();

        let saved = &store.chats().unwrap()[0];
        assert_eq!(saved.name, "depois");
        assert!(!saved.auto_name);
        assert_eq!(saved.last_activity_at, Timestamp(500));
        assert_eq!(saved.created_at, Timestamp(100));
        let session = &store.sessions().unwrap()[0];
        assert_eq!(session.name, "Projeto A");
        assert_eq!(session.last_activity_at, Timestamp(500));
    }

    #[test]
    fn a_title_never_replaces_a_name_someone_chose() {
        // Duas instâncias do CLT, o mesmo banco: em uma o usuário dá um nome
        // ao chat; na outra, que ainda o tem como automático, a aba troca de
        // título. O nome escolhido fica, e é devolvido a quem tentou gravar.
        let dir = std::env::temp_dir().join(format!("clt-store-auto-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("clt.db");
        let mut here = Store::open(&path).unwrap();
        let mut there = Store::open(&path).unwrap();
        let session = here
            .create_session("A", Path::new("/a"), Timestamp(1))
            .unwrap();
        let new = NewChat {
            session: session.id,
            name: "Novo chat".to_string(),
            auto_name: true,
            work_dir: PathBuf::from("/a"),
            branch: None,
            worktree: false,
        };
        let created = here.create_chat(&new, Timestamp(2)).unwrap();

        let saved = here.save_auto_name(created.id, "Corrigir o login").unwrap();
        assert_eq!(saved, None);
        there.rename_chat(created.id, "Login", false).unwrap();
        let saved = here.save_auto_name(created.id, "Outro assunto").unwrap();
        assert_eq!(saved.as_deref(), Some("Login"));
        let saved = &here.chats().unwrap()[0];
        assert_eq!((saved.name.as_str(), saved.auto_name), ("Login", false));

        // De volta ao automático, o título volta a valer.
        there.rename_chat(created.id, "Novo chat", true).unwrap();
        let saved = here.save_auto_name(created.id, "Outro assunto").unwrap();
        assert_eq!(saved, None);
        assert_eq!(here.chats().unwrap()[0].name, "Outro assunto");

        // Um chat removido pela outra instância não volta, e não é erro.
        there.delete_chat(created.id).unwrap();
        let saved = here.save_auto_name(created.id, "Fantasma").unwrap();
        assert_eq!(saved, None);
        assert!(here.chats().unwrap().is_empty());
        drop((here, there));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn renaming_what_is_no_longer_there_is_an_error() {
        // Com duas instâncias do CLT abertas, uma pode remover o que a outra
        // ainda mostra. Renomear não pode fingir que deu certo.
        let mut store = store();
        let session = store
            .create_session("A", Path::new("/a"), Timestamp(1))
            .unwrap();
        let created = chat(&mut store, session.id, "some");
        store.delete_chat(created.id).unwrap();
        let error = store
            .rename_chat(created.id, "novo nome", false)
            .unwrap_err();
        assert!(matches!(error, StoreError::Missing(_)), "{error}");
        assert_eq!(
            error.to_string(),
            "o chat não existe mais no banco de dados"
        );

        store.delete_session(session.id).unwrap();
        let error = store.rename_session(session.id, "novo nome").unwrap_err();
        assert!(matches!(error, StoreError::Missing(_)), "{error}");
    }

    #[test]
    fn data_survives_reopening_the_file() {
        let dir = std::env::temp_dir().join(format!("clt-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("sub").join("clt.db");
        {
            let mut store = Store::open(&path).expect("criar o banco e a pasta");
            let session = store
                .create_session("A", Path::new("/a"), Timestamp(1))
                .unwrap();
            chat(&mut store, session.id, "um");
            chat(&mut store, session.id, "dois");
            store.delete_chat(ChatId(2)).unwrap();
        }
        // Só o dono lê o banco e os arquivos auxiliares do SQLite.
        use std::os::unix::fs::PermissionsExt;
        for entry in std::fs::read_dir(path.parent().unwrap()).unwrap() {
            let entry = entry.unwrap();
            let mode = entry.metadata().unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "{:?}", entry.file_name());
        }
        let mut store = Store::open(&path).expect("reabrir");
        assert_eq!(store.sessions().unwrap().len(), 1);
        assert_eq!(store.chats().unwrap().len(), 1);
        // A numeração continua de onde parou, mesmo com o chat 2 apagado.
        assert_eq!(chat(&mut store, SessionId(1), "três").id, ChatId(3));
        drop(store);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_newer_schema_is_refused_instead_of_being_damaged() {
        let dir = std::env::temp_dir().join(format!("clt-store-new-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("clt.db");
        drop(Store::open(&path).unwrap());
        {
            let conn = Connection::open(&path).unwrap();
            conn.pragma_update(None, "user_version", SCHEMA_VERSION + 1)
                .unwrap();
        }
        let error = Store::open(&path).err().expect("deveria recusar");
        assert!(
            matches!(error, StoreError::NewerSchema { found } if found == SCHEMA_VERSION + 1),
            "{error}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn custom_profile() -> ProfileSettings {
        ProfileSettings {
            name: "Codex Backend Developer".to_string(),
            provider: Provider::Codex,
            interface: Interface::Chat,
            icon: "◆".to_string(),
            executable: "~/bin/codex".to_string(),
            model: "gpt-5.5".to_string(),
            effort: "high".to_string(),
            role: "Backend Developer".to_string(),
            instructions: "Escreva testes.\nNão mexa no front: \"só\" a API.".to_string(),
            permissions: vec![
                ("sandbox".to_string(), "workspace-write".to_string()),
                ("approval".to_string(), "on-request".to_string()),
            ],
            args: "--search --add-dir '../lib comum'".to_string(),
            env: "RUST_LOG=debug".to_string(),
        }
    }

    #[test]
    fn a_new_database_has_one_default_profile_per_provider() {
        let store = store();
        let profiles = store.profiles().unwrap();
        let names: Vec<&str> = profiles.iter().map(|p| p.settings.name.as_str()).collect();
        assert_eq!(names, ["Codex", "Claude", "Antigravity"]);
        for (profile, provider) in profiles.iter().zip(Provider::ALL) {
            // O padrão é o CLI como ele vem: nenhuma opção.
            assert_eq!(profile.settings, ProfileSettings::default_for(provider));
        }
        assert_eq!(profiles[0].id, ProfileId(1));
    }

    #[test]
    fn profiles_round_trip_with_every_field() {
        let mut store = store();
        let created = store
            .create_profile(&custom_profile(), Timestamp(5))
            .unwrap();
        assert_eq!(created.id, ProfileId(4));
        assert_eq!(created.settings, custom_profile());
        assert_eq!(store.profiles().unwrap().last(), Some(&created));

        let mut changed = custom_profile();
        changed.name = "Claude Architect".to_string();
        changed.provider = Provider::Claude;
        changed.permissions = vec![("mode".to_string(), "plan".to_string())];
        changed.instructions.clear();
        store
            .update_profile(created.id, &changed, Timestamp(6))
            .unwrap();
        let stored = store.profiles().unwrap();
        assert_eq!(stored.last().map(|p| &p.settings), Some(&changed));
        assert_eq!(stored.len(), 4);

        store.delete_profile(created.id).unwrap();
        assert_eq!(store.profiles().unwrap().len(), 3);
        // O número de um perfil removido não volta a ser usado.
        let again = store
            .create_profile(&custom_profile(), Timestamp(7))
            .unwrap();
        assert_eq!(again.id, ProfileId(5));
    }

    #[test]
    fn profile_names_are_unique_whatever_the_case() {
        let mut store = store();
        let mut settings = custom_profile();
        settings.name = "CODEX".to_string();
        let error = store.create_profile(&settings, Timestamp(1)).unwrap_err();
        assert!(
            matches!(&error, StoreError::DuplicateProfile(name) if name == "Codex"),
            "{error}"
        );
        // Renomear para o nome de outro perfil também é recusado; manter o
        // próprio nome, não.
        let created = store
            .create_profile(&custom_profile(), Timestamp(1))
            .unwrap();
        settings.name = "claude".to_string();
        assert!(matches!(
            store.update_profile(created.id, &settings, Timestamp(2)),
            Err(StoreError::DuplicateProfile(_))
        ));
        settings.name = "codex backend developer".to_string();
        store
            .update_profile(created.id, &settings, Timestamp(2))
            .unwrap();
        // Alterar um perfil que não existe mais é um erro, não um silêncio.
        settings.name = "Outro nome".to_string();
        assert!(matches!(
            store.update_profile(ProfileId(99), &settings, Timestamp(3)),
            Err(StoreError::Missing("o perfil"))
        ));
    }

    #[test]
    fn a_database_from_the_previous_version_gains_profiles_and_keeps_its_data() {
        let dir = std::env::temp_dir().join(format!("clt-store-v1-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("clt.db");
        {
            // Um banco como o da versão anterior: só o esquema 1.
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(SCHEMA_V1).unwrap();
            conn.execute(
                "INSERT INTO sessions (name, project_dir, created_at, last_activity_at)
                 VALUES ('App', '/projetos/app', 1, 1)",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO chats (session_id, name, work_dir, created_at, last_activity_at)
                 VALUES (1, 'Login', '/projetos/app', 2, 2)",
                [],
            )
            .unwrap();
            conn.pragma_update(None, "user_version", 1).unwrap();
        }
        let mut store = Store::open(&path).expect("migrar");
        assert_eq!(store.sessions().unwrap().len(), 1);
        assert_eq!(store.chats().unwrap()[0].name, "Login");
        assert_eq!(store.profiles().unwrap().len(), 3);
        // Os perfis criados pela migração usam o chat do CLT, o padrão.
        assert!(
            store
                .profiles()
                .unwrap()
                .iter()
                .all(|profile| profile.settings.interface == Interface::Chat)
        );

        // Os perfis padrão nascem uma vez só: removidos, não voltam.
        for profile in store.profiles().unwrap() {
            store.delete_profile(profile.id).unwrap();
        }
        drop(store);
        let store = Store::open(&path).expect("reabrir");
        assert!(store.profiles().unwrap().is_empty());
        let version: i32 = store
            .conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
        drop(store);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_database_from_before_automatic_names_keeps_the_names_people_chose() {
        let dir = std::env::temp_dir().join(format!("clt-store-v2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("clt.db");
        {
            // Um banco como o da versão anterior: esquemas 1 e 2.
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(SCHEMA_V1).unwrap();
            conn.execute_batch(SCHEMA_V2).unwrap();
            conn.execute(
                "INSERT INTO sessions (name, project_dir, created_at, last_activity_at)
                 VALUES ('App', '/projetos/app', 1, 1)",
                [],
            )
            .unwrap();
            for name in ["Login", "Novo chat"] {
                conn.execute(
                    "INSERT INTO chats (session_id, name, work_dir, created_at, last_activity_at)
                     VALUES (1, ?1, '/projetos/app', 2, 2)",
                    params![name],
                )
                .unwrap();
            }
            conn.pragma_update(None, "user_version", 2).unwrap();
        }
        let store = Store::open(&path).expect("migrar");
        let chats: Vec<(String, bool)> = store
            .chats()
            .unwrap()
            .into_iter()
            .map(|chat| (chat.name, chat.auto_name))
            .collect();
        // Só o nome padrão, que ninguém escolheu, passa a acompanhar a aba.
        assert_eq!(
            chats,
            [
                ("Login".to_string(), false),
                ("Novo chat".to_string(), true)
            ]
        );
        // Nenhum perfil foi criado de novo, e a versão é a atual.
        assert!(store.profiles().unwrap().is_empty());
        let version: i32 = store
            .conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
        drop(store);
        // Reabrir não migra de novo.
        let store = Store::open(&path).expect("reabrir");
        assert_eq!(store.chats().unwrap().len(), 2);
        drop(store);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_database_with_one_session_per_directory_keeps_everything_when_rebuilt() {
        let dir = std::env::temp_dir().join(format!("clt-store-v3-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("clt.db");
        {
            // Um banco como o da versão anterior: esquemas 1 a 3, com
            // sessões, chats e uma sessão de número alto já removida.
            let conn = Connection::open(&path).unwrap();
            conn.pragma_update(None, "foreign_keys", true).unwrap();
            conn.execute_batch(SCHEMA_V1).unwrap();
            conn.execute_batch(SCHEMA_V2).unwrap();
            conn.execute_batch(SCHEMA_V3).unwrap();
            for (name, project) in [
                ("App", "/p/app"),
                ("Site", "/p/site"),
                ("Velha", "/p/velha"),
            ] {
                conn.execute(
                    "INSERT INTO sessions (name, project_dir, created_at, last_activity_at)
                     VALUES (?1, ?2, 10, 20)",
                    params![name, project],
                )
                .unwrap();
            }
            for (session, name, auto) in [(1, "Login", 0), (1, "Novo chat", 1), (2, "Capa", 0)] {
                conn.execute(
                    "INSERT INTO chats
                        (session_id, name, work_dir, branch, worktree,
                         created_at, last_activity_at, auto_name)
                     VALUES (?1, ?2, '/p/x', 'main', 1, 30, 40, ?3)",
                    params![session, name, auto],
                )
                .unwrap();
            }
            conn.execute("DELETE FROM sessions WHERE id = 3", [])
                .unwrap();
            conn.pragma_update(None, "user_version", 3).unwrap();
        }
        /// As linhas de uma consulta, cada uma como texto, para comparar.
        fn dump(conn: &Connection, sql: &str) -> Vec<String> {
            let mut statement = conn.prepare(sql).unwrap();
            let rows = statement
                .query_map([], |row| {
                    (0..row.as_ref().column_count())
                        .map(|i| row.get::<_, rusqlite::types::Value>(i))
                        .collect::<Result<Vec<_>, _>>()
                        .map(|values| format!("{values:?}"))
                })
                .unwrap();
            rows.map(Result::unwrap).collect()
        }
        const SESSIONS: &str = "SELECT id, name, project_dir, created_at, last_activity_at
                                FROM sessions ORDER BY id";
        // As colunas que o banco antigo tinha (o esquema 5 acrescenta outras).
        const CHATS: &str = "SELECT id, session_id, name, work_dir, branch, worktree,
                                    created_at, last_activity_at, auto_name
                             FROM chats ORDER BY id";
        let before = {
            let conn = Connection::open(&path).unwrap();
            (dump(&conn, SESSIONS), dump(&conn, CHATS))
        };
        assert_eq!((before.0.len(), before.1.len()), (2, 3));

        let mut store = Store::open(&path).expect("migrar");
        let read = |store: &Store, sql: &str| dump(&store.conn, sql);
        // Nenhuma linha mudou: sessões e chats são os mesmos, campo a campo.
        assert_eq!(read(&store, SESSIONS), before.0);
        assert_eq!(read(&store, CHATS), before.1);
        assert_eq!(
            read(&store, "PRAGMA foreign_key_check"),
            Vec::<String>::new()
        );
        assert_eq!(read(&store, "PRAGMA foreign_keys"), ["[Integer(1)]"]);
        assert_eq!(
            read(&store, "PRAGMA user_version"),
            [format!("[Integer({SCHEMA_VERSION})]")]
        );
        // A tabela antiga e a de passagem não ficam para trás.
        assert_eq!(
            read(
                &store,
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name LIKE 'sessions%'"
            ),
            ["[Text(\"sessions\")]"]
        );

        // O diretório que já tinha uma sessão aceita outra…
        let second = store
            .create_session("App 2", Path::new("/p/app"), Timestamp(50))
            .expect("segunda sessão no mesmo diretório");
        // …e o número da sessão removida antes da migração não volta.
        assert_eq!(second.id, SessionId(4));
        // Os chats continuam presos às sessões deles: criar um chat em uma
        // sessão que não existe é recusado, e remover uma sessão leva só os
        // chats dela.
        let orphan = NewChat {
            session: SessionId(99),
            name: "Solto".to_string(),
            auto_name: false,
            work_dir: PathBuf::from("/p/x"),
            branch: None,
            worktree: false,
        };
        assert!(store.create_chat(&orphan, Timestamp(60)).is_err());
        store.delete_session(SessionId(1)).unwrap();
        let left: Vec<String> = store
            .chats()
            .unwrap()
            .into_iter()
            .map(|chat| chat.name)
            .collect();
        assert_eq!(left, ["Capa"]);
        drop(store);

        // Reabrir não reconstrói de novo.
        let store = Store::open(&path).expect("reabrir");
        assert_eq!(store.sessions().unwrap().len(), 2);
        assert_eq!(store.chats().unwrap().len(), 1);
        drop(store);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_new_database_already_accepts_several_sessions_per_directory() {
        // Um banco criado agora passa pela mesma reconstrução, com a tabela
        // vazia: o resultado tem de ser o mesmo de um banco migrado.
        let mut store = store();
        let table: String = store
            .conn
            .query_row(
                "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'sessions'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(!table.contains("UNIQUE"), "{table}");
        assert!(table.contains("AUTOINCREMENT"), "{table}");
        let first = store
            .create_session("A", Path::new("/a"), Timestamp(1))
            .unwrap();
        assert_eq!(first.id, SessionId(1));
        store.delete_session(first.id).unwrap();
        // Um número de sessão já usado não volta.
        let second = store
            .create_session("B", Path::new("/a"), Timestamp(2))
            .unwrap();
        assert_eq!(second.id, SessionId(2));
    }

    #[test]
    fn a_profile_of_an_unknown_provider_does_not_hide_the_others() {
        let store = store();
        store
            .conn
            .execute(
                "INSERT INTO profiles (name, provider, created_at, updated_at)
                 VALUES ('Outro', 'provedor-do-futuro', 1, 1)",
                [],
            )
            .unwrap();
        assert_eq!(store.profiles().unwrap().len(), 3);
        let (_, skipped) = store.load_profiles().unwrap();
        assert_eq!(skipped.len(), 1);
        assert!(skipped[0].contains("provedor desconhecido"), "{skipped:?}");
    }

    #[test]
    fn rows_the_form_would_refuse_are_left_out_not_used() {
        let store = store();
        let insert = |sql: &str| store.conn.execute(sql, []).unwrap();
        // Alterado por fora: uma opção no lugar do modelo, uma permissão que
        // não existe, um tipo de coluna errado e uma credencial.
        insert(
            "INSERT INTO profiles (name, provider, model, created_at, updated_at)
             VALUES ('Modelo', 'claude', '--dangerously-skip-permissions', 1, 1)",
        );
        insert(
            "INSERT INTO profiles (name, provider, permissions, created_at, updated_at)
             VALUES ('Permissão', 'claude', 'mode=qualquer-coisa', 1, 1)",
        );
        insert(
            "INSERT INTO profiles (name, provider, model, created_at, updated_at)
             VALUES ('Tipo', 'codex', x'00ff', 1, 1)",
        );
        insert(
            "INSERT INTO profiles (name, provider, env, created_at, updated_at)
             VALUES ('Segredo', 'codex', 'OPENAI_API_KEY=abc', 1, 1)",
        );
        let (profiles, skipped) = store.load_profiles().unwrap();
        // Os três perfis padrão continuam lá; os quatro de fora, não.
        let names: Vec<&str> = profiles.iter().map(|p| p.settings.name.as_str()).collect();
        assert_eq!(names, ["Codex", "Claude", "Antigravity"]);
        assert_eq!(skipped.len(), 4, "{skipped:?}");
        // As linhas não são apagadas.
        let rows: i64 = store
            .conn
            .query_row("SELECT COUNT(*) FROM profiles", [], |row| row.get(0))
            .unwrap();
        assert_eq!(rows, 7);
    }

    #[test]
    fn the_database_itself_refuses_a_repeated_name() {
        let store = store();
        // Mesmo sem passar pela conferência do CLT, o índice barra.
        let repeated = store.conn.execute(
            "INSERT INTO profiles (name, provider, created_at, updated_at)
             VALUES ('CODEX', 'codex', 1, 1)",
            [],
        );
        assert!(repeated.is_err());
    }

    #[test]
    fn several_instances_opening_at_once_all_succeed() {
        // Dois casos: um banco da Fase 3, que todos tentam migrar, e um banco
        // que ainda não existe, que todos tentam criar.
        for old in [true, false] {
            let dir =
                std::env::temp_dir().join(format!("clt-store-race-{}-{old}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join("clt.db");
            if old {
                let conn = Connection::open(&path).unwrap();
                conn.execute_batch(SCHEMA_V1).unwrap();
                conn.pragma_update(None, "user_version", 1).unwrap();
            }
            let start = std::sync::Arc::new(std::sync::Barrier::new(8));
            let workers: Vec<_> = (0..8)
                .map(|_| {
                    let (path, start) = (path.clone(), start.clone());
                    std::thread::spawn(move || {
                        start.wait();
                        Store::open(&path).map(|store| store.profiles())
                    })
                })
                .collect();
            for worker in workers {
                let profiles = worker.join().unwrap().expect("abrir").expect("listar");
                assert_eq!(profiles.len(), 3, "uma migração só, vista por todos");
            }
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    // -- esquema 5: execuções, prompts, rascunhos e configurações ----------------

    fn new_instance(chat: ChatId, label: &str) -> NewInstance {
        NewInstance {
            chat,
            profile: ProfileId(1),
            profile_name: "Codex".to_string(),
            provider: Provider::Codex,
            icon: "⌘".to_string(),
            label: label.to_string(),
            mode: LaunchMode::New,
            model: Some("modelo-x".to_string()),
            effort: None,
            started_at: Timestamp(1_000),
            seen: Seen::default(),
        }
    }

    /// Um banco com uma sessão e um chat.
    fn with_chat() -> (Store, Chat) {
        let mut store = store();
        let session = store
            .create_session("App", Path::new("/projetos/app"), Timestamp(10))
            .unwrap();
        let chat = chat(&mut store, session.id, "Login");
        (store, chat)
    }

    const OWNER: Owner = Owner {
        pid: 4242,
        started: 99,
    };

    #[test]
    fn an_execution_is_recorded_updated_ended_and_closed() {
        let (mut store, chat) = with_chat();
        let id = store
            .create_instance(&new_instance(chat.id, "Codex"), Some(OWNER))
            .unwrap();
        let (open, skipped) = store.open_instances().unwrap();
        assert!(skipped.is_empty());
        assert_eq!(open.len(), 1);
        let record = &open[0];
        assert_eq!(record.id, id);
        assert_eq!(record.chat, chat.id);
        assert_eq!(record.label, "Codex");
        assert_eq!(record.provider, Provider::Codex);
        assert_eq!(record.mode, LaunchMode::New);
        assert_eq!(record.model.as_deref(), Some("modelo-x"));
        assert_eq!(record.effort, None);
        assert_eq!(record.seen, Seen::default());
        assert_eq!(record.started_at, Timestamp(1_000));
        assert_eq!((record.ended_at, record.ending.clone()), (None, None));
        assert!(record.open);
        assert_eq!(record.owner, Some(OWNER));
        assert!(store.instance_open(id).unwrap());

        // O que o CLI informou: tudo o que veio fica; o que não veio, vazio.
        let seen = Seen {
            session: Some("01a2be76-daf6-7cd3-8b04-b1322a445aac".to_string()),
            session_whole: true,
            model: Some("GPT A".to_string()),
            effort: Some("low".to_string()),
            tokens: Some(Tokens {
                input: 12_300,
                output: 950,
                cache_read: Some(4_000),
                cache_write: None,
                reasoning: Some(120),
            }),
        };
        store.update_instance(id, &seen).unwrap();
        assert_eq!(store.open_instances().unwrap().0[0].seen, seen);

        // O primeiro fim registrado é o que vale.
        store
            .end_instance(id, Timestamp(5_000), &Ending::Exited(3))
            .unwrap();
        store
            .end_instance(id, Timestamp(9_000), &Ending::Closed)
            .unwrap();
        let record = store.open_instances().unwrap().0.remove(0);
        assert_eq!(record.ended_at, Some(Timestamp(5_000)));
        assert_eq!(record.ending, Some(Ending::Exited(3)));
        assert_eq!(
            record.owner,
            Some(OWNER),
            "a aba segue na tela de quem a abriu"
        );
        assert_eq!(record.seconds(), Some(4));
        assert!(record.open, "a aba continua aberta");

        // Fechada a aba, a execução sai das que voltam e fica na história.
        store.close_instance(id, Timestamp(9_500)).unwrap();
        assert!(store.open_instances().unwrap().0.is_empty());
        assert!(!store.instance_open(id).unwrap());
        let history = store.instance_history(chat.id, 10).unwrap();
        assert_eq!(history.len(), 1);
        assert!(!history[0].open);
        assert_eq!(history[0].ended_at, Some(Timestamp(5_000)));
        assert_eq!(history[0].seen, seen);
        assert_eq!(store.instance_count(chat.id).unwrap(), 1);
        // Uma execução que não existe não está aberta.
        assert!(!store.instance_open(InstanceId(999)).unwrap());
    }

    #[test]
    fn how_an_execution_ended_reads_back_as_it_was_written() {
        let (mut store, chat) = with_chat();
        let endings = [
            Ending::Exited(0),
            Ending::Exited(137),
            Ending::Signaled("SIGKILL".to_string()),
            Ending::Closed,
            Ending::Lost,
        ];
        for ending in &endings {
            let id = store
                .create_instance(&new_instance(chat.id, "Codex"), None)
                .unwrap();
            store.end_instance(id, Timestamp(2_000), ending).unwrap();
        }
        let read: Vec<Ending> = store
            .open_instances()
            .unwrap()
            .0
            .into_iter()
            .filter_map(|record| record.ending)
            .collect();
        assert_eq!(read, endings);
        // Um fim que não foi registrado não vira uma duração.
        let records = store.open_instances().unwrap().0;
        assert_eq!(records[3].seconds(), Some(1));
        assert_eq!(records[4].ended_at, Some(Timestamp(2_000)));
        assert_eq!((records[4].ended(), records[4].seconds()), (None, None));

        // Fechar a aba com o processo em execução conta como fim.
        let id = store
            .create_instance(&new_instance(chat.id, "Codex"), Some(OWNER))
            .unwrap();
        store.close_instance(id, Timestamp(3_000)).unwrap();
        let closed = &store.instance_history(chat.id, 1).unwrap()[0];
        assert_eq!(closed.id, id);
        assert_eq!(closed.ended_at, Some(Timestamp(3_000)));
        assert_eq!(closed.ending, Some(Ending::Closed));
        assert_eq!(closed.owner, None);
    }

    #[test]
    fn token_counts_that_were_not_informed_stay_empty() {
        let (mut store, chat) = with_chat();
        let id = store
            .create_instance(&new_instance(chat.id, "Codex"), None)
            .unwrap();
        let read = |store: &Store| store.open_instances().unwrap().0[0].seen.tokens.clone();
        assert_eq!(read(&store), None, "sem contagem não é zero");

        // Zero informado é zero.
        let zero = Tokens::default();
        store
            .update_instance(
                id,
                &Seen {
                    tokens: Some(zero.clone()),
                    ..Seen::default()
                },
            )
            .unwrap();
        assert_eq!(read(&store), Some(zero));

        // Um número que não cabe na coluna não vira outro número.
        let huge = Tokens {
            input: u64::MAX,
            output: 7,
            ..Tokens::default()
        };
        store
            .update_instance(
                id,
                &Seen {
                    tokens: Some(huge),
                    ..Seen::default()
                },
            )
            .unwrap();
        assert_eq!(read(&store), None);

        // E a contagem volta a ficar vazia quando deixa de existir.
        store.update_instance(id, &Seen::default()).unwrap();
        assert_eq!(read(&store), None);
    }

    #[test]
    fn tabs_come_back_in_their_order_with_the_active_one() {
        let (mut store, chat) = with_chat();
        let other = super::tests::chat(&mut store, chat.session, "Capa");
        let a = store
            .create_instance(&new_instance(chat.id, "Codex"), None)
            .unwrap();
        let b = store
            .create_instance(&new_instance(chat.id, "Codex 2"), None)
            .unwrap();
        let c = store
            .create_instance(&new_instance(other.id, "Claude"), None)
            .unwrap();
        let order = |store: &Store| -> Vec<InstanceId> {
            store
                .open_instances()
                .unwrap()
                .0
                .iter()
                .map(|record| record.id)
                .collect()
        };
        // Por chat e, dentro dele, na ordem em que as abas foram abertas.
        assert_eq!(order(&store), [a, b, c]);
        assert!(store.active_instances().unwrap().is_empty());

        store.arrange_instances(chat.id, &[b, a], Some(b)).unwrap();
        assert_eq!(order(&store), [b, a, c]);
        assert_eq!(store.active_instances().unwrap(), [(chat.id, b)]);
        // A ordem de um chat não mexe nas abas de outro, nem quando o
        // identificador de uma delas é informado por engano.
        store.arrange_instances(other.id, &[a, c], None).unwrap();
        assert_eq!(order(&store), [b, a, c]);
        assert_eq!(store.active_instances().unwrap(), [(chat.id, b)]);

        // Uma aba nova entra depois das que estão abertas.
        store.close_instance(a, Timestamp(1)).unwrap();
        let d = store
            .create_instance(&new_instance(chat.id, "Codex 3"), None)
            .unwrap();
        assert_eq!(order(&store), [b, d, c]);
        // A história do chat são as execuções que terminaram, da mais nova
        // para a mais antiga; o limite vale depois de as outras saírem.
        let history = |store: &Store, limit| -> Vec<InstanceId> {
            store
                .instance_history(chat.id, limit)
                .unwrap()
                .iter()
                .map(|record| record.id)
                .collect()
        };
        assert_eq!(history(&store, 2), [a]);
        store
            .end_instance(b, Timestamp(2), &Ending::Exited(0))
            .unwrap();
        // `d` está em execução e é a mais nova: não ocupa lugar na lista. A
        // de outro chat (`c`) não entra.
        assert_eq!(history(&store, 2), [b, a]);
        assert_eq!(history(&store, 1), [b]);
        store.close_instance(d, Timestamp(4)).unwrap();
        assert_eq!(history(&store, 10), [d, b, a]);
    }

    #[test]
    fn executions_and_prompts_go_away_with_the_chat_and_with_the_session() {
        let (mut store, chat) = with_chat();
        let other = super::tests::chat(&mut store, chat.session, "Capa");
        for target in [chat.id, other.id] {
            store
                .create_instance(&new_instance(target, "Codex"), None)
                .unwrap();
            store.add_prompt(target, "oi", Timestamp(1), 10).unwrap();
            store.save_draft(target, "rascunho").unwrap();
        }
        store.delete_chat(chat.id).unwrap();
        assert_eq!(store.instance_count(chat.id).unwrap(), 0);
        assert!(store.prompts(chat.id, 10).unwrap().is_empty());
        assert_eq!(store.open_instances().unwrap().0.len(), 1);
        assert_eq!(store.prompts(other.id, 10).unwrap(), ["oi"]);
        assert_eq!(
            store.drafts().unwrap(),
            [(other.id, "rascunho".to_string())]
        );

        store.delete_session(chat.session).unwrap();
        assert!(store.open_instances().unwrap().0.is_empty());
        assert!(store.prompts(other.id, 10).unwrap().is_empty());
        assert!(store.drafts().unwrap().is_empty());
        let rows: i64 = store
            .conn
            .query_row(
                "SELECT (SELECT count(*) FROM instances) + (SELECT count(*) FROM prompts)",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(rows, 0);
    }

    #[test]
    fn the_prompt_history_keeps_the_newest_of_each_chat_in_order() {
        let (mut store, chat) = with_chat();
        let other = super::tests::chat(&mut store, chat.session, "Capa");
        for n in 0..7 {
            store
                .add_prompt(chat.id, &format!("prompt {n}"), Timestamp(n), 5)
                .unwrap();
        }
        // Uma linha de comando escrita antes não é o prompt inicial.
        assert_eq!(store.first_prompt(other.id).unwrap(), None);
        for (n, line) in ["/usage", "//status", "/help"].iter().enumerate() {
            store
                .add_prompt(other.id, line, Timestamp(20 + n as i64), 2)
                .unwrap();
        }
        // Sem nenhum prompt para o agente, não há prompt inicial — e o
        // histórico continua sendo aparado.
        assert_eq!(store.first_prompt(other.id).unwrap(), None);
        assert_eq!(store.prompts(other.id, 100).unwrap(), ["//status", "/help"]);
        for (n, line) in ["corrigir o login", "/usage", "e os testes", "/help"]
            .iter()
            .enumerate()
        {
            store
                .add_prompt(other.id, line, Timestamp(30 + n as i64), 2)
                .unwrap();
        }
        assert_eq!(
            store.first_prompt(other.id).unwrap().as_deref(),
            Some("corrigir o login")
        );
        assert_eq!(
            store.prompts(other.id, 100).unwrap(),
            ["corrigir o login", "e os testes", "/help"]
        );
        let other = super::tests::chat(&mut store, chat.session, "Rodapé");
        store
            .add_prompt(other.id, "do outro chat", Timestamp(9), 5)
            .unwrap();
        // Ficam os cinco mais recentes, do mais antigo para o mais novo — e
        // o primeiro de todos, que é o prompt inicial do chat.
        assert_eq!(
            store.prompts(chat.id, 5).unwrap(),
            ["prompt 2", "prompt 3", "prompt 4", "prompt 5", "prompt 6"]
        );
        assert_eq!(
            store.prompts(chat.id, 100).unwrap(),
            [
                "prompt 0", "prompt 2", "prompt 3", "prompt 4", "prompt 5", "prompt 6"
            ]
        );
        assert_eq!(
            store.first_prompt(chat.id).unwrap().as_deref(),
            Some("prompt 0")
        );
        assert_eq!(store.first_prompt(ChatId(999)).unwrap(), None);
        // Quem pede menos recebe os últimos, ainda em ordem.
        assert_eq!(store.prompts(chat.id, 2).unwrap(), ["prompt 5", "prompt 6"]);
        assert_eq!(store.prompts(other.id, 100).unwrap(), ["do outro chat"]);
        // Texto com quebras de linha e aspas volta como foi.
        let odd = "linha 1\nlinha \"2\"; DROP TABLE prompts; --";
        store.add_prompt(other.id, odd, Timestamp(10), 5).unwrap();
        assert_eq!(store.prompts(other.id, 1).unwrap(), [odd]);
    }

    #[test]
    fn drafts_are_saved_and_cleared_by_chat() {
        let (mut store, chat) = with_chat();
        assert!(store.drafts().unwrap().is_empty());
        store.save_draft(chat.id, "corrigir o\nlogin").unwrap();
        assert_eq!(
            store.drafts().unwrap(),
            [(chat.id, "corrigir o\nlogin".to_string())]
        );
        store.save_draft(chat.id, "").unwrap();
        assert!(store.drafts().unwrap().is_empty());
        // Os dados do chat não mudam com o rascunho.
        assert_eq!(store.chats().unwrap()[0].name, "Login");
    }

    #[test]
    fn the_team_mode_is_kept_by_project_and_leaves_with_it() {
        let mut store = store();
        let session = |store: &mut Store, name: &str| {
            store
                .create_session(name, Path::new("/projeto"), Timestamp(1))
                .unwrap()
                .id
        };
        let (a, b) = (session(&mut store, "a"), session(&mut store, "b"));
        for id in [a, b] {
            store.set_team(id, true, Timestamp(2)).unwrap();
        }
        assert_eq!(store.team_projects().unwrap(), [a, b]);
        // Não é uma configuração.
        assert!(store.settings().unwrap().is_empty());
        store.set_team(a, false, Timestamp(3)).unwrap();
        store.delete_session(b).unwrap();
        assert!(store.team_projects().unwrap().is_empty());
    }

    #[test]
    fn settings_changed_inside_the_clt_are_kept_by_key() {
        let mut store = store();
        assert!(store.settings().unwrap().is_empty());
        store
            .set_setting("terminal.scrollback", "500", Timestamp(1))
            .unwrap();
        store
            .set_setting("interface.blink", "false", Timestamp(2))
            .unwrap();
        store
            .set_setting("terminal.scrollback", "900", Timestamp(3))
            .unwrap();
        let pair = |key: &str, value: &str| (key.to_string(), value.to_string());
        assert_eq!(
            store.settings().unwrap(),
            [
                pair("interface.blink", "false"),
                pair("terminal.scrollback", "900")
            ]
        );
        store.unset_setting("interface.blink").unwrap();
        store.unset_setting("nunca.existiu").unwrap();
        assert_eq!(
            store.settings().unwrap(),
            [pair("terminal.scrollback", "900")]
        );
    }

    #[test]
    fn leaving_the_clt_saves_everything_at_once() {
        let (mut store, chat) = with_chat();
        let running = store
            .create_instance(&new_instance(chat.id, "Codex"), Some(OWNER))
            .unwrap();
        let exited = store
            .create_instance(&new_instance(chat.id, "Codex 2"), Some(OWNER))
            .unwrap();
        store
            .end_instance(exited, Timestamp(2_000), &Ending::Exited(1))
            .unwrap();
        // O processo terminou, mas a aba segue na tela de quem a abriu.
        assert_eq!(store.open_instances().unwrap().0[1].owner, Some(OWNER));
        // Uma aba guardada, que este CLT tinha na tela sem nunca retomar.
        let other = super::tests::chat(&mut store, chat.session, "Capa");
        let kept = store
            .create_instance(&new_instance(other.id, "Claude"), Some(OWNER))
            .unwrap();
        store
            .end_instance(kept, Timestamp(1_500), &Ending::Closed)
            .unwrap();
        let seen = Seen {
            session: Some("abc".to_string()),
            ..Seen::default()
        };
        let state = ExitState {
            instances: vec![
                (running, seen.clone(), true),
                (exited, Seen::default(), false),
            ],
            tabs: vec![(chat.id, vec![exited, running], Some(running))],
            drafts: vec![(chat.id, "pela metade".to_string())],
            owner: Some(OWNER),
        };
        store.save_exit(&state, Timestamp(7_000)).unwrap();

        let open = store.open_instances().unwrap().0;
        assert_eq!(
            open.iter().map(|record| record.id).collect::<Vec<_>>(),
            [exited, running, kept]
        );
        // O rascunho e a aba ativa de um chat que não está no estado de
        // saída ficam como estavam.
        assert_eq!(store.drafts().unwrap().len(), 1);
        // A que estava em execução terminou com o CLT; a outra já tinha
        // terminado, e o fim dela não muda.
        assert_eq!(open[1].ended_at, Some(Timestamp(7_000)));
        assert_eq!(open[1].ending, Some(Ending::Closed));
        assert_eq!(open[1].seen, seen);
        assert_eq!(open[0].ended_at, Some(Timestamp(2_000)));
        assert_eq!(open[0].ending, Some(Ending::Exited(1)));
        assert!(open.iter().all(|record| record.owner.is_none()));
        assert_eq!(store.active_instances().unwrap(), [(chat.id, running)]);
        assert_eq!(
            store.drafts().unwrap(),
            [(chat.id, "pela metade".to_string())]
        );
    }

    #[test]
    fn a_stored_execution_this_version_does_not_understand_is_skipped_not_deleted() {
        let (mut store, chat) = with_chat();
        let good = store
            .create_instance(&new_instance(chat.id, "Codex"), None)
            .unwrap();
        for (column, value) in [("provider", "outro-cli"), ("mode", "teleporte")] {
            let id = store
                .create_instance(&new_instance(chat.id, "Estranho"), None)
                .unwrap();
            store
                .conn
                .execute(
                    &format!("UPDATE instances SET {column} = ?1 WHERE id = ?2"),
                    params![value, id.0],
                )
                .unwrap();
        }
        // Um dono fora do formato só deixa de ser dono.
        store
            .conn
            .execute(
                "UPDATE instances SET owner = 'não é um processo' WHERE id = ?1",
                params![good.0],
            )
            .unwrap();
        let (open, skipped) = store.open_instances().unwrap();
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].id, good);
        assert_eq!(open[0].owner, None);
        assert_eq!(skipped.len(), 2);
        assert!(skipped[0].contains("provedor desconhecido"), "{skipped:?}");
        assert!(skipped[1].contains("modo de abertura desconhecido"));
        // Nada foi apagado.
        assert_eq!(store.instance_count(chat.id).unwrap(), 3);
        // A história também deixa as ilegíveis de fora.
        store
            .conn
            .execute("UPDATE instances SET ended_at = 5", [])
            .unwrap();
        assert_eq!(store.instance_history(chat.id, 10).unwrap().len(), 1);
        // E quem toma as abas ao abrir também: ficam onde estão.
        let claimed = store
            .claim_instances(Some(OWNER), Timestamp(9), &|_| false)
            .unwrap();
        assert_eq!(claimed.records.len(), 1);
        assert_eq!(claimed.skipped.len(), 2);
        assert_eq!(store.instance_count(chat.id).unwrap(), 3);
    }

    #[test]
    fn a_tab_belongs_to_the_clt_that_has_it_on_screen() {
        let (mut store, chat) = with_chat();
        const OTHER: Owner = Owner {
            pid: 7,
            started: 70,
        };
        const GONE: Owner = Owner {
            pid: 8,
            started: 80,
        };
        const ME: Owner = Owner {
            pid: 9,
            started: 90,
        };
        let mut open = |label: &str, owner: Option<Owner>, ended: bool| {
            let id = store
                .create_instance(&new_instance(chat.id, label), owner)
                .unwrap();
            if ended {
                store
                    .end_instance(id, Timestamp(2_000), &Ending::Exited(0))
                    .unwrap();
            }
            id
        };
        // Em outro CLT aberto: uma em execução e uma cujo processo terminou
        // mas segue na tela dele.
        open("lá, rodando", Some(OTHER), false);
        open("lá, terminada", Some(OTHER), true);
        // De ninguém: guardada por um CLT que saiu normalmente.
        let free = open("guardada", None, true);
        // De um CLT que não existe mais: uma interrompida, uma terminada.
        let lost = open("interrompida", Some(GONE), false);
        let ended = open("terminada", Some(GONE), true);

        let alive = |owner: Owner| owner == OTHER;
        let claimed = store
            .claim_instances(Some(ME), Timestamp(9_000), &alive)
            .unwrap();
        assert_eq!(claimed.elsewhere, 2);
        assert_eq!(
            claimed
                .records
                .iter()
                .map(|record| record.id)
                .collect::<Vec<_>>(),
            [free, lost, ended]
        );
        assert!(claimed.records.iter().all(|r| r.owner == Some(ME)));
        // A interrompida não ganha uma hora de término inventada.
        assert_eq!(claimed.records[1].ending, Some(Ending::Lost));
        assert_eq!(claimed.records[1].ended(), None);
        assert_eq!(claimed.records[2].ending, Some(Ending::Exited(0)));
        assert_eq!(claimed.records[2].ended(), Some(Timestamp(2_000)));

        // Um terceiro CLT, aberto enquanto os dois vivem, não fica com nada.
        const THIRD: Owner = Owner {
            pid: 10,
            started: 100,
        };
        let both = |owner: Owner| owner == OTHER || owner == ME;
        let third = store
            .claim_instances(Some(THIRD), Timestamp(9_500), &both)
            .unwrap();
        assert_eq!((third.records.len(), third.elsewhere), (0, 5));

        // Quando este sai, o que era dele fica livre para o próximo.
        let state = ExitState {
            owner: Some(ME),
            ..ExitState::default()
        };
        store.save_exit(&state, Timestamp(9_800)).unwrap();
        let next = store
            .claim_instances(Some(THIRD), Timestamp(9_900), &alive)
            .unwrap();
        assert_eq!((next.records.len(), next.elsewhere), (3, 2));
        // O fim registrado antes não muda ao trocar de dono.
        assert_eq!(next.records[1].ending, Some(Ending::Lost));
    }

    #[test]
    fn a_resumed_conversation_replaces_its_tab_or_nothing_changes() {
        let (mut store, chat) = with_chat();
        let old = store
            .create_instance(&new_instance(chat.id, "Codex"), Some(OWNER))
            .unwrap();
        store
            .end_instance(old, Timestamp(2_000), &Ending::Closed)
            .unwrap();
        let new = store
            .reopen_instance(
                old,
                &new_instance(chat.id, "Codex"),
                Some(OWNER),
                Timestamp(3_000),
            )
            .unwrap();
        let open = store.open_instances().unwrap().0;
        assert_eq!(open.iter().map(|r| r.id).collect::<Vec<_>>(), [new]);
        assert!(!store.instance_open(old).unwrap());
        // A anterior fica na história, com o fim que já tinha.
        let history = store.instance_history(chat.id, 5).unwrap();
        assert_eq!(history[0].id, old);
        assert_eq!(history[0].ended_at, Some(Timestamp(2_000)));

        // Se a nova não pôde ser gravada (aqui, o chat não existe), a
        // anterior continua guardada: é ela que volta na próxima vez.
        let failed = store.reopen_instance(
            new,
            &new_instance(ChatId(999), "Codex"),
            Some(OWNER),
            Timestamp(4_000),
        );
        assert!(failed.is_err());
        assert!(store.instance_open(new).unwrap());
        assert_eq!(store.open_instances().unwrap().0.len(), 1);
    }

    #[test]
    fn recording_an_execution_waits_for_another_clt_that_is_writing() {
        // A posição da aba é lida antes de gravar. Sem pedir a trava de
        // escrita logo de início, a gravação de outro CLT no meio fazia
        // esta falhar na hora ("database is locked"), sem esperar.
        let dir = std::env::temp_dir().join(format!("clt-store-wait-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("clt.db");
        let mut store = Store::open(&path).unwrap();
        let session = store
            .create_session("A", Path::new("/a"), Timestamp(1))
            .unwrap();
        let chat = chat(&mut store, session.id, "Login");
        let (locked, wait) = std::sync::mpsc::channel();
        let other = {
            let path = path.clone();
            std::thread::spawn(move || {
                let conn = Connection::open(&path).unwrap();
                conn.execute_batch("BEGIN IMMEDIATE; UPDATE chats SET name = name;")
                    .unwrap();
                locked.send(()).unwrap();
                std::thread::sleep(Duration::from_millis(250));
                conn.execute_batch("COMMIT;").unwrap();
            })
        };
        wait.recv().unwrap();
        let started = std::time::Instant::now();
        let id = store.create_instance(&new_instance(chat.id, "Codex"), Some(OWNER));
        other.join().unwrap();
        assert!(id.is_ok(), "{id:?}");
        assert!(
            started.elapsed() >= Duration::from_millis(150),
            "não esperou"
        );
        assert_eq!(store.open_instances().unwrap().0.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_cell_that_cannot_be_read_does_not_hide_the_rest() {
        // Um valor de outro tipo em uma célula (um banco mexido por fora)
        // tira de cena só aquela linha.
        let (mut store, chat) = with_chat();
        let other = super::tests::chat(&mut store, chat.session, "Capa");
        let tab = store
            .create_instance(&new_instance(chat.id, "Codex"), None)
            .unwrap();
        store.arrange_instances(chat.id, &[tab], Some(tab)).unwrap();
        store.save_draft(chat.id, "pela metade").unwrap();
        store
            .set_setting("terminal.scrollback", "900", Timestamp(1))
            .unwrap();
        store
            .conn
            .execute_batch(&format!(
                "UPDATE chats SET active_instance = 'x', draft = x'00ff' WHERE id = {};
                 INSERT INTO settings (key, value, updated_at) VALUES ('log.level', x'00ff', 1);",
                other.id.0
            ))
            .unwrap();
        assert_eq!(store.active_instances().unwrap(), [(chat.id, tab)]);
        assert_eq!(
            store.drafts().unwrap(),
            [(chat.id, "pela metade".to_string())]
        );
        assert_eq!(
            store.settings().unwrap(),
            [("terminal.scrollback".to_string(), "900".to_string())]
        );
    }

    #[test]
    fn a_database_from_before_persistence_keeps_its_data_and_gains_the_new_tables() {
        let dir = std::env::temp_dir().join(format!("clt-store-v4-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("clt.db");
        {
            // Um banco como o da Fase 7: esquema 4.
            let conn = Connection::open(&path).unwrap();
            for schema in [SCHEMA_V1, SCHEMA_V2, SCHEMA_V3, SCHEMA_V4] {
                conn.execute_batch(schema).unwrap();
            }
            conn.execute(
                "INSERT INTO sessions (name, project_dir, created_at, last_activity_at)
                 VALUES ('App', '/projetos/app', 1, 1)",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO chats (session_id, name, work_dir, created_at, last_activity_at,
                                    auto_name)
                 VALUES (1, 'Login', '/projetos/app', 2, 2, 0)",
                [],
            )
            .unwrap();
            conn.pragma_update(None, "user_version", 4).unwrap();
        }
        let mut store = Store::open(&path).expect("migrar");
        let version: i32 = store
            .conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
        assert_eq!(store.sessions().unwrap()[0].name, "App");
        let chats = store.chats().unwrap();
        assert_eq!(chats[0].name, "Login");
        // O que é novo nasce vazio e já pode ser usado.
        assert!(store.open_instances().unwrap().0.is_empty());
        assert!(store.drafts().unwrap().is_empty());
        assert!(store.settings().unwrap().is_empty());
        assert!(store.active_instances().unwrap().is_empty());
        let id = store
            .create_instance(&new_instance(chats[0].id, "Codex"), Some(OWNER))
            .unwrap();
        store
            .add_prompt(chats[0].id, "oi", Timestamp(3), 10)
            .unwrap();
        drop(store);

        // Reabrir não migra de novo nem perde o que foi gravado.
        let store = Store::open(&path).expect("reabrir");
        assert_eq!(store.open_instances().unwrap().0[0].id, id);
        assert_eq!(store.prompts(chats[0].id, 10).unwrap(), ["oi"]);
        drop(store);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_conversation_of_a_chat_tab_is_kept_with_its_instance() {
        let mut store = Store::open_in_memory().unwrap();
        // Uma execução qualquer, direto no banco, para ter a quem pertencer.
        store
            .conn
            .execute_batch(
                "INSERT INTO sessions (id, project_dir, created_at, updated_at)
                     VALUES (1, '/p', 0, 0);",
            )
            .ok();
        let chat: Option<i64> = store
            .conn
            .query_row("SELECT id FROM chats LIMIT 1", [], |row| row.get(0))
            .optional()
            .unwrap();
        let Some(chat) = chat else {
            // Sem chat neste banco vazio, só a ausência é conferida.
            assert_eq!(store.talk(InstanceId(1)).unwrap(), None);
            return;
        };
        store
            .conn
            .execute(
                "INSERT INTO instances (id, chat_id, profile_id, profile_name, provider, label,
                     mode, started_at) VALUES (10, ?1, 1, 'p', 'codex', 'l', 'new', 0),
                     (11, ?1, 1, 'p', 'codex', 'l', 'new', 0)",
                params![chat],
            )
            .unwrap();
        let (old, new) = (InstanceId(10), InstanceId(11));
        assert_eq!(store.talk(old).unwrap(), None);
        store
            .save_talk(old, "[1]", None, None, Timestamp(1))
            .unwrap();
        store
            .save_talk(old, "[2]", Some("auto"), None, Timestamp(2))
            .unwrap();
        assert_eq!(
            store.talk(old).unwrap(),
            Some(("[2]".to_string(), Some("auto".to_string())))
        );
        // Retomada: a conversa passa para a execução nova.
        store
            .save_talk(new, "[3]", None, Some(old), Timestamp(3))
            .unwrap();
        assert_eq!(store.talk(old).unwrap(), None);
        assert_eq!(store.talk(new).unwrap(), Some(("[3]".to_string(), None)));
        store.drop_talk(new).unwrap();
        assert_eq!(store.talk(new).unwrap(), None);
    }

    #[test]
    fn a_database_from_version_8_gains_the_roles_and_keeps_its_profiles() {
        let dir = std::env::temp_dir().join(format!("clt-store-v8-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("clt.db");
        {
            let mut store = Store::open(&path).unwrap();
            store
                .create_profile(&custom_profile(), Timestamp(1))
                .unwrap();
            // Como a versão anterior deixou: sem a tabela.
            store
                .conn
                .execute_batch("DROP TABLE roles; ALTER TABLE talks DROP COLUMN mode;")
                .unwrap();
            store.conn.pragma_update(None, "user_version", 8).unwrap();
        }
        let mut store = Store::open(&path).expect("migrar");
        assert_eq!(store.profiles().unwrap().len(), 4);
        let (roles, skipped) = store.load_roles().unwrap();
        assert_eq!(roles.len(), BUILTIN.len());
        assert!(roles.iter().all(Role::is_original) && skipped.is_empty());
        // Uma removida não volta ao reabrir.
        store.delete_role(roles[0].id).unwrap();
        drop(store);
        let store = Store::open(&path).expect("reabrir");
        assert_eq!(store.load_roles().unwrap().0.len(), BUILTIN.len() - 1);
        drop(store);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_stored_role_that_does_not_pass_the_check_is_left_out() {
        let mut store = Store::open_in_memory().unwrap();
        store
            .conn
            .execute_batch(
                "INSERT INTO roles (name, instructions, builtin, created_at, updated_at)
                 VALUES ('Vazia', NULL, 'de-outra-versao', 1, 1), ('Boa', 'Faça.', NULL, 1, 1);",
            )
            .unwrap();
        let (roles, skipped) = store.load_roles().unwrap();
        assert_eq!(roles.last().map(|role| role.name.as_str()), Some("Boa"));
        assert_eq!((roles.len(), skipped.len()), (BUILTIN.len() + 1, 1));
        let settings = RoleSettings::checked("Outra", "x", None).unwrap();
        assert!(matches!(
            store.update_role(RoleId(999), &settings, Timestamp(1)),
            Err(StoreError::Missing(_))
        ));
    }
}
