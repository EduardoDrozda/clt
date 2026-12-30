//! A memória do projeto na aplicação.
//!
//! O que é a memória e como ela é lida está em [`crate::memory`]. Aqui fica
//! o que a aplicação faz com ela: o aviso entregue a cada agente aberto, as
//! janelas `/memory` e de contexto em `/usage`, a busca e as referências que vão para a
//! área de entrada.
//!
//! Nada daqui envia a um agente o conteúdo de um arquivo de memória. O
//! aviso diz onde ela está; uma referência diz o arquivo e as linhas; o
//! pedido de consolidação é um prompt que o usuário revisa e envia. Quem lê
//! os arquivos é o agente, com as ferramentas e as permissões do CLI dele.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

use super::palette::InfoLine;
use super::usage::{muted, note, paragraph, row};
use super::{App, NoticeLevel};
use crate::agents::LaunchMode;
use crate::agents::profile::{MemoryNotice, ProfileSettings, secret_shape};
use crate::agents::usage::grouped;
use crate::commands::parser::{self, Input};
use crate::config::display_path;
use crate::config::settings::Key;
use crate::memory::notice::{self, size_text};
use crate::memory::{self, Index, Matching, estimate_tokens, plain_line};
use crate::sessions::Timestamp;
use crate::terminal::TerminalId;

/// Quantos resultados uma busca mostra.
pub const MAX_RESULTS: usize = 8;
/// Caracteres do trecho mostrado de cada resultado.
const SNIPPET_CHARS: usize = 130;
/// Caracteres dos termos de busca repetidos no título da janela.
const QUERY_CHARS: usize = 60;

/// O que `/memory` faz, pela primeira palavra depois do comando.
pub const ACTIONS: &[(&str, crate::i18n::Text)] = &[
    (
        "init",
        crate::tx!(
            "creates the initial files that are missing",
            "cria os arquivos iniciais que faltam"
        ),
    ),
    (
        "add",
        crate::tx!(
            "adds a note to KNOWLEDGE.md",
            "acrescenta uma nota a KNOWLEDGE.md"
        ),
    ),
    (
        "search",
        crate::tx!(
            "searches the memory sections",
            "procura nas seções da memória"
        ),
    ),
    (
        "cite",
        crate::tx!(
            "puts a reference to a result in the prompt",
            "põe no prompt a referência a um resultado"
        ),
    ),
    (
        "consolidate",
        crate::tx!(
            "prepares the request to record what the chat produced",
            "prepara o pedido de registro do que o chat produziu"
        ),
    ),
];

/// Os resultados da última busca, para `/memory cite`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Search {
    /// O projeto em cuja memória a busca foi feita.
    pub project: PathBuf,
    pub found: Vec<Found>,
}

/// Um resultado de uma busca: o que `/memory cite` precisa dele. A
/// referência é escrita na hora de citar, para o chat que estiver
/// selecionado então.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub file: String,
    pub first_line: usize,
    pub last_line: usize,
    /// O título da seção, como está no arquivo.
    pub title: String,
}

impl App {
    // -- o aviso entregue na abertura ------------------------------------------

    /// O aviso da memória do projeto em `project` para uma abertura do
    /// perfil `settings`: o texto a entregar com as instruções, se houver, e
    /// o que fica registrado na execução.
    pub(super) fn memory_notice(
        &self,
        project: Option<&Path>,
        work_dir: &Path,
        settings: &ProfileSettings,
        mode: LaunchMode,
    ) -> (Option<String>, MemoryNotice) {
        let not_sent = |why: &str| (None, MemoryNotice::NotSent(why.to_string()));
        if !self.settings.memory_notice() {
            return not_sent(crate::tr!(
                "turned off in the memory.notice setting",
                "desligado na configuração memory.notice"
            ));
        }
        if let Some(why) = settings.notice_obstacle(mode) {
            return not_sent(why);
        }
        let Some(project) = project else {
            return not_sent(crate::tr!(
                "the chat is not in a session",
                "o chat não está em uma sessão"
            ));
        };
        let listing = match memory::list(project) {
            Ok(Some(listing)) => listing,
            Ok(None) => {
                return not_sent(crate::tr!(
                    "the project has no memory yet (/memory init creates it)",
                    "o projeto ainda não tem memória (/memory init cria)"
                ));
            }
            Err(error) => {
                tracing::warn!(%error, "memória do projeto não lida");
                return not_sent(&crate::trf!(
                    "the memory could not be read: {error}",
                    "a memória não pôde ser lida: {error}"
                ));
            }
        };
        let written = memory::written(&listing);
        if written.is_empty() {
            return not_sent(crate::tr!(
                "the memory has nothing written yet",
                "a memória ainda não tem nada escrito"
            ));
        }
        let text =
            notice::shown_dir(project, work_dir).and_then(|place| notice::launch(&place, &written));
        match text {
            Some(text) => {
                let sent = MemoryNotice::Sent {
                    bytes: text.len(),
                    files: written.len(),
                };
                (Some(text), sent)
            }
            None => not_sent(crate::tr!(
                "the project path has characters that cannot go into the notice",
                "o caminho do projeto tem caracteres que não podem ir para o aviso"
            )),
        }
    }

