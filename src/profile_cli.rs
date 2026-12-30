//! Perfis de agentes pela linha de comando: `clt create-agent`,
//! `clt edit-agent`, `clt remove-agent` e `clt list-agents`.
//!
//! São as mesmas regras do formulário da interface, sem a interface: o que
//! é guardado passa por [`ProfileSettings::validated`], o nome "Shell" é
//! reservado, e opções que reduzem as confirmações de um agente só são
//! guardadas com um "sim" explícito — aqui, `--allow-unattended`. Remover
//! pede `--yes`, porque não há a quem perguntar.

use std::fmt::Write as _;
use std::fs;

use crate::agents::Provider;
use crate::agents::profile::{Interface, Profile, ProfileError, ProfileSettings};
use crate::cli::{CreateAgentArgs, EditAgentArgs, ProfileFields, RemoveAgentArgs};
use crate::sessions::Timestamp;
use crate::storage::Store;

/// O modo de interface escrito na linha de comando.
pub fn parse_interface(text: &str) -> Result<Interface, String> {
    Interface::from_key(&text.trim().to_lowercase()).ok_or_else(|| {
        crate::trf!(
            "unknown interface: {text} (use chat or terminal)",
            "interface desconhecida: {text} (use chat ou terminal)"
        )
    })
}

/// Lê o nome de um provedor (`codex`, `claude`, `antigravity`).
pub fn parse_provider(text: &str) -> Result<Provider, String> {
    Provider::from_key(&text.to_lowercase()).ok_or_else(|| {
        let known: Vec<&str> = Provider::ALL.into_iter().map(Provider::key).collect();
        crate::trf!(
            "unknown provider; accepted values: {}",
            "provedor desconhecido; valores aceitos: {}",
            known.join(", ")
        )
    })
}

/// `clt create-agent`.
pub fn create(store: &mut Store, args: &CreateAgentArgs) -> Result<String, String> {
    let mut settings = ProfileSettings::default_for(args.provider);
    settings.name.clone_from(&args.name);
    settings.interface = Interface::Chat;
    apply(&mut settings, &args.fields)?;
    let settings = checked(settings, &[], args.fields.allow_unattended)?;
    let profile = store
        .create_profile(&settings, Timestamp::now())
        .map_err(|error| error.to_string())?;
    Ok(crate::trf!(
        "Profile created: {}\n{}",
        "Perfil criado: {}\n{}",
        profile.settings.name,
        describe(&profile.settings)
    ))
}

/// `clt edit-agent`: só os campos informados mudam.
pub fn edit(store: &mut Store, args: &EditAgentArgs) -> Result<String, String> {
    let current = find(store, &args.profile)?;
    let mut settings = current.settings.clone();
    if let Some(name) = &args.name {
        settings.name.clone_from(name);
    }
    if let Some(provider) = args.provider {
        settings.provider = provider;
    }
    apply(&mut settings, &args.fields)?;
    // O "sim" dado antes vale para aquele CLI: se o provedor ou o
    // executável mudou, tudo é perguntado de novo (como no formulário).
    let same_cli = current.settings.provider == settings.provider
        && current.settings.executable.trim() == settings.executable.trim();
    let before = if same_cli {
        current.settings.unattended()
    } else {
        Vec::new()
    };
    let settings = checked(settings, &before, args.fields.allow_unattended)?;
    store
        .update_profile(current.id, &settings, Timestamp::now())
        .map_err(|error| error.to_string())?;
    Ok(crate::trf!(
        "Profile changed: {}\n{}\nAgents already open and a running CLT keep what they had.",
        "Perfil alterado: {}\n{}\nAgentes já abertos e um CLT em execução continuam com o que tinham.",
        settings.name,
        describe(&settings)
    ))
}

/// `clt remove-agent`: sem `--yes`, só diz o que seria removido.
pub fn remove(store: &mut Store, args: &RemoveAgentArgs) -> Result<String, String> {
    let profile = find(store, &args.profile)?;
    if !args.yes {
        return Err(crate::trf!(
            "removing profile \"{}\" cannot be undone: repeat with --yes to confirm. Nothing is deleted in the CLI ({}).",
            "remover o perfil \"{}\" não tem volta: repita com --yes para confirmar. Nada é apagado no CLI ({}).",
            profile.settings.name,
            profile.settings.provider.adapter().display_name()
        ));
    }
    store
        .delete_profile(profile.id)
        .map_err(|error| error.to_string())?;
    Ok(crate::trf!(
        "Profile removed: {}",
        "Perfil removido: {}",
        profile.settings.name
    ))
}

