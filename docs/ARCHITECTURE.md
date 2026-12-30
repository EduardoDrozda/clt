# Arquitetura

Estado: Fase 9 (motor de terminais, interface completa, sessões e chats
persistentes com Git, perfis de agentes, comandos `/`, estados dos agentes,
modelo e consumo, persistência das execuções, dos prompts e das
configurações, e a memória do projeto em Markdown).
Este documento descreve o que está implementado e onde entram as próximas
fases. As razões de cada escolha estão em [DECISIONS.md](DECISIONS.md).

## Visão geral

O CLT é um único binário Rust (`clt`), um monólito modular. Não há daemon,
rede, nem serviço externo: tudo roda no processo da interface, e os agentes são
processos filhos comuns ligados a pseudoterminais. Os dados ficam em um arquivo
SQLite local; a memória de cada projeto, em arquivos Markdown dentro dele.

```
                     terminal do usuário (hospedeiro)
                                  │ teclas, mouse, redimensionamento
                                  ▼
┌────────────────────────────── processo clt ──────────────────────────────┐
│                                                                          │
│  tui/        entrada → Action          desenho ← estado + Snapshot       │
│    │                                        ▲                            │
│    ▼                                        │                            │
│  app/        App: sessões, chats, abas, modos, formulários, avisos,      │
│    │         estado e consumo de cada agente                             │
│    │  SpawnSpec, KeyInput…         ▲ TerminalEvent, JobDone, QueryDone   │
│    ├──────────────┬───────────────┐         │                            │
│    ▼              ▼               ▼         │                            │
│  sessions/     storage/         git.rs ─────┘ (thread de fundo)          │
│  chats/        Store (SQLite)     │ processo `git`                       │
│  memory/         │                │                                      │
│  team/           │                │                                      │
│  (domínio)       │                │                                      │
│    ▼             │                │                                      │
│  terminal/   TerminalManager ── Terminal ── Emulator (grade de células)  │
│                  │                │ PTY                                  │
└──────────────────┼────────────────┼──────────────────────────────────────┘
                   ▼                ▼
          ~/.clt/clt.db    codex │ claude │ agy │ bash … (um grupo cada)

  memory/ lê e escreve <projeto>/.clt/memory/*.md; os agentes leem os mesmos
  arquivos, com as ferramentas deles.
  team/ lê o plano e os resultados em <diretório do chat>/.clt/chats/<NN>/ e
  decide o próximo passo; quem abre agentes e envia pedidos é o app/.
```

## Camadas e regra de dependência

As dependências apontam sempre para baixo. Conferido no código: `ratatui` e
`crossterm` só aparecem em `tui/`, em `app/run.rs` (o laço que liga as partes)
e no modo bruto do simulador.

| Módulo | Responsabilidade | Depende de |
|---|---|---|
| `terminal/` | Motor: PTYs, processos, emulação, entrada codificada, encerramento | `portable-pty`, `alacritty_terminal`, `rustix`, canal do `tokio` |
| `terminal/program_status.rs` | Leitor do protocolo de estado (OSC 7501), das notificações e do progresso (OSC 9), ao lado do emulador; os registros que cada programa informou. Sem dependências | — |
| `agents/` | Um adaptador por provedor (opções, permissões, instruções, continuação) e o domínio dos perfis e das instâncias | `terminal::SpawnSpec`, `sessions::Timestamp` |
| `agents/usage.rs`, `agents/catalog.rs` | O que um agente informa de si (modelo, esforço, contexto, tokens, limites) com a fonte de cada valor, e a lista de modelos de um CLI. Tipos e formatação; nenhum formato de CLI | — |
| `agents/codex/`, `agents/claude/`, `agents/antigravity/` | Leitores dos formatos de cada CLI: título e arquivo de sessão do Codex, resposta de `codex debug models`; transcrito do Claude Code; respostas de `agy models` e `agy usage --json`. Funções puras, de texto para os tipos acima | `serde_json` |
| `agents/query.rs` | Executa um comando de um CLI sem terminal, com prazo e limite de saída, e devolve o texto | `std::process`, `rustix` |
| `acp/` | Cliente do Agent Client Protocol (JSON-RPC pela entrada e saída padrão do agente, ambiente limpo), o servidor do próprio Codex (`acp/appserver.rs`), a conversa com um agente igual nos dois protocolos (`acp/chat.rs`), detecção dos executáveis e leitura do uso das assinaturas (`clt usage`, `/usage`). `acp/fake.rs` é o agente fictício dos testes | `serde_json`, `agents` |
| `local_use.rs` | Memória e tempo de processador de uma árvore de processos, lidos de `/proc` | `rustix` (`param`) |
| `agents/state.rs` | Os nove estados de um agente, a regra que os calcula a partir de dois fatos (processo e relato) e a ordem de urgência de um chat. Rust puro: não conhece terminal nem interface | — |
| `sessions/`, `chats/` | Domínio: identificadores, nomes, datas, onde um chat trabalha. Sem disco, sem interface | — |
| `memory/` | A memória do projeto: quais arquivos contam, leitura com limites, criação dos arquivos iniciais, nota datada, estimativa de tokens (`mod.rs`); divisão em seções pelos títulos (`section.rs`); busca lexical BM25 em processo (`search.rs`); os textos que vão para um agente — aviso de abertura, pedido de consolidação, referência a um trecho (`notice.rs`). Não conhece a aplicação, o banco nem a interface | — |
| `team/` | A orquestração (Fase 10; é o `orchestrator/` que a especificação sugere): leitura estrita do plano (`plan.rs`); o agendador — uma máquina de estados sem E/S, que recebe o que se observa de cada agente e devolve passos (`run.rs`); os arquivos da equipe, com as pastas conferidas a cada acesso (`files.rs`); os textos — pedido de uma tarefa, modelo de plano, relatório (`text.rs`). Não conhece a aplicação, o banco nem a interface | `agents/state.rs`, `memory` (abertura sem seguir links) |
| `agents/instance.rs` | O que fica guardado de uma execução de agente (o que foi pedido, o que o CLI informou, como terminou, quem é o dono). Tipos; sem disco | `agents`, `chats`, `sessions` |
| `storage/` | Persistência em SQLite: sessões, chats, perfis, execuções de agentes, prompts, rascunhos e configurações; migração do esquema | `rusqlite`, `sessions`, `chats`, `agents` |
| `config/settings.rs` | As configurações do CLT: o catálogo das chaves, a leitura do `config.toml` e a precedência entre linha de comando, arquivo, banco e padrão. Não conhece a aplicação nem o banco (recebe os pares já lidos) | `toml` |
| `git.rs` | Repositório, branches e worktrees pelo programa `git`; branch atual lida do disco | `std::process` |
| `app/mod.rs` | Estado da aplicação e regras (abas, modos, envio de prompts, confirmações) | `terminal`, `agents`, `sessions`, `chats`, `storage` |
| `app/workspace.rs` | Sessões e chats dentro do `App`: seleção, criar, renomear, remover, sessão de partida, operações Git em segundo plano | `storage`, `git`, `sessions`, `chats` |
| `app/form.rs` | Formulários (novo chat, nova sessão, renomear, perfil): campos, opções, validação. Sem interface | `app/prompt.rs`, `chats` |
| `app/profiles.rs`, `app/profile_form.rs` | Perfis dentro do `App`: seletor, abrir e continuar, criar, editar, remover; o formulário de perfil | `agents`, `storage`, `app/form.rs` |
| `app/prompt.rs` | Editor de prompts e histórico: Rust puro, sem interface | `unicode-segmentation`, `unicode-width` |
| `commands/` | Mecanismo dos comandos `/`: registro, leitura da linha, autocompletar. Não conhece a aplicação: pergunta o que precisa por um trait (`Catalog`) | — |
| `app/commands.rs` | A lista dos comandos e as funções que os executam; as respostas da aplicação ao autocompletar | `commands`, o resto de `app` |
| `team/flow.rs`, `app/flow.rs` | O trabalho em equipe pela conversa: os blocos que os agentes escrevem, quem recebe o quê, os limites e a pausa (`team/`, sem E/S); as abas, as entregas e os recados (`app/`) | `agents`, `storage`, `team/members.rs` |
| `team/members.rs`, `app/project_team.rs`, `app/team_form.rs` | A equipe de um projeto: `.clt/team.toml` e `.clt/roles/`, a pergunta em um projeto novo e a janela de `/team on` | `agents`, `roles.rs`, `memory`, `storage` |
| `roles.rs`, `app/roles.rs`, `app/role_form.rs` | Roles: nome e instruções sem modelo, as que vêm prontas, os comandos, o formulário e a entrega ao agente | `agents`, `storage`, `i18n` |
| `app/palette.rs` | A janela de comandos (linha, opção marcada, erro) e a janela de leitura do `/help` e do `/list-agents` | `commands`, `app/prompt.rs` |
| `app/persist.rs` | Persistência dentro do `App`: o que volta ao abrir (abas guardadas, rascunhos), quando cada coisa é gravada, a retomada de uma conversa no lugar da aba, o histórico de prompts | `storage`, `agents`, `local_use` |
| `app/memory.rs` | A memória dentro do `App`: o aviso de cada abertura e o motivo quando ele não vai, as janelas `/memory` e `/context`, a busca, a referência e o pedido de consolidação postos na área de entrada | `memory`, `agents`, `config/settings.rs` |
| `app/team.rs` | A equipe dentro do `App`: os comandos `/team`, a conferência do plano contra os perfis, a execução dos passos do agendador (abrir um agente ao fundo, entregar o pedido, encerrar), a janela de acompanhamento e o relatório | `team`, `agents`, `config/settings.rs` |
| `app/home.rs` | A tela inicial de um chat sem abas (o agente padrão, a troca com Tab, o prompt que espera o agente abrir) e a escolha do tema, com a prévia | `agents`, `config/settings.rs` |
| `app/settings.rs` | Configurações dentro do `App`: a janela `/settings`, mudar e desfazer, aplicar o que vale na hora | `config/settings.rs`, `storage` |
| `app/usage.rs` | Modelo e consumo dentro do `App`: quando ler o título e o arquivo de sessão de cada aba, as perguntas aos CLIs em segundo plano, a janela `/usage` | `agents`, `local_use`, `terminal` |
| `app/states.rs` | Estados dentro do `App`: de que fatos sai o estado de cada aba, o que vira aviso, quando um resultado conta como visto, a recusa de prompts a quem espera o usuário, a tecla `a` | `agents/state.rs`, `terminal` |
| `tui/` | Desenho, tema, layout, tradução de eventos em ações | `app` (somente leitura), tipos do `terminal` |
| `app/run.rs` | Laço de eventos | `app`, `tui`, `tokio`, `crossterm` |
| `sim.rs` | Agente simulado determinístico para testes | — |
| `cli.rs`, `main.rs`, `config/mod.rs` | Linha de comando, inicialização (banco → configurações → log → interface), caminhos de `~/.clt` | — |

