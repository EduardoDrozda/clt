//! CLT — Command Line Team.
//!
//! Orquestrador local de agentes de IA para desenvolvimento de software,
//! inteiramente no terminal. A biblioteca é dividida por responsabilidade:
//!
//! - [`terminal`]: motor de PTYs e emulação (não depende da TUI);
//! - [`agents`]: adaptadores dos CLIs de agentes, um por provedor;
//! - [`sessions`], [`chats`]: o domínio — projetos e fluxos de trabalho;
//! - [`roles`]: o que um agente faz: nome e instruções, sem modelo nem CLI;
//! - [`storage`]: persistência local em SQLite;
//! - [`git`]: leitura do repositório, branches e worktrees;
//! - [`local_use`]: CPU e memória da árvore de processos de um terminal;
//! - [`memory`]: memória compartilhada do projeto, em arquivos Markdown:
//!   leitura com limites, seções, busca e os avisos entregues aos agentes;
//! - [`team`]: equipe — o plano de tarefas de um chat, o agendador que as
//!   distribui entre agentes e os arquivos de resultado;
//! - [`commands`]: biblioteca de comandos (`/comando`): registro, leitura
//!   da linha e autocompletar, sem conhecer a aplicação;
//! - [`app`]: estado da aplicação, ações e laço de eventos;
//! - [`tui`]: renderização e tradução de eventos de entrada;
//! - [`config`]: caminhos locais e configurações;
//! - [`sim`]: simulador determinístico de agente, usado nos testes.

// O projeto não tem nenhum bloco `unsafe`, e o compilador passa a recusar um.
#![forbid(unsafe_code)]

pub mod acp;
pub mod agents;
pub mod app;
pub mod chats;
pub mod cli;
pub mod commands;
pub mod config;
pub mod git;
pub mod i18n;
pub mod local_use;
pub mod memory;
pub mod profile_cli;
pub mod roles;
pub mod sessions;
pub mod sim;
pub mod storage;
pub mod team;
pub mod terminal;
pub mod tui;
pub mod voice;
