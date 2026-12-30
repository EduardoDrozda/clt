//! O transcrito que o Claude Code grava de cada sessão
//! (`projects/<projeto>/<id da sessão>.jsonl`).
//!
//! Formato conferido com o Claude Code 2.1.358, em um transcrito gravado
//! por ele: uma linha JSON por registro. As respostas do modelo são as
//! linhas com `"type":"assistant"`; cada uma traz `message.id`,
//! `message.model` e `message.usage` (`input_tokens`,
//! `cache_creation_input_tokens`, `cache_read_input_tokens`,
//! `output_tokens`), além de `effort` e `isSidechain`. A mesma resposta
//! aparece em mais de uma linha (uma por bloco de conteúdo), sempre com os
//! mesmos números: ela é contada uma vez, pelo `message.id`.
//!
//! O transcrito não traz o tamanho da janela de contexto do modelo nem
//! limites de assinatura: esses campos ficam sem valor.
//!
//! A leitura é incremental — cada chamada lê só o que foi acrescentado
//! desde a anterior — e limitada: uma linha maior do que [`MAX_LINE`] é
//! ignorada, e cada chamada lê no máximo [`MAX_READ`] bytes. Quando sobra
//! arquivo por ler, o cursor fica marcado (`behind`): o total ainda não é o
//! da conversa, e quem chama deve ler de novo antes de mostrá-lo.
//!
//! O arquivo é de terceiros: um número ausente fica sem valor (e uma linha
//! sem as contagens de entrada e de saída não é contada), e nenhuma soma
//! estoura.

use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::agents::is_session_id;
use crate::agents::usage::{Cursor, MAX_NAME, SessionUsage, clean};

/// Quanto uma chamada lê, no máximo. O que ficar para depois é lido na
/// chamada seguinte.
const MAX_READ: u64 = 8 * 1024 * 1024;
/// Maior linha examinada. As respostas são pequenas; as linhas grandes são
/// resultados de ferramentas, que não interessam aqui.
const MAX_LINE: usize = 1024 * 1024;
/// Quantas respostas recentes são lembradas para não contar duas vezes.
const RECENT: usize = 256;
/// Quantos projetos são examinados à procura do transcrito.
const MAX_PROJECTS: usize = 10_000;

/// Lê o que há de novo no transcrito da sessão `session` e devolve o total
/// acumulado. `Ok(None)`: o transcrito ainda não existe (o Claude Code só o
/// grava depois da primeira mensagem).
pub fn read(
    dir: &Path,
    session: &str,
    cursor: &mut Cursor,
) -> Result<Option<SessionUsage>, String> {
    if !is_session_id(session, true) {
        return Err(
            crate::tr!("invalid session id", "identificador de sessão inválido").to_string(),
        );
    }
    if cursor.path.as_ref().is_none_or(|path| !path.exists()) {
        *cursor = Cursor {
            path: locate(dir, session),
            ..Cursor::default()
        };
    }
    let Some(path) = cursor.path.clone() else {
        return Ok(None);
    };
    advance(&path, cursor).map_err(|error| format!("ler o transcrito: {error}"))?;
    // O transcrito existe: sem respostas, o consumo é zero de verdade.
    cursor.total.counted = true;
    Ok(Some(cursor.total.clone()))
}

/// O transcrito da sessão `session` existe? O Claude Code só o grava depois
/// da primeira mensagem: sem ele, não há conversa a retomar.
pub fn exists(dir: &Path, session: &str) -> bool {
    is_session_id(session, true) && locate(dir, session).is_some()
}

fn locate(dir: &Path, session: &str) -> Option<PathBuf> {
    let name = format!("{session}.jsonl");
    fs::read_dir(dir.join("projects"))
        .ok()?
        .filter_map(Result::ok)
        .take(MAX_PROJECTS)
        .map(|project| project.path().join(&name))
        .find(|file| file.is_file())
}

