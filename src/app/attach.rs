//! Imagens em um prompt: cada uma é uma marca `[imagem: /caminho]` no texto
//! — visível na área de entrada, apagável como qualquer texto, guardada no
//! rascunho e no histórico. O arquivo só é lido no envio.

use std::io::Read;
use std::path::{Path, PathBuf};

use crate::acp::chat::Image;

/// As aberturas de uma marca: as dos dois idiomas valem, porque rascunhos e
/// histórico podem ter sido escritos com o outro.
const OPENS: [&str; 2] = ["[image: ", "[imagem: "];
/// O maior arquivo aceito: o limite do Claude, o menor dos três.
const MAX_BYTES: u64 = 5 * 1024 * 1024;
/// Quantas imagens cabem em um prompt.
const MAX_IMAGES: usize = 8;

/// A marca de um arquivo.
pub fn marker(path: &Path) -> String {
    format!("{}{}]", crate::tr!(OPENS[0], OPENS[1]), path.display())
}

/// As marcas de `text`: onde cada uma começa e termina, e o caminho. Um
/// caminho que não é absoluto não é uma marca: é texto do usuário.
fn markers(text: &str) -> Vec<(usize, usize, &str)> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some((at, open)) = OPENS
        .iter()
        .filter_map(|open| Some((text[from..].find(open)?, open)))
        .min_by_key(|(at, _)| *at)
    {
        let start = from + at;
        let path = start + open.len();
        let Some(length) = text[path..].find([']', '\n']) else {
            break;
        };
        let end = path + length;
        if text[end..].starts_with(']') && text[path..].starts_with('/') {
            found.push((start, end + 1, &text[path..end]));
        }
        from = end;
    }
    found
}

/// `text` com o caminho de cada marca reduzido ao nome do arquivo, para a
/// conversa na tela.
pub fn shortened(text: &str) -> String {
    let mut out = String::new();
    let mut from = 0;
    for (start, end, path) in markers(text) {
        let name = Path::new(path)
            .file_name()
            .map_or_else(|| path.into(), |name| name.to_string_lossy());
        out.push_str(&text[from..start]);
        // A abertura fica como foi escrita.
        let open = &text[start..end - path.len() - 1];
        out.push_str(&format!("{open}{name}]"));
        from = end;
    }
    out.push_str(&text[from..]);
    out
}

fn has_image_name(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ["png", "jpg", "jpeg", "gif", "webp"]
                .iter()
                .any(|known| ext.eq_ignore_ascii_case(known))
        })
}

/// O tipo de uma imagem, pelos primeiros bytes.
fn mime_of(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => Some("image/png"),
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        [b'G', b'I', b'F', b'8', ..] => Some("image/gif"),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some("image/webp"),
        _ => None,
    }
}

/// Como um terminal escreve o caminho de um arquivo colado ou arrastado para
/// ele: entre aspas, com espaços escapados, como `file://` ou como um
/// caminho do Windows (no WSL).
fn typed_path(text: &str) -> Option<PathBuf> {
    let text = text.trim();
    let quoted = ['"', '\'']
        .iter()
        .find_map(|&quote| text.strip_prefix(quote)?.strip_suffix(quote));
    let text = match quoted {
        Some(inner) => inner.to_string(),
        None => text.replace("\\ ", " "),
    };
    if text.contains('\n') {
        return None;
    }
    if let Some(url) = text.strip_prefix("file://") {
        return Some(PathBuf::from(url.replace("%20", " ")));
    }
    let mut chars = text.chars();
    match (chars.next(), chars.next(), chars.next()) {
        (Some(drive), Some(':'), Some('\\')) if drive.is_ascii_alphabetic() => {
            let rest = text[3..].replace('\\', "/");
            Some(PathBuf::from(format!(
                "/mnt/{}/{rest}",
                drive.to_ascii_lowercase()
            )))
        }
        _ => Some(PathBuf::from(text)),
    }
}

/// O que foi colado é o caminho de uma imagem que existe, e nada mais.
pub fn pasted_image(text: &str) -> Option<PathBuf> {
    let path = typed_path(text)?;
    (path.is_absolute() && has_image_name(&path) && path.is_file()).then_some(path)
}

