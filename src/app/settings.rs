//! As configurações na aplicação: a janela `/settings` e as mudanças feitas
//! de dentro do CLT.
//!
//! As regras de onde vale cada valor estão em [`crate::config::settings`].
//! Aqui, uma mudança é gravada no banco e aplicada ao que está em execução;
//! o `config.toml` nunca é escrito.

use super::palette::InfoLine;
use super::usage::{note, paragraph, row};
use super::{App, NoticeLevel};
use crate::config::display_path;
use crate::config::settings::{Applies, DEFAULT_WORD, Key, Source};
use crate::sessions::Timestamp;

impl App {
    /// `/settings`: mostra cada configuração, o valor em uso e de onde vem.
    pub(super) fn show_settings(&mut self) {
        let lines = self.settings_lines();
        self.show_info("Configurações".to_string(), lines);
    }

    fn settings_lines(&self) -> Vec<InfoLine> {
        let mut lines = Vec::new();
        for key in Key::all() {
            let spec = key.spec();
            let (value, source) = self.settings.value(key);
            lines.push(row(
                spec.name,
                format!("{} · {}", spec.shown(value), source.label()),
            ));
            // Na largura toda: ao lado do nome da chave, o texto não cabe.
            note(&mut lines, &format!("{}.", spec.summary));
            note(
                &mut lines,
                &format!("Aceita: {} · {}.", spec.accepts(), spec.applies.describe()),
            );
        }
        lines.push(InfoLine::Blank);
        lines.push(InfoLine::Heading("Arquivo".to_string()));
        let place = self
            .config_file
            .as_deref()
            .map_or_else(|| "config.toml".to_string(), display_path);
        let found = if self.settings.file_found() {
            "lido quando o CLT foi aberto"
        } else {
            "não existe (é opcional)"
        };
        paragraph(&mut lines, &format!("{place} — {found}."));
        for problem in self.settings.problems() {
            paragraph(&mut lines, &format!("Problema: {problem}."));
        }
        lines.push(InfoLine::Blank);
        lines.push(InfoLine::Heading("Como mudar".to_string()));
        paragraph(
            &mut lines,
            "/settings <chave> <valor> guarda a mudança no banco do CLT; \
             /settings <chave> padrão a desfaz.",
        );
        paragraph(
            &mut lines,
            "O arquivo config.toml é escrito por você e só é lido pelo CLT: o que ele define \
             vale sobre o que foi guardado, e só muda no próprio arquivo. As opções da linha \
             de comando valem para a execução em que foram dadas.",
        );
        lines
    }

    /// A configuração `key`, em uma linha: o valor, a origem e o que aceita.
    pub(super) fn setting_line(&self, key: Key) -> String {
        let spec = key.spec();
        let (value, source) = self.settings.value(key);
        format!(
            "{}: {} ({}) — aceita {}",
            spec.name,
            spec.shown(value),
            source.label(),
            spec.accepts()
        )
    }

    /// `/settings <chave> <valor>`: guarda o valor no banco e o aplica.
    /// `padrão` apaga o que estava guardado.
    pub(super) fn change_setting(&mut self, key: Key, text: &str) -> Result<(), String> {
        let spec = key.spec();
        if self.settings.in_file(key) {
            // O caminho do arquivo está em `/settings`: aqui ele tiraria do
            // aviso a parte que diz o que fazer.
            return Err(format!(
                "{}: definida no config.toml — mude no arquivo",
                spec.name
            ));
        }
        let wanted = text.trim();
        let reset = matches!(
            wanted.to_lowercase().as_str(),
            DEFAULT_WORD | "padrao" | "default"
        );
        let value = if reset {
            None
        } else {
            Some(spec.parse(wanted)?)
        };
        let saved = match value {
            Some(value) => self
                .store
                .set_setting(spec.name, &value.stored(), Timestamp::now()),
            None => self.store.unset_setting(spec.name),
        };
        saved.map_err(|error| format!("{}: não foi gravada — {error}", spec.name))?;
        self.settings.set_stored(key, value);
        self.apply_setting(key);
        let (now, source) = self.settings.value(key);
        let shown = spec.shown(now);
        let said = if source == Source::CommandLine {
            // O que foi guardado vale a partir da próxima execução.
            let kept = value.map_or_else(|| "o padrão".to_string(), |value| spec.shown(value));
            format!(
                "{}: guardado {kept}; nesta execução vale a linha de comando ({shown})",
                spec.name
            )
        } else {
            let origin = if reset { " (padrão)" } else { "" };
            let when = match spec.applies {
                Applies::Now => String::new(),
                later => format!(" — {}", later.describe()),
            };
            format!("{}: {shown}{origin}{when}", spec.name)
        };
        self.notify(said, NoticeLevel::Info);
        Ok(())
    }

    /// Passa a usar o valor vigente de `key` no que está em execução.
    fn apply_setting(&mut self, key: Key) {
        match key {
            Key::Sidebar => self.sidebar = self.settings.sidebar(),
            // O motor usa estes valores nos terminais que abrir a seguir.
            Key::Scrollback => {
                self.manager.config_mut().scrollback_lines = self.settings.scrollback();
            }
            Key::SubmitPause => {
                self.manager.config_mut().submit_pause = self.settings.submit_pause();
            }
            Key::ReactionTimeout => {
                self.manager.config_mut().submit_reaction_timeout =
                    self.settings.reaction_timeout();
            }
            // Lidos de `settings` por quem os usa (a tela, o histórico, a
            // abertura de um agente), ou só valem ao reabrir (o mouse, o log).
            Key::SidebarWidth
            | Key::SidebarSide
            | Key::Theme
            | Key::Blink
            | Key::PromptHistory
            | Key::MemoryNotice
            | Key::TeamParallel
            | Key::TeamTaskMinutes
            | Key::TeamUnattended
            | Key::Mouse
            | Key::LogLevel => {}
        }
    }
}