fn advance(path: &Path, cursor: &mut Cursor) -> std::io::Result<()> {
    let mut file = File::open(path)?;
    let length = file.metadata()?.len();
    if length < cursor.offset {
        // O arquivo encolheu: não é mais o que vinha sendo lido.
        *cursor = Cursor {
            path: cursor.path.take(),
            ..Cursor::default()
        };
    }
    // Há mais arquivo do que esta chamada lê: o total fica incompleto.
    cursor.behind = length > cursor.offset.saturating_add(MAX_READ);
    file.seek(SeekFrom::Start(cursor.offset))?;
    let mut reader = BufReader::new(file.take(MAX_READ));
    let mut line = Vec::new();
    loop {
        line.clear();
        // Uma linha é lida aos pedaços, sem guardar mais do que o limite.
        let mut whole = false;
        let mut size = 0usize;
        loop {
            let chunk = reader.fill_buf()?;
            if chunk.is_empty() {
                break;
            }
            let (used, ended) = match chunk.iter().position(|byte| *byte == b'\n') {
                Some(at) => (at + 1, true),
                None => (chunk.len(), false),
            };
            if size + used <= MAX_LINE {
                line.extend_from_slice(&chunk[..used]);
            }
            size += used;
            reader.consume(used);
            if ended {
                whole = true;
                break;
            }
        }
        if size == 0 {
            return Ok(());
        }
        if !whole && size < MAX_LINE && !cursor.skipping {
            // Linha ainda sendo gravada: fica para a próxima leitura.
            return Ok(());
        }
        cursor.offset += size as u64;
        let skipped = std::mem::replace(&mut cursor.skipping, !whole);
        if skipped || !whole || size > MAX_LINE {
            continue;
        }
        count(&line, cursor);
    }
}

