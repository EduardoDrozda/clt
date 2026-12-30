# Roadmap técnico

As fases seguem a especificação (§20). Cada fase termina com `cargo fmt`,
`cargo clippy` e `cargo test` limpos, testes novos para o que foi adicionado e
os documentos atualizados. Nenhuma fase começa antes de a anterior ser aceita.
**As dez fases estão concluídas e aprovadas** (a última em 2026-12-29).

## Fase 1 — Pesquisa e prova de conceito · **concluída e aprovada (2026-12-28)**

| Item da especificação | Situação | Evidência |
|---|---|---|
| Investigar as bibliotecas | feito | [LIBRARIES.md](LIBRARIES.md) |
| Verificar a documentação oficial dos agentes | feito, com a origem de cada dado marcada | [AGENT_CAPABILITIES.md](AGENT_CAPABILITIES.md) |
| Validar execução real de PTYs | feito | testes do motor (`tests/engine.rs`) |
| Validar emulação ANSI | feito | testes do emulador; reprodução idêntica à do tmux |
| Executar o Codex em um painel Ratatui | feito | [TESTING.md](TESTING.md#codex-cli-01800--portão-da-fase-1) |
| Enviar entradas ao Codex | feito | idem |
| Testar redimensionamento | feito | idem + testes |
| Testar saída contínua | feito | idem + testes |
| Testar encerramento | feito | idem + testes |
| Benchmarks iniciais | feito | [BENCHMARKS.md](BENCHMARKS.md) |

As duas decisões que dependiam de validação foram aprovadas: `Esc` é repassado
ao agente e `Ctrl+]` volta ao CLT ([ADR-008](DECISIONS.md#adr-008)), e o
recorte da Fase 1 ([ADR-016](DECISIONS.md#adr-016)).

## Fase 2 — Interface TUI · **concluída e aprovada (2026-12-28)**

| Item da especificação (§20) | Situação | Evidência |
|---|---|---|
| Barra lateral | feito: sessão, chats com número, ícones, `+N`, situação, seleção | `tui/sidebar.rs`; testes de renderização e ponta a ponta |
| Abas | feito na Fase 1; agora por chat | `tui/tabs.rs` |
| Painel | feito na Fase 1 | `tui/terminal.rs` |
| Área de entrada | feito: várias linhas, histórico, edição, alternância com o PTY | `app/prompt.rs`, `tui/chat.rs`; Codex real |
| Barra de contexto | feito; métricas sem fonte continuam `N/D` | `tui/context_bar.rs` |
| Navegação | feito: `↑↓` chats, `←→` abas, `Tab` foco, `Enter`, `Esc`, `?` | `tui/input.rs` |
| Identidade visual | feito: paleta do projeto, sem branco | testes de paleta em todos os modos |
| Estados de foco | feito: três modos, com cor e rodapé próprios | [ADR-022](DECISIONS.md#adr-022) |

Da área de entrada, comandos `/` e autocompletar pertencem à Fase 5.

As três decisões que dependiam de validação foram aprovadas: o Enter retido
quando o agente não reage ao texto ([ADR-020](DECISIONS.md#adr-020)), o ciclo
de foco e as teclas ([ADR-022](DECISIONS.md#adr-022)) e o recorte da fase
([ADR-024](DECISIONS.md#adr-024)).

Questão que continua em aberto: a área de entrada duplica o campo de digitação
que cada agente já tem. Ela passa a valer mais quando houver envio a vários
agentes (Fase 10) e comandos (Fase 5); até lá, o modo Terminal continua sendo
o caminho direto.

## Fase 3 — Sessões e chats · **concluída e aprovada em 2026-12-28**

| Item da especificação (§20) | Situação | Evidência |
|---|---|---|
| Criar sessões | feito: a do diretório de partida é criada sozinha; `S` cria outras | `app/workspace.rs`; testes de aplicação e ponta a ponta |
| Remover sessões | feito, com confirmação; encerra os processos, não toca no disco | idem |
| Criar chats | feito: formulário com nome e onde trabalhar | `app/form.rs` |
| Remover chats | feito, com confirmação; apaga registro, rascunho e histórico | [ADR-031](DECISIONS.md#adr-031) |
| IDs numéricos | feito: persistentes, exclusivos do CLT, nunca reutilizados | `storage/`; teste de reinício com o binário real |
| Associação com projetos | feito: sessões associadas a diretórios existentes (várias por diretório desde a Fase 5); detecção de repositório Git | [ADR-027](DECISIONS.md#adr-027), [ADR-052](DECISIONS.md#adr-052) |
| Suporte a Git worktrees | feito: diretório da sessão, branch existente, branch nova ou worktree isolado | [ADR-029](DECISIONS.md#adr-029); testes com repositórios temporários |

Além da lista: renomear sessões e chats (`r`), resumo da sessão no painel e
histórico de prompts por chat.

Decisões desta fase, aprovadas em 2026-12-28:

1. O SQLite entrou agora, só com sessões e chats, em vez de esperar a Fase 8
   ([ADR-025](DECISIONS.md#adr-025)).
2. Abrir `clt` em um diretório sem sessão cria a sessão e um primeiro chat
   ([ADR-027](DECISIONS.md#adr-027)).
3. A sessão é uma linha selecionável da barra lateral; `c`, `S`, `r` e `d`
   criam, renomeiam e removem ([ADR-028](DECISIONS.md#adr-028)).
4. As opções de branch trocam a branch do diretório da sessão; os worktrees
   ficam em `~/.clt/worktrees`, fora do projeto
   ([ADR-029](DECISIONS.md#adr-029)).
5. O CLT não apaga worktrees, branches nem arquivos; a operação separada de
   excluir um worktree ficou de fora ([ADR-031](DECISIONS.md#adr-031)).
6. Confirmar passou a exigir um `s` deliberado, depois de 0,4 s; qualquer
   outra tecla cancela, e teclas digitadas logo depois de um programa
   terminar são descartadas ([ADR-034](DECISIONS.md#adr-034)), o que mudou
   uma regra da ADR-022.

Verificação: 250 testes automáticos (10 execuções seguidas sem falha no código
final), validação manual com o binário real e uma revisão independente do
código, que apontou 15 pontos: 9 corrigidos por inteiro, 5 corrigidos em
parte, com o restante registrado como limitação, e 1 mantido como decisão
documentada ([TESTING.md](TESTING.md#defeitos-encontrados-pelos-testes)).
O benchmark foi refeito no código final ([BENCHMARKS.md](BENCHMARKS.md#fase-2--fase-3)).

Pendência de pesquisa que segue para a Fase 4: como obter o identificador de
sessão de cada agente, para associar chat ↔ sessão nativa (só o Claude Code
aceita um identificador definido de antemão).

## Fase 4 — Agentes · **concluída e aprovada em 2026-12-28**

| Item da especificação (§20) | Situação | Evidência |
|---|---|---|
| Perfis globais | feito: nome, provedor, ícone, executável, argumentos, modelo, esforço, papel, instruções, permissões e variáveis de ambiente; criar, editar e remover; vários por provedor; gravados no banco | `agents/profile.rs`, `storage/`; [ADR-035](DECISIONS.md#adr-035) |
| Codex | feito: modelo, esforço, sandbox, aprovação, instruções e continuação; conferido com o CLI real até o `/status` e a mensagem montada | `agents/codex.rs`; [TESTING.md](TESTING.md#fase-4--perfis-com-os-três-clis-reais) |
| Claude | feito: modelo, esforço, modo de permissão, instruções e continuação; com o CLI real, só até o diálogo de confiança | `agents/claude.rs`; idem |
| Antigravity | feito: modelo, esforço, modo, sandbox, instruções como primeira mensagem e continuação; com o CLI real, só até o diálogo de confiança | `agents/antigravity.rs`; idem |
| Múltiplos agentes por chat | feito: perfis diferentes lado a lado e várias instâncias do mesmo perfil | testes de aplicação com CLIs falsos |
| Terminais adicionais | feito: shell pelo seletor e por `/create-terminal` (a tecla `t` foi removida) | [ADR-043](DECISIONS.md#adr-043) |
| Configurações individuais | feito: por perfil; cada instância guarda as suas | [ADR-041](DECISIONS.md#adr-041) |

Além da lista: continuar a conversa mais recente de um agente (`r`), o aviso
de perfis que reduzem confirmações e a recusa de credenciais em variáveis de
ambiente.

Decisões desta fase, aprovadas em 2026-12-28:

1. Os perfis ficam no banco, não em `~/.clt/profiles/`, e o CLT cria um perfil
   sem opções para cada CLI ([ADR-035](DECISIONS.md#adr-035)).
2. Papel e instruções chegam por um caminho diferente em cada CLI; **no
   Antigravity vão como primeira mensagem**, e no Codex por uma opção que a
   ajuda local marca como obsoleta ([ADR-037](DECISIONS.md#adr-037)).
3. Um perfil **pode** reduzir as confirmações do agente, desde que o usuário
   responda "sim" ao salvar; o CLT avisa em vermelho, mas não proíbe
   ([ADR-038](DECISIONS.md#adr-038)).
4. A retomada entregue é "continuar a mais recente do diretório"; retomar a
   conversa de uma aba específica e restaurar abas ficam para a Fase 8
   ([ADR-040](DECISIONS.md#adr-040)).
5. Teclas novas (`t`; `r`, `a`, `e`, `d` no seletor) e `--open <PERFIL>` por
   nome ([ADR-042](DECISIONS.md#adr-042)).
6. O recorte da fase, em especial a leitura de "terminais adicionais" e
   "configurações individuais" ([ADR-043](DECISIONS.md#adr-043)).

O que **não** foi verificado, por exigir o uso da conta do usuário ou aceitar
um diálogo de confiança: um agente real obedecendo às instruções de um perfil;
a continuação de uma conversa com mensagens; a interface principal do Claude
Code e do Antigravity.

Verificação: 320 testes automáticos (10 execuções seguidas sem falha no código
final), `cargo fmt --check` e `cargo clippy --all-targets` sem avisos, nenhum
`unsafe`, validação manual com os três CLIs reais através do CLT (sem enviar
prompts e sem aceitar diálogos de confiança) e uma revisão independente do
código, que apontou sete pontos — um alto (opções que reduzem confirmações
não detectadas em "Argumentos"), um médio (credenciais ainda graváveis) e
cinco baixos. Os sete foram corrigidos, cada um com teste; o que a detecção e
a recusa de credenciais continuam sem alcançar está escrito nas ADRs 038 e
039. A repetição da bateria ainda encontrou um defeito herdado da Fase 3 (duas
instâncias abrindo o banco ao mesmo tempo), também corrigido
([TESTING.md](TESTING.md#defeitos-encontrados-pelos-testes)). O benchmark foi
refeito no código final ([BENCHMARKS.md](BENCHMARKS.md#fase-3--fase-4)).

Pendência de pesquisa que segue para a Fase 8: como obter o identificador de
sessão de cada agente (só o Claude Code aceita um identificador definido de
antemão).

Regra mantida: nenhuma opção que reduza confirmações é passada por iniciativa
do CLT.

## Fase 5 — Slash commands · **concluída e aprovada em 2026-12-28**

| Item da especificação (§20) | Situação | Evidência |
|---|---|---|
| Registro de comandos | feito: 24 comandos, cada um com nome, apelidos, resumo, detalhes, argumentos, contexto, disponibilidade e handler; declarações incoerentes são recusadas ao registrar | `commands/mod.rs`, `app/commands.rs`; [ADR-044](DECISIONS.md#adr-044) |
| Parser | feito: palavras, aspas, barra invertida, último argumento com o resto da linha; separa comando, texto para o agente (`//`) e prompt | `commands/parser.rs`; [ADR-045](DECISIONS.md#adr-045) |
| Autocomplete | feito: nomes e apelidos enquanto se digita; argumentos com o que existe (chats, sessões, perfis, abas, comandos); `Tab` completa | `commands/complete.rs`, `app/palette.rs`; [ADR-046](DECISIONS.md#adr-046) |
| Ajuda contextual | feito: o pé da janela acompanha o comando marcado e o argumento da vez; `/help` lista e `/help comando` detalha | idem |
| Aliases | feito: `/hire`, `/fire`, `/payroll`, `/overtime`, `/department`, `/meeting`; os convencionais continuam valendo | [ADR-048](DECISIONS.md#adr-048) |
| Validações | feito: nome desconhecido (com os parecidos), contexto que falta, argumento que não existe, argumentos demais, aspas abertas, nomes inválidos; um erro não fecha a janela | testes de unidade e de aplicação |

Dos 24 comandos, **17 funcionam** e **7 aguardam a fase deles** — `/model`,
`/effort`, `/usage` (7), `/settings` (8), `/memory`, `/context`, `/clear` (9):
aparecem apagados na lista, com a fase, e não executam nada
([ADR-047](DECISIONS.md#adr-047)).

Entraram durante a fase, a pedido do usuário (2026-12-28):

- **O chat usa o nome que a primeira aba dá a si mesma**, até ser renomeado
  ([ADR-049](DECISIONS.md#adr-049)).
- **`/rename-session` e `/rename-chat`** — renomear já existia pela tecla `r`
  ([ADR-048](DECISIONS.md#adr-048)).
- **O formulário de nova sessão começa pelo nome**, e a janela de comandos diz
  onde digitar um nome ([ADR-050](DECISIONS.md#adr-050)).
- **Sessão sem diretório informado fica no diretório em que o `clt` foi
  aberto.** Para isso valer no caso comum, um diretório passou a aceitar mais
  de uma sessão, e o banco foi para o esquema 4
  ([ADR-052](DECISIONS.md#adr-052)).

Decisões desta fase, aprovadas em 2026-12-28:

1. Na área de entrada, `/texto` é comando do CLT e `//texto` vai ao agente; um
   comando desconhecido não é repassado ([ADR-045](DECISIONS.md#adr-045)).
   **Muda um comportamento da Fase 2.**
2. A janela de comandos e as teclas dela ([ADR-046](DECISIONS.md#adr-046)).
3. Comandos de fases futuras listados, sem executar; `/model` e `/effort`
   ficam para a Fase 7 ([ADR-047](DECISIONS.md#adr-047)).
4. O que cada comando faz — em especial, `/fire` encerra o processo e deixa a
   aba ([ADR-048](DECISIONS.md#adr-048)).
5. As regras do nome automático dos chats, inclusive valer para um shell na
   primeira aba ([ADR-049](DECISIONS.md#adr-049)).
6. O nome primeiro no formulário de sessão ([ADR-050](DECISIONS.md#adr-050)).
7. O recorte da fase ([ADR-051](DECISIONS.md#adr-051)).
8. Diretório em branco é o de partida, e um diretório pode ter várias sessões
   ([ADR-052](DECISIONS.md#adr-052)). **Muda um ponto já aprovado da
   ADR-027** e reconstrói a tabela de sessões do banco.

Perguntas em aberto para o usuário: o que `/clear` deve limpar; se `/context`
é da Fase 7 ou da 9.

O que **não** foi verificado: os títulos que o Claude Code e o Antigravity dão
a si mesmos (não passaram do diálogo de confiança) e o nome automático com o
Codex real em execução (a regra vem das capturas da Fase 1; os testes usam o
agente simulado). Nenhum comando foi executado com um agente real aberto.

Verificação: 399 testes automáticos (10 execuções seguidas sem falha no código
final), `cargo fmt --check` e `cargo clippy --all-targets` sem avisos, nenhum
`unsafe`, validação manual com o binário de release sem nenhum CLI real, e uma
revisão independente do código, que apontou oito pontos:

- dois no `Enter` da janela de comandos — executava um comando diferente do
  escrito quando o cursor estava no meio do nome (alto), e abria o perfil
  errado em nomes de várias palavras (médio-alto);
- quatro no caminho do título até o nome do chat — **um programa conseguia
  travar a interface** com um título enorme e uma rajada de trocas (médio;
  era suspeita e foi reproduzido com o binário), nome sem limite em bytes,
  título gravado por cima de um nome escolhido em outra instância, e um
  número completado com outro (baixos);
- dois menores — texto colado que perdia as quebras de linha e um agente que
  caía com erro marcado como "encerrado a pedido".

Os oito foram corrigidos, cada um com teste; a regra do `Enter` mudou por
causa deles ([ADR-046](DECISIONS.md#adr-046)), e o título passou a ter custo
limitado em todo o caminho ([ADR-049](DECISIONS.md#adr-049)). A revisão leu
por inteiro o código novo da fase; não leu `app/profile_form.rs`, os desenhos
de `tui/` fora da janela de comandos, `agents/`, `git.rs` nem `sim.rs`.

A sessão sem diretório informado ([ADR-052](DECISIONS.md#adr-052)) entrou
**depois** dessa revisão e não passou por ela. O que a sustenta: testes nos
quatro níveis; as duas travas da migração do banco exercitadas quebrando o
código de propósito; e a migração conferida em uma cópia do banco do usuário
(esquema 2 para 4, nenhuma linha alterada). Uma rodada de 10 execuções da
bateria teve duas falhas, de duas corridas antigas nos próprios testes, que
foram reproduzidas sob carga e corrigidas ([TESTING.md](TESTING.md)).

## Fase 6 — Estados e notificações · **concluída e aprovada em 2026-12-28**

| Item da especificação (§20) | Situação | Evidência |
|---|---|---|
| Status dos agentes | feito: os nove estados do §11, calculados do processo e do que o programa informa pelo OSC 7501; estado do chat pelo agente mais urgente; `Estado:` na barra de contexto e em `/list-agents` | `terminal/program_status.rs`, `agents/state.rs`, `app/states.rs`; [ADR-053](DECISIONS.md#adr-053), [ADR-055](DECISIONS.md#adr-055), [ADR-056](DECISIONS.md#adr-056) |
| Indicadores animados | feito: ponto verde piscando (trabalhando), laranja fixo (concluído), linha do chat e aba piscando em âmbar (aguardando), vermelho, cinza; cada estado também tem uma marca própria; nada pisca sem um estado informado | `tui/indicator.rs`; [ADR-058](DECISIONS.md#adr-058) |
| Solicitações de aprovação | feito: `blocked` + `permission`; aviso, alerta no cabeçalho, tecla `a`; **o CLT não responde** e recusa prompts da área de entrada enquanto o agente espera. Visto com o Claude Code e o Antigravity reais, no diálogo de confiança | [ADR-059](DECISIONS.md#adr-059); [TESTING.md](TESTING.md#fase-6--estados-com-os-três-clis-reais) |
| Solicitações de informações | feito: `blocked` + `question`, `auth` ou sem motivo; o mesmo alerta, com outra marca (`?`). Com agentes reais, só o pedido de login do Antigravity foi visto, por um instante | idem |
| Detecção de erros | feito: erro informado pelo programa (some ao ser visto) e erro do processo (código de saída ou sinal; definitivo) | [ADR-055](DECISIONS.md#adr-055), [ADR-057](DECISIONS.md#adr-057) |
| Encerramento | feito: processo que termina com sucesso, ou a pedido, fica "encerrado"; o que ele dizia estar fazendo é descartado | idem |

Além da lista: a resposta à consulta de capacidades, sem a qual o Claude Code
e o Antigravity não informam nada ([ADR-054](DECISIONS.md#adr-054));
notificações e progresso por OSC 9 ([ADR-060](DECISIONS.md#adr-060)); a
legenda dos indicadores em `/list-agents`.

Decisões desta fase, **aprovadas em 2026-12-28**:

1. O estado vem **só** do que o programa informa; não há dedução pela tela.
   Quem não informa fica N/D ([ADR-053](DECISIONS.md#adr-053)).
2. O CLT responde à consulta `OSC 7501 ; ?` — a única coisa que ele escreve
   em um terminal sem o usuário pedir ([ADR-054](DECISIONS.md#adr-054)).
3. Como os nove estados saem dos fatos: o fim do processo vale mais que o
   último relato; "iniciando" só para agentes; bloqueio sem motivo é
   "aguardando resposta" ([ADR-055](DECISIONS.md#adr-055)).
4. A ordem de urgência do estado do chat, considerando todas as abas
   ([ADR-056](DECISIONS.md#adr-056)).
5. "Concluído" e "erro informado" ficam até o usuário fazer algo com a aba
   ([ADR-057](DECISIONS.md#adr-057)).
6. Os indicadores: "amarelo" é o âmbar da paleta; "quadro do chat piscando" é
   a linha do chat na barra lateral, com a aba ([ADR-058](DECISIONS.md#adr-058)).
7. Avisos, alerta no cabeçalho, tecla `a`, e a recusa de prompts a quem
   espera o usuário ([ADR-059](DECISIONS.md#adr-059)). **Completa a ADR-020.**
8. OSC 9 vira aviso; OSC 9;4 só vale sem OSC 7501
   ([ADR-060](DECISIONS.md#adr-060)).
9. O recorte da fase e os limites da detecção — em especial, **hooks e linha
   de status dos CLIs ficaram fora**, porque exigem escrever na configuração
   dos CLIs do usuário ([ADR-061](DECISIONS.md#adr-061)).

O que **não** foi verificado com agentes reais: o pedido de aprovação de um
comando ou de uma edição durante uma tarefa, em qualquer dos três; `working`
e `done` no Claude Code e no Antigravity; `question` e `error`. Exigem enviar
um prompt e, nos dois últimos, aceitar o diálogo de confiança. Nesses casos o
comportamento do CLT está coberto só pelo agente simulado.

Perguntas em aberto para o usuário:

- Quer que o CLT avise **fora** dele (campainha do terminal, que no Windows
  Terminal pisca a aba e a barra de tarefas) quando um agente pedir aprovação
  e a janela estiver sem foco? Hoje não avisa.
- Hooks e linha de status dos CLIs como segunda fonte de estado (e fonte de
  modelo, contexto e consumo na Fase 7): o CLT pode escrever na configuração
  dos CLIs, mesclando com o que existe? Sem isso, a Fase 7 fica limitada ao
  que cada CLI expõe por linha de comando.

Verificação: 472 testes automáticos (10 execuções seguidas sem falha no
código final; cada teste novo e cada bateria inteira repetidos também sob
carga), `cargo fmt --check` e `cargo clippy --all-targets` sem avisos, nenhum
`unsafe`, validação manual com o agente simulado e com os três CLIs reais
(sem enviar prompt e sem aceitar nada em nome do usuário), o benchmark
completo no código final ([BENCHMARKS.md](BENCHMARKS.md)) e uma revisão
independente do código, que apontou catorze pontos:

- **dois graves.** O Enter de um prompt confirmava um pedido de aprovação
  que o agente abrisse durante o envio — a conferência do estado era feita só
  quando o usuário enviava, não na hora de escrever (reproduzido pela
  revisão; contraria o "não aprovar automaticamente"). E um programa que
  consultasse o estado sem ler as respostas enchia o log do CLT a 2 GB por
  minuto.
- **dois médios.** Entre 24 e 44 colunas nada na tela indicava um agente à
  espera em outro chat; e o aviso de "pede aprovação" podia se perder com a
  fila de eventos cheia.
- **seis menores, corrigidos**: texto do programa que fechava as aspas do
  aviso; pilhas de acentos; roda e clique do mouse chegando a um agente com
  pedido aberto; um "0%" que o programa não informou; uma aba fora da tela
  que acordava o CLT; e a lista de `/list-agents`, que não dizia ser uma
  fotografia.
- **quatro que são limites do desenho, agora escritos**: o estado deixado
  por um programa que morre dentro de um shell vivo; um programa que ocupa o
  rodapé com avisos; a resposta à consulta dada também com um pedido aberto;
  e o fato de qualquer coisa que escreva no terminal poder apagar um
  `blocked` ([ADR-054](DECISIONS.md#adr-054),
  [ADR-061](DECISIONS.md#adr-061)).

Os dez defeitos foram corrigidos, cada um com teste; os três testes do Enter
foram conferidos contra o código sem a correção (falham). A revisão leu por
inteiro o leitor do protocolo, o motor de terminais, a máquina de estados, a
aplicação, o laço de eventos, os indicadores e as nove decisões; leu em parte
`tui/view.rs`, `tui/input.rs`, `app/commands.rs` e `tests/engine.rs`; não leu
`app/profiles.rs`, `terminal/emulator.rs`, `terminal/input.rs`,
`terminal/manager.rs` nem o restante dos testes. Não executou a bateria nem
CLIs reais.

**As correções entraram depois dessa revisão e não passaram por outra.** O
que as sustenta são os testes (nos três níveis para o Enter e para a fila de
eventos), a conferência contra o código sem a correção e a repetição sob
carga. A repetição das baterias inteiras sob carga encontrou ainda dois
testes antigos, das Fases 1 e 3, com uma suposição de ordem que a máquina
carregada não respeita; eram defeitos dos testes e foram corrigidos
([TESTING.md](TESTING.md#defeitos-encontrados-pelos-testes)).

Regra mantida: o CLT mostra o pedido de aprovação e leva o usuário até ele;
nunca responde em seu lugar.

## Fase 7 — Modelos e consumo · **concluída e aprovada em 2026-12-28**

| Item da especificação (§20) | Situação | Evidência |
|---|---|---|
| Seleção de modelos | feito: `/model [nome]` muda o modelo no perfil do agente da aba ativa; sem o nome, mostra a lista que o próprio CLI fornece (`codex debug models`, `agy models`; o Claude Code não lista). Vale na próxima abertura do perfil | `agents/catalog.rs`, `agents/query.rs`, `app/commands.rs`; [ADR-066](DECISIONS.md#adr-066), [ADR-067](DECISIONS.md#adr-067) |
| Configuração de esforço | feito: `/effort [nível]` (`/overtime`), com os níveis fixos do CLI ou, no Codex, os que o modelo do perfil aceita | idem |
| Métricas | feito, só com o que cada CLI informa: modelo e esforço **em uso**, contexto, tokens (com cache), limites da assinatura, tempo de execução, uso local de processador e memória. O que não tem fonte é N/D, com o motivo | `agents/usage.rs`, `agents/codex/{title,rollout}.rs`, `agents/claude/transcript.rs`, `agents/antigravity/query.rs`, `local_use.rs`; [ADR-062](DECISIONS.md#adr-062) a [ADR-065](DECISIONS.md#adr-065) |
| Barra de contexto | feito: modelo, esforço, contexto e tokens reais quando o CLI os informa; "(perfil)" quando só se sabe o que foi pedido; N/D no resto | `tui/context_bar.rs` |
| Monitoramento de uso | feito: `/usage` (`/payroll`), com blocos separados para tokens, limites da assinatura, consumo faturado (N/D), estimativa de custo (N/D), uso local e fontes; resumo de todos os agentes abertos | `app/usage.rs`; [ADR-068](DECISIONS.md#adr-068) |

Além da lista, a pedido do usuário durante a fase: a área de prompt do CLT
com moldura, título e cor de foco ([ADR-071](DECISIONS.md#adr-071)).

O que cada provedor informa está na tabela da
[ADR-072](DECISIONS.md#adr-072). Em resumo: o **Codex** informa quase tudo
(pelo título que o CLT pede e pelo arquivo de sessão); o **Claude Code**
informa modelo, esforço e tokens, mas não o percentual de contexto nem os
limites; o **Antigravity** informa só os limites da conta.

Decisões desta fase, **aprovadas em 2026-12-28**:

1. Só o que o próprio CLI informa, por três caminhos (título, arquivo de
   sessão, comando); nenhuma API de provedor; **nada é escrito na
   configuração dos CLIs** ([ADR-062](DECISIONS.md#adr-062)).
2. O CLT pede ao Codex, em toda abertura, o título do terminal com os
   números do consumo — o que faz o Codex abrir em "modo embutido", com um
   aviso ao iniciar ([ADR-063](DECISIONS.md#adr-063)).
3. Conversas novas do Claude Code abrem com um identificador de sessão
   escolhido pelo CLT, para o transcrito ser encontrado
   ([ADR-064](DECISIONS.md#adr-064)).
4. No Antigravity, só os limites da conta ([ADR-065](DECISIONS.md#adr-065)).
5. A lista de modelos é a do CLI, pedida quando o usuário usa `/model` ou
   `/effort` sem argumento ([ADR-066](DECISIONS.md#adr-066)).
6. `/model` e `/effort` mudam o perfil e valem na próxima abertura; o CLT
   não digita no agente para trocar o modelo de uma conversa em andamento
   ([ADR-067](DECISIONS.md#adr-067)).
7. `/usage` separa tokens, limites, cobrança, estimativas e uso local;
   cobrança e custo ficam N/D ([ADR-068](DECISIONS.md#adr-068)).
8. Sem relógio: as métricas mudam com eventos
   ([ADR-069](DECISIONS.md#adr-069)).
9. A área de prompt com moldura ([ADR-071](DECISIONS.md#adr-071)).
10. Escopo e limites ([ADR-072](DECISIONS.md#adr-072)).

Perguntas feitas no portão — **respondidas em 2026-12-29, todas de uma vez:
"Vale o comportamento atual"**. O que está descrito em cada uma fica como
está:

- **Codex em "modo embutido".** Aceitar isso em todo Codex aberto pelo CLT,
  ou criar um interruptor por perfil para abrir sem o pedido de título (e,
  então, sem modelo, contexto e tokens na barra)?
- **Hooks e linha de status** (pergunta herdada da Fase 6): o CLT pode
  escrever na configuração dos CLIs? Sem isso, o Claude Code não informa o
  percentual de contexto nem os limites.
- **`/model` vale na próxima abertura** — ou o usuário prefere que o CLT
  digite o comando de troca no agente em execução, sabendo que ele pode
  estar no meio de uma tarefa?
- **Esforço do Codex pela linha de comando.** Com um esforço no perfil, o
  Codex 0.180.0 avisa ao abrir que essa forma de passá-lo está em desuso
  ("Save defaults in config.toml"). Ainda funciona. Se deixar de funcionar,
  o único outro caminho é o arquivo de configuração do CLI — a mesma
  pergunta dos hooks, acima.
- **O layout**: a moldura do prompt resolveu o que estava "pequeno demais"?
  E a ideia de "só o chat do CLT" (abaixo, em pedidos fora das fases)?

**Não visto com os CLIs reais** — depende de o usuário enviar um prompt:
o título do Codex com números diferentes de zero; o transcrito do Claude
Code nascer com o identificador escolhido pelo CLT. Detalhes na
[ADR-072](DECISIONS.md#adr-072).

**Verificação e revisão.** 543 testes (71 a mais que na Fase 6), dez
execuções seguidas sem falha, e as cinco baterias repetidas sob carga;
`clippy` sem avisos; nenhum `unsafe`; benchmark com a CPU em repouso em
0,00 % ([BENCHMARKS.md](BENCHMARKS.md#fase-6--fase-7)). Validação manual com
os três CLIs reais, sem enviar prompt e sem responder a diálogos
([TESTING.md](TESTING.md#fase-7--modelo-e-consumo-com-os-três-clis-reais)).

O código passou por uma revisão independente, que apontou treze pontos:

- **um grave.** Depois de trocar de conversa dentro do Codex (`/new`,
  `/resume`), a janela de uso continuava mostrando os números exatos da
  conversa anterior: o arquivo de sessão já encontrado era reutilizado sem
  conferir de quem era.
- **cinco em que o CLT mostrava, ou gravaria, o que não é verdade:** o total
  de um pedaço de um transcrito longo como se fosse o da sessão; zero onde o
  CLI não gravou número nenhum; a opção marcada na lista de modelos mudando
  de item quando a resposta do CLI chegava; a lista e os limites de uma
  conta mostrados a outro perfil do mesmo CLI; e uma conversa chamada, por
  exemplo, "Budget 40% left" lida como um limite da conta.
- **cinco de robustez:** somas que podiam estourar; uma data malformada que
  derrubava a leitura, e uma pergunta que quebrasse por dentro deixando a
  janela esperando para sempre; uma resposta grande demais relatada como
  "interrompido"; uma resposta completa descartada por causa de um processo
  deixado para trás; um processo de nome fora de UTF-8 sumindo do uso local.
- **um limite, agora escrito:** trocar de conversa **dentro** do Claude Code
  pode levar o CLI a gravar em outro arquivo, e o CLT continua lendo o da
  sessão que abriu. Não pôde ser observado
  ([ADR-064](DECISIONS.md#adr-064)).
- **um que é a decisão tomada:** `Enter` grava o modelo ou o esforço como
  foi escrito, mesmo sem a lista do CLI para conferir
  ([ADR-067](DECISIONS.md#adr-067)).

Os onze defeitos foram corrigidos, cada um com teste; os da conversa
trocada, do arquivo longo e da opção marcada foram conferidos contra o
código sem a correção (falham). Das observações menores da revisão, uma
também foi corrigida: um perfil que dá outro `HOME` ao CLI ficava em N/D
com um motivo enganoso. **As correções entraram depois da revisão e não
passaram por outra.** A revisão foi só de leitura: não executou a bateria
nem CLIs reais.

A repetição das baterias sob carga encontrou ainda quatro falhas
intermitentes, **todas dos testes** — a principal, um `mkdir` que não é
atômico nesta máquina (uutils coreutils), do qual o CLI falso dos testes
dependia. Uma delas mostrou um comportamento do código da Fase 6 que ficou
como dívida (abaixo): um estado que dure menos que o tratamento de um
evento não gera aviso novo.

## Fase 8 — Persistência · **concluída e aprovada em 2026-12-29**

| Item da especificação (§20) | Situação | Evidência |
|---|---|---|
| SQLite | feito: esquema 5 — execuções de agentes (`instances`), prompts, configurações, rascunho e aba ativa de cada chat; migração da versão 4; um binário anterior recusa o banco migrado | `storage/mod.rs`; [ADR-073](DECISIONS.md#adr-073) |
| Configurações | feito: `~/.clt/config.toml` (do usuário; o CLT só lê), `/settings` (guarda no banco), linha de comando por cima (`--scrollback`, `--no-mouse`, `--log-level`); nove chaves | `config/settings.rs`, `app/settings.rs`; [ADR-079](DECISIONS.md#adr-079), [ADR-080](DECISIONS.md#adr-080) |
| Histórico | feito: prompts de cada chat (200, e o primeiro que não é um comando) e o rascunho, em disco, com barreira para o que parece credencial; execuções anteriores de cada chat em `/usage`, sem somas | `app/persist.rs`, `app/usage.rs`; [ADR-078](DECISIONS.md#adr-078), [ADR-081](DECISIONS.md#adr-081) |
| Recuperação de sessões | feito: as abas de agentes voltam **guardadas** (sem processo); `Enter` retoma a conversa **daquela** aba pelo identificador (`codex resume <id>`, `claude --resume=<id>`), a mais recente quando o CLT não o conhece, ou uma conversa nova quando o CLI não gravou a anterior — dito antes e depois | `app/persist.rs`, `agents/{codex,claude}.rs`, `tui/terminal.rs`; [ADR-074](DECISIONS.md#adr-074), [ADR-075](DECISIONS.md#adr-075), [ADR-076](DECISIONS.md#adr-076) |
| Recuperação de perfis | já voltavam desde a Fase 4 ([ADR-035](DECISIONS.md#adr-035)); nesta fase, uma aba guardada cujo perfil foi removido diz que não pode ser reaberta, e a história das execuções sobrevive à remoção do perfil | `storage/mod.rs`, `app/persist.rs` |

Da lista que este roteiro previa para a fase, **ficaram de fora**: a paleta
do terminal, a tecla de saída do modo Terminal e o tamanho das filas como
configurações (nenhum pedido concreto; cada uma tem custo de teste próprio);
configurações **por sessão** (as de hoje são globais — não há nada, ainda,
que varie por projeto); o interruptor do pedido de título ao Codex (a
pergunta do portão da Fase 7 foi respondida em 2026-12-29: vale o
comportamento atual, sem o interruptor); e a pasta `.clt/` dentro
dos projetos ([ADR-082](DECISIONS.md#adr-082)).

Decisões desta fase, **aprovadas em 2026-12-29**:

1. O banco guarda as execuções de agentes (e só elas: shells não), os
   prompts, os rascunhos e as configurações; o banco migrado não abre em um
   binário anterior ([ADR-073](DECISIONS.md#adr-073)).
2. Reabrir o CLT **não inicia processo nenhum**: as abas de agentes voltam
   guardadas, e é o usuário quem retoma cada uma
   ([ADR-074](DECISIONS.md#adr-074)).
3. Retomar é no lugar da aba, pelo identificador quando o CLT o conhece;
   senão, a mais recente, dito com essas palavras; uma conversa que o CLI
   não gravou é reaberta como nova, e isso é dito; um perfil que mudou de
   CLI não retoma; `/resume-agent` sem argumento passou a fazer isso
   ([ADR-075](DECISIONS.md#adr-075)).
4. Dois CLTs no mesmo banco: cada aba é do CLT que a tem na tela; o que é
   de outro CLT aberto fica com ele, e os dois nunca mostram a mesma aba
   ([ADR-076](DECISIONS.md#adr-076)).
5. Gravações só em acontecimentos; uma falha do banco não impede o uso, nem
   a abertura ([ADR-077](DECISIONS.md#adr-077)).
6. Prompts e rascunhos em disco, em texto puro, com uma barreira heurística
   para credenciais; `history.prompts` desliga sem apagar; o rascunho só é
   gravado por quem o mudou ([ADR-078](DECISIONS.md#adr-078)).
7. `config.toml` é do usuário e só é lido; vale sobre o que `/settings`
   guarda no banco; a linha de comando vale sobre os dois
   ([ADR-079](DECISIONS.md#adr-079)).
8. A biblioteca `toml` ([ADR-080](DECISIONS.md#adr-080)).
9. Histórico de utilização por execução, sem somas
   ([ADR-081](DECISIONS.md#adr-081)).
10. Nada é gravado dentro dos projetos nesta fase
    ([ADR-082](DECISIONS.md#adr-082)).
11. Escopo e limites ([ADR-083](DECISIONS.md#adr-083)).

Perguntas feitas no portão — **respondidas em 2026-12-29, todas de uma vez:
"Vale o comportamento atual"**. O que está descrito em cada uma fica como
está:

- **Abas guardadas, ou reabrir os agentes sozinho?** Hoje nada é iniciado
  ao abrir o CLT. Uma opção "reabrir tudo ao iniciar" é possível, com os
  custos descritos na [ADR-074](DECISIONS.md#adr-074).
- **Prompts em disco**: manter ligado por padrão, com a barreira para
  credenciais, ou começar desligado?
- **`history.prompts = não` não apaga** o que já foi guardado. É o esperado,
  ou desligar deveria limpar?
- **`.clt/` no projeto**: confirmar que o histórico dos chats fica só no
  banco global, e que a pasta do projeto fica para a memória (Fase 9).
- **Execuções guardadas sem limite** por chat: aceitar, ou definir um teto?
- As perguntas do portão da Fase 7, acima, continuam valendo.

**Não visto com os CLIs reais** — depende de o usuário enviar um prompt:
retomar, pelo identificador, uma conversa **com mensagens**, no Codex e no
Claude Code. **Visto**, com o binário final e sem enviar prompt: o Codex
não grava uma sessão sem mensagens quando é encerrado pelo CLT, e `codex
resume <id>` dela responde "No saved session found" (o CLT então abre uma
conversa nova e avisa); de uma sessão que o Codex gravou ao sair por conta
própria, `codex resume <id>` abre com o mesmo identificador e o mesmo
arquivo; `claude --resume=<id>` de uma conversa inexistente dá erro e
código 1. Detalhes em
[AGENT_CAPABILITIES.md](AGENT_CAPABILITIES.md#4-sessões-e-retomada).

**Para quem já abriu o CLT durante esta fase:** o `clt.db` de quem rodou um
binário compilado no meio da fase já está no esquema 5 (o esquema não mudou
desde então), mas aquele binário é anterior às correções da revisão:
recompile antes de usar (`cargo build --release`).

**Verificação e revisão.** 618 testes (75 a mais que na Fase 7), dez
execuções seguidas sem falha no código final (6 180 aprovações), e as cinco
baterias repetidas sob carga, também no código final (480 execuções com
oito cópias em paralelo, nenhuma falha); `clippy` sem avisos; nenhum `unsafe`,
e agora o compilador recusa um (`#![forbid(unsafe_code)]`); benchmark com a
CPU em repouso em 0,00 % e o custo de cada gravação medido
([BENCHMARKS.md](BENCHMARKS.md#fase-7--fase-8)). Validação manual com um
Codex falso e com o Codex real, sem enviar prompt e sem responder a diálogos
([TESTING.md](TESTING.md#fase-8--persistência-com-o-agente-simulado-e-com-o-codex-real)).

O código passou por uma revisão independente, que apontou onze pontos. Os
onze procediam e foram corrigidos, com teste
([ADR-083](DECISIONS.md#adr-083) tem a tabela):

- **quatro em que dois CLTs abertos estragavam o trabalho um do outro:** o
  último a sair apagava o rascunho escrito no outro; uma aba ainda na tela
  de um podia ser fechada ou retomada pelo outro; registrar uma aba falhava
  na hora se o outro gravasse no mesmo instante, e a aba não voltava; fechar
  a execução anterior e registrar a nova, em uma retomada, não era uma
  operação só.
- **três em que o CLT dizia, ou fazia, o que não é verdade:** entregava a um
  CLI o identificador de uma conversa de outro, quando o perfil tinha mudado
  de provedor; dizia "retomar a conversa desta aba" quando os argumentos do
  perfil é que escolhiam a conversa; trazia de volta, como rascunho, um
  texto já enviado.
- **quatro de robustez e de detalhe:** um erro de leitura do que a fase
  guarda impedia o CLT de abrir; uma gravação que falhava era tentada de
  novo a cada mudança, parando a interface a cada vez; `/usage` podia
  mostrar menos execuções anteriores do que havia; o "prompt inicial" de um
  chat podia ser um `/comando`.

Fora da revisão, **a validação com o Codex real achou o defeito mais
visível da fase**: a retomada de uma aba do Codex fechada antes da primeira
mensagem terminava em erro, porque o Codex não grava uma sessão sem
mensagens quando é encerrado pelo CLT — e o teste anterior tinha fechado o
Codex por dentro, caso em que ele grava. Corrigido: o CLT confere o arquivo
antes e, se ele não existe, abre uma conversa nova e avisa.

Três coisas que ficam para a sua decisão, além das perguntas acima:

- **Uma aba do Codex fechada sem mensagens não tem o que retomar.** O CLT
  poderia pedir ao Codex que saísse por conta própria (o que o faz gravar a
  sessão) em vez de encerrá-lo. Não fiz: mudaria o encerramento de todos os
  agentes ([ADR-007](DECISIONS.md#adr-007)) por causa de uma conversa vazia.
- **A CPU com 100 terminais emitindo ao mesmo tempo ficou cerca de um ponto
  acima da Fase 7** (6,4–8,3 % contra 6,1–6,7 %), e eu não sei dizer se é o
  código ou a máquina: não há binário da Fase 7 para medir lado a lado. Com
  1 a 50 terminais as medidas coincidem
  ([BENCHMARKS.md](BENCHMARKS.md#fase-7--fase-8)). Um primeiro commit por
  fase resolveria isso daqui em diante.
- **O projeto continua sem nenhum commit.** Nada foi commitado porque você
  não pediu.

O que não se recupera: os processos. Ao reabrir, o CLT retoma as sessões
nativas dos agentes — a pedido do usuário —, não os processos anteriores, a
menos que o motor vá para um daemon, o que continua fora do MVP.

## Fase 9 — Memória · **concluída e aprovada em 2026-12-29**

A fase começou pela pesquisa que a especificação pede (§16), antes de
qualquer código: as doze abordagens, com as fontes conferidas, estão em
[MEMORY.md](MEMORY.md).

| Item da especificação (§20) | Situação | Evidência |
|---|---|---|
| Memória em Markdown | feito: `<projeto>/.clt/memory/`, com os seis arquivos da especificação e os outros `.md` que o usuário puser ali; criada só por `/memory init` ou `/memory add`; nunca sobrescrita nem apagada pelo CLT; independente dos chats (remover um chat ou uma sessão não a toca) | `memory/mod.rs`, `app/memory.rs`; [ADR-084](DECISIONS.md#adr-084), [ADR-089](DECISIONS.md#adr-089) |
| Compartilhamento de contexto | feito, **entre conversas e entre agentes do mesmo projeto**: todo agente aberto recebe um aviso de onde a memória está e de para que servem os arquivos iniciais — pelo canal de instruções de cada CLI —, e lê o que precisar. Chats em worktrees recebem o caminho da memória do projeto. O Antigravity só recebe o aviso com um perfil que tenha instruções | `memory/notice.rs`, `agents/profile.rs`; [ADR-085](DECISIONS.md#adr-085), [ADR-086](DECISIONS.md#adr-086) |
| Recuperação seletiva | feito: `/memory search` procura por palavras nas seções (BM25 em processo) e mostra; `/memory cite` põe no prompt a **referência** ao trecho, não o trecho | `memory/search.rs`, `memory/section.rs`; [ADR-087](DECISIONS.md#adr-087), [ADR-088](DECISIONS.md#adr-088) |
| Economia de tokens | feito: o conteúdo da memória nunca é injetado — o custo fixo é o aviso, uma vez por conversa; `/context` mostra o que o CLI informa e o que o CLT pediu a ele; `/clear` reinicia o agente com uma conversa nova; as estimativas de tokens são calibradas e sempre marcadas com "≈" | `app/memory.rs`; [ADR-090](DECISIONS.md#adr-090), [ADR-091](DECISIONS.md#adr-091), [ADR-092](DECISIONS.md#adr-092) |
| Benchmarks de contexto | feito: `cargo bench --bench context` — texto inserido por estratégia, relevância da busca (contra SQLite FTS5), latência, memória e um indicador indireto de continuidade, em dois corpos com 100 consultas rotuladas | `benches/context.rs`, `benches/fixtures/context/`; [BENCHMARKS.md](BENCHMARKS.md#benchmark-de-contexto) |

Da especificação, **ficou de fora ou foi interpretado**:

- **Nada é resumido nem consolidado sozinho.** A especificação pede para
  "evitar adicionar indiscriminadamente todo o conteúdo das conversas"; o
  CLT não lê as conversas dos agentes e não chama modelo nenhum. Quem
  escreve na memória é o usuário (`/memory add`, ou um editor) e os
  agentes, a pedido dele (`/memory consolidate` deixa o pedido pronto na
  área de entrada) ([ADR-089](DECISIONS.md#adr-089)).
- **`.clt/instructions/` e `.clt/chats/`**, sugeridas no §14, não são
  usadas: instruções continuam nos perfis, e o histórico dos chats, no
  banco ([ADR-094](DECISIONS.md#adr-094)).
- **O "contexto compartilhado" de cada chat** (§5) — quem está fazendo o
  quê, entre os agentes de um mesmo chat — fica para a Fase 10: sem
  orquestração, o CLT não tem o que pôr ali que não seja a memória do
  projeto ([ADR-094](DECISIONS.md#adr-094)).
- **MCP, FTS5, embeddings, banco vetorial, busca híbrida, sumarização e
  compactação feitas pelo CLT**: investigados, e os dois primeiros medidos
  ou conferidos nos CLIs; nenhum adotado ([ADR-087](DECISIONS.md#adr-087),
  [MEMORY.md](MEMORY.md)).

Decisões desta fase, **aprovadas em 2026-12-29**:

1. A memória é do projeto: arquivos Markdown em `.clt/memory`, criados só a
   pedido; limites de nomes, quantidade, tamanho e forma; links não são
   seguidos; o CLT não mexe no `.gitignore`
   ([ADR-084](DECISIONS.md#adr-084)).
2. O agente recebe um aviso de onde a memória está, nunca o conteúdo; o
   aviso só nomeia os seis arquivos iniciais, não avaliza o que eles dizem
   e é mostrado em `/memory` ([ADR-085](DECISIONS.md#adr-085)).
3. Por onde o aviso vai em cada CLI, e quando não vai
   ([ADR-086](DECISIONS.md#adr-086)).
4. Busca por palavras em processo; sem índice em disco, FTS5, MCP ou
   embeddings — o FTS5 empata em relevância e é mais rápido, e não foi
   adotado por não haver necessidade medida de manter um índice guardado
   ([ADR-087](DECISIONS.md#adr-087)).
5. `/memory search` mostra, `/memory cite` aponta
   ([ADR-088](DECISIONS.md#adr-088)).
6. Quem escreve na memória ([ADR-089](DECISIONS.md#adr-089)).
7. `/context`: o que o CLI informa e o que o CLT pediu a ele
   ([ADR-090](DECISIONS.md#adr-090)).
8. `/clear` reinicia o agente da aba com uma conversa nova, com confirmação
   ([ADR-091](DECISIONS.md#adr-091)).
9. Tokens da memória são estimativas, bytes ÷ 3,5
   ([ADR-092](DECISIONS.md#adr-092)).
10. O conteúdo da memória é dado não confiável: o que o CLT faz e o que não
    garante ([ADR-093](DECISIONS.md#adr-093)).
11. Escopo e limites ([ADR-094](DECISIONS.md#adr-094)).

Perguntas feitas no portão — **respondidas em 2026-12-29, todas de uma vez:
"Vale o comportamento atual"**. O que está descrito em cada uma fica como
está:

- **Memória só a pedido.** Hoje o CLT não cria `.clt/memory` sozinho em
  projeto nenhum. Prefere que cada sessão nova já nasça com os seis
  arquivos?
- **Aviso ligado por padrão.** Todo agente aberto em um projeto com memória
  escrita recebe o aviso (algumas centenas de tokens, uma vez por
  conversa). `memory.notice` desliga. **A revisão levantou um caso**: em um
  repositório clonado que já traga `.clt/memory`, o aviso aponta os agentes
  para um texto que você não escreveu. O aviso passou a não avalizar a
  memória, a não levar nomes de arquivo livres e a aparecer em `/memory`;
  não há confirmação no primeiro uso. Manter ligado por padrão, desligar
  por padrão, ou pedir confirmação na primeira vez em cada projeto?
- **Antigravity sem aviso** quando o perfil não tem instruções: ali o único
  canal é a primeira mensagem, que custa uma resposta do modelo. Aceitar, ou
  enviar mesmo assim?
- **`.clt/memory` no Git do projeto**: o CLT não decide — não mexe no
  `.gitignore` nem commita. É o que você espera?
- **`/clear` como reinício do agente**: é a única forma que o CLT tem de
  garantir uma conversa nova nos três CLIs. O comando nativo de cada um
  continua disponível com `//clear`.
- **Um teste de continuidade com agentes de verdade** gastaria da sua cota
  (abrir um agente em um projeto com memória, perguntar algo que só a
  memória responde, e ver se ele a lê). Não fiz. Quer que eu faça, ou
  prefere fazer você?
- **A busca não entende sinônimos**: "banco" não acha "PostgreSQL". Medido:
  nas perguntas feitas com outras palavras, a seção certa veio em primeiro
  em 1 de cada 10. Aceitar como limite desta fase?
- **Busca sem índice guardado.** A medição mostrou que o SQLite FTS5 seria
  mais rápido (0,4 ms contra 14 ms em uma memória de 624 KB) com a mesma
  relevância; não adotei porque a busca atual já é curta e um índice
  guardado é estado a manter em dia. Aceitar, ou prefere o índice?
- **O benchmark guarda no repositório uma cópia de 624 KB da documentação**
  (`benches/fixtures/context/docs/`), para os números não mudarem a cada
  edição. Aceitar, ou trocar por um corpo menor?
- As perguntas dos portões das Fases 7 e 8, acima, continuam valendo.

**Não visto com os CLIs reais** — depende de enviar um prompt: um agente
**abrir** um arquivo da memória por causa do aviso; o que cada CLI pergunta
ao ler a memória do projeto a partir de um worktree; o aviso sobrevivendo a
uma compactação da conversa; se uma conversa retomada aplica o aviso novo;
o que vale quando o perfil passa instruções próprias nos argumentos extras;
se um CLI segue um link ao escrever em um arquivo da memória. **Visto**, sem enviar prompt: o Codex real
aceita o argumento, põe o aviso inteiro em uma mensagem de papel
`developer` e não carrega sozinho o conteúdo da pasta
([TESTING.md](TESTING.md#fase-9--memória-com-clis-falsos-e-com-o-codex-real)).

**Verificação e revisão.** 690 testes (72 a mais que na Fase 8), dez
execuções seguidas sem falha no código final (6 900 aprovações), e as cinco
baterias repetidas sob carga, também no código final (480 execuções com
oito cópias em paralelo, nenhuma falha — a primeira passada tinha achado
uma corrida em um teste novo, de 1 em 80 execuções, corrigida no teste);
`clippy` sem avisos; `cargo fmt --check` limpo; nenhum `unsafe`; nenhuma
dependência nova (só o recurso `fs` do `rustix`); o esquema do banco não
mudou. Validação manual com CLIs falsos e com o Codex real, sem enviar
prompt e sem responder a diálogos
([TESTING.md](TESTING.md#fase-9--memória-com-clis-falsos-e-com-o-codex-real)).

**Medições.** O benchmark de contexto
([BENCHMARKS.md](BENCHMARKS.md#benchmark-de-contexto)): o aviso custa de 653
a 949 bytes, contra 18,7 KB e 624 KB de enviar a memória inteira; na metade
das consultas que não foi usada para escolher os parâmetros, a seção certa
veio em primeiro em 68 % e entre as cinco primeiras em 82 % (58 % e 74 % sem
os ajustes; 68 % e 78 % no FTS5 com as mesmas palavras); abrir um agente
custa 7 a 8 µs a mais, e uma busca, 0,5 ms na memória de exemplo e 14 ms em
uma de 624 KB; no tamanho máximo (4 MiB), 0,10 s. O benchmark dos terminais,
repetido três vezes ([Fase 8 × Fase 9](BENCHMARKS.md#fase-8--fase-9)):
repouso em 0,00 %, memória 0,1 a 0,4 MiB acima da Fase 8, binário 164 KiB
maior. **Uma medida piorou e eu não sei por quê:** a vazão de um terminal só
veio entre 122 e 128 MiB/s, contra 143 a 148 na Fase 8, com o emulador
isolado igual — em uma máquina que não esteve parada em nenhuma das três
execuções. Sem commits no repositório, não há como medir as duas versões
lado a lado.

O código passou por uma revisão independente, que apontou 33 pontos (nove
de comportamento, sete de segurança, cinco de honestidade dos textos, seis
do benchmark e seis dos testes); a tabela está na
[ADR-094](DECISIONS.md#adr-094). Todos procediam:

- **o mais grave: um arquivo de memória dentro dos limites de tamanho
  esgotava a memória do processo** (845 MB e 5,8 s com um arquivo de
  128 KiB, medido pela revisão). Corrigido com limites de forma — título,
  número de seções, palavras de títulos por seção —, e o pior caso que
  consegui montar custa hoje 0,19 s e 27 MB;
- **o que ia para o agente sem o usuário ver:** um nome de arquivo podia ser
  uma frase e ia para o canal de instruções; caracteres invisíveis de um
  título chegavam ao prompt; o aviso dizia "mantida pelo CLT" sobre um texto
  que pode ter vindo de um repositório clonado. Corrigidos;
- **o que o CLT dizia além do que sabia:** `/context` dizia "entregue" sobre
  o que só foi posto na linha de comando; "nota guardada" em um arquivo que
  a listagem depois excluía; a confirmação de `/clear` falava de um agente
  que não existia. Corrigidos;
- **comandos que faziam outra coisa:** `/memory cite` com a busca de outra
  sessão; `/memory add` perdendo aspas e barras; várias linhas coladas
  virando prompt; "sessão" não achando "sessões". Corrigidos;
- **o benchmark favorecia a decisão já tomada:** a comparação com o FTS5 não
  era justa e os custos dele estavam inflados. Medido de novo, **a conclusão
  mudou** — o FTS5 empata em relevância e é mais rápido; a
  [ADR-087](DECISIONS.md#adr-087) foi reescrita com os motivos que restam,
  e a escolha virou pergunta do portão;
- **quatro testes passavam pelo motivo errado.** Reescritos.

**O que ficou, e por quê:** o aviso continua ligado por padrão (pergunta do
portão); a barreira de credenciais de `/memory add` continua sendo uma
heurística — pega formatos conhecidos, não "qualquer segredo"; palavras de
uma letra não são procuradas; um título dentro de um comentário HTML conta
como título; e a metade "de conferência" das consultas do benchmark já
tinha sido vista durante o desenvolvimento — não é uma amostra nova. **Não
houve segunda revisão independente depois das correções.**

As dívidas que esta fase deixa estão em
[Dívidas e melhorias conhecidas](#dívidas-e-melhorias-conhecidas), abaixo.

## Fase 10 — Orquestração · **concluída e aprovada em 2026-12-29** (última fase)

| Item da especificação (§20) | Situação | Evidência |
|---|---|---|
| Distribuição de tarefas | feito: o **plano de equipe** do chat, um arquivo TOML com as tarefas — conferido por `/team`, iniciado por `/team run` com confirmação. Quem escreve o plano é o usuário (`/team init` dá o modelo) ou um agente a pedido dele (`/team plan <objetivo>` deixa o pedido na área de entrada). O CLT não planeja | `team/plan.rs`, `app/team.rs`; [ADR-095](DECISIONS.md#adr-095) |
| Papéis | feito: o papel de uma tarefa é o perfil de agente dela — nome, modelo, instruções e permissões vêm do perfil; cada tarefa abre um agente novo, em uma aba do chat, ao fundo | `app/profiles.rs` (`launch_profile`); [ADR-096](DECISIONS.md#adr-096) |
| Dependências | feito: `needs`; plano sem círculos; uma tarefa só abre depois de as anteriores terminarem; as que dependem de uma tarefa que falhou ficam paradas, e a janela diz de qual | `team/run.rs`; [ADR-100](DECISIONS.md#adr-100) |
| Comunicação entre agentes | feito, **só por arquivos**: cada agente escreve o resultado em `.clt/chats/<NN>/run-<k>/<tarefa>.md`, e as tarefas seguintes recebem o caminho — nunca o conteúdo —, com a ressalva de que é informação a conferir. Não há outro canal | `team/text.rs`, `team/files.rs`; [ADR-098](DECISIONS.md#adr-098), [ADR-099](DECISIONS.md#adr-099) |
| Controle de execução | feito: o pedido só vai a um agente que informou repouso, pelo caminho protegido de um prompt digitado; limite de agentes ao mesmo tempo e de tempo por tarefa; uma tarefa cujo agente precisa do usuário espera, e o CLT nunca responde por ele; falhas param a execução à espera do usuário (`/team retry`, `/team done`, `/team cancel`) | `team/run.rs`, `app/team.rs`; [ADR-097](DECISIONS.md#adr-097), [ADR-100](DECISIONS.md#adr-100), [ADR-101](DECISIONS.md#adr-101) |
| Consolidação de resultados | feito: `REPORT.md` na pasta da execução — o que o CLT observou de cada tarefa e o que cada agente escreveu, copiado como está; sem modelo | `team/text.rs`; [ADR-103](DECISIONS.md#adr-103) |

Da especificação (§18), **ficou de fora ou foi interpretado**:

- **O CLT não é o "tech lead".** Ele executa um plano escrito; não decide o
  que fazer, não escolhe o agente de uma tarefa e não chama modelo nenhum.
  O "tech lead" do exemplo da especificação é um perfil, que escreve o
  plano quando o usuário pede ([ADR-095](DECISIONS.md#adr-095)).
- **"Não permitir que agentes removam arquivos [ou] executem ações
  irreversíveis […] sem respeitar as políticas de permissão
  configuradas"**: as políticas são as do perfil e do CLI de cada agente. A
  orquestração não as amplia, não aprova nada e recusa, por padrão, perfis
  que dispensam confirmações; **mas não impede** o que o CLI permite — o
  CLT não é uma caixa de areia ([ADR-101](DECISIONS.md#adr-101)).
- **Os protocolos programáticos** (`codex app-server`, `agy acp`,
  `claude --print`), que este roteiro mandava avaliar: avaliados pela ajuda
  dos CLIs e pela documentação já reunida, e não adotados — nem
  experimentados ([ADR-097](DECISIONS.md#adr-097)).
- **As execuções não são guardadas**: fechar o CLT interrompe o plano, e
  ele não é retomado ([ADR-102](DECISIONS.md#adr-102)).
- **Os agentes de um plano trabalham todos no diretório do chat**; não há
  worktree por tarefa ([ADR-096](DECISIONS.md#adr-096)).

Decisões desta fase, **aprovadas em 2026-12-29**:

1. A orquestração é um plano em arquivo, conferido e iniciado pelo usuário;
   leitura estrita; o CLT não planeja ([ADR-095](DECISIONS.md#adr-095)).
2. Um agente por tarefa, em uma aba do chat, aberto ao fundo; o perfil é o
   papel; todos no diretório do chat ([ADR-096](DECISIONS.md#adr-096)).
3. O pedido chega pelo terminal, como um prompt, e só a quem informou que
   está em repouso — por 1 segundo, e com colagem delimitada; por que não
   os protocolos programáticos nem o prompt inicial na linha de comando
   ([ADR-097](DECISIONS.md#adr-097)).
4. Uma tarefa termina pelo arquivo de resultado, com o agente em repouso
   **depois de ter recebido o pedido**; entre agentes, só caminhos de
   arquivos ([ADR-098](DECISIONS.md#adr-098)).
5. Onde ficam os arquivos da equipe e como o CLT lida com eles
   ([ADR-099](DECISIONS.md#adr-099)).
6. Bloqueios, falhas e limites: a execução espera o usuário — o que fica
   dito no cabeçalho enquanto durar —, e nada se repete sozinho
   ([ADR-100](DECISIONS.md#adr-100)).
7. Permissões: nada é acrescentado nem aprovado; perfis que dispensam
   confirmações só com `team.unattended`; o que o CLT não garante
   ([ADR-101](DECISIONS.md#adr-101)).
8. Execuções só na memória do processo; não são retomadas
   ([ADR-102](DECISIONS.md#adr-102)).
9. A consolidação é um relatório montado sem modelo
   ([ADR-103](DECISIONS.md#adr-103)).
10. Escopo da fase e limites ([ADR-104](DECISIONS.md#adr-104)).

Perguntas feitas no portão — **respondidas em 2026-12-29, todas de uma vez:
"Vale o comportamento atual"**. O que está descrito em cada uma fica como
está:

1. **Execuções que não sobrevivem ao fechamento do CLT.** Está bom assim,
   ou vale guardar as execuções no banco e oferecer "continuar"? (Seria uma
   migração do banco e a decisão de como retomar cada agente.)
2. **`team.unattended` desligado por padrão.** Um plano recusa perfis que
   dispensam confirmações até você ligar a configuração. É o padrão certo?
   Sem esses perfis, um plano para a cada pedido de aprovação — é mais
   seguro e muito menos "automático".
3. **Limite de 60 minutos de trabalho por tarefa**, com o agente encerrado
   ao passar. O valor serve? Prefere que o padrão seja sem limite?
4. **Dois agentes ao mesmo tempo, por plano.** O padrão serve? Deve haver
   um limite para o CLT inteiro, e não por plano?
5. **Todos os agentes no mesmo diretório.** Quer um modo com um worktree
   por tarefa (o CLT criaria as branches; juntar o trabalho ficaria com
   você)?
6. **O plano e os resultados ficam em `.clt/chats/`, dentro do projeto.**
   Devem ficar fora dele (em `~/.clt`)? Dentro, os agentes os leem com
   caminhos simples e você pode versioná-los; fora, não sujam o repositório.
7. **Teste com agentes reais.** Nenhum CLI real executou uma tarefa de
   plano, porque isso gasta a sua cota. Quer que eu rode um plano mínimo
   (duas tarefas curtas) com os CLIs reais, em uma pasta descartável, para
   ver o que os testes não veem?

**Verificação da fase** (2026-12-29, no código final): 761 testes, todos
passando — 449 de unidade, 163 de aplicação, 67 de renderização, 42 do
motor e 40 de ponta a ponta (eram 690 ao fim da Fase 9). A bateria completa
rodou 10 vezes seguidas sem falha, e as cinco baterias sob carga (oito
cópias de cada ao mesmo tempo, 480 execuções) também. `cargo fmt --check`
limpo, `cargo clippy --all-targets` sem avisos, nenhum `unsafe`. Sem
dependência nova e sem mudança no banco (esquema 5). O binário de release
tem 5,1 MiB. Os números por nível e o que cada teste confere estão em
[TESTING.md](TESTING.md).

**Revisão independente.** Um revisor sem acesso à conversa da fase leu o
código e os testes e apontou 9 defeitos e 3 fraquezas dos testes; os 12
procediam e foram corrigidos. O mais grave: uma tarefa podia ser **dada por
concluída sem o agente ter feito nada**, quando já havia um arquivo no
lugar do resultado no instante do envio do pedido — e os testes não viam,
porque o agente simulado do agendador reagia no mesmo instante. A lista
inteira, com o que foi feito de cada item e das suspeitas que o revisor não
pôde confirmar, está na [ADR-104](DECISIONS.md#adr-104). Treze correções
foram conferidas contra o código sem elas (o teste falha; em um caso
passava, e foi reforçado). **Não houve segunda revisão depois das
correções.**

**O que não foi verificado** (dito no portão, antes da aprovação):

- **Nenhum CLI real executou uma tarefa de plano** (pergunta 7). Tudo o
  que está acima foi visto com um agente simulado, que segue à risca o
  protocolo de estado.
- **O limite de tempo de uma tarefa, o prazo de 2 minutos para o agente
  ficar pronto e os 30 segundos de silêncio depois do pedido** só são
  testados no agendador, com relógio simulado — não com a aplicação e um
  terminal de verdade.
- **A medição de CPU** do agendador (2 centésimos de segundo em 30 s com um
  plano à espera) foi feita uma vez, com o binário de antes das correções
  da revisão, e não foi repetida.

**Respondidas em 2026-12-29**, junto com as sete acima, as perguntas dos
portões anteriores — "Vale o comportamento atual". Ficam como estão,
portanto: as quatro da Fase 7 (o Codex em "modo embutido"; o CLT poder escrever na
configuração dos CLIs, para hooks e linha de status; `/model` valer na
próxima abertura; o esforço do Codex pela linha de comando), as cinco da
Fase 8 (abas guardadas ou reabrir os agentes sozinho; prompts em disco por
padrão; `history.prompts = não` não apagar o que já existe; `.clt/` no
projeto; execuções guardadas sem limite) e as nove da Fase 9 (memória só a
pedido; o aviso ligado por padrão; o Antigravity sem aviso; `.clt/memory`
no Git; `/clear` como reinício; o teste de continuidade com agentes reais;
a busca sem sinônimos; a busca sem índice guardado; a cópia de 624 KB no
benchmark). Estão por extenso nas seções dessas fases, acima. Duas
consequências que convém ter à vista: **o CLT continua sem escrever na
configuração dos CLIs**, e **nenhum teste com agentes reais que envie
prompts foi feito nem está combinado** — nem o de continuidade da Fase 9,
nem o plano mínimo da Fase 10.

## V2 — Agentes por ACP

Decidida depois da prova de conceito de 2026-12-29
([ADR-110](DECISIONS.md#adr-110)). O terminal da V1 continua como
alternativa.

- **V2.1 — Cliente ACP e monitor de uso · feita.** O
  módulo `acp` ([ADR-111](DECISIONS.md#adr-111)) e `clt usage`
  ([ADR-112](DECISIONS.md#adr-112)), também na janela `/usage`. O comando
  foi conferido com os três agentes reais, sem prompts; a janela, só com o
  agente fictício.
- **V2.2 — Conversa no domínio · feita.** `acp::chat`
  ([ADR-114](DECISIONS.md#adr-114)): abrir, enviar, receber em pedaços,
  ferramentas, aprovação, cancelamento e retomada como acontecimentos do
  CLT, iguais nos dois protocolos, sem interface. Conferida com os três
  agentes reais (um prompt curto cada).
- **V2.3 — Chat próprio na interface.** O chat de um agente desenhado pelo
  CLT, no lugar do terminal do CLI.
  - **Parte 1 · feita** ([ADR-115](DECISIONS.md#adr-115)):
    o perfil escolhe `chat` ou `terminal`; a aba de chat mostra falas,
    ferramentas e pedidos de aprovação; prompt pela área de entrada; teclas
    para aprovar e `Esc` para interromper; estados, avisos e barras como na
    V1.
  - **Parte 2 · feita** ([ADR-116](DECISIONS.md#adr-116)):
    a saída dos comandos e o diff das alterações, recolhidos e abertos com
    `Ctrl+O` (o que se vai aprovar aparece aberto); markdown simples nas
    respostas (títulos, listas, blocos de código, negrito, código).
  - **Depois:** os planos de equipe conduzindo agentes pelo chat.
- **V2.4 — Modelo, esforço e modo no chat · feita**
  ([ADR-117](DECISIONS.md#adr-117)): o perfil é aplicado ao abrir; `/model`
  e `/effort` valem já, na conversa; `/mode` troca o modo, só a pedido; a
  barra de contexto mostra os três.
- **V2.5 — Restauração e uso · feita**
  ([ADR-127](DECISIONS.md#adr-127)): a conversa de uma aba de chat é
  guardada e volta à tela ao reabrir o CLT, retomada na mesma aba pelo
  identificador dela; a barra de contexto mostra os limites da assinatura,
  em âmbar perto do fim. O uso do Claude Code sem adaptador veio junto
  ([ADR-125](DECISIONS.md#adr-125)). Conferida com os agentes simulados
  e com os três reais.

Sem Node ([ADR-113](DECISIONS.md#adr-113)): a conversa com o Codex vai
pelo servidor do próprio CLI (`codex app-server`), e a dos outros dois por
ACP. A conversa pelo servidor do Codex foi provada em 2026-12-29, como a
prova de conceito provou a do ACP.

Em aberto: como o chat por ACP convive com as equipes da Fase 10, que hoje
entregam tarefas pelo terminal.

## Pedidos fora das fases

- **Memória do projeto no chat** — as abas de chat não recebiam o aviso da
  memória ([ADR-086](DECISIONS.md#adr-086)); corrigido em 2026-12-29: ele
  vai junto com o primeiro prompt, com o papel e as instruções.

- **O agente trabalhando, à vista** — pedido pelo usuário em 2026-12-29.
  **Feito no mesmo dia** ([ADR-122](DECISIONS.md#adr-122)): linha de
  atividade animada no pé da conversa.

- **Esforço dentro do `/model`** — pedido pelo usuário em 2026-12-29.
  **Feito no mesmo dia** ([ADR-121](DECISIONS.md#adr-121)); `/effort`
  deixou de existir.

- **Chat do Claude Code sem adaptador** — pedido pelo usuário em
  2026-12-29. **Feito no mesmo dia** ([ADR-120](DECISIONS.md#adr-120)), conferido
  com o `claude` real em três prompts curtos.

- **Chat como padrão** — pedido pelo usuário em 2026-12-29. **Feito no
  mesmo dia** ([ADR-119](DECISIONS.md#adr-119)): todo perfil usa o chat do
  CLT, os que existiam inclusive; o terminal fica para quem o escolher.

- **Entrar na conversa sem o `Enter`** — pedido pelo usuário em 2026-12-29.
  **Feito no mesmo dia** ([ADR-118](DECISIONS.md#adr-118)): a aba guardada
  que está à vista é retomada sozinha.

- **Script de instalação (`install.sh`)** — pedido pelo usuário em 2026-12-28,
  durante a Fase 4, para ser feito depois. **Feito em 2026-12-29**, depois
  da aprovação da última fase. O que ficou decidido não passou por portão;
  informado das escolhas, o usuário respondeu no mesmo dia "Vale o
  comportamento atual" ([ADR-105](DECISIONS.md#adr-105)): compila na máquina (não
  há binário publicado para baixar); instala em `~/.local/bin/clt`, ou em
  `<dir>/bin/clt` com `--prefix`; sem `sudo`; não altera o `PATH` nem os
  arquivos do shell (diz a linha a acrescentar); rodar de novo atualiza;
  `--uninstall` remove só o binário, nunca os dados. Sete testes
  (`tests/install.rs`, com um `cargo` falso) e uma instalação real em uma
  pasta descartável ([TESTING.md](TESTING.md#instalador-7)). **O instalador
  não foi executado na pasta pessoal do usuário**: instalar é com ele.

- **Layout com mais respiro, tela inicial, agente padrão, temas e lado
  da barra lateral** — pedidos pelo usuário em 2026-12-29; **feitos**
  ([ADR-107](DECISIONS.md#adr-107), [ADR-108](DECISIONS.md#adr-108),
  [ADR-109](DECISIONS.md#adr-109)). Sem revisão independente; nenhum CLI
  real recebeu um prompt pela tela inicial.
- **Perfis pela linha de comando** — pedido pelo usuário em 2026-12-29
  ("`clt create-agent --name` ou `-n` `--prompt` etc."). **Feito no mesmo
  dia**: `clt list-agents`, `create-agent`, `edit-agent` e `remove-agent`,
  com as regras do formulário; opções que dispensam confirmações pedem
  `--allow-unattended`, e remover pede `--yes`. Não passou por portão
  ([ADR-106](DECISIONS.md#adr-106)).

- **Painel de arquivos e cartões de agentes** — em 2026-12-28 o usuário
  mostrou a referência visual que tem em mente (uma aplicação de janela com
  três colunas: cartões de agentes com modelo, esforço e barra de contexto;
  árvore de arquivos do projeto, com duplo clique abrindo no VS Code; e o
  terminal do agente) e perguntou se cabe em um terminal. A disposição cabe;
  o acabamento gráfico (logotipos, fontes de tamanhos diferentes, sombras)
  não, e uma aplicação gráfica está fora do que a especificação permite
  hoje. **Nada foi decidido nem construído**: o painel de arquivos não está
  na especificação; os dados dos cartões (modelo, esforço, contexto) são da
  Fase 7.

- **Só o chat do CLT, sem a caixa de entrada nativa dos CLIs** — em
  2026-12-28, durante a Fase 7, o usuário perguntou se dá para esconder do
  terminal o chat nativo do Codex, do Claude Code e dos demais e deixar só o
  do CLT. Resposta dada: escondendo só a caixa, não — ela é parte da tela que
  o próprio CLI desenha, nenhuma opção oficial para ocultá-la é conhecida
  (falta conferir na documentação de cada CLI) e cortar as últimas linhas
  esconderia também os pedidos de aprovação e os menus, que aparecem na mesma
  região. O caminho possível é outro modo de integração: abrir o CLI em modo
  não interativo, com saída estruturada, e o CLT desenhar a conversa inteira
  — uma mudança grande (aprovações, retomada de conversa, o que cada CLI
  suporta oficialmente), próxima do layout de cartões acima. **Nada foi
  decidido nem construído.**

## Dívidas e melhorias conhecidas

Pequenas, registradas para não se perderem:

- Orquestração (Fase 10): as execuções não são guardadas nem retomadas; o
  limite de agentes é por plano, não global; não há worktree por tarefa; o
  CLT não confere o conteúdo dos resultados; a janela `/team` não tem ação
  por tecla (repetir, concluir) — só pelos comandos; os ids das tarefas não
  são completados na biblioteca de comandos; um plano só usa perfis — não
  há tarefa para um shell ou um comando
  ([ADR-104](DECISIONS.md#adr-104)).
- Orquestração (Fase 10): nenhum agente real foi visto executando uma
  tarefa de plano; em particular, não se sabe se cada CLI informa repouso
  depois do diálogo de confiança da primeira abertura em uma pasta — se não
  informar, a tarefa falha em 2 minutos — nem se algum deles informa
  repouso e abre um diálogo mais de 1 segundo depois (o pedido cairia
  nele, e só a guarda do Enter o seguraria).
- Orquestração (Fase 10): a aba guardada de uma tentativa que falhou, se o
  usuário a retomar, pode escrever o arquivo de resultado enquanto o agente
  da tentativa nova trabalha, e a tarefa termina com ele; um agente pode
  escrever o resultado de outra tarefa; entre conferir as pastas da
  execução e abrir um arquivo há um intervalo em que um agente pode trocar
  uma pasta por um link; o custo de conferir o plano a cada mudança de
  estado, sob uma rajada delas, não foi medido
  ([ADR-104](DECISIONS.md#adr-104)).
- Orquestração (Fase 10): o alerta do plano no cabeçalho não diz de qual
  chat é; `▲ plano espera você` não leva à aba com uma tecla, como a tecla
  `a` faz com quem pede aprovação — o caminho é `/team`.
- Instalador: a instalação por `curl … | sh`, com binário pronto, veio
  depois ([ADR-126](DECISIONS.md#adr-126)); os binários são só para Linux
  com a biblioteca C do Ubuntu 22.04 ou mais nova (não há binário
  estático), e o binário de aarch64 nunca foi executado; não
  instala o Rust nem o compilador C (diz o que falta); só foi executado nesta máquina (Ubuntu
  26.04 no WSL2, com `dash` como `/bin/sh`); a primeira compilação do zero
  por ele não foi cronometrada ([ADR-105](DECISIONS.md#adr-105)).
- Limpeza: o mecanismo de "comando de fase futura"
  (`Availability::Planned`) ficou sem uso depois da última fase e não foi
  removido ([ADR-104](DECISIONS.md#adr-104)).

- Desempenho (Fase 9): a vazão de um terminal só caiu de 143–148 para
  122–128 MiB/s entre as medições das Fases 8 e 9, com o emulador isolado
  igual e a máquina ocupada nas três execuções da Fase 9. Não foi
  explicada: repetir com a máquina parada e, havendo commits, medir as
  duas versões lado a lado
  ([BENCHMARKS.md](BENCHMARKS.md#fase-8--fase-9)).
- Memória (Fase 9): a busca é feita na thread da interface e refaz o índice
  a cada vez (14 ms com 624 KB de memória; 0,10 s no tamanho máximo, 0,19 s
  na pior forma construída); um índice FTS5 guardado seria mais rápido — é
  a primeira coisa a rever se as memórias ficarem grandes
  ([ADR-087](DECISIONS.md#adr-087)); não acha sinônimos nem paráfrases;
  palavras de uma letra não são procuradas; as regras do plural são
  grosseiras; um título dentro de um comentário HTML conta como título; os
  números de linha de uma citação envelhecem se o arquivo mudar antes do
  envio; `/memory` não abre os arquivos em um editor nem mostra o conteúdo
  de um arquivo inteiro; não há comando para apagar ou renomear arquivos da
  memória (é pelo sistema de arquivos); a barreira de credenciais de
  `/memory add` é uma lista de formatos; as janelas são fotografias e não
  se atualizam sozinhas.
- Memória (Fase 9): o Antigravity só recebe o aviso com um perfil que tenha
  instruções; em uma conversa continuada (`--continue`) de qualquer CLI, o
  aviso depende do que o CLI faz com as instruções ao retomar
  ([ADR-086](DECISIONS.md#adr-086)); o `developer_instructions` do Codex
  vai por `--config`, que o próprio CLI diz estar em desuso.
- Memória (Fase 9): o mecanismo de "comando de fase futura"
  (`Availability::Planned`) ficou sem uso no catálogo real
  ([ADR-094](DECISIONS.md#adr-094)).
- Persistência (Fase 8): as execuções guardadas de um chat não têm limite
  nem limpeza; não há comando para apagar o histórico de prompts de um chat
  sem removê-lo; o "prompt inicial" de cada chat é guardado, mas nenhuma
  tela o mostra; o limite de 200 prompts é fixo; o `config.toml` só é lido
  ao abrir; a mensagem de um erro de sintaxe do arquivo vem em inglês, da
  biblioteca; a tecla que oculta a barra lateral não é lembrada entre
  execuções (o que vale ao abrir é `interface.sidebar`).
- Persistência (Fase 8): um CLT interrompido (não fechado) perde o rascunho
  novo, a ordem das abas e os últimos 30 s do que cada agente informou
  ([ADR-077](DECISIONS.md#adr-077)); a conferência do dono de uma aba
  depende de `/proc` ([ADR-076](DECISIONS.md#adr-076)); com dois CLTs
  abertos, o que um tem na tela só aparece no outro depois de o primeiro
  sair e o outro ser reaberto.
- Persistência (Fase 8): uma aba do Codex fechada antes da primeira mensagem
  não tem conversa a retomar (o Codex não a grava quando é encerrado pelo
  CLT); o CLT não pede ao Codex para sair por conta própria, o que a
  gravaria. Depois que o processo de um agente termina, a barra de contexto
  mostra N/D para o modelo (o título some); o que foi informado fica no
  banco e no cartão da aba guardada, não na barra.
- Persistência (Fase 8): a tela e o scrollback de um terminal não são
  guardados; ao retomar, o que aparece é o que o CLI redesenha.

- Consumo (Fase 7): o formulário de perfil ainda recebe modelo e esforço em
  texto livre, sem a lista do CLI; a lista de modelos fica guardada enquanto
  o CLT está aberto (não há como pedir de novo sem reabri-lo, a não ser
  depois de uma falha); a janela `/usage` é uma fotografia e não se atualiza
  sozinha; o percentual de contexto do Claude Code é N/D por falta do
  tamanho da janela do modelo; o banco de conversas do Antigravity não foi
  examinado; o identificador inteiro de uma conversa do Codex só é conhecido
  se o título foi visto antes de ela ganhar nome (o arquivo de sessão, que
  o traz no nome, já é localizado pelo começo dele).
- Consumo (Fase 7): `/model` e `/effort` agem sobre o perfil do agente da
  aba ativa; não aceitam o nome de outro perfil (para isso, `/edit-agent`).
- Consumo (Fase 7): trocar de conversa dentro do Claude Code não é
  acompanhado, e um transcrito trocado por outro de tamanho igual ou maior
  não é percebido ([ADR-064](DECISIONS.md#adr-064)); um esforço escrito sem
  a lista do CLI é gravado sem conferência
  ([ADR-067](DECISIONS.md#adr-067)); uma pergunta ao CLI ainda em execução
  quando o CLT sai não é encerrada por ele: o comando segue até terminar
  sozinho, e o prazo de 20 s deixa de valer (não conferido na prática); um processo que o comando de consulta deixe para trás
  não é encerrado ([ADR-066](DECISIONS.md#adr-066)).
- Consumo (Fase 7): o esforço do Codex é passado por uma opção que o próprio
  CLI diz estar em desuso ([ADR-063](DECISIONS.md#adr-063)).
- Estados (código da Fase 6, achado na Fase 7): **um estado que dure menos
  que o tratamento de um evento não é visto.** Se um agente fecha um pedido
  e abre outro nesse intervalo, ou troca o texto do pedido sem mudar de
  estado, o indicador continua certo, mas não há aviso novo, e o aviso que
  estiver no rodapé continua citando o texto anterior até vencer (4 s). Só
  programas que seguem o protocolo de estado informam esse texto. Refazer o
  aviso quando o texto muda resolveria.
- Estados (idem): um prompt recusado no mesmo instante em que o pedido do
  agente chega tem o aviso da recusa trocado pelo aviso do pedido; o
  rascunho fica na área de entrada.
- Testes: as pastas temporárias ficam em `target/tmp` e não são apagadas
  (as repetições da Fase 7 deixaram 16 GB, já removidos).

- Estados (Fase 6): o CLT não avisa fora dele quando a janela está sem foco;
  a linha `msg` do agente (o que ele pede) só aparece no aviso do rodapé, não
  na barra de contexto; o histórico de estados não é guardado; a legenda dos
  indicadores está em `/list-agents`, não na ajuda (`?`); o período do
  pisca-pisca não é configurável (desde a Fase 8 dá para desligá-lo:
  `interface.blink`).
- Estados (Fase 6): recusar o diálogo de confiança do Claude Code faz o
  processo sair com código 1, que aparece como "erro · código 1".
- Estados (Fase 6): um programa que informa `blocked` ou `working` e morre
  sem avisar, dentro de um shell que continua vivo, deixa o estado na aba
  até um `reset` ou até a aba ser fechada. Saber qual processo está em
  primeiro plano no terminal resolveria; não há um jeito de dispensar o
  estado pela interface ([ADR-061](DECISIONS.md#adr-061)).
- Estados (Fase 6): há um aviso só no rodapé, e vale o último — um programa
  barulhento cobre os avisos dos outros. Uma lista de avisos resolveria.
- Estados (Fase 6): a área de entrada não envia a resposta a uma pergunta do
  agente; ela é dada no terminal dele.

- Seleção de texto com o mouse dentro do painel (hoje: seleção nativa com
  `Shift`).
- Teclas alternativas do protocolo kitty não são enviadas (limitação do
  codificador; não afetou nenhum dos três agentes nos testes).
- XTVERSION e o modo 2031 (notificação de tema), consultados pelo Claude Code,
  não são respondidos.
- `--open` e `--exec` não preservam a ordem relativa entre si na linha de
  comando.
- Teste de longa duração e investigação de vazamento de memória.
- Validação em outros terminais hospedeiros (Windows Terminal, Alacritty,
  kitty, Ghostty).
- Editor de prompts sem seleção, desfazer e clique para posicionar o cursor.
- Roda do mouse sobre a barra lateral ainda não rola a lista de chats.
- Envio de prompts pela área de entrada ainda não verificado com Claude Code
  e Antigravity além do diálogo de confiança.
- O rascunho não é restaurado quando o Enter é retido (o prompt fica no
  histórico, `↑`).
- Excluir um worktree pelo CLT, como operação separada e com confirmação
  própria (hoje: `git worktree remove`).
- Duas instâncias do CLT abertas não veem, sem reiniciar, o que a outra criou;
  remover uma sessão em uma deixa a outra mostrando chats que já não estão no
  banco ([ADR-025](DECISIONS.md#adr-025)).
- A branch exibida só é relida quando a tela é redesenhada: com o CLT parado,
  uma troca feita por fora aparece na próxima tecla ou saída
  ([ADR-030](DECISIONS.md#adr-030)).
- O `git` e os hooks dele rodam com acesso ao terminal do usuário; a
  interrupção com `Esc` é a saída para um hook que fique esperando entrada.
- Interromper uma operação do Git não desfaz o que ela já fez (uma branch
  criada, um worktree pela metade): o CLT só avisa onde olhar.
- Sair do CLT ficou alguns milissegundos mais lento por causa do fechamento
  do banco ([BENCHMARKS.md](BENCHMARKS.md#fase-2--fase-3)).
- Campo de diretório da nova sessão sem autocompletar de caminho.
- Comandos (Fase 5): não há comandos nem apelidos definidos pelo usuário; os
  comandos digitados na Navegação não ficam em histórico; a janela de comandos
  não usa o mouse; o CLT não conhece os comandos nativos de cada CLI, então
  não os completa nem avisa quando um `//comando` não existe no agente.
- Nome automático dos chats ([ADR-049](DECISIONS.md#adr-049)): o rótulo das
  abas continua sendo o nome do perfil — só o chat acompanha o título; com um
  shell na primeira aba, o nome é o título do shell; duas instâncias do CLT
  não veem, sem reiniciar, o nome que a outra deu (a não ser ao tentar gravar
  um título por cima de um nome escolhido).
- Títulos enormes: o CLT limita o que guarda e examina, mas o emulador
  (`alacritty_terminal`) guarda o título inteiro e uma pilha de até 4096
  títulos, sem limite de tamanho — um programa pode ocupar memória do CLT
  assim. Não medido.
- Sob uma rajada contínua de trocas de título ou de campainhas, a interface
  responde, mas a thread dela fica perto de 80–90 % de um núcleo enquanto a
  rajada dura (observado à mão). Os avisos de saída acompanham a taxa de
  quadros; os de título e de campainha, não.
- O diretório de uma sessão não pode ser alterado; se a pasta for movida, a
  sessão precisa ser recriada.
- Caminhos que não são UTF-8 são recusados com erro.
- Perfis (Fase 4): não há como duplicar um perfil, reordenar a lista, nem
  exportar e importar; o ícone tem um caractere só.
- A detecção de opções que reduzem confirmações é pelo texto dos argumentos
  do perfil: não vê a configuração do próprio CLI, o conteúdo de um arquivo de
  `--settings`, os perfis de configuração do Codex (`-p`), variáveis de
  ambiente, o que um script usado como executável faz, nem opções de versões
  futuras ([ADR-038](DECISIONS.md#adr-038)).
- A recusa de credenciais é uma heurística, pelo nome da variável e pelo
  formato dos valores e dos argumentos: um segredo sem formato reconhecível
  passa, e alguns nomes inofensivos são recusados
  ([ADR-039](DECISIONS.md#adr-039)).
- Um perfil gravado que esta versão não consegue ler fica de fora da lista,
  com um aviso; não há, na interface, como apagá-lo
  ([ADR-035](DECISIONS.md#adr-035)).
- As instruções de um perfil aparecem na lista de processos do sistema, como
  qualquer argumento de linha de comando.
- O seletor abre no primeiro perfil **disponível**; se nenhum CLI de agente
  estiver instalado, abre no Shell, que é o último item.
- Abas de agente continuadas (`r`) não são marcadas como tal na barra de
  contexto: só o aviso do rodapé, no momento de abrir, diz o que foi pedido.
