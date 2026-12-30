//! O arquivo de sessão que o Codex grava (`rollout-…-<id>.jsonl`).
//!
//! Formato conferido com `codex-cli 0.180.0`, em arquivos gravados por ele:
//! uma linha JSON por registro. Interessam dois:
//!
//! - `{"type":"event_msg","payload":{"type":"token_count","info":{…},
//!   "rate_limits":{…}}}` — os totais da conversa (`total_token_usage`), o
//!   uso da última resposta (`last_token_usage`), a janela de contexto do
//!   modelo (`model_context_window`) e os limites da assinatura;
//! - `{"type":"turn_context","payload":{"model":…,"effort":…}}` — o modelo
//!   e o esforço de cada rodada.
//!
//! O formato não é documentado: um campo que não estiver onde se espera
//! fica sem valor (N/D na interface), e nada é deduzido.

use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::agents::is_session_id;
use crate::agents::usage::{
    Cursor, Limit, MAX_NAME, SessionUsage, Tokens, clean, permille, window_label,
};

/// Quanto do fim do arquivo é lido: os registros de consumo são pequenos e
/// o mais recente fica perto do fim.
const TAIL_BYTES: u64 = 4 * 1024 * 1024;
/// Quantas entradas de diretório são examinadas à procura do arquivo.
const MAX_ENTRIES: usize = 50_000;

/// Lê o consumo da sessão `session` (o identificador ou o começo dele).
pub fn read(
    dir: &Path,
    session: &str,
    cursor: &mut Cursor,
) -> Result<Option<SessionUsage>, String> {
    if !is_session_id(session, false) {
        return Err(
            crate::tr!("invalid session id", "identificador de sessão inválido").to_string(),
        );
    }
    // O arquivo já localizado só serve se for o desta sessão: dentro do
    // Codex o usuário pode começar ou retomar outra conversa, e o
    // identificador muda.
    let serves = |path: &PathBuf| names(path, session) && path.exists();
    if !cursor.path.as_ref().is_some_and(serves) {
        cursor.path = locate(dir, session);
    }
    let Some(path) = cursor.path.as_ref() else {
        return Ok(None);
    };
    let bytes = tail(path).map_err(|error| {
        crate::trf!(
            "read the session file: {error}",
            "ler o arquivo de sessão: {error}"
        )
    })?;
    Ok(Some(parse(&bytes)))
}

/// Procura `rollout-…-<session…>.jsonl` em `dir/sessions/ano/mês/dia`, dos
/// dias mais recentes para os mais antigos.
fn locate(dir: &Path, session: &str) -> Option<PathBuf> {
    search(dir, session).0
}

/// O arquivo da sessão, e se a procura viu **tudo** o que havia para ver.
/// Só uma procura completa que não achou nada diz que o arquivo não existe:
/// uma pasta que não pôde ser lida, ou mais entradas que o limite, deixam a
/// pergunta sem resposta.
fn search(dir: &Path, session: &str) -> (Option<PathBuf>, bool) {
    let mut budget = MAX_ENTRIES;
    let mut complete = true;
    let mut newest_first = |path: &Path| -> Vec<PathBuf> {
        let entries = match fs::read_dir(path) {
            Ok(entries) => entries,
            // Sem a pasta, não há sessões ali: isso é uma resposta.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
            Err(_) => {
                complete = false;
                return Vec::new();
            }
        };
        let mut found = Vec::new();
        for entry in entries {
            if found.len() >= budget {
                complete = false;
                break;
            }
            match entry {
                Ok(entry) => found.push(entry.path()),
                Err(_) => complete = false,
            }
        }
        budget = budget.saturating_sub(found.len());
        found.sort_unstable_by(|a, b| b.cmp(a));
        found
    };
    for year in newest_first(&dir.join("sessions")) {
        for month in newest_first(&year) {
            for day in newest_first(&month) {
                for file in newest_first(&day) {
                    if names(&file, session) {
                        return (Some(file), true);
                    }
                }
            }
        }
    }
    (None, complete)
}

/// O Codex gravou o arquivo da sessão `session`? `None`: não deu para
/// saber (identificador inválido, pasta ilegível, arquivos demais).
///
/// Visto com o Codex 0.180.0: uma sessão **sem mensagens** só ganha arquivo
/// quando o Codex termina por conta própria (ele então escreve "To continue
/// this session, run: codex resume …"); encerrado por quem o abriu, não
/// grava nada, e `codex resume <id>` responde "No saved session found".
pub fn exists(dir: &Path, session: &str) -> Option<bool> {
    if !is_session_id(session, true) {
        return None;
    }
    match search(dir, session) {
        (Some(_), _) => Some(true),
        (None, true) => Some(false),
        (None, false) => None,
    }
}