    // -- /memory -----------------------------------------------------------------

    /// O projeto cuja memória os comandos usam: o da sessão selecionada.
    fn memory_project(&self) -> Result<PathBuf, String> {
        self.selected_session()
            .map(|session| session.project_dir.clone())
            .ok_or_else(|| {
                crate::tr!(
                    "select a session: the memory belongs to its project",
                    "selecione uma sessão: a memória é do projeto dela"
                )
                .to_string()
            })
    }

    /// A pasta da memória como deve ser escrita em um prompt: relativa,
    /// quando o chat trabalha no próprio diretório do projeto; inteira,
    /// quando ele trabalha em outro (um worktree). `None`: o caminho não
    /// pode ser escrito em uma linha de texto.
    fn memory_dir_for_prompt(&self, project: &Path) -> Option<String> {
        match self.selected_chat() {
            Some(chat) => notice::shown_dir(project, chat.work_dir()),
            None => notice::shown_dir(project, project),
        }
    }

    /// `/memory`: o que há na memória do projeto e o que os agentes recebem.
    pub(super) fn show_memory(&mut self) -> Result<(), String> {
        let project = self.memory_project()?;
        let lines = self.memory_lines(&project);
        self.show_info(
            crate::tr!("Project memory", "Memória do projeto").to_string(),
            lines,
        );
        Ok(())
    }

