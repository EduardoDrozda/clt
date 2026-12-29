# Matriz de capacidades dos agentes

Levantamento feito em 2026-12-28 com as versões instaladas nesta máquina:

| Agente | Executável | Versão |
|---|---|---|
| OpenAI Codex CLI | `codex` | 0.180.0 |
| Anthropic Claude Code | `claude` | 2.1.358 |
| Google Antigravity CLI | `agy` | 1.6.4 |

Não existe executável `antigravity` nem `gemini` nesta máquina: o CLI do
Antigravity chama-se `agy`.

## Como ler este documento

Cada informação traz a origem. Só as duas primeiras foram conferidas por mim
nesta fase; a terceira **não foi reproduzida** e deve ser confirmada antes de
virar código.

| Marca | Origem |
|---|---|
| **E** | Executado: observado ao rodar o CLI dentro do CLT (tela capturada; na Fase 1, também com a saída do PTY gravada por `CLT_PTY_DUMP`) |
| **H** | Ajuda local: saída de `--help` da versão instalada |
| **D** | Documentação oficial ou código-fonte, lidos durante a pesquisa. **Não reproduzido por mim.** |
| **P** | Só a análise de argumentos foi conferida: o CLI aceitou a opção junto com `--version` e recusou uma grafia errada. Diz que a opção existe, não o que ela faz. **Não vale para o Claude Code 2.1.358** (ver a nota abaixo). |

**Nota da Fase 8 sobre a marca P.** Refeita a conferência, o Claude Code
2.1.358 responde a versão, com código 0, **também a uma opção que não
existe** (`claude --opcao-que-nao-existe --version`, **E**). Junto de
`--version` ele não analisa as demais opções: para o Claude Code, uma linha
**P** deste documento vale só o que a ajuda (**H**) diz. O Codex e o
Antigravity recusam a grafia errada, e neles a marca continua valendo. Para
`--session-id` há uma evidência melhor que a marca: `claude --session-id
--version` — em que `--version` fica no lugar do valor — termina com "Error:
Invalid session ID. Must be a valid UUID." e código 1 (**E**): a opção existe
e exige um UUID.

Regra para a implementação: nenhum comando, parâmetro ou nome de modelo entra
no código a partir de uma linha **D** sem antes ser conferido. Nomes de modelos
nunca são fixados no código — são listados em tempo de execução.

## 1. Execução interativa dentro do CLT

| | Codex | Claude Code | Antigravity |
|---|---|---|---|
| Abre e desenha corretamente no painel | sim (**E**) | sim, até o diálogo de confiança (**E**) | sim, até o diálogo de confiança (**E**) |
| Recebe teclas | sim: texto, Enter, Esc, F2 (**E**) | sim: Enter (**E**) | sim: setas, Enter (**E**) |
| Responde a um prompt | sim (**E**) | não testado | não testado |
| Aceita um prompt enviado pela área de entrada do CLT (colagem + Enter) | sim, com uma e com duas linhas (**E**) | não testado | não testado |
| Diálogo aberto ignora texto colado, sem mudar a tela | não testado | sim, no diálogo de confiança (**E**) | sim, no diálogo de confiança (**E**) |
| Acompanha o redimensionamento | sim (**E**) | não testado | não testado |
| Encerra com SIGHUP | sim, nas 4 execuções, sem precisar de SIGKILL (**E**, pelo log) | não testado (saiu por conta própria) | não testado (saiu por conta própria) |
| Diálogo de confiança em pasta nova | não apareceu no diretório de teste (**E**) | sim; padrão "No, exit" (**E**) | sim; padrão "Yes, I trust this folder" (**E**) |
| Memória do processo ocioso | 132 MiB em 2 processos (**E**) | não medido | não medido |

Nos testes com Claude Code e Antigravity o diálogo de confiança foi **recusado**
de propósito: aceitar gravaria uma autorização na configuração do usuário. Por
isso a interface principal desses dois não foi exercitada. Os únicos prompts
enviados a um agente real foram quatro pedidos de uma palavra ao Codex (um na
Fase 1, três na Fase 2).

