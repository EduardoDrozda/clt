//! O CLT abre em inglês. Os demais testes rodam em português
//! (`.cargo/config.toml`); estes rodam o binário sem essa variável.

mod common;

fn usage_text(lang: Option<&str>) -> String {
    let dir = common::temp_dir("i18n");
    let empty = dir.join("bin");
    std::fs::create_dir_all(&empty).expect("criar");
    let mut command = std::process::Command::new(common::clt_bin());
    command
        .arg("usage")
        .env_clear()
        .env("PATH", &empty)
        .env("CLT_HOME", dir.join("clt"));
    if let Some(lang) = lang {
        command.env("CLT_LANG", lang);
    }
    let output = command.output().expect("rodar");
    assert!(output.status.success());
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn clt_speaks_english_unless_told_otherwise() {
    let english = usage_text(None);
    assert!(english.contains("N/A: codex"), "{english}");
    assert!(!english.contains("ASSINATURAS"), "{english}");
    let portuguese = usage_text(Some("pt"));
    assert!(portuguese.contains("USO DAS ASSINATURAS"), "{portuguese}");
}