/// `path` é o arquivo da sessão `session` (o identificador ou o começo
/// dele)? O nome é `rollout-<data>-<identificador>.jsonl`.
fn names(path: &Path, session: &str) -> bool {
    id_in_name(path).is_some_and(|id| id.starts_with(session))
}

/// O identificador que o nome do arquivo traz: os 36 últimos caracteres
/// antes da extensão.
fn id_in_name(path: &Path) -> Option<&str> {
    let name = path.file_name().and_then(|name| name.to_str())?;
    name.strip_prefix("rollout-")
        .and_then(|rest| rest.strip_suffix(".jsonl"))
        .and_then(|stem| stem.len().checked_sub(36).and_then(|at| stem.get(at..)))
        .filter(|id| is_session_id(id, true))
}

/// O identificador inteiro da sessão `session` (ele mesmo ou o começo
/// dele), tirado do nome do arquivo que o Codex gravou. `None`: não há
/// arquivo dessa sessão.
pub fn whole_id(dir: &Path, session: &str) -> Option<String> {
    if !is_session_id(session, false) {
        return None;
    }
    let file = locate(dir, session)?;
    id_in_name(&file).map(str::to_string)
}

/// O fim do arquivo, a partir do começo de uma linha.
fn tail(path: &Path) -> std::io::Result<Vec<u8>> {
    let mut file = File::open(path)?;
    let length = file.metadata()?.len();
    let start = length.saturating_sub(TAIL_BYTES);
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::new();
    file.take(TAIL_BYTES).read_to_end(&mut bytes)?;
    if start > 0 {
        // A leitura começou no meio de uma linha: ela é descartada.
        let first = bytes
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(bytes.len(), |at| at + 1);
        bytes.drain(..first);
    }
    Ok(bytes)
}

/// Junta, das linhas mais recentes para as mais antigas, o último registro
/// de cada tipo.
fn parse(bytes: &[u8]) -> SessionUsage {
    let mut usage = SessionUsage::default();
    let (mut counted, mut limited, mut contexted) = (false, false, false);
    for line in bytes.rsplit(|byte| *byte == b'\n') {
        if counted && limited && contexted {
            break;
        }
        let wanted = (!counted || !limited) && contains(line, b"\"token_count\"")
            || !contexted && contains(line, b"\"turn_context\"");
        if !wanted {
            continue;
        }
        let Ok(record) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        let payload = &record["payload"];
        match record["type"].as_str() {
            Some("turn_context") if !contexted => {
                usage.model = text(&payload["model"]);
                usage.effort = text(&payload["effort"]);
                contexted = usage.model.is_some();
            }
            Some("event_msg") if payload["type"].as_str() == Some("token_count") => {
                let info = &payload["info"];
                if !counted && info.is_object() {
                    counted = read_counts(info, &mut usage);
                }
                let limits = &payload["rate_limits"];
                if !limited && limits.is_object() {
                    read_limits(limits, &mut usage);
                    limited = true;
                }
            }
            _ => {}
        }
    }
    usage
}

fn read_counts(info: &Value, usage: &mut SessionUsage) -> bool {
    let total = &info["total_token_usage"];
    let (Some(input), Some(output)) = (
        total["input_tokens"].as_u64(),
        total["output_tokens"].as_u64(),
    ) else {
        return false;
    };
    usage.counted = true;
    usage.tokens = Tokens {
        input,
        output,
        cache_read: total["cached_input_tokens"].as_u64(),
        cache_write: total["cache_write_input_tokens"].as_u64(),
        reasoning: total["reasoning_output_tokens"].as_u64(),
    };
    // O Codex chama de "tokens na janela de contexto" o total da última
    // resposta (`TokenUsage::tokens_in_context_window`).
    usage.context_tokens = info["last_token_usage"]["total_tokens"].as_u64();
    usage.context_window = info["model_context_window"]
        .as_u64()
        .filter(|size| *size > 0);
    true
}

fn read_limits(limits: &Value, usage: &mut SessionUsage) {
    for key in ["primary", "secondary"] {
        let window = &limits[key];
        if !window.is_object() {
            continue;
        }
        let used = window["used_percent"].as_f64();
        usage.limits.push(Limit {
            label: window["window_minutes"]
                .as_i64()
                .map_or_else(|| crate::tr!("window", "janela").to_string(), window_label),
            left_permille: used.and_then(|used| permille(100.0 - used.clamp(0.0, 100.0), 100.0)),
            resets_at: window["resets_at"].as_i64(),
        });
    }
    usage.plan = text(&limits["plan_type"]);
    let credits = &limits["credits"];
    usage.credits = match (credits["unlimited"].as_bool(), text(&credits["balance"])) {
        (Some(true), _) => Some("ilimitados".to_string()),
        (_, Some(balance)) => Some(balance),
        _ => None,
    };
}