    fn memory_lines(&self, project: &Path) -> Vec<InfoLine> {
        let mut lines = Vec::new();
        let dir = memory::folder(project);
        lines.push(InfoLine::Heading(plain_line(&display_path(&dir), 70)));
        let listing = match memory::list(project) {
            Ok(Some(listing)) => listing,
            Ok(None) => {
                paragraph(
                    &mut lines,
                    crate::tr!(
                        "This project has no memory yet. /memory init creates the folder with the six initial files; /memory add <text> does too, and saves the first note.",
                        "Este projeto ainda não tem memória. /memory init cria a pasta com os seis \
                     arquivos iniciais; /memory add <texto> também, e já guarda a primeira nota."
                    ),
                );
                lines.push(InfoLine::Blank);
                memory_help(&mut lines);
                return lines;
            }
            Err(error) => {
                paragraph(
                    &mut lines,
                    &crate::trf!(
                        "The memory could not be read: {error}.",
                        "A memória não pôde ser lida: {error}."
                    ),
                );
                return lines;
            }
        };
        let (documents, unread) = memory::read(&listing);
        let all = memory::sections(&documents);
        let now = Timestamp::now();
        let (mut bytes, mut sections, mut written) = (0u64, 0usize, 0usize);
        for (index, document) in documents.iter().enumerate() {
            let name = document.info.name.as_str();
            if document.is_blank() {
                lines.push(muted(name, crate::tr!("blank", "em branco")));
                continue;
            }
            let count = all.iter().filter(|section| section.file == index).count();
            bytes += document.info.bytes;
            sections += count;
            written += 1;
            let mut said = format!(
                "{} · ≈ {} tokens · {}",
                size_text(document.info.bytes),
                grouped(estimate_tokens(document.info.bytes)),
                counted(
                    count,
                    crate::tr!("section", "seção"),
                    crate::tr!("sections", "seções")
                ),
            );
            if let Some(changed) = document.info.modified.and_then(timestamp) {
                said.push_str(&format!(" · {}", changed.ago(now)));
            }
            lines.push(row(name, said));
        }
        if written > 1 {
            lines.push(row(
                crate::tr!("Total", "Total"),
                format!(
                    "{} · ≈ {} tokens · {}",
                    size_text(bytes),
                    grouped(estimate_tokens(bytes)),
                    counted(
                        sections,
                        crate::tr!("section", "seção"),
                        crate::tr!("sections", "seções")
                    ),
                ),
            ));
        }
        left_out_notes(&mut lines, &listing, unread);
        if all.len() >= memory::section::MAX_SECTIONS {
            note(
                &mut lines,
                &crate::trf!(
                    "The memory reached the maximum of {} sections: from here on headings no longer split, and the text stays in the last section.",
                    "A memória chegou ao máximo de {} seções: daí em diante os títulos não \
                     dividem mais, e o texto fica na última seção.",
                    grouped(memory::section::MAX_SECTIONS as u64)
                ),
            );
        }

        lines.push(InfoLine::Blank);
        lines.push(InfoLine::Heading(
            crate::tr!("What agents receive", "O que os agentes recebem").to_string(),
        ));
        let (value, source) = self.settings.value(Key::MemoryNotice);
        let on = self.settings.memory_notice();
        let text = self
            .memory_dir_for_prompt(project)
            .and_then(|place| notice::launch(&place, &memory::written(&listing)));
        match text {
            Some(text) if on => {
                paragraph(
                    &mut lines,
                    &crate::trf!(
                        "When opening an agent, CLT tells it where the memory is and which files it has: ≈ {} tokens, once per conversation. The content is not sent: the agent reads the file it needs. Sending everything in every prompt would cost ≈ {} tokens per prompt.",
                        "Ao abrir um agente, o CLT avisa onde a memória está e que arquivos \
                         ela tem: ≈ {} tokens, uma vez por conversa. O conteúdo não é \
                         enviado: o agente lê o arquivo de que precisar. Enviar tudo em cada \
                         prompt custaria ≈ {} tokens por prompt.",
                        grouped(estimate_tokens(text.len() as u64)),
                        grouped(estimate_tokens(bytes)),
                    ),
                );
                // O texto inteiro, para o usuário ver o que vai em seu nome.
                note(
                    &mut lines,
                    crate::tr!("The notice, as it is sent:", "O aviso, como ele vai:"),
                );
                for line in text.lines() {
                    note(&mut lines, line);
                }
            }
            Some(_) => paragraph(
                &mut lines,
                crate::tr!(
                    "Nothing: the opening notice is turned off. Agents only know about the memory from what you write in the prompt (/memory cite helps).",
                    "Nada: o aviso de abertura está desligado. Os agentes só sabem da memória pelo \
                 que você escrever no prompt (/memory cite ajuda)."
                ),
            ),
            None if written == 0 => paragraph(
                &mut lines,
                crate::tr!(
                    "Nothing for now: no file has content. The opening notice is only sent when there is something to read.",
                    "Nada, por enquanto: nenhum arquivo tem conteúdo. O aviso de abertura só vai \
                 quando há o que ler."
                ),
            ),
            None => paragraph(
                &mut lines,
                crate::tr!(
                    "Nothing: the project path has characters that cannot go into an agent's instructions.",
                    "Nada: o caminho do projeto tem caracteres que não podem ir para as instruções \
                 de um agente."
                ),
            ),
        }
        let spec = Key::MemoryNotice.spec();
        lines.push(row(
            spec.name,
            format!("{} · {}", spec.shown(value), source.label()),
        ));
        note(
            &mut lines,
            crate::tr!(
                "The notice goes through the channel of the profile instructions. Where they are the 1st message of the conversation (Antigravity), it is only sent with a profile that has instructions. /usage shows what CLT asked of the CLI of the active tab's agent.",
                "O aviso vai pelo canal das instruções do perfil. Onde elas são a 1ª mensagem da \
             conversa (Antigravity), ele só vai com um perfil que tenha instruções. /usage \
             mostra o que o CLT pediu ao CLI do agente da aba ativa."
            ),
        );
        lines.push(InfoLine::Blank);
        memory_help(&mut lines);
        lines
    }

    /// `/memory init`: cria a pasta e os arquivos iniciais que faltarem.
    pub(super) fn memory_init(&mut self) -> Result<(), String> {
        let project = self.memory_project()?;
        let created = memory::init(&project).map_err(|error| error.to_string())?;
        let place = display_path(&memory::folder(&project));
        let said = if created.is_empty() {
            crate::trf!(
                "memory: nothing to create in {place} — the initial files already exist",
                "memória: nada a criar em {place} — os arquivos iniciais já existem"
            )
        } else if created.len() == memory::STANDARD.len() {
            crate::trf!(
                "memory created in {place}: {} files",
                "memória criada em {place}: {} arquivos",
                created.len()
            )
        } else {
            crate::trf!(
                "memory in {place}: created {}",
                "memória em {place}: criados {}",
                created.join(", ")
            )
        };
        self.notify(said, NoticeLevel::Info);
        Ok(())
    }

