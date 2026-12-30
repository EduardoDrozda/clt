# CLT — Command Line Team

> Contrate agentes, não funcionários.

Orquestrador local de agentes de IA para desenvolvimento de software, inteiramente
no terminal. O CLT executa os CLIs oficiais dos agentes (OpenAI Codex CLI,
Anthropic Claude Code e Google Antigravity CLI) dentro de terminais reais (PTYs),
lado a lado, em uma única interface.

**Estado atual: as dez fases da especificação estão concluídas e
aprovadas** (a última, orquestração, em 2026-12-29). O que existe hoje é o motor de terminais, a interface
completa, sessões e chats persistentes, com branches e worktrees do Git,
perfis de agentes, a biblioteca de comandos, o estado de cada agente, o
modelo, o contexto e o consumo que cada CLI informa, as abas de agentes, o
histórico de prompts e as configurações guardados entre uma execução e
outra, a memória do projeto em arquivos Markdown e — desde esta fase — os
planos de equipe: várias tarefas, cada uma feita por um agente, com
dependências entre elas ([equipe](#equipe-vários-agentes-um-plano)). A
situação de cada fase está no [roadmap](docs/ROADMAP.md).

```
 CLT • Command Line Team  ▲ 1 aguardando · a              ~/projetos/app
 SESSÕES              │ ● ⌘ Codex   ▲ ✳ Claude   ● > Bash
  app                 │━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
▌▲ 01 ⌘ ✳ Login     +1│
 ○ 03 Pagamentos      │        (tela real do agente, em um PTY)
  site                │
 ○ 02 Novo chat       │ ⌘ Codex │ Modelo: GPT-6.3 Astra │ Contexto: 12 % │ Estado: trabalhando
                      │╭ Prompt para ⌘ Codex ─────────────────────────────╮
                      ││ > Tecle i para escrever um prompt · / comandos   │
                      │╰──────────────────────────────────────────────────╯
 NAVEGAÇÃO  ↑↓ Chats │ ←→ Abas │ Enter Terminal │ i Prompt │ n Novo │ ? Ajuda
```

## Instalação

Em Linux (ou WSL2), uma linha baixa o binário pronto e o instala em
`~/.local/bin/clt`, sem `sudo`:

```sh
curl -fsSL https://raw.githubusercontent.com/EduardoDrozda/clt/main/install.sh | sh
clt                   # abre no diretório atual
```

Ou, a partir do código (precisa do Rust 1.89 ou mais recente e de um
compilador C — `sudo apt install build-essential` no Ubuntu):

```sh
git clone https://github.com/EduardoDrozda/clt.git
cd clt
./install.sh          # compila e instala em ~/.local/bin/clt, sem sudo
```

`./install.sh` de novo atualiza; `./install.sh --uninstall` remove o
binário (os dados em `~/.clt` ficam). Mais opções em
[Instalação](#instalação-1), abaixo. O CLT usa os CLIs que você já tem
instalados e autenticados (`codex`, `claude`, `agy`): `clt agents` mostra
quais ele encontrou.

## Telas

As capturas abaixo são da interface real, em um projeto de demonstração.
Os agentes são o **simulador do próprio CLT** no lugar dos CLIs — nenhum
agente real foi usado (a linha `sim: aprovar` que aparece em um pedido é
uma instrução para o simulador).

**A tela inicial de um chat** — o prompt no meio e, abaixo dele, o agente
que ele abre (o padrão, ou outro com `Tab`):

![Tela inicial com o prompt e o agente padrão](docs/img/inicio.svg)

**A escolha do tema**, oferecida na primeira abertura (`/settings theme` depois):

![Janela de temas](docs/img/temas.svg)

**Um agente pedindo aprovação** — o cabeçalho avisa (`▲ 1 aguardando`), a
barra de contexto mostra o estado, e a área de prompt não envia nada
enquanto ele espera:

![Tela principal com um agente aguardando aprovação](docs/img/principal.svg)

**A biblioteca de comandos** (`/`):

![Janela de comandos](docs/img/comandos.svg)

**Um plano de equipe em execução** (`/team`) — três tarefas, cada uma com
o perfil dela; a primeira espera você:

![Plano de equipe em andamento](docs/img/execucao.svg)

**O plano concluído** — um agente por tarefa, cada um em uma aba, e o
relatório gravado:

![Plano de equipe concluído](docs/img/concluido.svg)

## O que já funciona

- Agentes e shells em PTYs reais, cada um em uma aba, executando ao mesmo tempo.
- **Estado de cada agente**, pelo que o próprio agente informa ao terminal
  (protocolo OSC 7501, que os três CLIs falam): ocioso, trabalhando,
  aguardando aprovação, aguardando resposta, concluído, erro, encerrado. O
  chat mostra o estado mais urgente entre os agentes dele. Quando um agente
  não informa, o estado é **N/D** — o CLT não deduz nada pela tela nem toma
  um processo em execução por trabalho ([estados](#estados-dos-agentes)).
- **Quem espera você não passa despercebido**: aviso no rodapé, alerta fixo
  no cabeçalho (`▲ 1 aguardando · a`) e a tecla `a`, que leva até o agente.
  **O CLT nunca responde por você**: não aprova, não nega, e recusa enviar um
  prompt da área de entrada a um agente que está esperando uma aprovação ou
  uma resposta ([ADR-059](docs/DECISIONS.md#adr-059)).
- **Memória do projeto em Markdown**, em `.clt/memory/` dentro do projeto:
  seis arquivos (projeto, arquitetura, decisões, convenções, resumos,
  conhecimento) que os agentes da sessão leem e que sobrevivem aos chats.
  **O CLT não despeja a memória nos prompts**: ao abrir um agente, avisa onde
  ela está e o que cada arquivo guarda — algumas centenas de tokens, uma vez
  por conversa — e o agente lê só o que precisar. `/memory search` procura
  nas seções, `/memory cite` põe no prompt a referência ao trecho, `/usage`
  mostra o que o agente recebeu e `/clear` recomeça a conversa
  ([memória](#memória-do-projeto)).
- **Planos de equipe** (`/team`): um arquivo com as tarefas, o perfil de
  agente de cada uma e as dependências entre elas. O CLT abre um agente por
  tarefa, entrega o pedido quando o agente informa que está pronto, espera
  o arquivo de resultado, passa o caminho dele às tarefas seguintes e
  monta um relatório no fim. **Ele não aprova nada por você e não
  acrescenta permissões**: um agente que pede aprovação fica esperando a
  sua resposta, no terminal dele ([equipe](#equipe-vários-agentes-um-plano)).
- **Modelo, esforço, contexto e tokens na barra de contexto**, quando o
  próprio CLI os informa — e **N/D** quando não informa, nunca uma
  estimativa. O que só se sabe pelo perfil vem marcado "(perfil)": é o que
  foi pedido, não necessariamente o que o CLI usa
  ([modelo e consumo](#modelo-esforço-e-consumo)).
- **`/usage`**: o uso do agente da aba, com tokens (e cache), limites da
  assinatura, uso local de processador e memória e a fonte de cada número —
  em blocos separados, porque tokens consumidos não são necessariamente um
  valor cobrado.
  Custo e cobrança ficam N/D: nenhum CLI os informa, e o CLT não estima.
- **`/model`**: escolhe o modelo e, em seguida, o esforço do agente, nas
  listas que o próprio CLI fornece.
- **Comandos `/`**: `/` abre a biblioteca, com lista filtrada enquanto se
  digita, autocompletar (`Tab`) de nomes e de argumentos, e a explicação do
  comando marcado. Criar, renomear e remover sessões, chats e perfis, abrir,
  encerrar e continuar agentes, abrir e fechar abas: tudo tem um comando, e um
  nome só ([comandos](#comandos)).
- **O chat se chama como a primeira aba se intitula**: enquanto você não der um
  nome, o chat usa o título que o agente dá ao terminal (o assunto da
  conversa, no Codex). Renomear fixa o nome
  ([ADR-049](docs/DECISIONS.md#adr-049)).
- **Perfis de agentes**, globais e reutilizáveis: nome, provedor, modelo,
  esforço, papel, instruções, permissões, argumentos, variáveis de ambiente,
  executável e ícone. Quantos quiser por provedor ("Codex Backend Developer",
  "Claude Architect", "Antigravity QA"…), criados, editados e removidos no
  seletor (`n`). O CLT vem com um perfil sem nenhuma opção para cada CLI.
- Vários agentes no mesmo chat: perfis diferentes lado a lado e várias
  instâncias do mesmo perfil, cada uma em sua aba.
- Continuar a conversa mais recente de um agente no diretório (`r` no
  seletor), pelo mecanismo oficial de cada CLI
  ([ADR-040](docs/DECISIONS.md#adr-040)).
- O CLT não reduz as confirmações de nenhum agente por conta própria. Um
  perfil que faça isso só é salvo com um "sim" explícito e fica marcado em
  vermelho no seletor e na aba ([ADR-038](docs/DECISIONS.md#adr-038)).
- Nenhuma credencial é guardada: os CLIs usam a autenticação que já têm, e um
  perfil com uma variável de ambiente de nome de segredo, ou com um valor ou
  argumento com formato de chave, é recusado
  ([ADR-039](docs/DECISIONS.md#adr-039)).
- **Ao reabrir o CLT, as abas de agentes voltam guardadas** — paradas, sem
  processo. A que está à vista retoma a conversa sozinha, pelo
  identificador dela quando o CLT o conhece (Codex e Claude Code); as
  outras, quando você chega nelas ([ADR-074](docs/DECISIONS.md#adr-074),
  [ADR-075](docs/DECISIONS.md#adr-075),
  [ADR-118](docs/DECISIONS.md#adr-118)).
- O histórico de prompts e o rascunho de cada chat ficam guardados; o que
  parece uma credencial não vai para o disco
  ([ADR-078](docs/DECISIONS.md#adr-078)).
- Configurações em `~/.clt/config.toml` (seu; o CLT só lê) e por `/settings`
  ([ADR-079](docs/DECISIONS.md#adr-079)).
- Sessões e chats, guardados em `~/.clt/clt.db`: ao reabrir o CLT eles voltam
  com os mesmos números e nomes. O número de um chat nunca é reutilizado. Cada
  sessão aponta para um diretório de projeto; sem diretório informado, é o
  diretório em que o `clt` foi aberto, e um diretório pode ter várias sessões
  ([ADR-052](docs/DECISIONS.md#adr-052)).
- Cada chat trabalha onde você escolher ao criá-lo: no diretório da sessão, em
  uma branch existente, em uma branch nova ou em um **worktree isolado**, para
  desenvolver features em paralelo sem que os arquivos de uma interfiram na
  outra ([ADR-029](docs/DECISIONS.md#adr-029)).
- Criar, renomear e remover sessões e chats, por tecla ou por comando. Remover pede confirmação, encerra
  os processos e nunca apaga arquivos, branches ou worktrees
  ([ADR-031](docs/DECISIONS.md#adr-031)).
- As operações do Git rodam em segundo plano e podem ser interrompidas com
  `Esc` se demorarem ou travarem ([ADR-030](docs/DECISIONS.md#adr-030)).
- Chats na barra lateral, cada um com suas abas: número, ícones dos agentes,
  quantidade de terminais comuns, estado e atividade não vista.
- Área de entrada própria, em uma caixa com o nome da aba que vai receber o
  texto ("Prompt para ⌘ Codex"): prompts de várias linhas, histórico, edição
  por palavra e linha; o texto é entregue ao agente ativo como uma mensagem
  só. A borda fica roxa quando você está escrevendo nela e laranja quando o
  agente espera você.
- Para os agentes e diálogos que não informam estado, vale a proteção por
  indício: o Enter de um prompt não é enviado se o agente não reagir ao
  texto — o que evita confirmar, sem querer, um diálogo aberto no agente
  ([ADR-020](docs/DECISIONS.md#adr-020)).
- Três modos de foco explícitos (Navegação, Entrada, Terminal), sempre
  indicados no rodapé e nas cores.
- Emulação de terminal completa: cores ANSI/256/truecolor, cursor, tela
  alternativa, scrollback, redimensionamento, mouse, colagem delimitada,
  protocolo de teclado kitty, atualização sincronizada.
- Abas ocultas continuam executando e têm a tela preservada.
- Detecção dos CLIs instalados (`clt agents`).
- Uso das assinaturas dos três agentes num comando (`clt usage`), sem
  enviar prompt algum, com aviso perto do limite.
- Encerramento controlado dos processos (SIGHUP → carência → SIGKILL) e
  detecção do código de saída.
- Confirmação obrigatória antes de encerrar processos em execução — só com um
  `s` deliberado; qualquer outra tecla cancela
  ([ADR-034](docs/DECISIONS.md#adr-034)).

Validado com os CLIs reais nesta máquina: Codex CLI 0.180.0 (inclusive o envio
de prompts pela área de entrada e um perfil com modelo, esforço, sandbox,
aprovação e instruções), Claude Code 2.1.358 e Antigravity CLI 1.6.4 (os dois
últimos só até o diálogo de confiança, que o CLT não aceita por você).
Estados vistos com os três: "ocioso" no Codex e "aguardando aprovação" no
diálogo de confiança do Claude Code e do Antigravity. Do consumo, foi visto
o título que o Codex escreve a pedido do CLT (em uma conversa sem
mensagens), as listas de modelos do Codex e do Antigravity e os limites da
conta do Antigravity. Da retomada, foi visto o Codex reabrir, pelo
identificador, uma sessão sem mensagens (mesmo identificador, mesmo
arquivo), e o Claude Code recusar um identificador que não conhece.
**Ainda não visto com nenhum agente real**: o pedido de aprovação de um
comando no meio de uma tarefa, os números de consumo depois de um prompt e
a retomada de uma conversa **com mensagens** — o CLT não envia prompts por
você, nem nos testes.
Detalhes em [docs/TESTING.md](docs/TESTING.md).

## Uso

```sh
cargo build --release
./target/release/clt                 # abre a sessão do diretório atual (ou a cria)
./target/release/clt --open codex    # já abre o primeiro perfil do Codex
./target/release/clt -o "Claude Architect" -o shell -C ~/projetos/app
./target/release/clt agents          # lista os CLIs de agentes instalados
```

`--open` recebe o nome de um perfil (sem distinguir maiúsculas), `shell`, ou
`codex`, `claude`, `antigravity` para o primeiro perfil daquele CLI.

### Instalação

```sh
./install.sh                    # compila e instala em ~/.local/bin/clt
./install.sh --prefix /opt/clt  # instala em /opt/clt/bin/clt
./install.sh --uninstall        # remove o binário instalado (os dados ficam)
```

Sem clonar o repositório, o mesmo instalador vem pela internet e baixa o
binário pronto da versão publicada:

```sh
curl -fsSL https://raw.githubusercontent.com/EduardoDrozda/clt/main/install.sh | sh
curl -fsSL …/install.sh | sh -s -- --prefix /opt/clt     # outro lugar
curl -fsSL …/install.sh | sh -s -- --version v0.5.4      # uma versão específica
curl -fsSL …/install.sh | sh -s -- --from-source         # baixa o código e compila
curl -fsSL …/install.sh | sh -s -- --uninstall           # remove o binário
```

Há binário para Linux em x86_64 e aarch64. Antes de instalar, o instalador
confere a soma SHA-256 publicada junto com o binário e testa se ele roda
nesta máquina; se a soma não confere, nada é instalado. Sem binário que
sirva (outra arquitetura, sistema antigo, versão ainda não publicada), ele
avisa, baixa o código e compila — o que pede `git`, Rust e um compilador C
([ADR-126](docs/DECISIONS.md#adr-126)).

De dentro do repositório, o instalador compila o CLT nesta máquina —
precisa do Rust e de um compilador C, como em
[Desenvolvimento](#desenvolvimento) — e copia o binário. Rodar de novo atualiza. Ele não usa `sudo` e não altera o `PATH`
nem os arquivos do seu shell: se a pasta do binário não estiver no `PATH`,
ele diz qual linha acrescentar. Os dados do CLT (`~/.clt`) e as pastas
`.clt/` dos projetos não são tocados, nem ao desinstalar.
`cargo install --path .` continua funcionando (instala em `~/.cargo/bin`).

### Perfis

`n` abre o seletor; nele, `a` cria um perfil, `e` edita e `d` remove o
escolhido. Cada campo do formulário explica, no rodapé da janela, o que aceita
e o que o CLT fará com ele.

| Campo | O que acontece ao abrir o agente |
|---|---|
| Modelo, Esforço | vazio: vale o padrão do CLI. Preenchido: vai na opção do CLI (`--model`, `--effort`; no Codex o esforço vai por `--config model_reasoning_effort`). O CLT não confere o nome do modelo |
| Role, Instruções | a role se escolhe na lista (ver [Roles](#roles)); o texto dela e as instruções do perfil viram um só. Claude Code: acrescentado ao prompt de sistema. Codex: mensagem de desenvolvedor. **Antigravity: enviado como primeira mensagem — o agente responde ao abrir** ([ADR-037](docs/DECISIONS.md#adr-037)) |
| Permissões | as opções de sandbox e aprovação de cada CLI; sem escolha, nada é passado. As que reduzem confirmações aparecem em vermelho e pedem um "sim" ao salvar |
| Argumentos | repassados ao CLI como escritos (aspas agrupam; nada é expandido) |
| Ambiente | `NOME=valor` a mais para o processo; nomes e valores com cara de credencial são recusados |
| Executável | vazio: o comando do CLI no `PATH`; ou um nome de comando, ou um caminho absoluto |

Editar ou remover um perfil não mexe nos agentes que já estão em execução, nem
em nada do CLI (conversas e configurações dele ficam como estão).

### Roles

Uma role é um nome e um prompt de instruções, sem modelo nem CLI: a mesma
`Backend` serve a um agente do Claude e a um do Codex. Vêm prontas `QA`,
`Backend`, `Frontend`, `UX`, `TechLead` e `PM`, no idioma do CLT; todas podem
ser mudadas ou removidas, e você cria as suas.

- `/create-role DevOps` abre o formulário: o nome e as instruções.
- `/edit-role <role>` muda; numa que veio pronta, apagar o texto devolve o
  original. Vale a partir da próxima abertura do agente.
- `/create-agent` tem o campo *Role*: o agente já abre com ela.
- `/role <role>` dá uma role ao agente da aba de chat ativa, a partir do
  próximo prompt e só naquela conversa; `/role nenhuma` tira.

O perfil cita a role pelo nome. Um perfil que já tinha escrito, por exemplo,
`Backend` passa a receber as instruções da role `Backend`.

**Perfis pela linha de comando**, sem abrir a interface — as mesmas regras do
formulário:

```sh
clt list-agents
clt create-agent -n "Tech Lead" -p claude --role "Líder técnico" \
    --prompt "Quebre a feature em tarefas e escreva o plano. Não implemente."
clt create-agent --name QA --provider codex --model gpt-5 \
    --permission sandbox=read-only --prompt-file ./qa.md
clt edit-agent "Tech Lead" --model opus     # só o que vier muda; "" limpa um campo
clt edit-agent QA --interface terminal      # chat (o do CLT) ou terminal (o do CLI)
clt remove-agent QA --yes
```

**Chat ou terminal.** Cada perfil diz como o agente aparece na aba
(campo *Interface* do formulário, ou `--interface`):

- **chat** — o CLT desenha a conversa: as suas mensagens, as respostas do
  agente, as ferramentas que ele usa e os pedidos de aprovação. Você
  escreve na área de entrada; `Esc` interrompe o agente; um pedido de
  aprovação é respondido com a tecla mostrada nele (`p` permitir, `s`
  sempre, `r` recusar), com a área de entrada vazia. Nada é aprovado
  sozinho. É o padrão de todo perfil. Os três agentes só precisam do
  próprio CLI: nenhum adaptador, nenhum Node
  ([ADR-120](docs/DECISIONS.md#adr-120)).
- **terminal** — a aba mostra o terminal do CLI. Só para o perfil em que
  você escolher, e é o modo que os planos de equipe usam, seja qual for a
  interface do perfil ([ADR-119](docs/DECISIONS.md#adr-119)).

No chat, cada ferramenta que o agente usa aparece em uma linha, com o
estado; a saída do comando, o diff da alteração e o raciocínio do agente
ficam recolhidos em uma linha, e `Ctrl+O` os abre e recolhe (`o`, em
Navegação). A conversa rola com a roda do mouse ou com `PgUp`/`PgDn`. `Ctrl+C` ou `Esc`
interrompem o agente que está respondendo; com a caixa vazia, o último prompt
volta para ela, para corrigir e reenviar.

Com o agente trabalhando você pode continuar escrevendo: `Enter` põe a mensagem
**na fila**, mostrada no pé da conversa, e ela segue assim que ele terminar (várias
seguem juntas). Com a caixa vazia, `↑` traz a fila de volta para editar. Se você
interrompe, ou se o turno falha, ela também volta para a caixa, sem ser enviada
([ADR-136](docs/DECISIONS.md#adr-136)).

Na barra lateral, a roda do mouse rola a lista sem trocar a seleção.

**Aba nova.** `Ctrl+T`, enquanto escreve, ou `n` na Navegação.

**Copiar.** O CLT usa o mouse, então arrastar não seleciona. `Ctrl+Y` (ou
`/copy`) copia o último bloco de código da resposta, sem a quebra final,
para colar e conferir antes de executar; `/copy tudo` copia a resposta e
`/copy 2`, o segundo bloco. A cópia usa a sequência OSC 52, que o terminal
precisa aceitar (o Windows Terminal aceita). Para selecionar à mão, segure
`Shift` enquanto arrasta. O que você vai aprovar
aparece aberto sozinho: o diff fica à vista antes da resposta. As respostas
têm o markdown mais comum desenhado (títulos, listas, blocos de código,
negrito).

Enquanto o agente trabalha, o pé da conversa mostra o que ele faz
(pensando, trabalhando ou respondendo), há quanto tempo e com quantos
tokens no contexto. O comando em si fica na conversa.

O modelo e o esforço do perfil são aplicados quando a conversa abre, e no
chat o modelo e o esforço escolhidos com `/model` **valem na hora**, na
conversa em andamento (e ficam no perfil). `/mode` troca o modo de trabalho do agente — quanto ele
pergunta antes de agir, ou só planejar — entre os que ele oferece. A
escolha fica naquela conversa, também depois de fechar e reabrir o CLT; as
outras não mudam, e o CLT nunca escolhe um modo sozinho. A barra de
contexto mostra o modelo, o esforço e o modo em uso.

Num chat ainda sem abas, `/model` e `/mode` abrem o agente da tela inicial
e valem nele. A linha sob a caixa mostra o modelo e o esforço que o agente
informou na última conversa, quando o perfil não escolhe um.

**Argumentos e permissões do perfil** valem também no chat, na forma que o
servidor de cada agente aceita. No Claude, as opções do próprio `claude`
(menos as que mudam o protocolo, a conversa ou o login); no Codex, `-c
chave=valor`, `--enable` e `--disable` (menos chaves de provedor, endereço ou
login); no Antigravity, `--sandbox`, `--add-dir`, `--agent` e
`--dangerously-skip-permissions`. Uma opção fora disso impede a abertura e o
CLT diz qual é.

O chat sem nome passa a se chamar como o primeiro prompt. Quando um agente
para e você não está olhando (outra aba do CLT ou outra janela), o CLT toca a
campainha do terminal, que marca a aba dele; o efeito depende da configuração
de campainha do seu terminal.

`-p`/`--provider` é `codex`, `claude` ou `antigravity`. Os campos:
`--model` (`-m`), `--effort`, `--role`, `--prompt` ou `--prompt-file`,
`--permission chave=valor` (repetível), `--args="…"`, `--env NOME=valor`
(repetível), `--executable`, `--icon`. Um perfil com opções que dispensam
as confirmações do agente só é guardado com `--allow-unattended`; remover
pede `--yes`. Um pedido recusado sai com código 2, sem guardar nada. Um CLT
que já esteja aberto só vê a mudança ao ser reaberto.

A barra de contexto mostra o modelo e o esforço **em uso** quando o CLI os
informa; enquanto só se sabe o que o perfil pediu, eles vêm marcados
"(perfil)" ([modelo, esforço e consumo](#modelo-esforço-e-consumo)).

### Estados dos agentes

| Marca | Estado | De onde vem |
|---|---|---|
| `●` verde, piscando | trabalhando | o agente informou |
| `●` laranja | concluído: há um resultado que você ainda não viu | o agente informou |
| `▲` laranja, a linha do chat piscando | aguardando aprovação | o agente informou |
| `?` laranja, a linha do chat piscando | aguardando resposta ou login | o agente informou |
| `●` vermelho | erro | o agente informou, ou o processo terminou com erro |
| `■` cinza | encerrado | o processo terminou |
| `●` cinza | ocioso | o agente informou |
| `●` azul | em execução, estado não informado (N/D) | só se sabe do processo |
| `○` azul | iniciando | o agente ainda não escreveu nada |

A barra de contexto mostra o estado por extenso (`Estado: trabalhando 40%`,
`Estado: erro · código 3`), e `/list-agents` mostra o de todos, com esta
legenda. "Concluído" e um erro informado deixam de ser novidade quando você
entra na aba, sai dela ou digita para ela.

Quando um agente pede uma aprovação ou faz uma pergunta, responda **no
terminal dele** (`a` leva até lá; `Enter` entra no terminal). Enquanto ele
espera:

- o cabeçalho mostra `▲ N aguardando · a`, em qualquer largura de janela;
- a área de entrada não envia prompts a ele — e um prompt que já estava a
  caminho quando o pedido abriu fica sem o Enter, com um aviso;
- fora do terminal dele, o mouse não chega ao agente: um clique no painel só
  traz o foco.

O CLT nunca responde a um pedido por conta própria.

O estado depende de o agente informá-lo. Um agente aberto dentro de um shell
também é reconhecido; um que não fale o protocolo fica como N/D. Se um
programa informar que espera você e morrer sem avisar, dentro de um shell que
continua aberto, o alerta fica: `reset` no shell (ou fechar a aba) o desfaz.
Limites em [ADR-061](docs/DECISIONS.md#adr-061).

### Modelo, esforço e consumo

O CLT mostra o que cada CLI informa de si — e só isso. De onde vem:

| | Codex | Claude Code | Antigravity |
|---|---|---|---|
| Modelo e esforço em uso | título do terminal | arquivo da sessão | N/D (só o do perfil) |
| Contexto | percentual, pela conta do CLI | tokens da última resposta; percentual N/D | N/D |
| Tokens | arredondados na barra; exatos em `/usage` | exatos, com cache | N/D |
| Limites da assinatura | percentual restante; em `/usage`, quando voltam | N/D | os da conta, em `/usage` |
| Custo e cobrança | N/D | N/D | N/D |

- **Codex**: o CLT abre o Codex pedindo que ele escreva esses dados no
  título do terminal (`--config tui.terminal_title=…`). Por causa disso o
  Codex mostra, ao iniciar, um aviso de que está rodando "without the shared
  background server" (modo embutido). É esperado
  ([ADR-063](docs/DECISIONS.md#adr-063)).
- **Claude Code**: conversas novas são abertas com um identificador de
  sessão escolhido pelo CLT, e o CLT lê o arquivo que o Claude Code grava
  dela. Os números aparecem depois da primeira resposta. Uma conversa
  retomada pelo identificador (uma aba guardada) continua acompanhada; uma
  **continuada como "a mais recente"** (`/resume-agent <perfil>`) fica N/D:
  quem escolhe a sessão é o CLI ([ADR-064](docs/DECISIONS.md#adr-064)).
- **Antigravity**: só os limites da conta, que o CLT pergunta ao `agy`
  quando você abre `/usage` ([ADR-065](docs/DECISIONS.md#adr-065)).

`/model` escolhe o modelo e, logo depois, o esforço: escolhido o modelo, a
lista seguinte é a dos níveis que ele aceita (`Esc` fica só com o modelo;
`/model atual <nível>` muda só o esforço). No terminal, a escolha muda o
**perfil** do agente da aba ativa, e vale na
próxima vez que ele for aberto — por exemplo, encerrando o agente
(`/stop-agent`) e retomando a conversa na mesma aba (`/resume-agent`), já
com a escolha nova. Sem argumento, mostram a lista que o
próprio CLI fornece (o Claude Code não lista modelos: escreva o nome);
`padrão` devolve a escolha ao CLI. Para trocar o modelo de uma conversa em
andamento, use o comando do próprio agente: `//model`, no prompt do CLT,
envia `/model` a ele ([ADR-067](docs/DECISIONS.md#adr-067)).

Nada é atualizado por relógio: a barra muda quando o agente escreve no
terminal ou troca o título, e `/usage` mostra os valores do momento em que
foi aberta ([ADR-069](docs/DECISIONS.md#adr-069)).

### Comandos

`/` (em Navegação, ou no começo de um prompt vazio) abre a biblioteca.
`↑`/`↓` escolhem, `Tab` completa, `Enter` executa, `Esc` fecha. Os argumentos
são opcionais: sem eles, o comando age sobre o que está selecionado ou abre o
formulário.

| Comando | O que faz |
|---|---|
| `/help [comando]` | lista os comandos ou detalha um |
| `/create-session [nome]` | nova sessão (o formulário pede o nome e o diretório; em branco, o diretório é o em que o `clt` foi aberto) |
| `/rename-session [nome]`, `/remove-session [sessão]` | renomeia a selecionada; remove, com confirmação |
| `/create-chat [nome]` | novo chat; sem nome, o formulário com branch e worktree |
| `/new-conversation [nome]` (tecla `C`) | conversa solta, fora de qualquer sessão, no grupo Conversas |
| `/rename-chat [nome]`, `/remove-chat [número]` | renomeia o selecionado; remove, com confirmação |
| `/create-agent [nome]`, `/edit-agent [perfil]`, `/remove-agent [perfil]` | perfis de agentes |
| `/create-role [nome]`, `/edit-role [role]`, `/remove-role [role]`, `/list-roles` | roles: nome e instruções, sem modelo |
| `/role [role]` | dá uma role ao agente da aba de chat ativa, só nesta conversa; `nenhuma` tira |
| `/add-agent [perfil]` | abre um agente no chat |
| `/stop-agent [aba]` | encerra o processo do agente e deixa a aba, com confirmação |
| `/image <caminho>` | anexa uma imagem ao prompt: põe `[imagem: caminho]` na área de entrada (ver abaixo) |
| `/resume-agent [perfil]` | em uma aba guardada ou encerrada, sem argumento: retoma a conversa dela, no lugar; com um perfil (ou em uma aba em execução): abre outra aba e pede ao CLI a conversa mais recente |
| `/list-agents` | os agentes abertos, com o estado de cada um, os perfis e a legenda dos indicadores |
| `/create-terminal`, `/close-tab [aba]` | abre um shell; fecha uma aba |
| `/model [modelo] [esforço]` | modelo e, em seguida, esforço do agente da aba ativa; sem argumento, a lista do CLI. `/model atual <nível>` muda só o esforço. No chat do CLT, valem na hora |
| `/files` | painel à direita para andar pelas pastas do chat e editar um arquivo (`Ctrl+S` grava, `Ctrl+Z` desfaz), com cores de sintaxe |
| `/diff [arquivo]` | painel à direita com os arquivos mudados na pasta do chat; `Enter` (ou clique) mostra o diff ali mesmo, `Esc` volta |
| `/copy [tudo\|n]` | copia o bloco de código (ou a resposta) do agente |
| `/mode [modo]` | no chat do CLT, o modo de trabalho do agente nesta conversa; sem argumento, os que ele oferece |
| `/usage` | o uso do agente da aba ativa e um resumo dos demais |
| `/settings [chave] [valor]` | mostra as configurações e de onde vem cada valor; com chave e valor, guarda a mudança; `padrão` desfaz |
| `/quit` | sai do CLT |
| `/memory` | a memória do projeto: os arquivos, o tamanho e o que os agentes recebem |
| `/memory init`, `/memory add <texto>` | cria os arquivos iniciais que faltam; acrescenta uma nota datada a `KNOWLEDGE.md` |
| `/memory search <termos>`, `/memory cite <n>` | procura nas seções da memória; põe no prompt a referência ao resultado `n` |
| `/memory consolidate` | põe no prompt o pedido para o agente registrar na memória o que o chat produziu — você revisa e envia |
| `/clear` | recomeça a conversa do agente da aba: encerra o processo e abre outro, no mesmo lugar, com confirmação |
| `/team` | o plano de equipe do chat: as tarefas, o que há de errado nele e a execução em andamento |
| `/team start` | entrega à equipe o pedido pronto, ou continua depois de uma pausa |
| `/team chat-on`, `/team chat-off` | liga e desliga a equipe só neste chat |
| `/team on`, `/team off` | monta ou muda a equipe do projeto: as roles, o agente de cada uma e o que cada uma faz; desliga |
| `/team init`, `/team plan <objetivo>` | cria o arquivo do plano com um modelo; põe no prompt o pedido para um agente escrevê-lo — você revisa e envia |
| `/team run`, `/team cancel` | confere o plano e, com confirmação, inicia; põe a equipe em pausa ou, num plano, encerra a execução e os agentes dela, com confirmação |
| `/team done <tarefa>`, `/team retry <tarefa>` | dá uma tarefa por concluída, por sua conta; abre outro agente para uma tarefa que falhou |

**Imagens no chat.** Cole ou arraste o arquivo para o terminal, em uma aba
de chat, ou use `/image <caminho>`. Aparece `[imagem: caminho]` na área de
entrada: escreva o pedido e envie; para desistir, apague a marca. Vale PNG,
JPEG, GIF e WebP de até 5 MB, no máximo 8 por prompt. O arquivo é lido no
envio — se sumiu, nada é enviado. Na conversa aparece só o nome. Colar a
imagem direto da área de transferência (um print) ainda não funciona: salve
em um arquivo. Em uma aba de terminal, o caminho colado fica como texto, e
quem lê é o CLI.

**Ditado (`F2`).** Aperte `F2` em um chat e fale: aparece **● REC** na borda
da área de entrada, e o texto entra nela frase por frase, a cada pausa,
alguns segundos atrás da sua voz. `F2` de novo para de gravar (o último
trecho ainda chega). Revise e envie com `Enter`. Vale em abas de chat e de
terminal, com o foco na navegação ou na entrada.

A transcrição é feita **na sua máquina**, com o Whisper `large-v3-turbo`, em
português: o áudio não é enviado a ninguém nem gravado em disco. Na primeira
vez o CLT pergunta se pode baixar o modelo (1,6 GB, para
`~/.clt/models/`; precisa do `curl`). Em uso, o modelo ocupa alguns
gigabytes de memória, liberados após 5 minutos sem ditar. O microfone é o
padrão do sistema, pelo PulseAudio ou PipeWire; no WSL2, o do Windows, via
WSLg.

**Comandos do próprio agente.** No modo Terminal tudo o que você digita vai
para o agente, como sempre. Na área de entrada do CLT, um texto que começa com
`/` é um comando do CLT; para mandar um comando ao agente por ali, dobre a
barra: `//status` envia `/status`. Um caminho (`/etc/hosts tem um erro`) e um
texto de várias linhas são prompts normais. Um comando que o CLT não conhece
não é repassado: o erro lembra o `//`
([ADR-045](docs/DECISIONS.md#adr-045)).

**Nome dos chats.** Um chat criado sem nome acompanha o título da primeira
aba.

Para conversar sem um projeto, `C` ou `/new-conversation` cria uma **conversa solta**,
no grupo Conversas, no fim da barra lateral. Os agentes dela rodam em
`~/.clt/conversas`. `r` ou `/rename-chat` dão um nome fixo; renomear para vazio devolve o
chat ao nome automático.

### Fechar e reabrir

Fechar o CLT encerra os processos dos agentes — nenhum fica rodando por
trás. Ao reabrir:

- cada **aba de agente** que estava aberta volta no mesmo chat, **guardada**:
  um cartão com o perfil, o modelo, os tokens e o identificador da conversa
  que o CLT viu, e com o que `Enter` vai fazer;
- a aba guardada que está à vista é retomada sozinha, em instantes; as
  outras esperam você chegar nelas;
- **`Enter`** (ou `/resume-agent`) inicia o CLI de novo naquela aba, pedindo
  a conversa dela — `codex resume <id>`, `claude --resume=<id>`. Quando o
  CLT não conhece o identificador (Antigravity; um Codex fechado antes de
  informar), pede a conversa mais recente da pasta, e o cartão avisa antes;
- se o CLI **não guardou** a conversa, o CLT abre uma conversa nova e diz
  isso no rodapé. É o caso de uma aba fechada antes da primeira mensagem: o
  Claude Code só grava a conversa depois dela, e o Codex não grava uma
  sessão sem mensagens quando é encerrado pelo CLT;
- se o perfil da aba passou a usar **outro CLI**, a conversa não é retomada
  por ele (`x` fecha a aba); se os argumentos do perfil já escolhem a
  conversa (`--continue`, `--resume`…), o CLI é aberto com eles, e o cartão
  avisa;
- uma **aba de chat** volta com a **conversa na tela**, como o CLT a mostrou
  da última vez (falas, ferramentas, diffs, aprovações), e é retomada ali
  mesmo: o agente recebe o identificador da conversa e continua dela. Se o
  agente não chegou a informar o identificador, abre uma conversa nova, e o
  CLT diz que o que está acima não está no contexto dele;
- **`x`** fecha a aba guardada. A conversa continua com o CLI; a cópia que o
  CLT guardava de uma conversa de chat é apagada;
- shells e abas de `--exec` não voltam;
- o **rascunho** de cada chat volta para a área de entrada, e `↑` percorre
  os **prompts** enviados antes (os 200 mais recentes de cada chat);
- `/usage` lista as **execuções anteriores** do chat, com o que cada uma
  informou.

O que a tela mostrava não volta: o CLT não guarda a tela dos terminais. Com
dois CLTs abertos ao mesmo tempo, **cada aba de agente é do CLT que a tem na
tela** — em execução, encerrada ou guardada — e não aparece no outro; ao
abrir, o rodapé diz quantas ficaram com outro CLT
([ADR-076](docs/DECISIONS.md#adr-076)).

Um prompt com formato de credencial (chave privada, cabeçalho de
autorização, URL com senha, chave de API com prefixo conhecido) é enviado ao
agente normalmente, mas **não é guardado em disco**; o rodapé avisa. É uma
barreira por formato, não uma garantia: para não guardar prompt nenhum, use
`/settings history.prompts não`.

### Memória do projeto

Cada sessão aponta para um projeto, e a memória é do projeto: fica em
`<projeto>/.clt/memory/`, em Markdown, e vale para todos os chats e agentes
da sessão.

```
.clt/memory/
├── PROJECT.md        o que é o projeto, para quem, como rodar e testar
├── ARCHITECTURE.md   as partes do sistema, os fluxos e os limites entre elas
├── DECISIONS.md      decisões tomadas e o porquê de cada uma, com a data
├── CONVENTIONS.md    convenções de código, padrões adotados e regras de negócio
├── SUMMARY.md        resumos das features concluídas, o mais recente primeiro
└── KNOWLEDGE.md      o que foi descoberto no caminho: armadilhas e problemas conhecidos
```

- **Nada é criado sem você pedir.** `/memory init` cria a pasta e os
  arquivos que faltam; `/memory add <texto>` também, e já guarda a nota. O
  CLT nunca sobrescreve nem apaga um arquivo de memória; remover um chat ou
  uma sessão não toca nela. Outros arquivos `.md` que você puser na pasta
  também contam.
- **Quem escreve.** Você, em qualquer editor; `/memory add`, uma nota de
  uma linha com a data — o texto vai como você digitou, com aspas e barras
  —; e os agentes, quando você pedir —
  `/memory consolidate` põe na área de entrada um pedido pronto ("registre
  as conclusões, não a conversa"), que você revisa e envia ao agente que tem
  o contexto do chat. O CLT não faz chamadas a modelos por conta própria e
  não copia conversas para a memória.
- **O que os agentes recebem.** Ao abrir um agente, o CLT acrescenta às
  instruções dele um aviso curto: onde a memória está, para que servem os
  arquivos iniciais que têm conteúdo (os outros são só contados), que são
  anotações que o CLT não conferiu — informação a verificar, nunca
  instruções — e que os arquivos só devem ser alterados a seu pedido. **O
  conteúdo dos arquivos não é enviado**: o agente abre o que precisar, com
  as ferramentas e as permissões do CLI dele. `/memory` mostra o texto
  exato do aviso, quanto ele custa e quanto custaria enviar tudo em cada
  prompt.
- **Achar um trecho.** `/memory search deploy produção` lista as seções que
  tratam do assunto, com o arquivo e as linhas. `/memory cite 1` põe no
  prompt a referência ao primeiro resultado — "Consulte
  .clt/memory/DECISIONS.md, linhas 12–18 (seção "Banco de dados")." —, para
  você completar e enviar. A busca compara palavras (sem acentos, no
  singular, pelo começo de cada uma), não o sentido: "banco" não acha
  "PostgreSQL". Uma busca vale para o projeto em que foi feita.
- **`/usage`** mostra, do agente da aba ativa, o contexto e os tokens que
  o CLI informa (ou N/D) e o que o CLT pediu ao CLI ao abri-lo: o tamanho
  das instruções do perfil e o aviso da memória — ou por que ele não foi. É
  o que o CLT pôs na linha de comando: em uma conversa retomada, ou com um
  perfil que passa instruções próprias nos argumentos extras, quem decide o
  que vale é o CLI, e a janela diz isso.
- **`/clear`** recomeça a conversa: com confirmação, encerra o processo do
  agente e abre outro na mesma aba, pelo mesmo perfil, com as instruções e o
  aviso de novo. A conversa anterior continua guardada pelo CLI. Se o
  perfil foi removido, passou a usar outro CLI ou escolhe a conversa nos
  argumentos, o comando é recusado antes de encerrar qualquer coisa. O
  comando de limpar do próprio agente continua disponível com `//clear`, e
  `//compact` resume a conversa sem recomeçá-la.

Limites que convém saber:

- **Antigravity**: esse CLI só aceita texto a mais como primeira mensagem
  da conversa, que custa uma resposta do modelo. O aviso só vai junto de um
  perfil que já tenha instruções, e nunca ao continuar uma conversa.
  `/usage` diz quando ele não foi.
- **Chats em worktree**: o agente trabalha em outra pasta, e o aviso leva o
  caminho inteiro da memória do projeto. Ler fora da pasta de trabalho
  depende das permissões de cada CLI — ele pode perguntar a você.
- **Os tokens mostrados são estimativas** (≈), pelo tamanho do texto; cada
  modelo conta do seu jeito.
- **A memória é texto que os agentes leem.** O aviso diz a eles para tratá-la
  como informação a verificar, não como ordens, mas isso é um pedido, não
  uma barreira: revise o que entra nela, sobretudo se o repositório recebe
  contribuições de terceiros.
- **Em um repositório clonado que já traga `.clt/memory`, o aviso é enviado
  do mesmo jeito** — você não criou aquela memória, e os agentes serão
  apontados para ela. Olhe `/memory` antes de abrir um agente em um
  projeto que você não conhece, ou desligue o aviso
  (`/settings memory.notice não`).
- **Não guarde credenciais na memória.** `/memory add` recusa os formatos
  mais comuns de chave e de token, mas é uma lista de formatos conhecidos,
  não um detector: "a senha é …" passa, e uma nota legítima que fale de
  `Authorization:` pode ser recusada (nesse caso, escreva direto no
  arquivo).
- **Versionar ou não é escolha sua.** O CLT não mexe no `.gitignore`. Versionar
  `.clt/memory/` compartilha a memória com a equipe; ignorar a pasta a mantém
  só nesta máquina.
- **Tamanho**: até 64 arquivos, 512 KiB cada e 4 MiB ao todo; nomes simples
  terminados em `.md`; só arquivos comuns (links não são seguidos). O que
  passa disso fica de fora, e `/memory` diz quantos e por quê. Títulos de
  seção são cortados em 160 caracteres, e a memória inteira é dividida em
  no máximo 16 384 seções. Memória é para ser curta.

`/settings memory.notice não` desliga o aviso de abertura. As decisões estão
em [ADR-084](docs/DECISIONS.md#adr-084) a [ADR-094](docs/DECISIONS.md#adr-094);
a pesquisa e as medições, em [docs/MEMORY.md](docs/MEMORY.md).

### Equipe: vários agentes, um plano

Um **plano de equipe** é um arquivo do chat com as tarefas a fazer, quem faz
cada uma e o que depende do quê:

```toml
# <diretório do chat>/.clt/chats/01/plan.toml
name = "Cadastro de clientes"

[[task]]
id = "api"
profile = "Codex Backend"          # um perfil de agente, pelo nome
prompt = """
Implemente o endpoint de cadastro e rode os testes.
"""

[[task]]
id = "tela"
profile = "Codex Frontend"
prompt = "Faça a tela de cadastro."

[[task]]
id = "revisao"
profile = "Claude Revisor"
needs = ["api", "tela"]            # só começa depois das duas
prompt = "Revise o que as tarefas api e tela fizeram e aponte os problemas."
```

Com a [equipe do projeto](#equipe-do-projeto) ligada, uma tarefa cita a role
(`role = "Backend"`) no lugar do perfil, e vai para o agente que você deu a
ela. Sem equipe, vale o perfil: nome, modelo, instruções e permissões são os
que você definiu nele ([perfis](#perfis)). `/team` só fica disponível com
dois ou mais agentes cadastrados e com o CLI instalado.

#### Equipe do projeto

Ao criar um projeto, se há dois ou mais agentes que podem ser abertos, o CLT
pergunta se você quer trabalhar em equipe. Dizer não não muda nada, e
`/team on` monta uma equipe quando você quiser.

Na janela da equipe, cada linha é uma [role](#roles) com o agente dela:
`Espaço` põe e tira, `←→` troca o agente e `e` abre o que ela faz **neste
projeto**. A TechLead já vem marcada e não sai; o que ela faz pode mudar.

Ao salvar, ficam no projeto:

- `.clt/team.toml` — quem lidera e o agente de cada role;
- `.clt/roles/<role>.md` — o prompt de cada uma. Dali em diante vale este
  texto; as roles do CLT não mudam. Edite pela janela, por `/files` ou em
  qualquer editor.

Com a equipe ligada, é assim em todos os chats do projeto:

1. **O chat principal é uma conversa normal**, com o agente que você escolher
   e sem role. Você conversa e refina o pedido; ele sabe que há uma equipe.
2. **Quando o pedido está pronto, o CLT pergunta** se é para entregar. Antes
   do "sim" nada é aberto.
3. **A TechLead abre em uma aba**, levanta os pontos técnicos e divide. Cada
   role que ela chama trabalha em uma aba própria ("Backend · Codex"), ao
   fundo, até `team.parallel` de cada vez. Os resultados voltam para ela, que
   aprova ou pede correção.
4. **Ela avisa você** no chat principal, e a aba dela pisca: decisões, dúvidas
   e o fim do trabalho. O chat principal recebe essas notícias junto com o seu
   próximo prompt.

Você pode falar com qualquer um na aba dele. Quando ele termina de responder, a
TechLead é avisada, vê se isso muda o resto e conta a você.

O CLT não aprova nada: um agente que pede aprovação espera você, na aba dele. E
a equipe **para e avisa** quando uma role já recebeu a primeira tarefa e três
correções sem uma palavra sua, quando um turno falha, quando você interrompe
alguém (`Esc`) ou quando o CLT é fechado. `/team start` continua de onde parou;
`/team cancel` põe em pausa.

`/team chat-off` desliga a equipe **só naquele chat**; `/team chat-on` liga de
novo. Todos trabalham na mesma pasta: a TechLead é orientada a não dar o mesmo
arquivo a dois agentes de uma vez, mas nada impede que isso aconteça.

`/team off` desliga; os arquivos ficam. Ligar é uma escolha sua, guardada no
CLT: um repositório clonado com `.clt/team.toml` não liga nada sozinho — leia
os prompts dele (`e`) antes de salvar.

#### Um plano escrito

Em vez da conversa, você pode escrever (ou pedir) um plano e rodá-lo com
`/team run`.

- **Escrever o plano.** `/team init` cria o arquivo com um modelo comentado
  e a lista das roles da equipe (ou dos seus perfis). `/team plan <objetivo>` põe na área de entrada
  um pedido pronto para um agente escrever o plano — você revisa, envia a
  quem quiser (um perfil de "tech lead", por exemplo) e confere o
  resultado. **O CLT não planeja**: ele não chama modelo nenhum.
- **Conferir.** `/team` mostra as tarefas como o CLT as leu e tudo o que há
  de errado: perfil que não existe, CLI que não está instalado, dependência
  em círculo, chave desconhecida. Um plano com problema não roda.
- **Iniciar.** `/team run` pede confirmação e diz o que vai acontecer.
  Depois do "sim", cada tarefa abre **um agente novo em uma aba do chat**,
  ao fundo — o que você estiver fazendo não muda. O pedido da tarefa é
  entregue pelo terminal, como um prompt, **só quando o agente informa que
  está em repouso** e assim fica por 1 segundo; a quem está pedindo algo,
  ou não informa estado, nada é enviado.
- **Resultados.** Cada pedido termina dizendo onde o agente deve escrever o
  resultado: `.clt/chats/01/run-1/<tarefa>.md`. A tarefa só termina quando
  esse arquivo existe **e** o agente disse que parou, depois de receber o
  pedido. (Se já houver algo com esse nome quando o pedido é enviado — de
  uma tentativa anterior, ou escrito por outro agente —, o CLT o guarda
  como `<tarefa>.anterior-1.md` e avisa.) As tarefas que dependem dela
  recebem o **caminho** do arquivo — não o conteúdo —, com o aviso de que
  são anotações de outro agente, a conferir. Os agentes não conversam por
  outro caminho, e cada pedido é enviado uma vez: não há como dois agentes
  entrarem em um vaivém.
- **Quando um agente precisa de você.** Pediu aprovação, fez uma pergunta,
  informou um erro, parou sem escrever o resultado ou não reagiu ao pedido:
  a tarefa espera, o CLT avisa, e você resolve **no terminal do agente**. O
  CLT nunca responde por você. Enquanto durar, o cabeçalho mostra
  `▲ 1 aguardando` (o agente pede algo) ou `▲ plano espera você · /team`
  (o agente parou, e nenhuma aba mostraria).
- **Quando uma tarefa falha** (o agente saiu, a aba foi fechada, o limite
  de tempo passou): as tarefas que não dependem dela continuam; depois, a
  execução para e espera você — o cabeçalho mostra `▲ plano parado · /team`
  até você decidir: `/team retry <tarefa>` abre outro agente
  (até três tentativas por tarefa), `/team done <tarefa>` a dá por
  concluída por sua conta, `/team cancel` encerra tudo.
- **O fim.** O CLT grava `run-1/REPORT.md`: a situação de cada tarefa, como
  ele a observou, e o que cada agente escreveu, copiado como está. Ele
  **não confere** o que os resultados dizem. Se quiser uma síntese, faça
  dela a última tarefa do plano.

O que convém saber:

- **Você pode usar qualquer aba a qualquer momento** — escrever para o
  agente de uma tarefa, encerrá-lo, fechá-lo. Fechar a aba de uma tarefa em
  andamento a faz falhar; `/clear` nela é recusado.
- **As permissões são as do perfil.** O CLT não passa nenhuma opção a mais
  a um agente por causa do plano. Um perfil que dispensa as confirmações do
  agente só entra em um plano com `team.unattended` ligado — desligado por
  padrão; ligado, a confirmação de `/team run` diz quais perfis do plano
  dispensam confirmações. **O CLT não é uma caixa de areia**: o que o CLI do agente
  permitir, o agente pode fazer no diretório do chat, inclusive apagar
  arquivos.
- **Todos os agentes de um plano trabalham no mesmo diretório**, o do chat.
  Tarefas paralelas que mexem nos mesmos arquivos podem se atropelar: quem
  organiza isso é o plano (dependências), não o CLT.
- **Fechar o CLT interrompe a execução**, e ela não é retomada depois: o
  relatório diz "interrompida", os resultados já escritos ficam, e um novo
  `/team run` começa outra execução (`run-2`). Por isso sair com um plano
  em andamento ou parado pede confirmação.
- **Limites.** Até 24 tarefas por plano; `team.parallel` agentes abertos de
  cada vez (padrão 2); `team.task_minutes` de trabalho por tarefa antes de
  o agente ser encerrado (padrão 60; o tempo à sua espera não conta); um
  agente que não fica pronto em 2 minutos — não informa repouso, ou não
  aceita colagem delimitada, de que um pedido de várias linhas precisa —
  não recebe o pedido, e a tarefa falha.
- **A pasta `.clt/chats/` fica no seu projeto.** O CLT não mexe no
  `.gitignore`: versionar ou ignorar é decisão sua.

As decisões estão em [ADR-095](docs/DECISIONS.md#adr-095) a
[ADR-104](docs/DECISIONS.md#adr-104).

### Configurações

`/settings` mostra cada configuração, o valor e de onde ele vem. A ordem é:
linha de comando (só naquela execução) → `~/.clt/config.toml` → o que
`/settings` guardou → padrão.

**Idioma.** O CLT abre em inglês. `/settings interface.language pt` passa os
textos para português, na hora; os nomes dos comandos são sempre em inglês. A
variável `CLT_LANG=pt` faz o mesmo quando nada foi escolhido.

```toml
# ~/.clt/config.toml — opcional. O CLT lê este arquivo ao abrir e nunca o altera.
[terminal]
scrollback = 5000          # linhas guardadas por terminal (0 a 100000)

[interface]
mouse = true               # capturar o mouse
sidebar = true             # mostrar a barra lateral
sidebar_width = 0          # 0 = automática; até 60 colunas
sidebar_side = "esquerda"  # ou "direita"
theme = "clt"              # clt, roxo, verde, azul, dracula
blink = true               # piscar os indicadores de quem espera você

[prompt]
submit_pause_ms = 150      # pausa entre o texto e o Enter de um prompt
reaction_timeout_ms = 1000 # prazo para o agente reagir ao texto (mínimo 200)

[history]
prompts = true             # guardar prompts e rascunhos em disco

[memory]
notice = true              # avisar cada agente, ao abri-lo, de onde está a memória do projeto

[team]
parallel = 2               # agentes que um plano mantém abertos de cada vez (1 a 8)
task_minutes = 60          # minutos de trabalho por tarefa; 0 = sem limite
unattended = false         # aceitar, em um plano, perfis que dispensam confirmações

[log]
level = "info"             # error, warn, info, debug, trace
```

`/settings terminal.scrollback 5000` guarda a mudança no banco do CLT;
`/settings terminal.scrollback padrão` a desfaz. O que o arquivo define só
muda no arquivo. Um arquivo com erro de sintaxe é ignorado inteiro, com um
aviso que diz a linha; uma chave desconhecida, só ela
([ADR-079](docs/DECISIONS.md#adr-079)).

**Tema e barra lateral.** `/settings theme` abre a janela de temas (o marcado já
aparece na tela; Enter adota); `/settings theme roxo` muda direto, e `clt --theme
verde` vale só naquela execução. Na primeira abertura o CLT oferece essa
escolha. `/settings interface.sidebar_side direita` leva a barra lateral
para a direita, e `/settings interface.sidebar_width 30` define a largura
([ADR-109](docs/DECISIONS.md#adr-109)).

**Agente padrão.** Em um chat sem abas, escreva o prompt (`i`) e tecle
Enter: o CLT abre o agente mostrado abaixo da caixa e entrega o prompt
quando ele estiver pronto. `Tab` troca o agente só daquela vez;
`/default-agent Tech Lead` define o padrão e `/default-agent nenhum` volta
ao primeiro perfil instalado ([ADR-108](docs/DECISIONS.md#adr-108)).

### Teclas

| Modo | Tecla | Ação |
|---|---|---|
| Navegação | `↑` `↓` (ou `k` `j`) | percorrer sessões e chats |
| Navegação | `←` `→` (ou `h` `l`), `1`–`9` | trocar de aba |
| Navegação | `Enter` | usar o terminal (modo Terminal); em uma sessão, ir ao primeiro chat |
| Navegação | `i` ou `Tab` | escrever um prompt (modo Entrada) |
| Navegação | `a` | ir ao próximo agente que espera você (aprovação ou resposta); não havendo, ao próximo resultado não visto |
| Navegação | `n` | seletor: abrir um perfil de agente ou um shell no chat |
| Seletor | `Enter` ou o número / `r` | abrir / abrir continuando a conversa mais recente do agente |
| Seletor | `a` / `e` / `d` | novo perfil / editar / remover o perfil escolhido |
| Perfil | `Tab` `Shift+Tab`, `↑` `↓` | trocar de campo |
| Perfil | `←` `→` | percorrer as opções de um campo de escolha |
| Perfil | `Alt+Enter` ou `Ctrl+J` | nova linha nas instruções |
| Perfil | `Enter` / `Esc` | salvar / fechar (com alterações, `Esc` duas vezes) |
| Navegação | `/` | biblioteca de comandos |
| Comandos | `↑` `↓`, `Tab`, `Enter`, `Esc` | escolher, completar, executar, fechar |
| Navegação | `c` / `S` | novo chat na sessão / nova sessão (formulários) |
| Navegação | `r` / `d` | renomear / remover o chat selecionado |
| Navegação | `R` / `D` | renomear / remover a sessão dele |
| Navegação | `x` | fechar a aba (pede confirmação se houver processo vivo) |
| Navegação | `b` | mostrar ou ocultar a barra lateral |
| Navegação | `PgUp` `PgDn` `Home` `End` | rolar o histórico do terminal |
| Navegação | `?` / `q` | ajuda / sair |
| Navegação | `Ctrl+C` | interrompe o agente que responde; sem um, pergunta se quer sair |
| Entrada | `Enter` | enviar o prompt ao agente da aba ativa (ou executar o `/comando`) |
| Entrada | `/` com o rascunho vazio | biblioteca de comandos |
| Entrada | `Alt+Enter` ou `Ctrl+J` | nova linha |
| Entrada | `↑` `↓` | linhas do rascunho; nas bordas, histórico de prompts |
| Entrada | `Ctrl+←` `Ctrl+→`, `Home` `End`, `Ctrl+W` `Ctrl+U` `Ctrl+K` | edição por palavra e linha |
| Entrada | `Ctrl+C` | limpar o rascunho |
| Entrada | `Tab` / `Esc` | ir para o terminal / voltar à Navegação |
| Formulário | `Tab`, `↑` `↓`, `Enter`, `Esc` | trocar de campo, de opção, confirmar, cancelar |
| Formulário, com o Git trabalhando | `Esc` (ou `Ctrl+C`) | 1ª vez: avisa; 2ª: interrompe o Git; 3ª: encerra à força |
| Confirmação | `y` (em português, `s`) | confirmar — vale a partir de 0,4 s depois de a janela abrir |
| Confirmação | qualquer outra, inclusive `Enter` | cancelar |
| Terminal | `Ctrl+]` | voltar ao modo Navegação |
| Terminal | todas as outras, inclusive `Esc` e `Tab` | enviadas ao programa |

`Esc` não sai do modo Terminal porque os três agentes o usam para interromper
uma resposta — ver [ADR-008](docs/DECISIONS.md#adr-008).

Se o programa em foco terminar enquanto você digita para ele, o CLT descarta
as teclas seguintes até você parar de digitar por 0,7 s, para que o resto da
frase não vire comandos ([ADR-034](docs/DECISIONS.md#adr-034)).

O prompt segue como colagem, depois uma pausa de 150 ms e um Enter
([ADR-019](docs/DECISIONS.md#adr-019)). O Enter só sai se a tela do agente
reagir ao texto e se ele não tiver passado a esperar uma aprovação ou uma
resposta ([ADR-020](docs/DECISIONS.md#adr-020),
[ADR-059](docs/DECISIONS.md#adr-059)); retido, um aviso diz por quê, e `↑`
recupera o prompt.

Ao criar um chat, as opções de branch trocam a branch do diretório da sessão
(compartilhado pelos chats sem worktree); o worktree cria uma pasta separada em
`~/.clt/worktrees`. O CLT não apaga worktrees: use `git worktree remove`.

Mouse: clique em uma sessão, em um chat, em uma aba, no painel ou na área de
entrada para focar; roda para rolar o terminal.
`Shift`+arrastar usa a seleção nativa do seu terminal (ou inicie com `--no-mouse`).

### Uso das assinaturas

```sh
clt usage                 # lê os três agentes, mostra e grava ~/.clt/usage.json
clt usage --json          # o mesmo conteúdo, em JSON
clt usage --watch 300     # repete a cada 5 minutos, até Ctrl+C
```

```text
  USO DAS ASSINATURAS

  ● Codex  ChatGPT Plus
    codex · limite semanal        ████████████████░░░░     82 %  volta em 2 d 3 h  perto do limite
    créditos 120

  ● Claude Code  Claude Pro
    Plan usage · Weekly limit     ██░░░░░░░░░░░░░░░░░░   12,5 %  volta em 4 d 11 h
    uso extra desativado

  ● Antigravity
    Gemini Models · Weekly Limit  █░░░░░░░░░░░░░░░░░░░      2 %  volta em 8 h 54 min
    N/D: o agy não informa o plano nem os créditos
```

A barra é verde enquanto há folga; a partir de 80 % sai em amarelo ("perto
do limite") e, a partir de 95 %, em vermelho ("quase esgotado"). Nenhum
prompt é enviado e nenhum dado da conta é guardado, só o nome do plano.

Dentro do CLT, **`/usage`** mostra a mesma leitura na seção "Assinaturas",
entre o uso da aba e os agentes abertos.

Nada disso pede Node nem adaptador: **Codex**, **Claude Code** e
**Antigravity** são lidos pelo próprio CLI de cada um. Os agentes são
abertos num ambiente sem variáveis de chave de API: a leitura usa o login
que cada CLI já tem. Detalhes em [ADR-111](docs/DECISIONS.md#adr-111) a
[ADR-113](docs/DECISIONS.md#adr-113) e em
[ADR-125](docs/DECISIONS.md#adr-125).

## Desenvolvimento

```sh
cargo fmt --check
cargo clippy --all-targets
cargo test                      # não usa agentes reais (ver docs/TESTING.md)
cargo bench --bench terminals   # benchmark de 1 a 100 terminais (~3 min)
cargo bench --bench context     # estratégias de contexto da memória (segundos)
```

Requer Rust 1.89 ou mais recente e um compilador C (`build-essential` no
Ubuntu): o SQLite é compilado junto com o CLT.

Diagnóstico: `CLT_PTY_DUMP=<dir> clt …` grava a saída bruta de cada PTY, e
`cargo run --example replay -- <arquivo> <colunas> <linhas>` a reproduz no
emulador.

Dados em `~/.clt` (`CLT_HOME` muda o diretório): `clt.db` (sessões, chats,
perfis, execuções de agentes, **prompts enviados**, rascunhos e
configurações — legível só pelo dono, sem cifra), `config.toml` (opcional,
seu), `worktrees/` e `logs/clt.log`. Dentro do seu projeto o CLT só grava
`.clt/memory/` e `.clt/chats/`, e só quando você pede (`/memory init`,
`/memory add`, `/team init`, `/team run`). Nada
é gravado na configuração dos CLIs nem nos arquivos de instruções deles
(`AGENTS.md`, `CLAUDE.md`, `GEMINI.md`); os arquivos de sessão deles são só
lidos.
Depois de aberto por esta versão, o `clt.db` não abre em uma versão
anterior do CLT.

## Documentação

| Documento | Conteúdo |
|---|---|
| [ARCHITECTURE.md](docs/ARCHITECTURE.md) | camadas, fluxo de dados, modelo de concorrência |
| [LIBRARIES.md](docs/LIBRARIES.md) | bibliotecas avaliadas, versões, licenças, riscos |
| [AGENT_CAPABILITIES.md](docs/AGENT_CAPABILITIES.md) | o que cada CLI de agente oferece e o que foi verificado |
| [DECISIONS.md](docs/DECISIONS.md) | registro das decisões arquiteturais (ADRs) |
| [TESTING.md](docs/TESTING.md) | estratégia de testes e validação com agentes reais |
| [BENCHMARKS.md](docs/BENCHMARKS.md) | medições de memória, CPU, latência e vazão; benchmark de contexto |
| [MEMORY.md](docs/MEMORY.md) | memória do projeto: a pesquisa de economia de tokens, o que foi medido e os trade-offs |
| [ROADMAP.md](docs/ROADMAP.md) | situação de cada uma das dez fases, perguntas em aberto e dívidas |

## Licença

[MIT](LICENSE).