O estado (`App`) não conhece a interface: recebe `Action`s e expõe consultas. A
interface não altera o estado: lê e desenha. Isso permite testar todas as regras
sem TTY (`tests/app.rs`) e a renderização sem processos reais de agente
(`tests/view.rs`).

## Sessões e chats

```
Sessão (um diretório de projeto)
 └── Chat (número exclusivo, nome, diretório de trabalho, branch, worktree)
      └── abas: agentes e shells em execução (só em memória)
```

- **Domínio** (`sessions/`, `chats/`): tipos simples e regras que não dependem
  de nada — validação de nomes, datas, `Workplace` (as quatro formas de um chat
  trabalhar) e o nome de pasta de um worktree.
- **Persistência** (`storage/`): `Store` é o único lugar com SQL. Grava a cada
  operação; a numeração dos chats é do banco e nunca se repete
  ([ADR-025](DECISIONS.md#adr-025), [ADR-026](DECISIONS.md#adr-026)).
- **No `App`**: as listas em memória são um espelho do banco, carregadas na
  partida. Toda mudança de sessão, chat ou perfil vai primeiro ao banco; se
  ele recusa, a memória não muda e o erro aparece no rodapé. Abas, rascunho
  e histórico de prompts pertencem ao chat; desde a Fase 8 as abas de
  agentes, o rascunho e os prompts também são guardados (seção
  [Persistência](#persistência-do-que-acontece-em-uma-execução)) — aí a
  ordem é a contrária: a memória vale, e uma gravação que falha não impede
  o uso.
- **Seleção**: uma sessão ou um chat (`Selection`). As linhas da barra lateral
  são as sessões, cada uma seguida dos seus chats. Sem chat selecionado não há
  abas, terminal nem prompt ([ADR-028](DECISIONS.md#adr-028)).
- **Partida**: o CLT seleciona a sessão do diretório em que foi aberto (ou o
  chat que trabalha nele, no caso de um worktree), ou a cria
  ([ADR-027](DECISIONS.md#adr-027)). Um diretório pode ter várias sessões:
  vale a usada por último, e uma sessão criada sem diretório informado fica
  no diretório de partida ([ADR-052](DECISIONS.md#adr-052)). Os terminais de
  `--open`/`--exec` nascem sempre nesse diretório.
- **Formulários** (`app/form.rs`): estado e validação fora da interface; a
  interface recebe uma lista de linhas (`FormView`) e só desenha.
- **Git** ([ADR-029](DECISIONS.md#adr-029), [ADR-030](DECISIONS.md#adr-030)):
  criar um chat em uma branch ou em um worktree executa o `git` em uma thread
  de fundo. O resultado (`JobDone`) volta ao laço por um canal, e só então o
  chat é gravado; se o Git recusa, nada é criado.
  - Enquanto a operação roda (`App::job_running`), `App::apply` recusa toda
    ação que não seja o pedido de cancelar, o redimensionamento e o foco da
    janela: a proteção está na aplicação, não só no mapeamento de teclas.
  - O `git` roda em um grupo de processos próprio e a thread guarda um
    `git::Interrupt`. O pedido de cancelar avisa, depois envia `SIGTERM` ao
    grupo, depois `SIGKILL`. O sinal e a coleta do processo usam a mesma
    trava, de modo que nunca se sinaliza um processo já colhido.
  - A thread sempre devolve um resultado, mesmo se entrar em pânico: sem ele
    o formulário esperaria para sempre.
  - Ao receber o resultado, o laço repinta a tela inteira (um hook pode ter
    escrito no terminal) e relê a branch.
- **Remoção** ([ADR-031](DECISIONS.md#adr-031)): confirmação, banco, depois
  processos. Nada é apagado do disco.
- **Nome automático dos chats** ([ADR-049](DECISIONS.md#adr-049)): o registro
  do chat diz se o nome foi escolhido (`auto_name`). Quando o motor avisa que
  o título de um terminal mudou (`TerminalEvent::TitleChanged`), a aplicação
  confere se ele é a primeira aba de um chat de nome automático e, se for,
  troca o nome pelo que `chats::name_from_title` tirar do título — uma função
  pura, que trata o título como texto de terceiros. A memória muda na hora; o
  banco, no máximo uma vez por segundo por chat, e o que ficou pendente é
  gravado no evento ou na ação seguinte e ao sair. Renomear grava
  `auto_name = 0`, e o título deixa de valer. A gravação do nome automático é
  condicional (`WHERE auto_name = 1`): se outra instância fixou um nome, ele
  é adotado.
  - O título é entrada não confiável, e o caminho inteiro tem custo limitado:
    o motor guarda até `MAX_TITLE_BYTES` de um título e emite um
    `TitleChanged` por terminal até a aplicação chamar
    `Terminal::take_title_changed`; `name_from_title` examina só o começo do
    título e limita o nome em caracteres e em bytes.

## Comandos

```
linha digitada ──► parser::classify ──► prompt (vai ao agente)
                          │              //texto (vai ao agente, sem uma barra)
                          ▼
                    comando do CLT ──► parser::parse ──► parser::check ──► handler(&mut App, args)
                                        (registro)        (Catalog)
```

- **Mecanismo** (`commands/`): `Registry<H>` guarda os comandos e os apelidos
  e recusa declarações incoerentes ao registrar; `parser` separa a linha em
  palavras (aspas, barra invertida, sem expansões) e confere quantidade,
  contexto e valores; `complete` devolve, para uma linha e uma posição do
  cursor, as opções da vez e o trecho que cada uma substitui. Nada ali
  depende da aplicação nem da interface, e tudo é testado sem elas.
- **Comandos** (`app/commands.rs`): uma lista estática, montada uma vez. Cada
  handler chama as mesmas funções que as teclas chamam — abrir um formulário,
  pedir uma confirmação, criar um chat —, de modo que um comando não contorna
  nenhuma proteção ([ADR-044](DECISIONS.md#adr-044)). Os que pertencem a
  fases futuras estão registrados com a fase, e o mecanismo se recusa a
  executá-los ([ADR-047](DECISIONS.md#adr-047)).
- **Onde uma linha é lida**: na janela de comandos (`/` em Navegação, ou `/`
  em um rascunho vazio) e no envio de um prompt de uma linha. A regra que
  decide entre comando, texto para o agente (`//`) e prompt está em um lugar
  só, `parser::classify` ([ADR-045](DECISIONS.md#adr-045)).
- **Janela de comandos** (`app/palette.rs`): o estado é a linha, a opção
  marcada e o último erro; a lista é recalculada a cada tecla a partir do
  registro e do estado da aplicação, e nunca é guardada. A interface recebe
  um `PaletteView` pronto e só desenha.
- **`Enter` executa o que está escrito**
  ([ADR-046](DECISIONS.md#adr-046)): uma opção da lista só substitui o texto
  se foi escolhida com as setas ou se o cursor está no fim do trecho em
  edição. A regra está em `App::run_palette`; `complete` informa o trecho
  (`start`, `end`), e o que é "o nome inteiro da linha" vem de
  `complete::command_word`.

## Agentes e perfis

```
Perfil (global, no banco)          Instância (uma aba, só em memória)
 nome, provedor, ícone,       ──▶   cópia do que foi pedido ao abrir
 executável, modelo, esforço,       + processo, PTY e estado do terminal
 papel, instruções, permissões,
 argumentos, ambiente
```

- **Adaptadores** (`agents/codex.rs`, `claude.rs`, `antigravity.rs`): tudo o
  que é próprio de um CLI fica em um arquivo — nomes do executável, valores de
  esforço, opções de permissão e o que cada uma faz, como as instruções são
  entregues, como continuar uma conversa, quais opções reduzem confirmações e
  a linha de comando resultante. O trait `AgentAdapter` é a única porta: o
  resto do sistema não conhece nenhuma opção de nenhum CLI.
- **Perfil** (`agents/profile.rs`, sem interface e sem banco): `ProfileSettings` valida os
  campos (`validated`), monta os argumentos pedindo-os ao adaptador
  (`arguments`), resolve o executável (`resolve_executable`) e produz o
  `SpawnSpec` do motor. Também decide o que não pode ser guardado: variáveis
  com nome de credencial, e valores e argumentos com formato de segredo
  ([ADR-039](DECISIONS.md#adr-039)). O banco passa por essa mesma validação
  ao carregar os perfis, de modo que nada chega à linha de comando de um
  agente sem ter passado por ela ([ADR-035](DECISIONS.md#adr-035)).
- **Instância** (`AgentInstance`): o que a aba sabe sobre o agente que nela
  roda — uma cópia tirada ao abrir, que edições e remoções do perfil não
  alteram ([ADR-041](DECISIONS.md#adr-041)).
- **Persistência**: tabela `profiles`, criada pela migração do esquema 1 para o
  2, que também insere um perfil por provedor
  ([ADR-035](DECISIONS.md#adr-035)). O esquema 6 acrescenta a coluna
  `interface` (`chat` ou `terminal`, [ADR-115](DECISIONS.md#adr-115)).
- **Aba de chat** (`app/talk.rs`, `tui/talk.rs`): um perfil de interface
  `chat` abre uma conversa (`acp::chat`) em vez de um terminal. `Talk`
  guarda as falas, as ferramentas e os pedidos de aprovação, deriva o
  estado da aba e entrega as linhas já quebradas, cada uma com o seu tom;
  a interface só as pinta. Os acontecimentos chegam ao laço principal por
  um canal próprio (`Events::talks`).
- **No `App`** (`app/profiles.rs`): a lista de perfis é um espelho do banco,
  como as sessões. O seletor é montado dela a cada uso (`launcher_entries`),
  com a disponibilidade do executável conferida na hora.
- **Formulário** (`app/profile_form.rs`): os campos dependem do provedor (as
  permissões vêm do adaptador). Como os outros formulários, entrega linhas
  prontas à interface e devolve um pedido (`Request::SaveProfile`); quem grava
  é o `App`.
- **Redução de confirmações** ([ADR-038](DECISIONS.md#adr-038)): cada
  adaptador sabe reconhecer as opções do seu CLI (`unattended`). O perfil
  examina as escolhas de permissão com o adaptador do provedor e os
  argumentos livres com os adaptadores dos três (`free_args_unattended`),
  porque o executável pode ser outro CLI; papel e instruções ficam de fora. O
  `App` compara com o que o perfil já tinha e, havendo opção nova (ou troca
  de provedor ou de executável), guarda o formulário em `pending_profile` e
  abre a confirmação; só o "sim" grava. A mesma lista vai para o seletor,
  para a instância e para a barra de contexto.
- **O que não é registrado**: o log anota que um agente foi aberto (perfil,
  provedor, se continuou, opções que reduzem confirmações), nunca a linha de
  comando — as instruções do perfil fazem parte dela.

### Modelo e consumo

```
           ┌─ título do terminal ──▶ adaptador.read_title ──┐
 CLI ──────┼─ arquivo de sessão ───▶ adaptador.read_session ─┼─▶ Tracking da aba
 (processo)│   (lido, nunca escrito)                         │    (valor + fonte)
           └─ comando sem terminal ▶ adaptador.parse_models ─┘         │
               (agents/query.rs)     adaptador.parse_limits            ▼
                                                        barra de contexto, /usage
```

- **Ao abrir**, o adaptador diz o que acrescentar à linha de comando para
  poder acompanhar o agente e por qual canal ele será lido (`track` devolve um
  `Plan`): o pedido de título no Codex, `--session-id` no Claude Code, nada no
  Antigravity. Quando não há como acompanhar, o plano traz o motivo, que é o
  que a interface mostra junto do N/D.
- **`Tracking`** (em `AgentInstance`) guarda o que foi informado, e de cada
  grupo de valores a fonte (`Source`: título, arquivo de sessão). A barra de
  contexto e `/usage` leem daí; nenhum deles conhece um formato de CLI.
- **`Meter`** (em cada aba, `app/usage.rs`) guarda o que a leitura precisa:
  a pasta de dados do CLI, a posição já lida do arquivo, a hora da última
  leitura.
- **Quando se lê** ([ADR-069](DECISIONS.md#adr-069)): o título, a cada
  `TitleChanged`; o arquivo de sessão, a cada evento de atividade da aba, com
  um intervalo mínimo de 2 s — o que chega antes agenda uma leitura única
  (`usage_due`, um prazo do laço, como o da conferência da branch). Não há
  temporizador periódico. Um arquivo maior que uma leitura (`Cursor.behind`)
  arma o prazo para já, até a leitura alcançar o fim; enquanto isso nenhum
  total parcial é publicado ([ADR-064](DECISIONS.md#adr-064)).
- **Conversa trocada** (`Tracking::report`): quando o identificador
  informado é de outra conversa, o que foi lido do arquivo da anterior é
  largado, e o arquivo guardado só serve se o nome dele traz o identificador
  atual.
- **Perguntas aos CLIs** (`start_query`): uma thread por pergunta
  (`clt-consulta`), que executa o comando com `agents/query.rs` e devolve um
  `QueryDone` por um canal do laço. Há no máximo uma pergunta de cada tipo
  por CLI em andamento. As listas de modelos ficam em `catalogs` e os
  limites em `limits` (com a hora da resposta), os dois por provedor,
  executável **e ambiente do perfil** (`QueryKey`): dois perfis do mesmo CLI
  com ambientes diferentes podem ser contas diferentes. Uma falha interna
  da pergunta vira uma resposta de erro (`guarded`), para a janela nunca
  ficar esperando.
- **O que vem do CLI é dado de terceiros**: textos passam por `usage::clean`
  (tamanho máximo, sem caracteres de controle); um identificador de sessão só
  vira nome de arquivo se tiver a forma de um UUID; arquivos são lidos em
  pedaços limitados; um campo ausente ou de outro tipo vira "sem valor".
- **Nos testes**, a pasta de dados dos CLIs é sempre uma pasta temporária
  (`Setup.agent_home`; `CODEX_HOME` e `CLAUDE_CONFIG_DIR` nos de ponta a
  ponta): nenhum teste lê `~/.codex` ou `~/.claude`.

### Persistência do que acontece em uma execução

Desde a Fase 8 ([ADR-073](DECISIONS.md#adr-073) a
[ADR-078](DECISIONS.md#adr-078)):

```
 CLT abre ───────────────► instances.owner = este CLT, nas abas que ele
                           passa a mostrar          (uma transação)
 aba de agente aberta ──► instances (uma linha por execução, com o dono)
 CLI informa a conversa ─► instances.session        (na hora)
 CLI informa modelo/tokens ► instances.*_seen, tokens (no máx. a cada 30 s)
 processo termina ───────► instances.ended_at, exit_code | exit_signal
                           (o dono continua: a aba segue na tela)
 aba fechada ────────────► instances.open = 0, sem dono (fica na história)
 aba retomada ───────────► a anterior fechada + a nova registrada
                           (uma transação: as duas ou nenhuma)
 prompt enviado ─────────► prompts                  (se não parece credencial)
                           chats.draft apagado, se o enviado era o guardado
 CLT sai ────────────────► uma transação: último estado de cada execução,
                           ordem das abas e aba ativa dos chats com abas
                           aqui, rascunhos que mudaram, abas sem dono
```

- **Ao abrir** (`App::restore`, `Store::claim_instances`): cada linha de
  `instances` com `open = 1` que não é de outro CLT vivo passa a ser deste
  e vira uma `Tab` **guardada** (`Tab::saved`), com um `TerminalId`
  reservado e sem terminal. Nenhum processo é iniciado. As de outro CLT vivo
  ficam com ele — em execução, encerradas ou guardadas — e só são contadas,
  para o aviso. Uma linha sem fim registrado cujo dono não existe mais é de
  um CLT interrompido: volta, com o fim marcado como não registrado. Se a
  leitura falhar, o CLT abre sem as abas e diz isso.
- **Retomar** (`App::resume_in_place`): o adaptador do provedor diz se
  aceita um identificador (`resumes_by_id`), completa um identificador
  parcial pelos arquivos do CLI (`whole_session`), diz se a conversa
  existe (`session_exists`: sim, não, ou "não sei" quando a procura não viu
  tudo) e se os argumentos do perfil já escolhem a conversa
  (`picks_conversation`); a aplicação decide entre retomar pelo
  identificador, pedir a mais recente, abrir uma conversa nova, abrir como o
  perfil pede ou recusar (perfil removido, ou que mudou de provedor), e
  monta a linha de comando pelo mesmo caminho de qualquer abertura
  (`ProfileSettings::spawn_spec`). Nenhuma regra de um CLI fica fora do
  adaptador dele.
- **O dono** de uma aba é o CLT que a tem na tela: o par (número do
  processo do CLT, instante em que ele começou), lido de `/proc` por
  `local_use::process_start`. Vale do momento em que o CLT a registra ou a
  toma ao abrir até ele fechá-la ou sair
  ([ADR-076](DECISIONS.md#adr-076)).
- **Transações**: toda transação de escrita começa pela trava de escrita
  (`BEGIN IMMEDIATE`); uma que lê antes de gravar não falha se outro CLT
  gravar no meio — espera por ele, até 2 s.
- **O que um CLI informou de uma conversa não é trocado por "desconhecido"**
  (`seen_to_save`): quando o título some no fim do processo, o modelo e o
  esforço informados antes continuam na linha da execução.
- **Histórico de prompts**: lido do banco na primeira vez em que o chat o
  usa (`load_history`), não na partida.

### Memória do projeto

```
<projeto>/.clt/memory/*.md ──► memory::list ──► memory::written ──► notice::launch
        ▲      │                (nomes, tamanhos;    (arquivos com        │ texto curto:
        │      │                 sem seguir links)    conteúdo)           │ onde, o quê, como tratar
        │      │                                                          ▼
        │      │                                   ProfileSettings::spawn_spec(…, aviso)
        │      │                                   instruções do perfil + aviso, pelo canal
        │      │                                   de instruções do adaptador do provedor
        │      │                                                          │
        │      └─► memory::read ─► section::split ─► search::Index ─► /memory search
        │                                                  │           (janela; nada vai ao agente)
        │                                                  └─► notice::citation ─► área de entrada
        │                                                                          (o usuário envia)
        └── o agente lê e, a pedido, escreve — com as ferramentas e as permissões do CLI dele
```

Três regras sustentam o desenho ([ADR-084](DECISIONS.md#adr-084) a
[ADR-093](DECISIONS.md#adr-093)):

- **O CLT nunca copia o corpo de um arquivo de memória para as instruções
  ou para um prompt.** O que sai do CLT em direção a um agente é um texto
  que o próprio CLT compõe: o aviso (quais dos seis nomes fixos existem,
  quantos outros arquivos há, tamanhos e frases fixas — nenhum nome de
  arquivo livre), a referência a um trecho (arquivo, linhas e o título
  visível, sem caracteres de controle nem invisíveis; montada na hora do
  `cite`, para o chat selecionado) e o pedido de consolidação (fixo).
- **Nada é lido nem indexado fora de um comando ou de uma abertura.** Não
  há índice em disco, relógio nem vigia de arquivos: `/memory search` relê a
  pasta e monta o índice na hora (milissegundos; 0,1 a 0,2 s no tamanho
  máximo — ver [BENCHMARKS.md](BENCHMARKS.md#benchmark-de-contexto)); abrir
  um agente
  lista a pasta e lê só os arquivos pequenos, para saber se estão em branco.
- **A pasta é tratada como entrada não confiável**: `.clt` e `.clt/memory`
  que sejam links simbólicos são recusados; arquivos que sejam links, que
  não sejam regulares, com nome fora do padrão, acima de 512 KiB, além de
  64 ou que façam a memória passar de 4 MiB são deixados de fora, e
  `/memory` diz quantos e por quê. Toda leitura e toda escrita passam por
  `memory::open_plain` — abertura sem seguir links e sem bloquear, com o
  tipo conferido no arquivo já aberto. A forma também tem limites: títulos
  cortados em 160 caracteres e compartilhados entre as seções
  (`Arc<str>`), 16 384 seções ao todo, 64 palavras de títulos por seção no
  índice.

O que o CLT pediu ao CLI em cada execução fica na própria `AgentInstance`
(`instructions_bytes`, `memory: MemoryNotice`) — é o que `/context` mostra,
como pedido e não como entrega: o que o CLI fez com isso o CLT não vê.
Não vai para o banco: o esquema continua o 5.

`/clear` não é da memória, mas usa o mesmo caminho: `App::clear_agent`
encerra o processo da aba e chama o mesmo `relaunch` da retomada da Fase 8,
com `Resume::Fresh` — uma conversa nova, com as instruções e o aviso
calculados de novo ([ADR-091](DECISIONS.md#adr-091)). O que impede o
reinício (`App::clear_obstacle`) é conferido antes da confirmação e de novo
depois dela.

### Orquestração (planos de equipe)

```
<chat>/.clt/chats/NN/plan.toml ─► plan::parse ─► conferência dos perfis ─► confirmação
                                                                               │ "s"
                                   files::new_run (run-k/, cópia do plano) ◄──┘
                                                 │
        ┌────────────── team::Run (agendador, sem E/S) ◄─── o que se observa: ───┐
        │ passos                                              estado do agente    │
        ▼                                                     (agents::state) e   │
  Open  → App::launch_profile(…, foco = não) → aba nova       files::result_view  │
  Send  → o que há no lugar do resultado sai do caminho; Terminal::submit         │
  Stop  → App::stop_agent                                                         │
  Done / Failed / Held / Stalled / Finished → avisos; no fim, REPORT.md           │
        └──────────── a cada segundo, e a cada mudança de estado de um agente ────┘
```

- **O agendador não faz E/S** (`team/run.rs`): a cada passo recebe, de cada
  tarefa em andamento, o que se observa do agente dela (sumiu, saiu, ou o
  estado que ele informa) e do arquivo de resultado (falta, pronto, ou não
  é um arquivo comum), e devolve o que fazer. É o que permite testá-lo com
  um relógio e um mundo simulados, sem terminais.
- **Quem executa é o `App`** (`app/team.rs`): abre o agente pelo mesmo
  caminho do seletor — `launch_profile`, que `open_as` também usa —, com a
  diferença de a aba abrir ao fundo; entrega o pedido por
  `Terminal::submit`, que devolve o número do prompt; e trata o
  `TerminalEvent::PromptHeld` **desse número** como assunto da equipe — um
  prompt do usuário retido na mesma aba segue o caminho comum.
- **O estado que o agendador lê não é o da interface.** `App::tab_state`
  serve para chamar a atenção: um erro ou um "concluído" já visto volta a
  "ocioso", e "concluído" vale mais que "trabalhando". `App::work_state`
  (de `Terminal::work_status`) diz o que o programa informou, visto ou
  não, com "trabalhando" à frente. E "parou" só vale **depois do pedido**:
  a thread escritora anota, ao escrever o Enter, quantos relatos de estado
  o programa já tinha feito (`Terminal::delivered`), e a aplicação compara
  com a contagem atual (`Terminal::status_changes`)
  ([ADR-098](DECISIONS.md#adr-098)).
- **O relógio só existe enquanto há agente aberto por um plano**:
  `App::team_due` devolve o próximo instante de conferência, e o laço
  principal o inclui no prazo do `select!`, ao lado do quadro, da branch e
  das leituras de consumo. Com a execução terminada, cancelada ou parada à
  espera do usuário, ele devolve `None`
  ([ADR-100](DECISIONS.md#adr-100)). O que o plano espera do usuário sem
  que uma aba o mostre vem de `App::team_alert` e fica no cabeçalho.
- **Nada vai para o banco**: as execuções ficam em `App::teams`, por chat;
  o esquema continua o 5. Ao sair, `App::shutdown` marca as que estavam em
  andamento como interrompidas e grava o relatório de cada uma
  ([ADR-102](DECISIONS.md#adr-102)).
- **Os arquivos são tratados como entrada não confiável**: as pastas do
  caminho são conferidas a cada leitura e a cada escrita, links não são
  seguidos, e tamanhos e nomes têm limite. O relatório é escrito em um
  arquivo novo e posto no lugar com `rename`; o que há no lugar de um
  resultado quando o pedido vai é renomeado, nunca apagado
  ([ADR-099](DECISIONS.md#adr-099)).

### Configurações

`config/settings.rs` tem o catálogo (`SPECS`): cada chave com tipo,
intervalo, padrão e quando a mudança passa a valer. `Settings::read` junta as
quatro origens — linha de comando, `config.toml`, banco, padrão — e guarda,
de cada chave, o valor e de onde ele veio. `main.rs` abre o banco, lê as
configurações e só então inicia o log e a interface; o motor de terminais
recebe scrollback, pausa e prazo de reação por `EngineConfig`, e as mudanças
feitas com `/settings` valem para os terminais abertos depois
([ADR-079](DECISIONS.md#adr-079)).

### Dados no disco

| Caminho | Conteúdo |
|---|---|
| `~/.clt/clt.db` | sessões, chats, perfis de agentes, execuções de agentes, prompts enviados, rascunhos e configurações (SQLite, modo WAL, permissão `0600`) |
| `~/.clt/config.toml` | configurações escritas pelo usuário; opcional; **só lido** |
| `~/.clt/worktrees/<projeto>-<sessão>/<branch>/` | worktrees criados pelo CLT |
| `~/.clt/logs/clt.log` | registro de diagnóstico |
| `<projeto>/.clt/memory/*.md` | a memória do projeto (Fase 9): criada só por `/memory init` ou `/memory add`; nunca sobrescrita nem apagada pelo CLT |
| `<projeto>/.clt/team.toml`, `<projeto>/.clt/roles/*.md` | a equipe do projeto e o prompt de cada role dela: gravados só pela janela de `/team on`. Um prompt que já existe só é trocado se foi mudado na janela. Se a equipe está ligada fica no banco (tabela `settings`, chaves `team:<sessão>`), e o trabalho de cada chat também (`flow:<chat>`) |
| `<diretório do chat>/.clt/chats/<NN>/` | os arquivos da equipe (Fase 10): `plan.toml` (do usuário; criado vazio só por `/team init`), e uma pasta `run-<k>/` por execução, com a cópia do plano, os resultados escritos pelos agentes, o que foi posto de lado (`<tarefa>.anterior-<k>.md`) e o `REPORT.md` do CLT. Nada é apagado pelo CLT |

`CLT_HOME` troca `~/.clt` por outro diretório. Dentro do projeto do usuário
o CLT só grava `.clt/memory/` e `.clt/chats/`, e só a pedido;
`.clt/instructions/`, sugerida pela especificação, não é usada
([ADR-094](DECISIONS.md#adr-094), [ADR-099](DECISIONS.md#adr-099)). O CLT não grava nem altera a configuração
dos CLIs (`~/.codex`, `~/.claude` e a do Antigravity) nem os arquivos de
instruções deles (`AGENTS.md`, `CLAUDE.md`, `GEMINI.md`): o que um perfil
pede, e o aviso da memória, vão na linha de comando do processo. As
credenciais ficam onde os CLIs as guardam.

Desde a Fase 7 o CLT **lê** arquivos dessas pastas — e só os de sessão:

| Caminho | Lido quando | Para quê |
|---|---|---|
| `$CODEX_HOME/sessions/ano/mês/dia/rollout-…-<id>.jsonl` (padrão `~/.codex`) | `/usage` aberto; processo encerrado | tokens exatos, janela de contexto, limites |
| `$CLAUDE_CONFIG_DIR/projects/*/<id>.jsonl` (padrão `~/.claude`) | atividade na aba, no máximo a cada 2 s | modelo, esforço, tokens |

Desde a Fase 8, ao **retomar** uma aba guardada, o CLT também confere se o
arquivo da conversa existe: procura pelo nome em `sessions/ano/mês/dia` do
Codex (sem abrir os arquivos), e confere o `<id>.jsonl` do Claude Code.

Vale a variável do ambiente do perfil, quando ele define uma. Do que é lido,
o CLT guarda no banco — desde a Fase 8 — só o que mostra na barra de
contexto: o identificador da conversa, o modelo, o esforço e as contagens de
tokens de cada execução. O conteúdo das conversas, as listas de modelos e os
limites da conta não são gravados, nem no banco nem no log.

## O motor de terminais

É o componente de maior risco e foi o centro da Fase 1.

### Um terminal

Cada `Terminal` reúne um processo filho em um PTY e um emulador:

- **PTY e processo** (`session.rs`): criados com `portable-pty`. O filho é líder
  de uma sessão e de um grupo de processos próprios, o que permite sinalizar a
  árvore inteira. O ambiente do filho descreve o terminal que ele realmente tem
  (`TERM=xterm-256color`, `COLORTERM=truecolor`, `TERM_PROGRAM=clt`) e não herda
  as variáveis de identidade do terminal hospedeiro.
- **Emulador** (`emulator.rs`): `alacritty_terminal::Term` alimentado pelo
  analisador `vte`. Mantém a grade de células, o scrollback, os modos e responde
  às consultas do programa (posição do cursor, atributos do terminal, cores).
- **Três threads** por terminal, nomeadas `clt-pty-<id>-…`:
  - *leitora*: lê o PTY em blocos de 64 KiB, passa-os pelo leitor do
    protocolo de estado e avança o emulador;
  - *escritora*: drena uma fila limitada de entrada para o PTY;
  - *vigia*: espera o processo sair e publica o resultado.

### A fronteira com o resto do sistema

Nada fora de `terminal/` vê tipos do `alacritty_terminal` ou do `portable-pty`.
A fronteira é feita de dados simples:

| Tipo | Direção | Conteúdo |
|---|---|---|
| `SpawnSpec` | entra | programa, argumentos, diretório, variáveis |
| `KeyInput`, `MouseInput`, colagem, foco | entra | entrada neutra; o motor codifica conforme os modos ativos do programa |
| `submit(texto)` | entra | um prompt inteiro: colagem, pausa e Enter (ver abaixo) |
| `Snapshot` | sai | cópia da tela visível: células (caractere, cores RGB, atributos), cursor, posição no histórico |
| `TerminalEvent` | sai | `Output`, `TitleChanged`, `Bell`, `PromptHeld`, `Exited`, `StatusChanged`, `Notified` |
| `StatusSummary` | sai | o que o programa informou de si: estado, motivo do bloqueio, progresso, nome, título e mensagem (texto já limpo e limitado) |

Consequências práticas: o emulador pode ser trocado sem tocar na interface, e o
motor pode ir para um daemon local no futuro — os tipos acima são exatamente o
que trafegaria por um socket. Nada disso foi implementado agora.

### Fluxo de saída (programa → tela)

1. A leitora recebe bytes e avança o emulador (sob um mutex justo).
2. Se o terminal ainda não tem aviso pendente, envia **um** `Output` ao laço da
   interface. Novos avisos só voltam a ser emitidos depois que a interface
   consumir o pendente — o que só acontece para a aba visível.
3. O laço marca que há algo a desenhar e desenha no máximo a cada 16 ms.
4. O desenho copia a tela do terminal ativo para um `Snapshot` reutilizado,
   pinta as células no buffer do Ratatui e envia só as diferenças, dentro de
   uma atualização sincronizada.

Uma aba oculta que emite 20 mil linhas gera um único evento (há teste para
isso). Em repouso o processo não acorda: não existe temporizador periódico.

O mesmo vale para os outros avisos de um terminal — título, campainha, estado
e notificação: cada um tem uma marca, e no máximo um aviso pendente por
marca. Se a fila de eventos estiver cheia, o aviso não é esquecido: a marca
continua armada, o motor anota que houve perda, e a aplicação, ao tratar o
evento seguinte, pede ao gerenciador os avisos refeitos a partir das marcas
(`TerminalManager::take_lost_events`). Só `Exited` e `PromptHeld` não são
agrupados; quem os emite espera lugar na fila.

### Estado informado pelo programa (programa → indicadores)

```
bytes do PTY ──► leitor (program_status.rs) ──► registros do terminal
      │                 │ consulta `7501;?`            │ StatusChanged (um por vez)
      ▼                 ▼                              ▼
   emulador      resposta fixa, na fila         App: estado = f(processo, relato)
                 de entrada do programa          │ avisos, alerta, recusa de prompt
                                                 ▼
                                    barra lateral, abas, barra de contexto
```

1. A leitora entrega cada bloco ao leitor do protocolo antes do emulador. O
   leitor só guarda OSC 7501, OSC 9 e OSC 133;A, com limites fixos; o
   emulador recebe os mesmos bytes e descarta essas sequências.
2. Uma consulta de capacidades é respondida **na posição em que apareceu**: o
   bloco é cortado ali, o emulador trata o que veio antes, a resposta entra na
   fila de entrada, e o emulador trata o resto
   ([ADR-054](DECISIONS.md#adr-054)).
3. Um relato atualiza os registros do terminal e gera `StatusChanged` — um
   pendente por terminal, como na saída e no título.
4. A aplicação não guarda o estado: calcula-o quando alguém pergunta, do
   processo e do resumo dos registros (`AgentState::derive`). Cada aba guarda
   só o último estado visto, para avisar da mudança
   ([ADR-055](DECISIONS.md#adr-055)).
5. O desenho pergunta o estado de cada aba e de cada chat a cada quadro.

Nada nesse caminho escreve no terminal do programa, além da resposta do
item 2. No sentido contrário, o estado decide o que **deixa de ser escrito**:
com a aba esperando o usuário, prompts da área de entrada não saem (item 5 do
envio de um prompt, abaixo) e, fora do modo Terminal, o mouse não é entregue
ao programa.

### Fluxo de entrada (tecla → programa)

1. `tui/input.rs` converte o evento do hospedeiro em `Action`, conforme o modo.
2. Em modo Terminal a tecla vira `Action::Key` e chega ao `Terminal` ativo.
3. O motor consulta os modos do programa (cursor de aplicação, protocolo kitty,
   colagem delimitada, relatório de mouse) e gera os bytes correspondentes.
4. Os bytes entram na fila da escritora. Se a fila (256 blocos) estiver cheia
   porque o programa não lê, o envio falha na hora com `InputQueueFull` — a
   interface nunca bloqueia esperando um processo.

### Envio de um prompt (área de entrada → programa)

1. O usuário escreve no editor do CLT (`app/prompt.rs`). Nada chega ao
   programa enquanto ele digita; caracteres de controle nunca entram no
   rascunho.
2. `Enter` vira `Action::SubmitPrompt`. Rascunho em branco não envia nada. Sem
   aba, ou com o processo encerrado, o rascunho é mantido e o motivo aparece
   no rodapé.
3. `Terminal::submit` enfileira **um** item com três passos: o texto como
   colagem delimitada, uma pausa de 150 ms e o `Enter`
   ([ADR-019](DECISIONS.md#adr-019)).
4. A thread escritora compara um resumo da tela do programa de antes e de
   depois do texto. Se nada mudar em 1 s, o `Enter` é descartado e o motor
   emite `PromptHeld` — é o que acontece quando um diálogo do agente ignora o
   texto ([ADR-020](DECISIONS.md#adr-020)).
5. A mesma thread confere se o programa **informou que espera o usuário**
   ([ADR-059](DECISIONS.md#adr-059)), em três momentos: a aplicação, ao
   aceitar o prompt; a escritora, antes do texto (não escreve nada) e antes
   do `Enter` (retém o `Enter`). Entre dois prompts seguidos ela espera a
   pausa, para o primeiro ter tempo de provocar o que for provocar. Cada
   retenção é um `PromptHeld` com o motivo (`HeldPrompt`) e o número do prompt, e vira um aviso.
6. Com o envio aceito pela fila, o prompt entra no histórico e o rascunho é
   limpo.

### Encerramento

- Fechar uma aba ou sair com processo vivo exige confirmação explícita: só
  `y` (em português, `s`), depois de 0,4 s; qualquer outra tecla cancela
  ([ADR-034](DECISIONS.md#adr-034)).
- O grupo de processos recebe `SIGHUP`; após 1,5 s sem sair, `SIGKILL`.
- `/stop-agent` usa o mesmo caminho sem fechar a aba (`Terminal::stop`): o
  processo é encerrado, a tela fica, e a saída não é tratada como falha.
- Fechar uma aba não bloqueia: a escalada acontece em uma thread própria. O
  gerenciador guarda o que resta do terminal fechado (`Closing`) até o
  processo terminar; se o CLT sair antes, é a saída que espera a carência e
  envia o `SIGKILL` — a thread morreria junto com o CLT.
- Ao sair, o terminal do usuário é restaurado antes de os processos serem
  encerrados; `SIGTERM`/`SIGHUP` recebidos pelo CLT seguem o mesmo caminho.
- Um pânico restaura o terminal antes de imprimir a mensagem.

## A interface

```
 cabeçalho
 barra lateral │ abas
               │ régua (cor do modo)
               │ painel do terminal
               │ barra de contexto
               │ área de entrada
 rodapé (modo e atalhos)
```

`tui/layout.rs` é a única fonte das dimensões: o tamanho dos PTYs é sempre o do
painel calculado ali, e o laço confere a cada quadro se ele mudou (janela
redimensionada, barra lateral mostrada ou oculta).

| Módulo | Desenha |
|---|---|
| `tui/sidebar.rs` | sessões (em maiúsculas) e chats: seleção, indicador de estado, número, nome, `+N`, atividade; à esquerda ou à direita |
| `tui/home.rs` | tela inicial de um chat sem abas: a marca e, abaixo da caixa do prompt, o agente que ele abre |
| `tui/tabs.rs` | abas do chat selecionado, cada uma com o indicador de estado, e a régua |
| `tui/indicator.rs` | a marca e a cor de cada estado; o relógio do pisca-pisca |
| `tui/terminal.rs` | a tela do programa (cópia do `Snapshot`), o resumo de uma sessão e o estado vazio |
| `tui/context_bar.rs` | agente, confirmações reduzidas, estado, modelo e esforço pedidos pelo perfil, contexto, tokens, branch, processo, papel |
| `tui/chat.rs` | a área de entrada: rascunho com quebra de linha, cursor, rolagem |
| `tui/view.rs` | cabeçalho (com o alerta de quem espera o usuário), rodapé, ajuda, seletor de perfis, formulários (com rolagem e campo de várias linhas), confirmações, a janela de comandos e a janela de leitura |
| `tui/input.rs` | teclado e mouse → `Action`, conforme o modo |

- **Janelas sobre a tela**: ajuda, seletor de perfis, formulários,
  confirmações, comandos e leitura (`/help`, `/list-agents`). Enquanto uma
  está aberta, teclado e mouse só valem para ela.
  O formulário de perfil não cabe em janelas baixas: o conteúdo rola para
  manter o campo em foco à vista, e as linhas de rodapé (alerta e dica do
  campo) ficam fixas.
- **Teclas atrasadas**: quando o programa em foco termina sozinho, o modo
  volta para Navegação e as teclas são descartadas (`Action::TypeAhead`) até
  uma pausa de 0,7 s — o resto de uma frase não vira comando
  ([ADR-034](DECISIONS.md#adr-034)).
- **Modos explícitos**: *Navegação* (teclas controlam o CLT), *Entrada*
  (teclas vão para o editor de prompts) e *Terminal* (teclas vão para o
  programa). O modo vigente aparece no rodapé, na cor da régua e na barra de
  seleção ([ADR-022](DECISIONS.md#adr-022)).
- **Área de entrada**: ocupa uma linha; em modo Entrada cresce sobre o painel
  conforme o rascunho, sem redimensionar os PTYs
  ([ADR-021](DECISIONS.md#adr-021)).
- **Barra lateral**: some sozinha em janelas estreitas e pode ser ocultada
  ([ADR-023](DECISIONS.md#adr-023)).
- **Indicadores honestos**: a marca de uma aba ou de um chat reflete o
  processo (em execução, encerrado, erro) e o que o programa informou de si
  (ocioso, trabalhando, aguardando, concluído). Sem informação, o ponto é
  azul e o estado é `N/D` — nunca "trabalhando" por haver saída
  ([ADR-053](DECISIONS.md#adr-053), [ADR-058](DECISIONS.md#adr-058)). Modelo
  e esforço mostram o que o perfil pediu, marcados "(perfil)" — não o que o
  agente está usando; sem pedido, `N/D`. Contexto e tokens são `N/D` até
  existir uma fonte real para eles.
- **Pisca-pisca sem temporizador fixo**: os indicadores que piscam alternam
  a cada meio segundo. O desenho informa ao laço quando será a próxima troca
  **só se** desenhou algo que pisca; sem isso, o laço continua sem acordar
  ([ADR-058](DECISIONS.md#adr-058)).
- **Paleta**: toda cor da interface vem da paleta definida no projeto, sem
  branco. As cores ANSI do programa são resolvidas na paleta do terminal;
  cores truecolor passam intactas.

## Concorrência

| Onde | Modelo |
|---|---|
| Laço da interface | uma thread, runtime `tokio` *current-thread*; `select!` sobre entrada, eventos dos terminais, resultados do Git e das perguntas aos CLIs, sinais e o prazo mais próximo (limite de quadros, fim de um aviso, próxima troca do pisca-pisca, conferência da branch, leitura adiada de um arquivo de sessão). Os eventos dos terminais são tratados em lotes de no máximo 256: uma rajada não tira a vez do teclado, dos sinais nem do desenho |
| Cada terminal | 3 threads de sistema bloqueadas em E/S (não consomem CPU paradas) |
| Operações Git que alteram o repositório | uma thread por operação (`clt-git`), no máximo uma por vez, mais uma auxiliar que lê a saída de erro do `git`; o resultado chega ao laço por um canal; interrompível pelo laço (`git::Interrupt`) |
| Perguntas aos CLIs (modelos, limites) | uma thread por pergunta (`clt-consulta`), mais duas que leem a saída do comando; prazo de 20 s, ao fim do qual o grupo de processos do comando é encerrado; o resultado chega ao laço por um canal |
| Arquivos de sessão dos CLIs | lidos pela thread do laço, em pedaços limitados (4 MiB do fim do arquivo do Codex; até 8 MiB novos do transcrito do Claude Code por leitura) |
| Banco de dados | acessado só pela thread do laço; operações curtas e síncronas, disparadas por acontecimentos (nunca por quadro nem por relógio); de 0,6 a 2,0 ms cada, na mediana, nesta máquina ([BENCHMARKS.md](BENCHMARKS.md)); toda transação de escrita começa pela trava de escrita, e espera até 2 s por outro CLT |
| Estado compartilhado | o emulador (mutex justo), os registros de estado do programa e a última notificação (um mutex cada, tocados pela leitora e pela interface) e alguns atômicos (avisos pendentes de saída, título, estado e notificação; campainha; "já escreveu"; bytes lidos) |

A thread escritora consulta o emulador por uma referência **fraca**: o emulador
guarda um remetente da fila dela, e uma referência forte no sentido contrário
impediria os dois de serem liberados ao fechar um terminal (há teste de
regressão).

O projeto não contém nenhum bloco `unsafe`.

## O que a especificação sugeria e não foi criado

Com a Fase 10, as dez fases estão entregues. Da estrutura de módulos que a
especificação sugere, dois nomes não existem no código:

| Sugerido | O que há no lugar |
|---|---|
| `events/` | nada com esse nome: o estado dos agentes coube em `terminal/program_status.rs`, `agents/state.rs` e `app/states.rs`, com os eventos pelo canal que já existia ([ADR-055](DECISIONS.md#adr-055)). A orquestração também não precisou de um barramento: o agendador é chamado pelo laço principal |
| `orchestrator/` | `team/` (o domínio) e `app/team.rs` (a execução) — o nome acompanha o comando `/team` |