    /// `/memory add <texto>`: acrescenta uma nota datada ao arquivo de notas.
    pub(super) fn memory_add(&mut self, text: &str) -> Result<(), String> {
        let project = self.memory_project()?;
        // Sem caracteres de controle nem invisíveis: a nota é lida por
        // agentes, e o que não se vê não pôde ser revisado.
        let text: String = text
            .chars()
            .filter(|c| (!c.is_control() || c.is_whitespace()) && !memory::invisible(*c))
            .collect();
        let text = text.trim();
        if text.is_empty() {
            return Err(crate::tr!(
                "write the note: /memory add <text>",
                "escreva a nota: /memory add <texto>"
            )
            .to_string());
        }
        if text.len() > memory::MAX_NOTE_BYTES {
            return Err(crate::trf!(
                "the note can be at most {} KiB; for long texts, edit the file",
                "a nota pode ter no máximo {} KiB; para textos longos, edite o arquivo",
                memory::MAX_NOTE_BYTES / 1024
            ));
        }
        // A memória é lida por todos os agentes da sessão e pode ir para o
        // repositório: uma credencial não entra nela por aqui.
        if let Some(what) = secret_shape(text) {
            return Err(crate::trf!(
                "the note seems to contain {what}: it was not saved (the memory is read by agents; if it is not a credential, write it directly in {})",
                "a nota parece conter {what}: não foi guardada (a memória é lida pelos agentes; \
                 se não for uma credencial, escreva direto em {})",
                memory::NOTES_FILE
            ));
        }
        let origin = crate::trf!("{} (user)", "{} (usuário)", today());
        let path =
            memory::append_note(&project, &origin, text).map_err(|error| error.to_string())?;
        self.notify(
            crate::trf!(
                "note saved in {}",
                "nota guardada em {}",
                display_path(&path)
            ),
            NoticeLevel::Info,
        );
        Ok(())
    }

    /// `/memory search <termos>`: mostra as seções que tratam dos termos. A
    /// busca é local e não envia nada a nenhum agente.
    pub(super) fn memory_search(&mut self, query: &str) -> Result<(), String> {
        let project = self.memory_project()?;
        if query.trim().is_empty() {
            return Err(crate::tr!(
                "write what to search for: /memory search <terms>",
                "escreva o que procurar: /memory search <termos>"
            )
            .to_string());
        }
        let listing = memory::list(&project)
            .map_err(|error| error.to_string())?
            .ok_or_else(|| {
                crate::tr!(
                    "the project has no memory yet: /memory init creates it",
                    "o projeto ainda não tem memória: /memory init cria"
                )
                .to_string()
            })?;
        let (documents, unread) = memory::read(&listing);
        let sections = memory::sections(&documents);
        let index = Index::build(&sections, Matching::DEFAULT);
        let hits = index.search(query, MAX_RESULTS);

        let mut lines = vec![InfoLine::Heading(crate::trf!(
            "Search: {}",
            "Busca: {}",
            plain_line(query, QUERY_CHARS)
        ))];
        let mut found = Vec::with_capacity(hits.len());
        for (position, hit) in hits.iter().enumerate() {
            let section = &sections[hit.section];
            let file = documents[section.file].info.name.as_str();
            let range = if section.first_line == section.last_line {
                crate::trf!("line {}", "linha {}", section.first_line)
            } else {
                crate::trf!(
                    "lines {}–{}",
                    "linhas {}–{}",
                    section.first_line,
                    section.last_line
                )
            };
            lines.push(row(
                format!("{} · {file}", position + 1),
                format!(
                    "{range} · ≈ {} tokens",
                    grouped(estimate_tokens(section.body.len() as u64))
                ),
            ));
            // O título e o trecho vêm do arquivo: vão sem caracteres de
            // controle, em uma linha.
            let trail = plain_line(&section.trail(), 120);
            if !trail.is_empty() {
                note(&mut lines, &trail);
            }
            note(&mut lines, &plain_line(&section.body, SNIPPET_CHARS));
            found.push(Found {
                file: file.to_string(),
                first_line: section.first_line,
                last_line: section.last_line,
                title: section.title().to_string(),
            });
        }
        if hits.is_empty() {
            paragraph(
                &mut lines,
                crate::tr!(
                    "No section talks about this in those words. The search compares words (without accents, in the singular, by the start of each), not meaning: try other terms, or /memory to see the files.",
                    "Nenhuma seção fala disso com essas palavras. A busca compara palavras (sem \
                 acentos, no singular, pelo começo de cada uma), não o sentido: tente outros \
                 termos, ou /memory para ver os arquivos."
                ),
            );
        }
        lines.push(InfoLine::Blank);
        paragraph(
            &mut lines,
            &crate::trf!(
                "Searched {} in {}. Nothing was sent to any agent.",
                "Procurado em {} de {}. Nada foi enviado a nenhum agente.",
                counted(
                    sections.len(),
                    crate::tr!("section", "seção"),
                    crate::tr!("sections", "seções")
                ),
                counted(
                    documents.iter().filter(|d| !d.is_blank()).count(),
                    crate::tr!("file", "arquivo"),
                    crate::tr!("files", "arquivos")
                ),
            ),
        );
        // O que ficou fora da busca: quem procura precisa saber.
        left_out_notes(&mut lines, &listing, unread);
        if !hits.is_empty() {
            paragraph(
                &mut lines,
                crate::tr!(
                    "/memory cite <n> puts a reference to result n in the prompt — the file, the lines and the heading — so the agent knows which passage to read.",
                    "/memory cite <n> põe no prompt a referência ao resultado n — o arquivo, as \
                 linhas e o título —, para o agente saber qual trecho ler."
                ),
            );
        }
        self.memory_found = Search { project, found };
        self.show_info(
            crate::tr!("Memory — search", "Memória — busca").to_string(),
            lines,
        );
        Ok(())
    }