/// `clt list-agents`: os perfis guardados.
pub fn list(store: &Store) -> Result<String, String> {
    let (profiles, skipped) = store.load_profiles().map_err(|error| error.to_string())?;
    let mut out = String::new();
    if profiles.is_empty() {
        out.push_str(crate::tr!("No profiles.\n", "Nenhum perfil.\n"));
    }
    for profile in &profiles {
        let _ = writeln!(out, "{}", profile.settings.name);
        for line in describe(&profile.settings).lines() {
            let _ = writeln!(out, "{line}");
        }
    }
    for reason in skipped {
        let _ = writeln!(
            out,
            "{}",
            crate::trf!("(profile ignored: {reason})", "(perfil ignorado: {reason})")
        );
    }
    Ok(out.trim_end().to_string())
}

/// O perfil com esse nome, sem distinguir maiúsculas.
fn find(store: &Store, name: &str) -> Result<Profile, String> {
    let profiles = store.profiles().map_err(|error| error.to_string())?;
    let wanted = name.trim().to_lowercase();
    let names: Vec<String> = profiles.iter().map(|p| p.settings.name.clone()).collect();
    profiles
        .into_iter()
        .find(|profile| profile.settings.name.to_lowercase() == wanted)
        .ok_or_else(|| {
            crate::trf!(
                "no profile named \"{}\"; existing ones: {}",
                "não há perfil chamado \"{}\"; os que existem: {}",
                name.trim(),
                if names.is_empty() {
                    crate::tr!("none", "nenhum").to_string()
                } else {
                    names.join(", ")
                }
            )
        })
}

/// Põe no perfil os campos que vieram na linha de comando.
fn apply(settings: &mut ProfileSettings, fields: &ProfileFields) -> Result<(), String> {
    let text_fields = [
        (&fields.model, &mut settings.model),
        (&fields.effort, &mut settings.effort),
        (&fields.role, &mut settings.role),
        (&fields.prompt, &mut settings.instructions),
        (&fields.args, &mut settings.args),
        (&fields.executable, &mut settings.executable),
        (&fields.icon, &mut settings.icon),
    ];
    if let Some(interface) = fields.interface {
        settings.interface = interface;
    }
    for (given, target) in text_fields {
        if let Some(value) = given {
            target.clone_from(value);
        }
    }
    if let Some(path) = &fields.prompt_file {
        settings.instructions = fs::read_to_string(path).map_err(|error| {
            crate::trf!(
                "could not read {}: {error}",
                "não foi possível ler {}: {error}",
                path.display()
            )
        })?;
    }
    if !fields.permissions.is_empty() {
        let mut permissions = Vec::new();
        for entry in fields.permissions.iter().filter(|entry| !entry.is_empty()) {
            let Some((key, value)) = entry.split_once('=') else {
                return Err(crate::trf!(
                    "permission `{entry}` is not in key=value format; for this CLI: {}",
                    "permissão `{entry}` não está no formato chave=valor; para este CLI: {}",
                    known_permissions(settings.provider)
                ));
            };
            permissions.push((key.trim().to_string(), value.trim().to_string()));
        }
        settings.permissions = permissions;
    }
    if !fields.env.is_empty() {
        settings.env = fields.env.join("\n");
    }
    Ok(())
}

/// Valida o perfil e recusa opções novas que reduzem confirmações, a não
/// ser que o usuário as tenha aceitado.
fn checked(
    settings: ProfileSettings,
    before: &[String],
    allowed: bool,
) -> Result<ProfileSettings, String> {
    if settings.name.trim().eq_ignore_ascii_case("shell") {
        return Err(crate::tr!(
            "the name \"Shell\" is reserved for the plain terminal",
            "o nome \"Shell\" é reservado ao terminal comum"
        )
        .to_string());
    }
    let provider = settings.provider;
    let settings = settings.validated().map_err(|error| {
        let text = error.to_string();
        if matches!(error, ProfileError::Permission(_)) {
            crate::trf!(
                "{text}; accepted: {}",
                "{text}; aceitas: {}",
                known_permissions(provider)
            )
        } else {
            text
        }
    })?;
    let added: Vec<String> = settings
        .unattended()
        .into_iter()
        .filter(|option| !before.contains(option))
        .collect();
    if !added.is_empty() && !allowed {
        return Err(crate::trf!(
            "this profile skips the agent's confirmations ({}): the agent will not stop to ask for approval. Nothing was saved; to accept, repeat with --allow-unattended.",
            "este perfil dispensa confirmações do agente ({}): o agente não vai parar para pedir aprovação. Nada foi guardado; para aceitar, repita com --allow-unattended.",
            added.join(", ")
        ));
    }
    Ok(settings)
}

