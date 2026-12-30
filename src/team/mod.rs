//! Equipe: vários agentes colaborando em um chat, a partir de um plano.
//!
//! Um **plano** é um arquivo que diz quais tarefas existem, que perfil de
//! agente faz cada uma e de quais outras cada uma depende ([`plan`]). Uma
//! **execução** do plano ([`run`]) abre um agente por tarefa, entrega o
//! pedido quando o agente informa que está pronto, espera o resultado e só
//! então libera as tarefas que dependiam dela.
//!
//! O que cada agente produz vai para um **arquivo de resultado**
//! ([`files`]); é por ele que o CLT sabe que a tarefa terminou e é ele que
//! as tarefas seguintes recebem — como referência, não como conteúdo. Os
//! agentes não falam entre si: quem encaminha é o CLT, uma vez, seguindo as
//! dependências do plano. Sem ciclos no plano e sem reenvio automático, não
//! há como uma conversa entre agentes se repetir sem fim.
//!
//! A **equipe** de um projeto ([`members`]) diz que agente faz cada role e com
//! que prompt; com ela, uma tarefa cita a role em vez do perfil.
//!
//! Sem plano escrito, o trabalho anda pela conversa ([`flow`]): o pedido sai
//! do chat principal, vai para quem lidera e dela para os demais.
//!
//! Este módulo não conhece a interface nem os terminais: o agendador recebe
//! o que foi observado de cada agente e devolve o que deve ser feito. Tudo o
//! que vem dos arquivos — o plano e os resultados — é dado não confiável: o
//! plano só é executado depois de o usuário confirmá-lo, e os resultados
//! nunca são copiados para dentro de um pedido.

pub mod files;
pub mod flow;
pub mod members;
pub mod plan;
pub mod run;
pub mod text;

pub use plan::{Plan, TaskSpec};
pub use run::{AgentRef, AgentView, End, Failure, Hold, Phase, ResultView, Run, Seen, Step, Task};