    /// `/memory cite <n>`: põe na área de entrada a referência ao resultado
    /// `n` da última busca.
    pub(super) fn memory_cite(&mut self, number: &str) -> Result<(), String> {
        let wanted = number.trim();
        let project = self.memory_project()?;
        if self.memory_found.found.is_empty() {
            return Err(crate::tr!(
                "no results: run a search with /memory search <terms>",
                "não há resultados: faça uma busca com /memory search <termos>"
            )
            .to_string());
        }
        // Os resultados são da memória de um projeto: em outra sessão, o
        // mesmo número apontaria para outro arquivo, ou para nenhum.
        if self.memory_found.project != project {
            return Err(crate::trf!(
                "the last search was in another project's memory ({}): search again in this session",
                "a última busca foi na memória de outro projeto ({}): faça a busca nesta sessão",
                plain_line(&display_path(&self.memory_found.project), 60)
            ));
        }
        let found = wanted
            .parse::<usize>()
            .ok()
            .and_then(|n| n.checked_sub(1))
            .and_then(|index| self.memory_found.found.get(index))
            .cloned()
            .ok_or_else(|| {
                crate::trf!(
                    "\"{wanted}\" is not a result of the last search (from 1 to {})",
                    "\"{wanted}\" não é um resultado da última busca (de 1 a {})",
                    self.memory_found.found.len()
                )
            })?;
        // O caminho é escrito para o chat selecionado agora — que pode não
        // ser o da hora da busca, e trabalhar em outro diretório.
        let dir = self.memory_dir_for_prompt(&project).ok_or_else(|| {
            crate::tr!(
                "the project path has characters that cannot go into a prompt",
                "o caminho do projeto tem caracteres que não podem ir para um prompt"
            )
            .to_string()
        })?;
        let lines = (found.first_line, found.last_line);
        let citation = notice::citation(&dir, &found.file, lines, &found.title);
        self.offer_in_prompt(&citation)?;
        let range = if found.first_line == found.last_line {
            crate::trf!("line {}", "linha {}", found.first_line)
        } else {
            crate::trf!(
                "lines {}–{}",
                "linhas {}–{}",
                found.first_line,
                found.last_line
            )
        };
        self.notify(
            crate::trf!(
                "reference in the prompt: {}, {range} — review and send",
                "referência no prompt: {}, {range} — revise e envie",
                found.file
            ),
            NoticeLevel::Info,
        );
        Ok(())
    }