/// Soma uma linha ao total, se ela for uma resposta do modelo.
fn count(line: &[u8], cursor: &mut Cursor) {
    if !contains(line, b"\"assistant\"") || !contains(line, b"\"usage\"") {
        return;
    }
    let Ok(record) = serde_json::from_slice::<Value>(line) else {
        return;
    };
    if record["type"].as_str() != Some("assistant") {
        return;
    }
    let message = &record["message"];
    let usage = &message["usage"];
    let Some(id) = message["id"].as_str().filter(|_| usage.is_object()) else {
        return;
    };
    // Mensagens que o próprio Claude Code fabrica (um erro da API, por
    // exemplo) vêm com um modelo entre `<>` e sem consumo: não são respostas.
    let model = message["model"].as_str();
    if model.is_some_and(|model| model.starts_with('<')) {
        return;
    }
    // Sem as duas contagens, a linha não diz o consumo da resposta: não é
    // contada (zero seria um número que ninguém informou).
    let number = |key: &str| usage[key].as_u64();
    let (Some(input), Some(output)) = (number("input_tokens"), number("output_tokens")) else {
        return;
    };
    let cache_write = number("cache_creation_input_tokens");
    let cache_read = number("cache_read_input_tokens");
    let now = [
        input,
        cache_write.unwrap_or(0),
        cache_read.unwrap_or(0),
        output,
    ];
    // A mesma resposta em outra linha: vale a diferença, se houver.
    let before = match cursor.recent.iter_mut().find(|(known, _)| known == id) {
        Some((_, counts)) => std::mem::replace(counts, now),
        None => {
            cursor.recent.push_back((id.to_string(), now));
            if cursor.recent.len() > RECENT {
                cursor.recent.pop_front();
            }
            cursor.total.responses += 1;
            [0; 4]
        }
    };
    let grown = |index: usize| now[index].saturating_sub(before[index]);
    let sum = |values: [u64; 3]| {
        values
            .iter()
            .fold(0u64, |all, more| all.saturating_add(*more))
    };
    let total = &mut cursor.total;
    let add = |slot: &mut Option<u64>, more: u64| {
        *slot = Some(slot.unwrap_or(0).saturating_add(more));
    };
    total.tokens.input = total
        .tokens
        .input
        .saturating_add(sum([grown(0), grown(1), grown(2)]));
    // O cache só tem número se o CLI o informou.
    if cache_write.is_some() {
        add(&mut total.tokens.cache_write, grown(1));
    }
    if cache_read.is_some() {
        add(&mut total.tokens.cache_read, grown(2));
    }
    total.tokens.output = total.tokens.output.saturating_add(grown(3));
    // O que vale para a conversa principal: o que um subagente usa não diz
    // qual é o modelo nem o tamanho do contexto dela.
    if record["isSidechain"].as_bool() != Some(true) {
        if let Some(model) = model {
            total.model = Some(clean(model, MAX_NAME));
        }
        if let Some(effort) = record["effort"].as_str() {
            total.effort = Some(clean(effort, MAX_NAME)).filter(|effort| !effort.is_empty());
        }
        total.context_tokens = Some(sum([now[0], now[1], now[2]]));
    }
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    const ID: &str = "b3a3eca0-b8ac-44be-a1b0-d7e4e88a1c20";

    fn home(name: &str) -> (PathBuf, PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("clt-transcrito-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let project = dir.join("projects/-tmp-projeto");
        fs::create_dir_all(&project).unwrap();
        (dir.clone(), project.join(format!("{ID}.jsonl")))
    }

    fn answer(id: &str, counts: [u64; 4], extra: &str) -> String {
        format!(
            "{{\"type\":\"assistant\",\"effort\":\"high\"{extra},\"message\":{{\"id\":\"{id}\",\
             \"model\":\"modelo-c\",\"usage\":{{\"input_tokens\":{},\
             \"cache_creation_input_tokens\":{},\"cache_read_input_tokens\":{},\
             \"output_tokens\":{}}}}}}}\n",
            counts[0], counts[1], counts[2], counts[3]
        )
    }

    fn append(file: &Path, text: &str) {
        let mut out = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(file)
            .unwrap();
        out.write_all(text.as_bytes()).unwrap();
    }

    #[test]
    fn numbers_the_cli_left_out_stay_unknown() {
        let (dir, file) = home("ausentes");
        let line = |id: &str, usage: &str| {
            format!(
                "{{\"type\":\"assistant\",\"message\":{{\"id\":\"{id}\",                 \"model\":\"modelo-c\",\"usage\":{{{usage}}}}}}}\n"
            )
        };
        // Sem as contagens de cache: entrada e saída valem, e o cache fica
        // sem valor — zero seria um número que o CLI não informou.
        append(
            &file,
            &line("msg_1", "\"input_tokens\":10,\"output_tokens\":5"),
        );
        let mut cursor = Cursor::default();
        let usage = read(&dir, ID, &mut cursor).unwrap().unwrap();
        assert_eq!(usage.responses, 1);
        assert_eq!((usage.tokens.input, usage.tokens.output), (10, 5));
        assert_eq!(usage.tokens.cache_read, None);
        assert_eq!(usage.tokens.cache_write, None);

        // Sem a entrada ou sem a saída, a linha não é contada.
        append(&file, &line("msg_2", "\"input_tokens\":99"));
        append(&file, &line("msg_3", "\"output_tokens\":99"));
        append(
            &file,
            &line("msg_4", "\"input_tokens\":\"7\",\"output_tokens\":-1"),
        );
        let usage = read(&dir, ID, &mut cursor).unwrap().unwrap();
        assert_eq!(usage.responses, 1);
        assert_eq!((usage.tokens.input, usage.tokens.output), (10, 5));

        // Uma resposta que informa só um dos dois caches.
        append(
            &file,
            &line(
                "msg_5",
                "\"input_tokens\":1,\"output_tokens\":2,\"cache_read_input_tokens\":30",
            ),
        );
        let usage = read(&dir, ID, &mut cursor).unwrap().unwrap();
        assert_eq!(usage.responses, 2);
        assert_eq!(usage.tokens.input, 10 + 31);
        assert_eq!(usage.tokens.cache_read, Some(30));
        assert_eq!(usage.tokens.cache_write, None);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn huge_numbers_in_the_file_do_not_overflow() {
        let (dir, file) = home("enormes");
        let max = u64::MAX;
        append(&file, &answer("msg_1", [max, 2, max, max], ""));
        append(&file, &answer("msg_2", [max, max, 3, max], ""));
        let mut cursor = Cursor::default();
        let usage = read(&dir, ID, &mut cursor).unwrap().unwrap();
        assert_eq!(usage.responses, 2);
        assert_eq!(usage.tokens.input, max);
        assert_eq!(usage.tokens.output, max);
        assert_eq!(usage.tokens.cache_read, Some(max));
        assert_eq!(usage.tokens.cache_write, Some(max));
        assert_eq!(usage.context_tokens, Some(max));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_file_longer_than_one_read_is_not_taken_as_read_whole() {
        let (dir, file) = home("longo");
        append(&file, &answer("msg_1", [10, 0, 0, 5], ""));
        // Mais do que uma chamada lê, em linhas que não são respostas.
        let filler = format!(
            "{{\"type\":\"user\",\"message\":{{\"content\":\"{}\"}}}}\n",
            "x".repeat(64 * 1024)
        );
        let lines = (MAX_READ as usize / filler.len()) + 8;
        append(&file, &filler.repeat(lines));
        append(&file, &answer("msg_2", [20, 0, 0, 7], ""));

        let mut cursor = Cursor::default();
        let usage = read(&dir, ID, &mut cursor).unwrap().unwrap();
        // A primeira chamada não chegou ao fim, e diz isso.
        assert!(cursor.behind);
        assert_eq!(usage.responses, 1);
        let mut calls = 1;
        while cursor.behind {
            read(&dir, ID, &mut cursor).unwrap().unwrap();
            calls += 1;
            assert!(calls < 8, "a leitura não avança");
        }
        let usage = read(&dir, ID, &mut cursor).unwrap().unwrap();
        assert!(!cursor.behind);
        assert_eq!(usage.responses, 2);
        assert_eq!((usage.tokens.input, usage.tokens.output), (30, 12));
        assert_eq!(cursor.offset, fs::metadata(&file).unwrap().len());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn answers_are_summed_once_each_and_only_the_new_part_is_read() {
        let (dir, file) = home("soma");
        let mut cursor = Cursor::default();
        // Sem transcrito ainda: nada a dizer, e não é um erro.
        assert_eq!(read(&dir, ID, &mut cursor), Ok(None));

        append(
            &file,
            "{\"type\":\"user\",\"message\":{\"content\":\"oi\"}}\n",
        );
        // A mesma resposta em três linhas conta uma vez.
        for _ in 0..3 {
            append(&file, &answer("msg_1", [10, 200, 3_000, 50], ""));
        }
        let usage = read(&dir, ID, &mut cursor)
            .expect("leitura")
            .expect("transcrito");
        assert!(usage.counted);
        assert_eq!(usage.responses, 1);
        assert_eq!(usage.tokens.input, 3_210);
        assert_eq!(usage.tokens.cache_write, Some(200));
        assert_eq!(usage.tokens.cache_read, Some(3_000));
        assert_eq!(usage.tokens.output, 50);
        assert_eq!(usage.tokens.reasoning, None);
        assert_eq!(usage.context_tokens, Some(3_210));
        assert_eq!(usage.context_window, None);
        assert_eq!(usage.model.as_deref(), Some("modelo-c"));
        assert_eq!(usage.effort.as_deref(), Some("high"));
        let read_so_far = cursor.offset;
        assert_eq!(read_so_far, fs::metadata(&file).unwrap().len());

        // Sem nada novo, nada muda; com mais uma resposta, só ela é somada.
        assert_eq!(read(&dir, ID, &mut cursor).unwrap().unwrap(), usage);
        append(&file, &answer("msg_2", [5, 0, 3_200, 70], ""));
        let usage = read(&dir, ID, &mut cursor)
            .expect("leitura")
            .expect("transcrito");
        assert_eq!(usage.responses, 2);
        assert_eq!(usage.tokens.input, 3_210 + 3_205);
        assert_eq!(usage.tokens.output, 120);
        assert_eq!(usage.context_tokens, Some(3_205));
        assert!(cursor.offset > read_so_far);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_line_still_being_written_waits_for_the_rest() {
        let (dir, file) = home("parcial");
        let whole = answer("msg_1", [1, 2, 3, 4], "");
        let (first, second) = whole.split_at(whole.len() / 2);
        append(&file, first);
        let mut cursor = Cursor::default();
        let usage = read(&dir, ID, &mut cursor).unwrap().unwrap();
        assert_eq!(usage.responses, 0);
        assert_eq!(cursor.offset, 0);
        append(&file, second);
        let usage = read(&dir, ID, &mut cursor).unwrap().unwrap();
        assert_eq!(usage.responses, 1);
        assert_eq!(usage.tokens.output, 4);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn what_is_not_an_answer_is_not_counted() {
        let (dir, file) = home("ruido");
        let huge = format!(
            "{{\"type\":\"assistant\",\"message\":{{\"id\":\"msg_grande\",\"usage\":{{\
             \"output_tokens\":999}},\"content\":\"{}\"}}}}\n",
            "x".repeat(MAX_LINE + 10)
        );
        let lines = [
            "isto não é JSON, mas cita \"assistant\" e \"usage\"\n".to_string(),
            "{\"type\":\"user\",\"message\":{\"content\":\"\\\"assistant\\\" \\\"usage\\\"\"}}\n"
                .to_string(),
            // Uma linha grande demais é ignorada inteira.
            huge,
            // Mensagem fabricada pelo Claude Code: não é uma resposta.
            "{\"type\":\"assistant\",\"message\":{\"id\":\"e\",\"model\":\"<synthetic>\",\
             \"usage\":{\"input_tokens\":0,\"output_tokens\":0}}}\n"
                .to_string(),
            // Subagente: soma no consumo, mas não muda modelo nem contexto.
            answer("msg_sub", [7, 0, 0, 9], ",\"isSidechain\":true"),
        ];
        append(&file, &lines.concat());
        let mut cursor = Cursor::default();
        let usage = read(&dir, ID, &mut cursor).unwrap().unwrap();
        assert_eq!(usage.responses, 1);
        assert_eq!(usage.tokens.input, 7);
        assert_eq!(usage.tokens.output, 9);
        assert_eq!(usage.model, None);
        assert_eq!(usage.context_tokens, None);
        assert_eq!(cursor.offset, fs::metadata(&file).unwrap().len());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_identifier_that_is_not_one_never_becomes_a_path() {
        let (dir, _) = home("caminho");
        for bad in [
            "",
            "../../etc/passwd",
            "b3a3eca0",
            "b3a3eca0-b8ac-44be-a1b0-d7e4e88a1c2/",
        ] {
            assert!(read(&dir, bad, &mut Cursor::default()).is_err(), "{bad}");
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_file_that_shrank_is_read_again_from_the_start() {
        let (dir, file) = home("encolheu");
        append(&file, &answer("msg_1", [1, 0, 0, 1], ""));
        append(&file, &answer("msg_2", [1, 0, 0, 1], ""));
        let mut cursor = Cursor::default();
        assert_eq!(read(&dir, ID, &mut cursor).unwrap().unwrap().responses, 2);
        fs::write(&file, answer("msg_9", [4, 0, 0, 4], "")).unwrap();
        let usage = read(&dir, ID, &mut cursor).unwrap().unwrap();
        assert_eq!(usage.responses, 1);
        assert_eq!(usage.tokens.output, 4);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_conversation_exists_only_when_its_transcript_was_written() {
        let (dir, file) = home("existe");
        // Sem nenhuma mensagem, o Claude Code não grava o transcrito.
        assert!(!exists(&dir, ID));
        append(&file, &answer("m1", [1, 2, 3, 4], ""));
        assert!(exists(&dir, ID));
        // Outra conversa, e o que não é um identificador.
        assert!(!exists(&dir, "0f0e0d0c-0b0a-4908-8706-050403020100"));
        for bad in ["", "../../etc/passwd", &ID[..29]] {
            assert!(!exists(&dir, bad), "{bad:?}");
        }
        assert!(!exists(&dir.join("não-existe"), ID));
        fs::remove_dir_all(&dir).unwrap();
    }
}