/// As permissões que o CLI de um provedor aceita, para as mensagens.
fn known_permissions(provider: Provider) -> String {
    let settings = provider.adapter().permission_settings();
    if settings.is_empty() {
        return crate::tr!("none", "nenhuma").to_string();
    }
    settings
        .iter()
        .map(|setting| {
            let values: Vec<&str> = setting.choices.iter().map(|c| c.value).collect();
            format!("{}={}", setting.key, values.join("|"))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// O perfil em linhas recuadas, sem o texto das instruções.
fn describe(settings: &ProfileSettings) -> String {
    let mut lines = vec![format!(
        "  CLI: {}",
        settings.provider.adapter().display_name()
    )];
    let mut field = |label: &str, value: &str| {
        if !value.is_empty() {
            lines.push(format!("  {label}: {value}"));
        }
    };
    field("Interface", settings.interface.key());
    field(crate::tr!("Model", "Modelo"), &settings.model);
    field(crate::tr!("Effort", "Esforço"), &settings.effort);
    field("Role", &settings.role);
    if !settings.instructions.is_empty() {
        field(
            crate::tr!("Instructions", "Instruções"),
            &format!("{} bytes", settings.instructions.len()),
        );
    }
    field(
        crate::tr!("Permissions", "Permissões"),
        &settings.permissions_text(),
    );
    field(crate::tr!("Arguments", "Argumentos"), &settings.args);
    field(
        crate::tr!("Environment", "Ambiente"),
        &settings.env.replace('\n', " "),
    );
    field(crate::tr!("Executable", "Executável"), &settings.executable);
    let unattended = settings.unattended();
    if !unattended.is_empty() {
        field(
            crate::tr!("Skips confirmations", "Dispensa confirmações"),
            &unattended.join(", "),
        );
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn store() -> Store {
        Store::open_in_memory().expect("banco")
    }

    fn fields() -> ProfileFields {
        ProfileFields::default()
    }

    fn create_args(name: &str, provider: Provider, fields: ProfileFields) -> CreateAgentArgs {
        CreateAgentArgs {
            name: name.to_string(),
            provider,
            fields,
        }
    }

    fn edit_args(profile: &str, fields: ProfileFields) -> EditAgentArgs {
        EditAgentArgs {
            profile: profile.to_string(),
            name: None,
            provider: None,
            fields,
        }
    }

    fn named(store: &Store, name: &str) -> Option<ProfileSettings> {
        store
            .profiles()
            .expect("perfis")
            .into_iter()
            .find(|profile| profile.settings.name == name)
            .map(|profile| profile.settings)
    }

    #[test]
    fn a_new_profile_is_a_chat_one_unless_the_terminal_is_asked_for() {
        let mut store = store();
        let out =
            create(&mut store, &create_args("Dev", Provider::Codex, fields())).expect("criar");
        assert!(out.contains("Interface: chat"), "{out}");
        assert_eq!(
            named(&store, "Dev").map(|s| s.interface),
            Some(Interface::Chat)
        );

        let terminal = ProfileFields {
            interface: Some(Interface::Terminal),
            ..fields()
        };
        create(&mut store, &create_args("QA", Provider::Codex, terminal)).expect("criar");
        assert_eq!(
            named(&store, "QA").map(|s| s.interface),
            Some(Interface::Terminal)
        );

        // Editar só muda a interface quando ela é informada.
        edit(
            &mut store,
            &edit_args(
                "QA",
                ProfileFields {
                    model: Some("x".into()),
                    ..fields()
                },
            ),
        )
        .expect("editar");
        assert_eq!(
            named(&store, "QA").map(|s| s.interface),
            Some(Interface::Terminal)
        );
        let chat = ProfileFields {
            interface: Some(Interface::Chat),
            ..fields()
        };
        edit(&mut store, &edit_args("QA", chat)).expect("editar");
        assert_eq!(
            named(&store, "QA").map(|s| s.interface),
            Some(Interface::Chat)
        );

        assert_eq!(parse_interface("Chat"), Ok(Interface::Chat));
        assert!(parse_interface("janela").is_err());
    }

    #[test]
    fn a_profile_is_created_with_the_fields_given_and_the_rules_of_the_form() {
        let mut store = store();
        let before = store.profiles().expect("perfis").len();
        let out = create(
            &mut store,
            &create_args(
                "Tech Lead",
                Provider::Claude,
                ProfileFields {
                    model: Some("opus".to_string()),
                    role: Some("Líder técnico".to_string()),
                    prompt: Some("Quebre a feature em tarefas.\nNão implemente.".to_string()),
                    ..fields()
                },
            ),
        )
        .expect("criar");
        assert!(out.starts_with("Perfil criado: Tech Lead\n"), "{out}");
        assert!(out.contains("Role: Líder técnico"), "{out}");
        // As instruções não são repetidas na saída: só o tamanho.
        assert!(!out.contains("Quebre a feature"), "{out}");
        let saved = named(&store, "Tech Lead").expect("guardado");
        assert_eq!(saved.provider, Provider::Claude);
        assert_eq!(saved.model, "opus");
        assert_eq!(
            saved.instructions,
            "Quebre a feature em tarefas.\nNão implemente."
        );
        assert_eq!(store.profiles().expect("perfis").len(), before + 1);

        // O mesmo nome, com outra caixa, é recusado; "Shell" é reservado; o
        // que a validação do formulário recusa é recusado aqui.
        let again = create(
            &mut store,
            &create_args("tech lead", Provider::Codex, fields()),
        );
        assert!(again.expect_err("repetido").contains("já existe"));
        let shell = create(&mut store, &create_args("shell", Provider::Codex, fields()));
        assert!(shell.expect_err("reservado").contains("reservado"));
        let bad = create(
            &mut store,
            &create_args(
                "Outro",
                Provider::Codex,
                ProfileFields {
                    model: Some("com espaço".to_string()),
                    ..fields()
                },
            ),
        );
        assert!(bad.expect_err("modelo").contains("modelo"));
        assert_eq!(store.profiles().expect("perfis").len(), before + 1);
    }

    #[test]
    fn options_that_dispense_confirmations_need_an_explicit_yes() {
        let mut store = store();
        let loose = || ProfileFields {
            permissions: vec!["approval=never".to_string()],
            ..fields()
        };
        let refused = create(&mut store, &create_args("Solto", Provider::Codex, loose()))
            .expect_err("sem o sim");
        assert!(refused.contains("--ask-for-approval never"), "{refused}");
        assert!(refused.contains("--allow-unattended"), "{refused}");
        assert!(named(&store, "Solto").is_none(), "nada foi guardado");

        let out = create(
            &mut store,
            &create_args(
                "Solto",
                Provider::Codex,
                ProfileFields {
                    allow_unattended: true,
                    ..loose()
                },
            ),
        )
        .expect("com o sim");
        assert!(out.contains("Dispensa confirmações"), "{out}");

        // Também quando a opção vem nos argumentos livres, e ao editar.
        create(
            &mut store,
            &create_args("Calmo", Provider::Claude, fields()),
        )
        .expect("criar");
        let risky = || ProfileFields {
            args: Some("--dangerously-skip-permissions".to_string()),
            ..fields()
        };
        let refused = edit(&mut store, &edit_args("Calmo", risky())).expect_err("sem o sim");
        assert!(
            refused.contains("--dangerously-skip-permissions"),
            "{refused}"
        );
        assert_eq!(named(&store, "Calmo").expect("perfil").args, "");
        // O que já tinha sido aceito não é perguntado de novo…
        edit(
            &mut store,
            &edit_args(
                "Solto",
                ProfileFields {
                    role: Some("Sem freio".to_string()),
                    ..fields()
                },
            ),
        )
        .expect("mesmas opções");
        // …a não ser que o CLI do perfil mude.
        let moved = edit(
            &mut store,
            &edit_args(
                "Solto",
                ProfileFields {
                    executable: Some("/opt/outro/codex".to_string()),
                    ..fields()
                },
            ),
        );
        assert!(
            moved
                .expect_err("outro executável")
                .contains("--allow-unattended")
        );
    }

    #[test]
    fn editing_changes_only_what_was_given() {
        let mut store = store();
        create(
            &mut store,
            &create_args(
                "QA",
                Provider::Codex,
                ProfileFields {
                    model: Some("gpt-x".to_string()),
                    role: Some("Testes".to_string()),
                    permissions: vec!["sandbox=read-only".to_string()],
                    env: vec!["MODO=teste".to_string(), "NIVEL=2".to_string()],
                    ..fields()
                },
            ),
        )
        .expect("criar");

        let mut args = edit_args(
            "qa",
            ProfileFields {
                role: Some(String::new()),
                effort: Some("high".to_string()),
                ..fields()
            },
        );
        args.name = Some("Qualidade".to_string());
        let out = edit(&mut store, &args).expect("editar");
        assert!(out.starts_with("Perfil alterado: Qualidade\n"), "{out}");
        assert!(named(&store, "QA").is_none());
        let saved = named(&store, "Qualidade").expect("renomeado");
        assert_eq!(saved.model, "gpt-x", "o que não foi informado fica");
        assert_eq!(saved.role, "", "um texto vazio limpa o campo");
        assert_eq!(saved.effort, "high");
        assert_eq!(
            saved.permissions,
            [("sandbox".to_string(), "read-only".to_string())]
        );
        assert_eq!(saved.env, "MODO=teste\nNIVEL=2");

        // Uma permissão que o CLI não tem é recusada, com as que ele aceita.
        let bad = edit(
            &mut store,
            &edit_args(
                "Qualidade",
                ProfileFields {
                    permissions: vec!["sandbox=aberta".to_string()],
                    ..fields()
                },
            ),
        )
        .expect_err("permissão");
        assert!(bad.contains("sandbox=read-only|"), "{bad}");
        let bad = edit(
            &mut store,
            &edit_args(
                "Qualidade",
                ProfileFields {
                    permissions: vec!["sem-igual".to_string()],
                    ..fields()
                },
            ),
        )
        .expect_err("formato");
        assert!(bad.contains("chave=valor"), "{bad}");
        // Uma permissão vazia limpa a lista.
        edit(
            &mut store,
            &edit_args(
                "Qualidade",
                ProfileFields {
                    permissions: vec![String::new()],
                    ..fields()
                },
            ),
        )
        .expect("limpar");
        assert!(
            named(&store, "Qualidade")
                .expect("perfil")
                .permissions
                .is_empty()
        );

        // Um perfil que não existe: a mensagem diz quais existem.
        let missing = edit(&mut store, &edit_args("Ninguém", fields())).expect_err("não há");
        assert!(missing.contains("Qualidade"), "{missing}");
    }

    #[test]
    fn the_instructions_can_come_from_a_file() {
        let mut store = store();
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("tmp")
            .join(format!("profile-cli-{}", std::process::id()));
        fs::create_dir_all(&dir).expect("pasta");
        let file = dir.join("lead.md");
        fs::write(&file, "Você é o tech lead.\n").expect("gravar");
        create(
            &mut store,
            &create_args(
                "Lead",
                Provider::Codex,
                ProfileFields {
                    prompt_file: Some(file.clone()),
                    ..fields()
                },
            ),
        )
        .expect("criar");
        assert_eq!(
            named(&store, "Lead").expect("perfil").instructions,
            "Você é o tech lead."
        );
        let missing = create(
            &mut store,
            &create_args(
                "Outro",
                Provider::Codex,
                ProfileFields {
                    prompt_file: Some(dir.join("não-existe.md")),
                    ..fields()
                },
            ),
        );
        assert!(
            missing
                .expect_err("arquivo")
                .contains("não foi possível ler")
        );
        assert!(named(&store, "Outro").is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn removing_asks_for_a_yes_and_listing_shows_what_is_stored() {
        let mut store = store();
        create(
            &mut store,
            &create_args("Revisor", Provider::Claude, fields()),
        )
        .expect("criar");
        let listed = list(&store).expect("listar");
        assert!(
            listed.contains("Revisor\n  CLI: Anthropic Claude Code"),
            "{listed}"
        );

        let mut args = RemoveAgentArgs {
            profile: "revisor".to_string(),
            yes: false,
        };
        let refused = remove(&mut store, &args).expect_err("sem --yes");
        assert!(refused.contains("--yes"), "{refused}");
        assert!(named(&store, "Revisor").is_some());
        args.yes = true;
        assert_eq!(
            remove(&mut store, &args).expect("remover"),
            "Perfil removido: Revisor"
        );
        assert!(named(&store, "Revisor").is_none());
        assert!(
            remove(&mut store, &args)
                .expect_err("já foi")
                .contains("não há perfil")
        );
    }

    #[test]
    fn the_provider_is_read_by_its_name() {
        assert_eq!(parse_provider("Claude"), Ok(Provider::Claude));
        assert_eq!(parse_provider("antigravity"), Ok(Provider::Antigravity));
        let error = parse_provider("gpt").expect_err("desconhecido");
        assert!(error.contains("codex, claude, antigravity"), "{error}");
    }
}