    /// `/memory consolidate`: põe na área de entrada o pedido para o agente
    /// registrar na memória o que o chat produziu. Quem envia é o usuário.
    pub(super) fn memory_consolidate(&mut self) -> Result<(), String> {
        let project = self.memory_project()?;
        if memory::list(&project)
            .map_err(|error| error.to_string())?
            .is_none()
        {
            return Err(crate::tr!(
                "the project has no memory yet: /memory init creates it",
                "o projeto ainda não tem memória: /memory init cria"
            )
            .to_string());
        }
        // O pedido manda o agente escrever nos arquivos iniciais: se um
        // deles é um atalho, a escrita iria para onde o atalho aponta.
        let odd = memory::irregular_standard(&project);
        if !odd.is_empty() {
            return Err(crate::trf!(
                "{} is not a regular file (it is a link or a folder) in {}: CLT does not ask an agent to write there — fix it before consolidating",
                "{} não é um arquivo comum (é um atalho ou uma pasta) em {}: o CLT não pede a \
                 um agente que escreva ali — corrija antes de consolidar",
                odd.join(", "),
                plain_line(&display_path(&memory::folder(&project)), 60)
            ));
        }
        let request = self
            .memory_dir_for_prompt(&project)
            .and_then(|dir| notice::consolidation(&dir))
            .ok_or_else(|| {
                crate::tr!(
                    "the project path has characters that cannot go into a prompt",
                    "o caminho do projeto tem caracteres que não podem ir para um prompt"
                )
                .to_string()
            })?;
        self.offer_in_prompt(&request)?;
        self.notify(
            crate::tr!("consolidation request in the prompt: review and send it to the agent that has this chat's context", "pedido de consolidação no prompt: revise e envie ao agente que tem o contexto \
             deste chat"),
            NoticeLevel::Info,
        );
        Ok(())
    }

    /// Põe `text` na área de entrada do chat selecionado, para o usuário
    /// revisar e enviar. Um comando do CLT que esteja lá — o que acabou de
    /// ser executado — dá lugar ao texto; um prompt em andamento fica, e o
    /// texto vai depois dele.
    pub(super) fn offer_in_prompt(&mut self, text: &str) -> Result<(), String> {
        let index = self.chat_index().ok_or_else(|| {
            crate::tr!(
                "select a chat: the text goes to its input area",
                "selecione um chat: o texto vai para a área de entrada dele"
            )
            .to_string()
        })?;
        let chat = &mut self.chats[index];
        let current = chat.draft.text().trim_end().to_string();
        let is_command = matches!(parser::classify(&current), Input::Command);
        let joined = if current.is_empty() || is_command {
            text.to_string()
        } else {
            format!("{current}\n{text}")
        };
        chat.draft.set_text(&joined);
        chat.history.reset();
        Ok(())
    }

    // -- contexto ---------------------------------------------------------------

