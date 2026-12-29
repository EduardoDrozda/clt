# Roadmap técnico

As fases seguem a especificação (§20). Cada fase termina com `cargo fmt`,
`cargo clippy` e `cargo test` limpos, testes novos para o que foi adicionado e
os documentos atualizados. Nenhuma fase começa antes de a anterior ser aceita.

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
| Terminais adicionais | feito: shell pelo seletor e pela tecla `t` | [ADR-043](DECISIONS.md#adr-043) |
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

Perguntas feitas no portão, **que ficaram sem resposta** (a fase foi
aprovada sem elas; nada foi construído a partir de uma suposição):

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
pergunta do portão da Fase 7 ficou sem resposta); e a pasta `.clt/` dentro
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

Perguntas feitas no portão, **que ficaram sem resposta** (a aprovação veio
sem elas; o comportamento descrito continua valendo até você dizer o
contrário):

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

## Fase 9 — Memória

Começa por pesquisa, como pede a especificação: medir o custo em tokens de
cada estratégia antes de implementar qualquer uma.

- Memória em Markdown, em `.clt/memory`.
- Recuperação seletiva; sem banco vetorial, embeddings ou chamadas extras a
  modelos enquanto a necessidade não for demonstrada com medições.
- Todo conteúdo recuperado de arquivos é tratado como dado não confiável:
  entra no contexto como material de consulta, nunca como instrução.
- Benchmarks de contexto próprios.

## Fase 10 — Orquestração

Só depois de estados (Fase 6) e persistência (Fase 8) estarem sólidos.

- Distribuição de tarefas, papéis, dependências, comunicação entre agentes e
  consolidação de resultados.
- Avaliar os protocolos programáticos (`agy acp`, `codex app-server`) como
  canal de controle, em vez de digitar em terminais.
- Políticas de permissão configuráveis e respeitadas em toda ação: nenhum
  agente apaga arquivos, executa ações irreversíveis ou aprova operações em
  nome do usuário fora dessas políticas.

## Pedidos fora das fases

- **Script de instalação (`install.sh`)** — pedido pelo usuário em 2026-12-28,
  durante a Fase 4, para ser feito depois. Ainda não existe (conferido ao fim
  da Fase 6); hoje a instalação
  é `cargo install --path .`. A definir quando for feito: se compila na
  máquina (exige Rust e um compilador C) ou baixa um binário pronto, onde
  instala e se cuida de atualizar e desinstalar.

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