A linha sobre diálogos importa para a segurança: como o texto colado é
ignorado, um Enter enviado logo depois confirmaria a opção padrão — que no
Antigravity é aceitar a confiança. É por isso que o CLT só envia o Enter de um
prompt quando a tela reage ao texto ([ADR-020](DECISIONS.md#adr-020)).

## 2. O que cada CLI pede ao terminal (observado)

Sequências vistas na saída gravada de cada CLI ao iniciar. É o que o emulador
do CLT precisa responder ou manter para o CLI funcionar como em um terminal
nativo.

| | Codex | Claude Code | Antigravity |
|---|---|---|---|
| Consulta o protocolo de teclado kitty (`CSI ? u`) | sim | sim | sim |
| Ativa o protocolo kitty | `CSI > 7 u` | `CSI > 5 u` | `CSI > 5 u`, `CSI = 0 ; 1 u` |
| Atributos do terminal (DA1) | sim | sim | — |
| Versão do terminal (XTVERSION) | — | sim | — |
| Posição do cursor (DSR 6) | sim | — | sim |
| Cores padrão (OSC 10/11) | 10 e 11 | — | 11 |
| Consulta de modos (DECRQM) | sim | — | 2026 e 2027 |
| Colagem delimitada (2004) | sim | sim | sim |
| Relatório de foco (1004) | sim | sim | — |
| Atualização sincronizada (2026) | sim | — | sim |
| Tela alternativa (1049) | sim | não (no diálogo) | sim (no diálogo) |
| Relatório de mouse (1000) | sim | — | — |
| Notificação de tema (2031) | — | sim | — |
| Título da janela (OSC 0) | sim, com animação | — | — |
| **Consulta OSC 7501** (`OSC 7501 ; ?`) | — | **sim** | **sim** |
| **Emite estado por OSC 7501** | **sim** | **sim**, depois de respondida a consulta (Fase 6) | **sim**, idem (Fase 6) |

"—" significa que a sequência não apareceu nas gravações, que cobrem só a
inicialização (e, no Codex, um prompt). Não é prova de que o CLI nunca a usa.

Tudo o que é consultado acima já é respondido pelo emulador, com exceção de
XTVERSION e do modo 2031. A consulta OSC 7501 é respondida pelo CLT desde a
Fase 6, por um leitor ao lado do emulador ([seção 3](#3-estado-do-agente)).

O título do Codex, como apareceu nas gravações da Fase 1: `work` (a pasta do
projeto) ao abrir; `⠋ work` enquanto inicia, com o primeiro símbolo trocando a
cada quadro; `⠧ Responda apenas com a palavra PRONTO, sem exe... | work`
durante a resposta; `Responder PRONTO | work` depois dela — um resumo do
assunto, seguido de ` | ` e da pasta. É desse formato que o CLT tira o nome
automático de um chat ([ADR-049](DECISIONS.md#adr-049)). Foi uma conversa só,
em uma versão (0.180.0): não é uma regra documentada do Codex. Os títulos do
Claude Code e do Antigravity depois do diálogo de confiança **não foram
observados**.

Observação: quando o terminal responde às consultas de cor, o Codex desenha o
campo de entrada com fundo sombreado e uma animação de boas-vindas em
caracteres braille; no tmux puro ele usa linhas horizontais. A reprodução dos
mesmos bytes no tmux e no emulador do CLT produziu telas idênticas, então a
diferença é uma escolha do Codex, não um erro de renderização.

## 3. Estado do agente

Os três CLIs falam o *Program Status Protocol* (**OSC 7501**), pelo qual o
programa informa ao terminal em que estado está. É dele que o CLT tira o
estado dos agentes desde a Fase 6 ([ADR-053](DECISIONS.md#adr-053)); o CLT
responde à consulta de capacidades ([ADR-054](DECISIONS.md#adr-054)).

O que cada um enviou, **dentro do CLT**, com a saída do PTY gravada
(`CLT_PTY_DUMP`). As linhas da Fase 6 são de 2026-12-28, com o binário de
release, cada CLI em uma pasta nova, sem enviar prompt e sem aceitar diálogo
nenhum:

| | Codex 0.180.0 | Claude Code 2.1.358 | Antigravity 1.6.4 |
|---|---|---|---|
| Consulta `OSC 7501 ; ?` ao iniciar | não | sim, terminada em BEL e seguida de `CSI c` (**E**) | sim, terminada em BEL e seguida de `OSC 11 ; ?` (**E**) |
| Informa sem ser consultado | sim (**E**) | não: na Fase 1, sem resposta, não informou nada neste mesmo diálogo (**E**) | não: idem (**E**) |
| Ao abrir | `state=idle:app=codex` (**E**) | — | — |
| No diálogo de confiança da pasta | não mostrou diálogo nesta pasta | `state=blocked:app=claude-code:kind=permission:msg=…` — "trust this folder" (**E**) | `state=blocked:kind=auth:app=antigravity:msg=…` — "Sign in required", por um instante; depois `state=blocked:kind=permission:app=antigravity:msg=…` — "Trust this folder?" (**E**) |
| Ao recusar o diálogo ("No, exit") | — | `state=clear`; o processo sai com código 1 (**E**) | `state=idle:app=antigravity`; o processo sai com código 0 (**E**) |
| Durante uma resposta | `state=working`, depois `state=done` (**E**, Fase 1) | não observado | não observado |
| Ao sair (`/quit`) | `state=clear` (**E**) | — | — |
| Terminador que usa | `ESC \` | BEL | BEL |
| Pedido de aprovação de um comando | `blocked` + `kind=permission` (**D**: código-fonte) | não observado | não observado |
| Registros além do principal | `startup/trust`, `startup/hooks` (permissão), `startup/update` (pergunta) (**D**) | — | — |
| Apaga o próprio `done` | sim, ao receber uma tecla, uma colagem ou um clique (**D**) | não observado | não observado |
| Desligar | — | — | variável `AGY_CLI_OSC7501=on\|off` (**D**) |

Como isso aparece no CLT (visto na mesma execução, **E**): com o diálogo de
confiança do Claude Code e do Antigravity na tela, o chat ficou com a marca
`▲` piscando em âmbar, o cabeçalho mostrou `▲ 1 aguardando · a`, a barra de
contexto `Estado: aguardando aprovação`, e a área de entrada "Claude
aguardando aprovação: responda no terminal dele". Com o Claude Code, um prompt
escrito na área de entrada foi recusado ("prompt não enviado") e o diálogo
continuou sem resposta; de outro chat, a tecla `a` levou até ele. Os dois
diálogos foram recusados por mim, no terminal de cada um. Com o Codex, a barra
mostrou `Estado: ocioso` e, depois do `/quit`, `encerrado · código 0`.

**O que continua sem ter sido visto:**

- o pedido de aprovação de um **comando ou de uma edição** durante uma tarefa,
  em qualquer dos três — exige enviar um prompt (e, no Claude Code e no
  Antigravity, aceitar antes o diálogo de confiança);
- `working` e `done` no Claude Code e no Antigravity; `kind=question` e
  `error` em qualquer um;
- o diálogo de confiança do Codex: nesta versão ele não aparece ao abrir em
  uma pasta nova (no código-fonte, a tela de confiança da partida está
  desligada e o diálogo aparece em outros fluxos).

Enquanto isso não for visto, o comportamento do CLT nesses casos está coberto
só pelo agente simulado.

Observações da Fase 6 que não são sobre estado:

- O Codex anima o título da janela com um símbolo giratório enquanto termina
  de iniciar — e, no mesmo período, o estado que ele informa é `idle`. O CLT
  mostra o que é informado; um título animado não é tomado por trabalho.
- Recusar o diálogo de confiança faz o Claude Code sair com código 1, que o
  CLT mostra como "erro · código 1". É o código de saída, não uma falha do
  agente.

Fontes alternativas ou complementares, todas **D** e **nenhuma usada pelo
CLT** ([ADR-061](DECISIONS.md#adr-061)):

| Mecanismo | Codex | Claude Code | Antigravity |
|---|---|---|---|
| Hooks (comandos executados em eventos) | sim; exigem confiança do usuário (`/hooks`). A flag `--dangerously-bypass-hook-trust` existe (**H**) e **não deve ser usada pelo CLT** | sim (SessionStart, PreToolUse, PermissionRequest, Notification, Stop…); recebem JSON com `session_id` | só por arquivo: `<projeto>/.agents/hooks.json` ou `~/.gemini/config/hooks.json` |
| Linha de status com dados estruturados | — | `statusLine`: modelo, custo estimado, uso de contexto, limites | scripts de status/título com `agent_state`, contexto, cota |
| Notificações do terminal | `tui.notifications`, OSC 9 ou campainha | evento `Notification` | OSC 9;4 (progresso) |
| Protocolo programático | `app-server` (experimental; **H**) | — | `agy acp` (Agent Client Protocol; **H**) |

O CLT lê OSC 9 e OSC 9;4 ([ADR-060](DECISIONS.md#adr-060)), mas **nenhum dos
três os enviou** nas gravações: esse caminho só foi exercitado com o agente
simulado.

O arquivo `~/.gemini/config/hooks.json` já existe nesta máquina: qualquer
integração por hooks terá de mesclar, nunca sobrescrever.

## 4. Sessões e retomada

| | Codex | Claude Code | Antigravity |
|---|---|---|---|
| Continuar a mais recente | `codex resume --last` (**H**) | `-c`, `--continue` (**H**) | `-c`, `--continue` (**H**) |
| Retomar por identificador | `codex resume <SESSION_ID>` (**H**) | `-r`, `--resume [valor]` (**H**) | `--conversation`, `-r`, `--resume` (**H**) |
| Bifurcar | `codex fork` (**H**) | `--fork-session` (**H**) | — |
| Definir o identificador ao criar | não há flag (**H**) | `--session-id <uuid>` (**H**) | não há flag (**H**) |
| Como descobrir o identificador | hooks, `notify`, nome do arquivo em `$CODEX_HOME/sessions/…` (**D**) | definido pelo próprio CLT; também nos hooks (**D**) | script de status, hooks, mensagem de saída (**D**) |

Só o Claude Code permite associar de antemão um chat do CLT a uma sessão do
agente. No Codex o identificador é capturado depois de criada a sessão, pelo
título que o CLT pede ([seção 7](#7-consumo-e-limites)); no Antigravity o CLT
não tem como conhecê-lo.

### O que a Fase 4 usa

O CLT usa só a primeira linha da tabela ([ADR-040](DECISIONS.md#adr-040)):

| | Codex | Claude Code | Antigravity |
|---|---|---|---|
| Linha de comando | `codex resume --last [opções]` | `claude --continue [opções]` | `agy --continue [opções]` |
| Alcance | sessões do diretório atual, salvo com `--all` (**H**, **D**) | "the most recent conversation in the current directory" (**H**) | a conversa mais recente do diretório (**D**, antigravity.google/docs/cli/conversations.md; a ajuda diz só "the most recent conversation") |
| Opções depois do subcomando | `resume` aceita as mesmas opções de `codex` (**H**, **E**) | — | — |
| Conferido | **E**: o Codex abriu com `resume --last --model … --config … --sandbox … --ask-for-approval …` | **P** | **P** |

Observado (**E**): em um diretório cuja única sessão do Codex não tinha
nenhuma mensagem, `codex resume --last` abriu uma sessão **nova** (um arquivo
novo em `~/.codex/sessions/`). **Não executado**: continuar uma conversa com
mensagens, em nenhum dos três — exigiria enviar prompts com a conta do
usuário.

Claude Code, ao continuar (**D**, code.claude.com/docs/en/cli-reference): o
prompt de sistema gravado na conversa é reutilizado até a próxima compactação,
a menos que se passe `--system-prompt-snapshot off`. Instruções novas de um
perfil podem, portanto, não valer de imediato em uma conversa continuada.

### O que a Fase 8 usa

Retomar **a conversa de uma aba**, pelo identificador que o CLT guardou
([ADR-075](DECISIONS.md#adr-075)):

| | Codex | Claude Code | Antigravity |
|---|---|---|---|
| Linha de comando | `codex resume <id> [opções]` | `claude --resume=<id> [opções]` | — (o CLT não conhece o identificador; usa `agy --continue`, como na Fase 4) |
| De onde vem o identificador | do título pedido pelo CLT; se o título só trouxe o começo, o resto vem do nome do arquivo `rollout-<data>-<id>.jsonl` | o CLT o escolheu ao abrir (`--session-id`) | — |
| Na ajuda | `codex resume [OPTIONS] [SESSION_ID] [PROMPT]`, "Session id (UUID) or session name" (**H**) | `-r, --resume [value]`; `--fork-session`: "When resuming, create a new session ID instead of reusing the original" (**H**) | `--conversation`, `-r`, `--resume` por identificador (**H**) |
| Visto | **E**: uma sessão **sem mensagens** só ganha arquivo quando o Codex termina por conta própria (`Ctrl+C` dentro dele; escreve "To continue this session, run: codex resume …"): aberto pelo CLT por 45 s e encerrado pelo CLT, **nenhum arquivo foi criado**. `codex resume <id>` de uma sessão sem arquivo: "ERROR: No saved session found with ID …", código 1. De uma sessão com arquivo (sem mensagens): abriu com o mesmo identificador no título, seguiu no **mesmo** arquivo (nenhum arquivo novo) e acrescentou a ele um registro `thread_settings_applied` | **E**: com o UUID de uma conversa que não existe, em uma pasta já confiada, o CLI escreveu "No conversation found with session ID: …" e terminou com código 1 | — |
| Não visto | retomar uma conversa **com mensagens** | retomar uma conversa que existe (abriria uma conversa real do usuário, ou exigiria enviar um prompt); `--session-id` seguido de `--resume` com o mesmo UUID | — |

Consequências que o código leva em conta:

- **Claude Code sem transcrito.** O Claude Code só grava o arquivo da
  conversa depois da primeira mensagem ([seção 7](#7-consumo-e-limites)).
  Pedir `--resume` de uma conversa sem arquivo termina em erro, como visto.
  Antes de retomar, o CLT confere se o arquivo `<id>.jsonl` existe na pasta
  de dados do Claude Code; se não existe, abre uma conversa **nova** e diz
  isso no rodapé.
- **Codex sem arquivo de sessão.** Como visto, pedir `resume <id>` de uma
  sessão que o Codex não gravou termina em erro — e é o caso de toda aba
  aberta e fechada pelo CLT sem nenhuma mensagem. Antes de retomar, o CLT
  procura o arquivo `rollout-…-<id>.jsonl` na pasta de dados do Codex; se a
  procura **viu tudo** e não achou, abre uma conversa **nova** e diz isso no
  rodapé. A procura tem um limite de trabalho (o mesmo da Fase 7): se ele
  foi atingido, ou uma pasta não pôde ser lida, não achar **não** é tratado
  como "não existe" — o CLT pede a retomada ao Codex, e é ele quem responde.
  A primeira versão desta fase supunha o contrário do que foi visto (que a
  sessão sem mensagens sempre tinha arquivo): no teste que deu origem a essa
  suposição o Codex tinha sido fechado com `Ctrl+C`, e não pelo CLT.
- **O título some quando o Codex termina.** Ele devolve o título do
  terminal ao sair; o que informou antes (modelo, esforço) continua
  guardado para a aba.
- **Pasta nova, diálogo de confiança.** Em uma pasta que o Claude Code ainda
  não conhece, o diálogo de confiança vem antes de qualquer retomada (**E**;
  recusei o diálogo). O CLT não responde a ele.
- **Bifurcar** (`codex fork`, `--fork-session`) não é usado.

## 5. Modelo e esforço

| | Codex | Claude Code | Antigravity |
|---|---|---|---|
| Escolher o modelo | `-m`, `--model` (**H**) | `--model` — apelido ou nome completo (**H**) | `--model` (**H**) |
| Listar modelos | `codex debug models` (JSON; **H**) | sem comando de listagem (**D**) | `agy models` (**H**) |
| Esforço de raciocínio | sem flag no modo interativo (**H**); `--config model_reasoning_effort="…"` (**E**: o `/status` mostra "reasoning high") | `--effort low\|medium\|high\|xhigh\|max` (**H**); valor desconhecido gera um aviso e é ignorado (**E**) | `--effort none\|low\|medium\|high\|xhigh\|max` (**H**); o rodapé do CLI mostra o valor pedido (**E**) |
| Configuração por execução | `-p`, `--profile` (**H**); `-c`, `--config chave=valor` (**H**, **E**) | `--settings <arquivo ou JSON>` (**H**) | `--settings` — só para a sessão, nunca gravado (**H**) |
| Instruções adicionais | `--config developer_instructions="…"` → mensagem de papel `developer` a mais (**E**, com `codex debug prompt-input`) | `--append-system-prompt <texto>` (**H**, **D**, **P**) | não há opção de prompt de sistema (**H**, **D**); `-i`, `--prompt-interactive <texto>` envia uma primeira mensagem e segue interativo (**H**, **P**) |

Os modelos disponíveis dependem da conta e mudam com frequência. O CLT não
mantém uma lista ([ADR-036](DECISIONS.md#adr-036)): desde a Fase 7, `/model`
e `/effort` mostram a que o próprio CLI fornece
([ADR-066](DECISIONS.md#adr-066)).

### O que a Fase 7 usa

- **`codex debug models`** (**E**, 2026-12-28): JSON
  `{"models":[{"slug", "display_name", "description",
  "default_reasoning_level", "supported_reasoning_levels":[{"effort",
  "description"}], "visibility", "context_window", …}]}`. `visibility` vale
  `list` ou `hide`; os ocultos não são oferecidos. O CLT usa `slug` como o
  nome a passar em `--model` e os níveis de cada modelo para conferir
  `/effort`.
- **`agy models`** (**E**): uma linha por modelo, `identificador<TAB>nome`;
  "Fetching available models..." sai pela saída de erro. Sem níveis de
  esforço por modelo: valem os fixos da ajuda (`--effort`).
- **Claude Code**: não há comando que liste modelos (**H**: nenhum na ajuda).
  O nome é escrito pelo usuário e não é conferido.
- **Trocar o modelo de uma conversa em andamento** é com o comando do
  próprio CLI — o Codex e o Claude Code têm `/model` (**D**, não exercitado
  aqui); o do Antigravity não foi conferido. O CLT não o digita pelo usuário
  ([ADR-067](DECISIONS.md#adr-067)).

### Notas da Fase 4

- **`codex --config`**: a ajuda local (0.180.0) diz "Deprecated. Override a
  legacy configuration key. Prefer a dedicated flag or set the key in
  `config.toml`… Values are parsed as TOML or, if parsing fails, as literal
  strings." A documentação oficial lida em 2026-12-28
  (learn.chatgpt.com/docs/config-file/config-reference e
  learn.chatgpt.com/docs/developer-commands) descreve `-c`/`--config` sem esse aviso. **As duas fontes divergem**; o CLT
  usa a opção porque não há alternativa que não altere o `config.toml` do
  usuário ([ADR-037](DECISIONS.md#adr-037)). Uma chave desconhecida faz o
  Codex sair com erro ("unknown configuration field", **E**).
- **Modelo do Codex**: um nome que a conta não lista não impede a abertura —
  o Codex abre e avisa na própria tela (**E**: "Your ChatGPT model list
  doesn't include `gpt-5.5`", com o modelo pedido no rodapé e no `/status`).
- **Níveis de esforço do Codex**: dependem do modelo. O catálogo embutido na
  versão 0.180.0 (`codex debug models --bundled`, 15 modelos) traz `low`,
  `medium`, `high` e `xhigh` em todos, `max` em 14, `ultra` em 11 e
  `persistent` em 1 (**E**). O CLT não fixa essa lista.
- **Forma `--opção=valor`**: aceita pelo Claude Code e pelo Antigravity
  (**P** — no Claude Code, ver a nota sobre a marca no início: vale o que a
  ajuda diz), inclusive com um valor que começa por `-`. O CLT usa essa forma
  nos dois para que o texto das instruções nunca seja lido como outra opção.
- **Claude Code**: `--permission-mode` com valor desconhecido é recusado com a
  lista dos válidos (**E**).
- **Antigravity**: uma opção inexistente é recusada ("flags provided but not
  defined", **E**). As opções longas são aceitas **com um traço só**:
  `agy -mode=plan --version` e `agy -effort low --version` respondem a versão,
  e `agy -modo=plan --version` é recusado (**P**). A detecção de opções que
  reduzem confirmações trata `-mode=auto` como `--mode=auto`.

## 6. Permissões e aprovação

| | Codex | Claude Code | Antigravity |
|---|---|---|---|
| Política de aprovação | `-a`, `--ask-for-approval`: `on-request`, `never` (**H**) | `--permission-mode`: `acceptEdits`, `auto`, `bypassPermissions`, `manual`, `dontAsk`, `plan` (**H**) | `--mode`: `accept-edits`, `auto`, `plan` (**H**) |
| Isolamento | `-s`, `--sandbox`: `read-only`, `workspace-write`, `danger-full-access` (**H**) | — | `--sandbox` (**H**) |
| Aprovação automática | `--approve-for-me` (**H**) | — | — |
| Desligar todas as confirmações | `--dangerously-bypass-approvals-and-sandbox` (**H**) | `--dangerously-skip-permissions` (**H**) | `--dangerously-skip-permissions` (**H**) |

O que cada valor faz, pela documentação oficial lida em 2026-12-28 (**D** —
não reproduzido; é o texto que o formulário de perfis resume):

| CLI | Valor | Efeito descrito |
|---|---|---|
| Codex | `--ask-for-approval on-request` | pede aprovação para editar fora do diretório de trabalho ou usar a rede |
| Codex | `--ask-for-approval never` | não pede aprovação |
| Codex | `--approve-for-me` | revisão automática das aprovações, com `on-request` e `workspace-write` |
| Claude Code | `manual` | o padrão: pergunta antes de editar, executar comandos ou usar a rede |
| Claude Code | `plan` | planeja; edições por ferramentas esperam aprovação |
| Claude Code | `dontAsk` | **nega** sem perguntar o que não estiver pré-aprovado |
| Claude Code | `acceptEdits` | aprova sozinho edições de arquivos e comandos comuns de arquivo (`mkdir`, `touch`, `rm`, `rmdir`, `mv`, `cp`, `sed`) |
| Claude Code | `auto` | executa sem as perguntas de rotina; um classificador barra o que julga arriscado |
| Claude Code | `bypassPermissions` | desliga a maior parte das perguntas e verificações |
| Antigravity | `plan` | analisa e descreve os passos antes de escrever código (a documentação não diz se as edições ficam bloqueadas) |
| Antigravity | `accept-edits` | aprova sozinho criar e editar arquivos no diretório; comandos de terminal ainda perguntam |
| Antigravity | `auto` | aprova edições e comandos no sandbox; ações irreversíveis ainda perguntam |
| Antigravity | `--sandbox` | contenção pelo sistema operacional, com restrições ao terminal |

Fontes: code.claude.com/docs/en/permission-modes;
learn.chatgpt.com/docs/agent-approvals-security;
antigravity.google/docs/cli/modes.md e antigravity.google/docs/sandbox.md. As
páginas foram lidas por uma ferramenta que extrai o texto, então a redação
acima é um resumo meu, não uma citação.

Executado (**E**): o Codex aberto pelo CLT com `--sandbox read-only
--ask-for-approval on-request` mostra, no `/status`, "Permissions: Read Only
(Ask for approval)"; o Antigravity aberto com `--mode=plan --effort=low`
mostra "plan · … · low" no rodapé.

Regras do CLT, independentes de fase:

- O CLT nunca responde a um pedido de aprovação em nome do usuário. Há um
  teste garantindo isso com o agente simulado.
- As opções que reduzem confirmações nunca são passadas por conta própria; só
  se o usuário as configurar em um perfil, e salvar um perfil assim exige um
  "sim" explícito ([ADR-038](DECISIONS.md#adr-038)). O CLT trata como tais:
  no Codex, `--ask-for-approval never`, `--sandbox danger-full-access`,
  `--approve-for-me`, as chaves `approval_policy`/`sandbox_mode` com esses
  valores e as opções `--dangerously-…`; no Claude Code, os modos
  `acceptEdits`, `auto` e `bypassPermissions`, `--dangerously-skip-permissions`
  e `--allow-dangerously-skip-permissions`; no Antigravity, os modos
  `accept-edits` e `auto` e `--dangerously-skip-permissions`.

Outros caminhos para o mesmo efeito, encontrados na revisão da Fase 4 e também
tratados como redução de confirmações quando escritos nos argumentos de um
perfil:

| CLI | O quê | Origem |
|---|---|---|
| Codex | `--yolo` = `--dangerously-bypass-approvals-and-sandbox`; `--not-so-yolo` = `--approve-for-me`. A ajuda não lista nenhum dos dois | **D** — código-fonte da versão 0.180.0 (`utils/cli/src/shared_options.rs`, atributos `alias`); não executados |
| Codex | chave `approvals_reviewer` com `auto_review` (ou o nome antigo, `guardian_subagent`): um subagente revisa os pedidos de aprovação no lugar do usuário | **D** — código-fonte (`protocol/src/config_types.rs`); não executado |
| Codex | `--dangerously-bypass-hook-trust` | **H** |
| Claude Code | `--allowedTools`, `--allowed-tools <tools...>`: "Comma or space-separated list of tool names to allow" | **H** |
| Claude Code | `--settings <file-or-json>`: o CLT lê o JSON escrito na linha de comando e aponta `permissions.defaultMode` com `acceptEdits`, `auto` ou `bypassPermissions` e uma lista `permissions.allow` não vazia | **H** para a opção; **D** para as chaves (code.claude.com/docs/en/permission-modes) |
| Antigravity | as mesmas opções com um traço só (`-mode=auto`) | **P** |

Não tratados, por não haver o que conferir no texto dos argumentos: o conteúdo
de um **arquivo** passado a `--settings`; o JSON de `--settings` do Antigravity
(a ajuda diz que aceita "a JSON object of settings.json keys", mas as chaves de
permissão não foram pesquisadas); um perfil de configuração do Codex (`-p`).

## 7. Consumo e limites

Levantado na Fase 7 (2026-12-28). O CLT usa o que o próprio CLI escreve no
terminal, grava no disco ou responde a um comando — e não usa hooks nem linha
de status, que exigiriam escrever na configuração do usuário
([ADR-062](DECISIONS.md#adr-062)).

| | Codex | Claude Code | Antigravity |
|---|---|---|---|
| No título do terminal | itens escolhidos por `--config tui.terminal_title=[…]` (**E**) | nada de modelo ou consumo (não observado depois do diálogo de confiança) | idem |
| Arquivo de sessão | `$CODEX_HOME/sessions/ano/mês/dia/rollout-<data>-<id>.jsonl` (**E**: formato lido em arquivos desta máquina) | `$CLAUDE_CONFIG_DIR/projects/<projeto>/<id>.jsonl` (**E**: idem) | `~/.gemini/antigravity-cli/conversations/<id>.db`, SQLite — **esquema não examinado** |
| Achar o arquivo de uma aba | identificador da conversa, lido do título | `--session-id <uuid>` escolhido pelo CLT (**H**; **E**: sem um UUID válido no lugar do valor, o CLI recusa com "Invalid session ID. Must be a valid UUID."; **não visto** o arquivo nascer com esse nome) | — |
| Comando para os limites da conta | não identificado | não há | `agy usage --json` (**E**) |
| Hooks / linha de status | `notify`, hooks (**D**) — não usados | `statusLine` com custo estimado, percentual de contexto e limites (**D**) — não usada | script de status, hooks (**D**) — não usados |

**Codex — o título pedido** ([ADR-063](DECISIONS.md#adr-063)). Itens, na
ordem: `model`, `reasoning`, `thread-id`, `context-used`, `used-tokens`,
`total-input-tokens`, `total-output-tokens`, `five-hour-limit`,
`weekly-limit`, `thread-title`.

- **E** (CLI real, pasta vazia, nenhum prompt): `GPT-6.3 Astra | low |
  01a2be76-daf6-7cd3-8b04-b1322... | Context 0% used | 0 in | 0 out | weekly
  100% left | 01a2be76-daf6-7cd3-8b04-b1322a445aac`. Os itens vêm separados
  por ` | `; o identificador é encurtado para 32 caracteres (29 e `...`); sem
  nome para a conversa, o último item é o identificador inteiro; `used-tokens`
  é omitido enquanto vale zero; o limite de 5 horas não apareceu (a conta
  desta máquina não o tem).
- **D** (código-fonte da 0.180.0, `tui/src/chatwidget/status_surfaces.rs`):
  itens sem valor são omitidos; `reasoning` vale `default` sem nível
  escolhido; os tokens saem como `950`, `12.3K`, `1.02M`; os limites, como
  `<rótulo> N% left`; "usados" é a entrada que não veio do cache mais a
  saída.
- **E — efeito colateral**: qualquer `-c`/`--config` faz o Codex 0.180.0
  abrir em "modo embutido" e mostrar, ao iniciar, "Running without the shared
  background server: a command-line configuration override (-c, --enable, or
  --disable) requires embedded mode." Vale também para os perfis com esforço
  ou instruções ([ADR-037](DECISIONS.md#adr-037)). Nesse modo o arquivo da
  conversa foi gravado normalmente.
- **E — esforço pela linha de comando em desuso**: com
  `--config model_reasoning_effort="…"`, o Codex 0.180.0 mostra também, ao
  iniciar, "-c/--config is deprecated for model_reasoning_effort. Save
  defaults in config.toml." A opção ainda é aplicada (o título trouxe o
  nível pedido). Visto na validação da Fase 7; nas fases anteriores o aviso
  não foi notado.
- **D** (mesmo arquivo do código-fonte): o item `thread-title`, quando há
  conversa, é o nome dela ou, sem nome, o identificador — nunca fica vazio.
  O CLT usa isso para não ler como métrica o último item do título.
- **Não visto**: o título depois de um prompt, com a conversa nomeada, e o
  item de 5 horas.
- O título padrão do Codex (o da [seção 2](#2-o-que-cada-cli-pede-ao-terminal-observado),
  "assunto | pasta") deixa de aparecer nos agentes abertos pelo CLT; o nome
  automático do chat passa a vir do item `thread-title`.

**Codex — o arquivo de sessão** (**E**, estrutura): uma linha JSON por
registro. `{"type":"event_msg","payload":{"type":"token_count","info":{
"total_token_usage":{"input_tokens", "cached_input_tokens",
"cache_write_input_tokens", "output_tokens", "reasoning_output_tokens",
"total_tokens"}, "last_token_usage":{…}, "model_context_window"},
"rate_limits":{"primary":{"used_percent", "window_minutes", "resets_at"},
"secondary":{…}, "credits":{…}, "plan_type"}}}` e
`{"type":"turn_context","payload":{"model", "effort", …}}`. `input_tokens`
já inclui os do cache. O processo do Codex não mantém o arquivo aberto.

**Claude Code — o transcrito** (**E**, estrutura): linhas
`"type":"assistant"` com `message.id`, `message.model`, `message.usage`
(`input_tokens`, `cache_creation_input_tokens`, `cache_read_input_tokens`,
`output_tokens`), `effort` e `isSidechain`. `input_tokens` **não** inclui o
cache. A mesma resposta aparece em até seis linhas, com os mesmos números (em
um transcrito de 2909 linhas de resposta, 1510 respostas, nenhuma diferença).
Mensagens geradas pelo próprio CLI trazem um modelo entre `<` e `>` e não
contam. Não há o tamanho da janela de contexto nem limites. O arquivo só
existe depois da primeira mensagem (**E**: nenhum arquivo depois de abrir e
fechar no diálogo de confiança).

**Antigravity — `agy usage --json`** (**E**): `{"status":"SUCCESS",
"command":{"data":{"groups":[{"name", "description", "buckets":[{"id",
"name", "window", "remaining_fraction", "reset_time"?}]}]}}}`. São cotas da
conta, por grupo de modelos; não há nada por conversa.

O que nenhuma dessas fontes informa fica `N/D` na interface: percentual de
contexto e limites no Claude Code; tudo o que é da conversa no Antigravity;
custo e cobrança nos três. O CLT não estima.

## 8. Teclas reservadas pelos agentes

Lista **D** (documentação), usada para escolher os atalhos do CLT:

- Os três usam `Esc` para interromper a resposta. Este ponto foi confirmado na
  interface do Codex, que exibe "esc to interrupt" enquanto trabalha (**E**).
- Codex: `Ctrl+C`, `Ctrl+D`, `Shift+Tab`, `Alt+←/→`.
- Claude Code: `Esc Esc`, `Ctrl+C/D/R/O/B/T/S/G/L/Z`, `Shift+Tab`, `Alt+P/T/O`.
- Antigravity: não levantado em detalhe.

Nenhum dos três usa `Ctrl+]`, escolhido para voltar ao modo Navegação
([ADR-008](DECISIONS.md#adr-008)).

Ponto de atenção: o Codex trata como colagem os caracteres que chegam com
menos de 8 ms de intervalo e, por 120 ms depois disso, interpreta `Enter` como
quebra de linha. Conferido no código-fonte da versão 0.180
(`codex-rs/tui/src/bottom_pane/paste_burst.rs`: `PASTE_BURST_CHAR_INTERVAL`,
`PASTE_ENTER_SUPPRESS_WINDOW`). Por isso o CLT envia um prompt como colagem
delimitada, espera 150 ms e só então manda o `Enter`, em escrita separada
([ADR-019](DECISIONS.md#adr-019)) — comportamento confirmado com o Codex real
(**E**). Digitação manual pelo painel não é afetada.

## 9. Instruções, memória e contexto

Levantado em 2026-12-29, para a Fase 9. Aqui a marca **D** vale para a
documentação oficial de cada CLI, lida na data e conferida, citação por
citação, contra as cópias baixadas; **nada desta seção foi reproduzido com
um modelo respondendo**, porque isso exigiria enviar prompts.

### Arquivos que cada CLI carrega sozinho

| | Codex CLI | Claude Code | Antigravity CLI |
|---|---|---|---|
| Arquivos de instruções | `AGENTS.md`, da raiz do projeto até o diretório de trabalho (**D**) | `CLAUDE.md`, `CLAUDE.local.md`, `.claude/rules/*.md` (**D**) | `AGENTS.md` ou `GEMINI.md`, `.agents/rules/*.md` (**D**) |
| Limite | "32 KiB by default" (`project_doc_max_bytes`) (**D**) | "target under 200 lines per CLAUDE.md file" — recomendação, não corte (**D**) | "24 KB (`24,000` bytes)" por arquivo; as regras sempre ativas dividem um orçamento de 20 000 tokens (**D**) |
| Como o conteúdo chega ao modelo | Não encontrado na documentação | "CLAUDE.md content is delivered as a user message after the system prompt, not as part of the system prompt itself" (**D**) | Não encontrado |
| Memória própria do CLI | Desligada por padrão (**D**) | Memória automática em `~/.claude/projects/…/memory/` (**D**) | Não encontrada na documentação do CLI |

**O CLT não escreve nenhum desses arquivos**
([ADR-085](DECISIONS.md#adr-085)): eles são do usuário e do projeto, e o que
está neles é lido como instrução.

### Texto a mais por execução

| | Codex CLI | Claude Code | Antigravity CLI |
|---|---|---|---|
| Canal | `--config developer_instructions="…"` (**E** na Fase 4, com `codex debug prompt-input`) | `--append-system-prompt <texto>`: "Add text to the end of the default system prompt" (**H**) | Nenhum: a ajuda e a tabela de opções não têm opção de instruções (**H**, **D**). O mais próximo é `--prompt-interactive`: "Run an initial prompt interactively and continue the session" (**H**) |
| Ressalva | A ajuda da 0.180.0 diz de `-c, --config`: "Deprecated. Override a legacy configuration key." (**H**). O registro de mudanças da 0.175.0: "Deprecated -c and --config and restricted them to legacy configuration keys" (**D**). `developer_instructions` está entre as chaves ainda aceitas — conferido só pela leitura do código-fonte da 0.180.0 e pelo uso na Fase 4. Nenhuma opção dedicada foi encontrada para substituí-la | Ao retomar uma conversa, o Claude Code "builds the system prompt once, on a conversation's first request" (**D**): um texto diferente só vale depois de uma compactação ou em conversa nova | Uma primeira mensagem custa uma resposta do modelo |

É por esses canais que vão as instruções do perfil ([ADR-037](DECISIONS.md#adr-037))
e, desde a Fase 9, o aviso da memória ([ADR-085](DECISIONS.md#adr-085),
[ADR-086](DECISIONS.md#adr-086)).

### Ler arquivos fora do diretório de trabalho

A memória fica em `<projeto>/.clt/memory`. Um chat que trabalha em um
worktree tem outro diretório de trabalho, e ler a memória passa a depender
das permissões do CLI:

| Codex CLI | Claude Code | Antigravity CLI |
|---|---|---|
| Nenhuma frase explícita encontrada. A documentação descreve os modos pelo que pode ser **editado** ("can read files, edit within the workspace") (**D**) | Leituras dispensam aprovação no diretório de trabalho e nos diretórios adicionais; fora deles, o CLI pergunta (**D**) | "Non-workspace files ask" (**D**) |

`--add-dir` existe nos três e **quer dizer três coisas diferentes**: no
Codex, "Additional directories that should be writable alongside the primary
workspace" (**H**) — dá escrita; no Claude Code, "More directories Claude can
access" (**H**); no Antigravity, "Add a directory to the workspace" (**H**),
o que faz o CLI procurar regras nessa pasta (**D**). O CLT não passa essa
opção por conta própria ([ADR-093](DECISIONS.md#adr-093)).

### Comandos nativos de contexto

O que cada CLI oferece dentro da conversa (no CLT, com `//`: `//compact`).
Nenhum foi executado por mim.

| | Codex CLI | Claude Code | Antigravity CLI |
|---|---|---|---|
| Conversa nova | `/clear`: "Clear the terminal and start a fresh chat."; `/new`: "Start a new chat inside the same CLI session." (**D**) | `/clear [name]`: "Start a new conversation with empty context." (**D**) | `/clear` existe na lista de comandos (**D**); a descrição não foi conferida |
| Compactar | `/compact`: "Summarize the visible chat to free tokens." (**D**) | `/compact [instructions]`: "Free up context by summarizing the conversation so far." (**D**) | `/compact`: resume a conversa em um ponto de compactação "to free context" (**D**) |
| Ver o uso | `/status`: "Display session configuration and token usage." (**D**) | `/context [all]`: "Visualize current context usage as a colored grid." (**D**) | `/context`: "Shows how much of the model’s context window the conversation uses." (**D**) |
| O que sobrevive à compactação | Não encontrado | "System prompt and output style: Both still apply"; "Project-root CLAUDE.md and unscoped rules: Reloaded from disk" (**D**) | As regras, habilidades, ferramentas e servidores MCP carregados "remain active as usual" (**D**) |

Consequências para o CLT: o aviso da memória vai pelo prompt de sistema no
Claude Code, que a documentação diz sobreviver à compactação; no Codex e no
Antigravity, **não sei** se o texto entregue na abertura sobrevive. O
`/clear` do CLT não digita o comando nativo: abre outro processo
([ADR-091](DECISIONS.md#adr-091)). `agy conversations compact` não é
compactação de contexto — "deduplicates repeated metadata and reclaims free
database pages offline" (**D**).

### Servidores MCP por execução

| Codex CLI | Claude Code | Antigravity CLI |
|---|---|---|
| Só pela configuração (`config.toml`) ou por chaves `mcp_servers.*` em `--config`, que está em desuso (**D**, leitura do código-fonte) | `--mcp-config <configs...>`: "Load MCP servers from JSON files or strings (space-separated)" (**H**) | Só por arquivos (`~/.gemini/config/mcp_config.json`, `<projeto>/.agents/mcp_config.json`); nenhuma opção por execução (**D**) |

Só o Claude Code tem um caminho por execução que não mexe em arquivos do
usuário. O CLT não registra servidor MCP nenhum
([ADR-087](DECISIONS.md#adr-087)).

### Contagem de tokens

- OpenAI: a regra geral é "1 token is approximately 4 characters" (**D**),
  com a ressalva de que outras línguas têm outras proporções. Há um
  tokenizador público que roda sem rede, o `tiktoken` — usado na calibragem
  de [BENCHMARKS.md](BENCHMARKS.md#benchmark-de-contexto).
- Anthropic: os modelos recentes "use a newer tokenizer that produces
  approximately 30 percent more tokens for the same text than earlier
  models" (**D**). **Não encontrei um tokenizador que rode sem rede** para
  eles; a contagem oficial é uma chamada de API, que o CLT não faz.
- Antigravity: nada encontrado.

O CLT mostra estimativas com "≈" e nunca as apresenta como contagem
([ADR-092](DECISIONS.md#adr-092)).

## 10. Pendências de verificação

Em ordem de importância para as próximas fases:

1. ~~Responder à consulta OSC 7501 e confirmar que Claude Code e Antigravity
   passam a emitir estados.~~ **Feito na Fase 6**: os dois passaram a informar
   ([seção 3](#3-estado-do-agente)).
2. Observar o estado *aguardando aprovação* nos três. **Em parte**: visto no
   diálogo de confiança do Claude Code e do Antigravity. Falta o caso
   principal — o pedido de aprovação de um comando ou edição durante uma
   tarefa, nos três — e `working`/`done` no Claude Code e no Antigravity.
   Depende de o usuário enviar um prompt e aceitar o diálogo de confiança.
3. ~~Confirmar como obter o identificador de sessão do Codex~~ **feito na
   Fase 7**: vem no título pedido pelo CLT ([seção 7](#7-consumo-e-limites)).
   Falta o do Antigravity.
4. Confirmar `claude --session-id` seguido de `--resume` com o mesmo UUID.
   Junto: continuar uma conversa **com mensagens** nos três
   (`codex resume --last`, `claude --continue`, `agy --continue`) — a Fase 4
   conferiu só que as linhas de comando são aceitas — e **retomar pelo
   identificador uma conversa com mensagens** (`codex resume <id>`,
   `claude --resume=<id>`), que é o que a Fase 8 passou a pedir: visto só
   com uma sessão do Codex sem mensagens e com um identificador que o
   Claude Code não conhecia ([seção 4](#4-sessões-e-retomada)). Tudo isso
   depende de o usuário enviar um prompt.
5. Fontes de consumo. **Em parte, na Fase 7**: `agy usage --json`, o
   título e o arquivo de sessão do Codex e o transcrito do Claude Code
   ([seção 7](#7-consumo-e-limites)). Faltam, e dependem de o usuário enviar
   um prompt: ver o título do Codex com números diferentes de zero e com a
   conversa nomeada; ver o transcrito do Claude Code nascer com o
   identificador escolhido pelo CLT. Faltam também: o esquema do banco de
   conversas do Antigravity; a `statusLine` do Claude Code (depende de o
   usuário autorizar o CLT a escrever na configuração dele); o que muda no
   Codex em "modo embutido"; se há outra forma, pela linha de comando, de
   passar o esforço ao Codex interativo, já que a atual está em desuso; e o
   que o Claude Code faz com os arquivos de sessão quando a conversa é
   trocada dentro dele (`/clear`, `/resume`).
6. Exercitar a interface principal de Claude Code e Antigravity dentro do CLT,
   o que exige o usuário aceitar o diálogo de confiança. Inclui confirmar que
   os dois aceitam um prompt enviado como colagem + pausa + Enter.
7. Verificar se os diálogos de **aprovação de comandos** dos três também
   ignoram texto colado sem mudar a tela, como os de confiança.
8. Ver as instruções de um perfil em uso de verdade no Claude Code
   (`--append-system-prompt`) e no Antigravity (`--prompt-interactive`): os
   dois pararam no diálogo de confiança, que recusei. No Codex o texto foi
   conferido até a mensagem montada (`codex debug prompt-input`), não em uma
   resposta do modelo.
9. **Fase 9 — o aviso da memória em uso de verdade.** Conferido só até a
   linha de comando (nos três, com CLIs falsos) e, no Codex, até a mensagem
   montada. Faltam, e dependem de o usuário enviar um prompt: ver um agente
   abrir um arquivo de `.clt/memory` por causa do aviso; ver o que cada CLI
   pergunta ao ler a memória a partir de um worktree; saber se o texto
   entregue na abertura sobrevive à compactação no Codex e no Antigravity; e
   a descrição do `/clear` do Antigravity.