    /// O que o CLT entregou ao agente ao abri-lo, para a janela de `/usage`.
    pub(super) fn asked_lines(&self, id: TerminalId) -> Vec<InfoLine> {
        let Some((_, tab)) = self.find_tab(id) else {
            return Vec::new();
        };
        let Some(agent) = tab.agent.as_ref() else {
            return Vec::new();
        };
        let adapter = agent.provider.adapter();
        let mut lines = Vec::new();
        lines.push(InfoLine::Blank);
        lines.push(InfoLine::Heading(
            crate::tr!(
                "What CLT asked of the CLI on opening",
                "O que o CLT pediu ao CLI ao abrir"
            )
            .to_string(),
        ));
        let sized = |bytes: usize| {
            format!(
                "{} · ≈ {} tokens",
                size_text(bytes as u64),
                grouped(estimate_tokens(bytes as u64))
            )
        };
        if tab.saved.is_some() {
            // De uma aba guardada o CLT não sabe: o que foi entregue fica
            // na execução, e não no banco.
            lines.push(muted(
                crate::tr!("Profile instructions", "Instruções do perfil"),
                crate::tr!("N/A", "N/D"),
            ));
            lines.push(muted(
                crate::tr!("Memory notice", "Aviso da memória"),
                crate::tr!("N/A", "N/D"),
            ));
            note(
                &mut lines,
                crate::tr!(
                    "Saved tab: CLT does not keep what it passed to a run that has already ended. After it is resumed, this window shows what gets passed.",
                    "Aba guardada: o CLT não guarda o que passou a uma execução que já terminou. \
                 Depois de retomada, esta janela mostra o que for passado."
                ),
            );
        } else {
            if agent.instructions_bytes > 0 {
                lines.push(row(
                    crate::tr!("Profile instructions", "Instruções do perfil"),
                    sized(agent.instructions_bytes),
                ));
            } else {
                lines.push(muted(
                    crate::tr!("Profile instructions", "Instruções do perfil"),
                    crate::tr!("none", "nenhuma"),
                ));
            }
            match &agent.memory {
                MemoryNotice::Sent { bytes, files } => {
                    lines.push(row(
                        crate::tr!("Memory notice", "Aviso da memória"),
                        crate::trf!(
                            "{} · mentions {}",
                            "{} · fala de {}",
                            sized(*bytes),
                            counted(
                                *files,
                                crate::tr!("file", "arquivo"),
                                crate::tr!("files", "arquivos")
                            )
                        ),
                    ));
                }
                MemoryNotice::NotSent(why) => {
                    lines.push(muted(
                        crate::tr!("Memory notice", "Aviso da memória"),
                        crate::tr!("not sent", "não enviado"),
                    ));
                    note(&mut lines, &crate::trf!("Reason: {why}.", "Motivo: {why}."));
                }
            }
            if agent.instructions_bytes > 0 || matches!(agent.memory, MemoryNotice::Sent { .. }) {
                note(
                    &mut lines,
                    &crate::trf!(
                        "How they are sent: {}.",
                        "Como vão: {}.",
                        adapter.instructions_via().describe()
                    ),
                );
                // O CLT sabe o que pôs na linha de comando, não o que o CLI
                // fez com isso.
                if agent.mode != LaunchMode::New {
                    note(
                        &mut lines,
                        crate::tr!(
                            "This conversation was resumed: the CLI may keep the instructions it started with and not apply these.",
                            "Esta conversa foi retomada: o CLI pode manter as instruções com que \
                         ela começou e não aplicar estas."
                        ),
                    );
                }
                note(
                    &mut lines,
                    crate::tr!(
                        "This is what CLT put on the command line. If the profile's extra arguments also pass instructions, the CLI decides which applies.",
                        "É o que o CLT pôs na linha de comando. Se os argumentos extras do perfil \
                     também passam instruções, é o CLI quem decide o que vale."
                    ),
                );
            }
        }
        paragraph(
            &mut lines,
            crate::tr!(
                "CLT adds nothing else: prompts go as you write them, and the memory content only enters the context when the agent reads a file. Token estimates are CLT's (≈); each model counts its own way.",
                "O CLT não acrescenta mais nada: os prompts vão como você os escreve, e o \
             conteúdo da memória só entra no contexto quando o agente lê um arquivo. As \
             estimativas de tokens são do CLT (≈); cada modelo conta do seu jeito."
            ),
        );

        lines.push(InfoLine::Blank);
        lines.push(InfoLine::Heading(
            crate::tr!("To free up context", "Para liberar contexto").to_string(),
        ));
        paragraph(
            &mut lines,
            crate::tr!(
                "/clear ends this agent and opens another in the same tab, with a new conversation (the instructions and the memory notice are sent again).",
                "/clear encerra este agente e abre outro na mesma aba, com uma conversa nova (as \
             instruções e o aviso da memória vão de novo)."
            ),
        );
        if let Some(command) = adapter.compact_command() {
            paragraph(
                &mut lines,
                &crate::trf!(
                    "/{command} sends {command} to the agent: it is the CLI's own command to summarize the conversation and continue in it.",
                    "/{command} envia {command} ao agente: é o comando do próprio CLI para \
                     resumir a conversa e continuar nela."
                ),
            );
        }
        paragraph(
            &mut lines,
            crate::tr!(
                "/memory consolidate prepares the request for the agent to record in the project memory what matters later — before clearing.",
                "/memory consolidate prepara o pedido para o agente registrar na memória do \
             projeto o que vale para depois — antes de limpar."
            ),
        );
        lines
    }
}

/// O que ficou fora da memória nesta leitura, e por quê.
fn left_out_notes(lines: &mut Vec<InfoLine>, listing: &memory::Listing, unread: usize) {
    for (reason, count) in &listing.left_out {
        note(
            lines,
            &crate::trf!(
                "Left out of memory: {} — {}.",
                "Fora da memória: {} — {}.",
                counted(
                    *count,
                    crate::tr!("folder item", "item da pasta"),
                    crate::tr!("folder items", "itens da pasta")
                ),
                reason.describe()
            ),
        );
    }
    if unread > 0 {
        note(
            lines,
            &crate::trf!(
                "Not read now: {}.",
                "Não lidos agora: {}.",
                counted(
                    unread,
                    crate::tr!("file", "arquivo"),
                    crate::tr!("files", "arquivos")
                )
            ),
        );
    }
}