fn text(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(|text| clean(text, MAX_NAME))
        .filter(|text| !text.is_empty())
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "01a2be76-daf6-7cd3-8b04-b1322a445aac";

    fn home(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("clt-rollout-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("sessions/2026/12/28")).unwrap();
        dir
    }

    fn count(input: u64, output: u64, last: u64) -> String {
        format!(
            "{{\"type\":\"event_msg\",\"payload\":{{\"type\":\"token_count\",\"info\":{{\
             \"total_token_usage\":{{\"input_tokens\":{input},\"cached_input_tokens\":81058,\
             \"cache_write_input_tokens\":0,\"output_tokens\":{output},\
             \"reasoning_output_tokens\":120,\"total_tokens\":{}}},\
             \"last_token_usage\":{{\"total_tokens\":{last}}},\"model_context_window\":258400}},\
             \"rate_limits\":{{\"primary\":{{\"used_percent\":12.5,\"window_minutes\":300,\
             \"resets_at\":1799021474}},\"secondary\":{{\"used_percent\":36.0,\
             \"window_minutes\":10080,\"resets_at\":1799500000}},\
             \"credits\":{{\"has_credits\":true,\"unlimited\":false,\"balance\":\"12.50\"}},\
             \"plan_type\":\"pro\"}}}}}}",
            input + output
        )
    }

    #[test]
    fn the_latest_records_of_the_session_are_read() {
        let dir = home("ultimo");
        let lines = [
            r#"{"type":"session_meta","payload":{"id":"x"}}"#.to_string(),
            r#"{"type":"turn_context","payload":{"model":"modelo-a","effort":"low"}}"#.to_string(),
            count(100, 10, 110),
            r#"{"type":"turn_context","payload":{"model":"modelo-b","effort":"high"}}"#.to_string(),
            count(93_030, 3_322, 22_459),
            r#"{"type":"response_item","payload":{"type":"message"}}"#.to_string(),
        ];
        let file = dir.join(format!(
            "sessions/2026/12/28/rollout-2026-12-28T17-56-03-{ID}.jsonl"
        ));
        fs::write(&file, lines.join("\n") + "\n").unwrap();

        let mut cursor = Cursor::default();
        // O começo do identificador basta para achar o arquivo.
        let usage = read(&dir, &ID[..29], &mut cursor)
            .expect("leitura")
            .expect("arquivo encontrado");
        assert_eq!(cursor.path.as_deref(), Some(file.as_path()));
        assert_eq!(usage.model.as_deref(), Some("modelo-b"));
        assert_eq!(usage.effort.as_deref(), Some("high"));
        assert!(usage.counted);
        assert_eq!(usage.tokens.input, 93_030);
        assert_eq!(usage.tokens.output, 3_322);
        assert_eq!(usage.tokens.cache_read, Some(81_058));
        assert_eq!(usage.tokens.cache_write, Some(0));
        assert_eq!(usage.tokens.reasoning, Some(120));
        assert_eq!(usage.context_tokens, Some(22_459));
        assert_eq!(usage.context_window, Some(258_400));
        assert_eq!(usage.plan.as_deref(), Some("pro"));
        assert_eq!(usage.credits.as_deref(), Some("12.50"));
        assert_eq!(
            usage.limits,
            [
                Limit {
                    label: "janela de 5 h".to_string(),
                    left_permille: Some(875),
                    resets_at: Some(1_799_021_474),
                },
                Limit {
                    label: "janela de 7 dias".to_string(),
                    left_permille: Some(640),
                    resets_at: Some(1_799_500_000),
                },
            ]
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_session_without_a_file_or_without_records_has_no_numbers() {
        let dir = home("vazio");
        let mut cursor = Cursor::default();
        assert_eq!(read(&dir, ID, &mut cursor), Ok(None));
        // Um identificador que não é um identificador não vira caminho.
        assert!(read(&dir, "../../etc", &mut cursor).is_err());

        let file = dir.join(format!(
            "sessions/2026/12/28/rollout-2026-12-28T10-00-00-{ID}.jsonl"
        ));
        fs::write(
            &file,
            "{\"type\":\"session_meta\"}\nlinha que não é JSON com \"token_count\"\n\
             {\"type\":\"event_msg\",\"payload\":{\"type\":\"token_count\",\"info\":null,\
             \"rate_limits\":null}}\n",
        )
        .unwrap();
        let usage = read(&dir, ID, &mut cursor)
            .expect("leitura")
            .expect("arquivo");
        assert_eq!(usage, SessionUsage::default());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn another_sessions_file_is_not_taken() {
        let dir = home("outro");
        let other = "0f00aaaa-daf6-7cd3-8b04-b1322a445aac";
        let file = dir.join(format!(
            "sessions/2026/12/28/rollout-2026-12-28T10-00-00-{other}.jsonl"
        ));
        fs::write(&file, count(1, 1, 2) + "\n").unwrap();
        assert_eq!(read(&dir, ID, &mut Cursor::default()), Ok(None));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_file_already_found_is_dropped_when_the_conversation_changes() {
        let dir = home("troca");
        let other = "0f00aaaa-daf6-7cd3-8b04-b1322a445aac";
        let file_of = |id: &str| {
            dir.join(format!(
                "sessions/2026/12/28/rollout-2026-12-28T10-00-00-{id}.jsonl"
            ))
        };
        fs::write(file_of(ID), count(100, 10, 110) + "\n").unwrap();

        let mut cursor = Cursor::default();
        let usage = read(&dir, ID, &mut cursor).unwrap().expect("a primeira");
        assert_eq!(usage.tokens.input, 100);

        // O usuário começou outra conversa dentro do Codex, e ela ainda não
        // tem arquivo: os números da primeira não são devolvidos como dela.
        assert_eq!(read(&dir, other, &mut cursor), Ok(None));
        assert_eq!(cursor.path, None);

        // Com o arquivo dela gravado, é ele o lido.
        fs::write(file_of(other), count(7, 1, 8) + "\n").unwrap();
        let usage = read(&dir, &other[..29], &mut cursor)
            .unwrap()
            .expect("a segunda");
        assert_eq!(usage.tokens.input, 7);
        assert_eq!(cursor.path.as_deref(), Some(file_of(other).as_path()));
        // E de volta à primeira (`/resume` dentro do Codex).
        let usage = read(&dir, ID, &mut cursor).unwrap().expect("de volta");
        assert_eq!(usage.tokens.input, 100);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_whole_id_of_a_session_comes_from_the_name_of_its_file() {
        let dir = home("inteiro");
        let file = dir.join(format!(
            "sessions/2026/12/28/rollout-2026-12-28T17-56-03-{ID}.jsonl"
        ));
        fs::write(&file, "{}\n").unwrap();
        // Arquivos que não são de sessão nenhuma ficam de fora.
        fs::write(dir.join("sessions/2026/12/28/anotações.txt"), "x").unwrap();
        fs::write(dir.join("sessions/2026/12/28/rollout-curto.jsonl"), "x").unwrap();

        // O identificador inteiro e o começo dele (como o título o traz)
        // levam ao mesmo arquivo.
        assert_eq!(whole_id(&dir, ID).as_deref(), Some(ID));
        assert_eq!(whole_id(&dir, &ID[..29]).as_deref(), Some(ID));
        assert_eq!(whole_id(&dir, &ID[..8]).as_deref(), Some(ID));
        // Outra sessão, uma pasta sem sessões e o que não é um
        // identificador: nada.
        assert_eq!(whole_id(&dir, "ffffffff-daf6-7cd3-8b04-b1322a445aac"), None);
        assert_eq!(whole_id(&dir.join("vazia"), ID), None);
        for bad in ["", "../..", "rollout", "01a2be76/../.."] {
            assert_eq!(whole_id(&dir, bad), None, "{bad:?}");
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_session_was_not_written_only_when_every_file_was_looked_at() {
        use std::os::unix::fs::PermissionsExt;

        let dir = home("existe");
        let day = dir.join("sessions/2026/12/28");
        fs::write(
            day.join(format!("rollout-2026-12-28T17-56-03-{ID}.jsonl")),
            "{}\n",
        )
        .unwrap();
        let other = "ffffffff-daf6-7cd3-8b04-b1322a445aac";
        assert_eq!(exists(&dir, ID), Some(true));
        // A procura viu tudo e o arquivo não está lá: o Codex não gravou
        // essa sessão (é o caso de uma conversa sem mensagens encerrada
        // por quem abriu o Codex).
        assert_eq!(exists(&dir, other), Some(false));
        // Sem a pasta de sessões, nenhuma foi gravada.
        assert_eq!(exists(&dir.join("vazia"), ID), Some(false));
        // Só o identificador inteiro responde: o começo dele pode ser o de
        // outra conversa.
        assert_eq!(exists(&dir, &ID[..29]), None);
        assert_eq!(exists(&dir, "../.."), None);

        // Uma pasta que não pode ser lida deixa a pergunta sem resposta:
        // quem decide é o Codex.
        let older = dir.join("sessions/2026/11/02");
        fs::create_dir_all(&older).unwrap();
        fs::set_permissions(&older, fs::Permissions::from_mode(0o000)).unwrap();
        // (Quem roda os testes como root lê a pasta do mesmo jeito.)
        if fs::read_dir(&older).is_err() {
            assert_eq!(exists(&dir, other), None);
            // O que foi achado antes de chegar nela vale do mesmo jeito.
            assert_eq!(exists(&dir, ID), Some(true));
        }
        fs::set_permissions(&older, fs::Permissions::from_mode(0o755)).unwrap();
        fs::remove_dir_all(&dir).unwrap();
    }
}