/// O caminho escrito em `/image`: absoluto, a partir de `dir` ou de `~`, e
/// já conferido.
pub fn resolve(written: &str, dir: &Path, home: Option<&Path>) -> Result<PathBuf, String> {
    let path = typed_path(written).ok_or(crate::tr!(
        "type the path of a file",
        "escreva o caminho de um arquivo"
    ))?;
    let path = match (path.strip_prefix("~"), home) {
        (Ok(rest), Some(home)) => home.join(rest),
        _ => dir.join(path),
    };
    if path.to_string_lossy().contains(']') {
        return Err(crate::tr!(
            "the path cannot contain \"]\"",
            "o caminho não pode ter \"]\""
        )
        .to_string());
    }
    read(&path)?;
    Ok(path)
}

/// Lê um arquivo de imagem, dentro do limite.
fn read(path: &Path) -> Result<(&'static str, Vec<u8>), String> {
    let shown = path.display();
    let info = std::fs::metadata(path)
        .map_err(|_| crate::trf!("image not found: {shown}", "imagem não encontrada: {shown}"))?;
    if !info.is_file() {
        return Err(crate::trf!(
            "not a file: {shown}",
            "não é um arquivo: {shown}"
        ));
    }
    let too_big = || {
        crate::trf!(
            "image larger than 5 MB: {shown}",
            "imagem maior que 5 MB: {shown}"
        )
    };
    if info.len() > MAX_BYTES {
        return Err(too_big());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(MAX_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|error| {
            crate::trf!(
                "could not read {shown}: {error}",
                "não foi possível ler {shown}: {error}"
            )
        })?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(too_big());
    }
    let mime = mime_of(&bytes).ok_or_else(|| {
        crate::trf!(
            "not a PNG, JPEG, GIF or WebP image: {shown}",
            "não é uma imagem PNG, JPEG, GIF ou WebP: {shown}"
        )
    })?;
    Ok((mime, bytes))
}

/// As imagens marcadas em `text`, lidas agora.
pub fn load(text: &str) -> Result<Vec<Image>, String> {
    let marked = markers(text);
    if marked.len() > MAX_IMAGES {
        return Err(crate::trf!(
            "at most {MAX_IMAGES} images per prompt",
            "no máximo {MAX_IMAGES} imagens por prompt"
        ));
    }
    marked
        .into_iter()
        .map(|(_, _, path)| {
            let (mime, bytes) = read(Path::new(path))?;
            Ok(Image {
                path: path.to_string(),
                mime,
                data: base64(&bytes),
            })
        })
        .collect()
}

pub(super) fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let mut three = [0u8; 3];
        three[..chunk.len()].copy_from_slice(chunk);
        let n = u32::from_be_bytes([0, three[0], three[1], three[2]]);
        for index in 0..4 {
            if index <= chunk.len() {
                let six = (n >> (18 - 6 * index)) & 63;
                out.push(char::from(ALPHABET[six as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_is_the_standard_one() {
        for (plain, coded) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(plain.as_bytes()), coded);
        }
    }

    #[test]
    fn only_absolute_paths_are_marks_and_the_screen_shows_the_name() {
        let text = "veja [imagem: /a/b/tela 1.png] e [imagem: exemplo] e [imagem: /x";
        assert_eq!(markers(text).len(), 1);
        assert_eq!(markers(text)[0].2, "/a/b/tela 1.png");
        assert_eq!(
            shortened(text),
            "veja [imagem: tela 1.png] e [imagem: exemplo] e [imagem: /x"
        );
    }

    #[test]
    fn a_dragged_path_is_understood_however_the_terminal_writes_it() {
        for (written, path) in [
            ("'/a/minha tela.png'", "/a/minha tela.png"),
            ("\"/a/minha tela.png\" ", "/a/minha tela.png"),
            ("/a/minha\\ tela.png", "/a/minha tela.png"),
            ("file:///a/minha%20tela.png", "/a/minha tela.png"),
            ("\"C:\\Users\\eu\\tela.png\"", "/mnt/c/Users/eu/tela.png"),
        ] {
            assert_eq!(typed_path(written), Some(PathBuf::from(path)), "{written}");
        }
        assert_eq!(pasted_image("um texto\ncom duas linhas.png"), None);
    }
}