/// As ações de `/memory`, para as janelas.
fn memory_help(lines: &mut Vec<InfoLine>) {
    lines.push(InfoLine::Heading(
        crate::tr!("Commands", "Comandos").to_string(),
    ));
    for (syntax, what) in [
        (
            "/memory init",
            crate::tr!(
                "creates the initial files that are missing",
                "cria os arquivos iniciais que faltam"
            ),
        ),
        (
            crate::tr!("/memory add <text>", "/memory add <texto>"),
            crate::tr!(
                "adds a dated note to KNOWLEDGE.md",
                "acrescenta uma nota datada a KNOWLEDGE.md"
            ),
        ),
        (
            crate::tr!("/memory search <terms>", "/memory search <termos>"),
            crate::tr!(
                "searches the sections; nothing goes to the agent",
                "procura nas seções; nada vai ao agente"
            ),
        ),
        (
            "/memory cite <n>",
            crate::tr!(
                "puts a reference to result n in the prompt",
                "põe no prompt a referência ao resultado n"
            ),
        ),
        (
            "/memory consolidate",
            crate::tr!(
                "prepares the request to record this chat",
                "prepara o pedido de registro deste chat"
            ),
        ),
    ] {
        lines.push(row(syntax, what));
    }
    paragraph(
        lines,
        crate::tr!(
            "The files belong to the project: edit them as you like, with your editor or by asking an agent. Removing a chat or a session does not touch this folder.",
            "Os arquivos são do projeto: edite-os como quiser, com o seu editor ou pedindo a um \
         agente. Remover um chat ou uma sessão não toca nesta pasta."
        ),
    );
}

/// `2 seções`, `1 seção`.
fn counted(count: usize, one: &str, many: &str) -> String {
    if count == 1 {
        format!("1 {one}")
    } else {
        format!("{} {many}", grouped(count as u64))
    }
}

fn timestamp(time: SystemTime) -> Option<Timestamp> {
    let elapsed = time.duration_since(SystemTime::UNIX_EPOCH).ok()?;
    i64::try_from(elapsed.as_millis()).ok().map(Timestamp)
}

/// A data de hoje no fuso do usuário (`2026-12-29`). Quem sabe o fuso é o
/// sistema: a data é pedida ao programa `date`. Sem ele, vale a data em UTC.
pub(super) fn today() -> String {
    let asked = Command::new("date")
        .arg("+%Y-%m-%d")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|text| text.trim().to_string())
        .filter(|text| is_date(text));
    asked.unwrap_or_else(|| utc_date(Timestamp::now()))
}

/// `text` tem a forma `AAAA-MM-DD`?
fn is_date(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 10
        && bytes.iter().enumerate().all(|(index, byte)| match index {
            4 | 7 => *byte == b'-',
            _ => byte.is_ascii_digit(),
        })
}

/// A data de `at` em UTC, como `AAAA-MM-DD`.
fn utc_date(at: Timestamp) -> String {
    // Dias desde 1970-01-01 para ano, mês e dia do calendário gregoriano
    // (o algoritmo de Howard Hinnant, `civil_from_days`).
    let days = at.0.div_euclid(86_400_000);
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_computed_from_the_clock() {
        let day = 86_400_000;
        assert_eq!(utc_date(Timestamp(0)), "1970-01-01");
        assert_eq!(utc_date(Timestamp(day - 1)), "1970-01-01");
        assert_eq!(utc_date(Timestamp(day)), "1970-01-02");
        // 2000-02-29 (ano bissexto de século) e o dia seguinte.
        assert_eq!(utc_date(Timestamp(11_016 * day)), "2000-02-29");
        assert_eq!(utc_date(Timestamp(11_017 * day)), "2000-03-01");
        // 2026-12-29 12:00 UTC.
        assert_eq!(utc_date(Timestamp(1_798_545_600_000)), "2026-12-29");
        assert_eq!(utc_date(Timestamp(1_798_761_599_000)), "2026-12-31");
        assert_eq!(utc_date(Timestamp(1_798_761_600_000)), "2027-01-01");
    }

    #[test]
    fn only_a_date_is_accepted_from_the_system() {
        assert!(is_date("2026-12-29"));
        for text in ["", "2026-12-9", "29/12/2026", "2026-12-29\n", "2026-12-2x"] {
            assert!(!is_date(text), "{text:?}");
        }
        assert!(is_date(&today()));
    }

    #[test]
    fn counts_agree_with_the_noun() {
        assert_eq!(counted(1, "seção", "seções"), "1 seção");
        assert_eq!(counted(0, "seção", "seções"), "0 seções");
        assert_eq!(counted(1200, "seção", "seções"), "1 200 seções");
    }
}
