//! O modelo de voz: baixado uma vez, a pedido, de uma revisão fixa, e só
//! aceito se o conteúdo for exatamente o conferido.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use sha2::{Digest, Sha256};

const REVISION: &str = "41f01f3fe87f28c78e2fbf8b568835947dd65ed9";
const SITE: &str = "https://huggingface.co/openai/whisper-large-v3-turbo/resolve";
/// O tamanho do download, como é dito a quem vai baixar.
pub const SIZE: crate::i18n::Text = crate::tx!("1.6 GB", "1,6 GB");

/// Nome, tamanho e SHA-256 de cada arquivo.
const FILES: [(&str, u64, &str); 3] = [
    (
        "config.json",
        1_256,
        "c5b526b3e3cd64cd8940dabb45e8ba726629e22d8ed389c29b552f9140daf04a",
    ),
    (
        "tokenizer.json",
        2_710_337,
        "297b13372ac43916285644fb9687add3cc62ee2a1adb60da3dc25cc94c1871fd",
    ),
    (
        "model.safetensors",
        1_617_824_864,
        "542566a422ae4f3fd23f1ba11add198fca01bbf82e66e6a2857b3f608b1eb9d1",
    ),
];

/// A pasta do modelo, dentro da pasta de dados do CLT.
pub fn dir(home: &Path) -> PathBuf {
    home.join("models").join("whisper-large-v3-turbo")
}

/// Os três arquivos estão lá, com o tamanho certo.
pub fn present(dir: &Path) -> bool {
    FILES
        .iter()
        .all(|(name, size, _)| fs::metadata(dir.join(name)).is_ok_and(|info| info.len() == *size))
}

fn sha256(path: &Path) -> Result<String, String> {
    let mut file = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 1 << 20];
    loop {
        let read = file.read(&mut buffer).map_err(|e| e.to_string())?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

/// Baixa o que falta, com o `curl`; `progress` recebe a porcentagem. Um
/// download interrompido continua de onde parou.
pub fn download(dir: &Path, mut progress: impl FnMut(u8)) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| {
        crate::trf!(
            "could not create {}: {e}",
            "não foi possível criar {}: {e}",
            dir.display()
        )
    })?;
    let total: u64 = FILES.iter().map(|(_, size, _)| size).sum();
    let mut before = 0;
    for (name, size, hash) in FILES {
        let path = dir.join(name);
        if !fs::metadata(&path).is_ok_and(|info| info.len() == size) {
            let part = dir.join(format!("{name}.parte"));
            let mut child = Command::new("curl")
                .args(["--fail", "--silent", "--location", "--proto", "=https"])
                .args(["--continue-at", "-", "--output"])
                .arg(&part)
                .arg(format!("{SITE}/{REVISION}/{name}"))
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| {
                    crate::trf!(
                        "could not run curl: {e}",
                        "não foi possível rodar o curl: {e}"
                    )
                })?;
            let status = loop {
                if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                    break status;
                }
                let got = fs::metadata(&part).map_or(0, |info| info.len()).min(size);
                progress(((before + got) * 100 / total) as u8);
                thread::sleep(Duration::from_millis(500));
            };
            if !status.success() {
                return Err(crate::trf!(
                    "download of {name} failed ({status})",
                    "o download de {name} falhou ({status})"
                ));
            }
            if sha256(&part)? != hash {
                let _ = fs::remove_file(&part);
                return Err(crate::trf!(
                    "{name} did not match what was expected and was deleted",
                    "{name} veio diferente do esperado e foi apagado"
                ));
            }
            fs::rename(&part, &path).map_err(|e| e.to_string())?;
        }
        before += size;
    }
    Ok(())
}
