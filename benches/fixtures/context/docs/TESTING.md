# Estratégia de testes

## Princípios

1. **Nenhum teste automático usa agentes reais.** Seriam lentos, dependeriam de
   rede e login e consumiriam cota. Os testes usam um agente simulado
   determinístico, embutido no binário (`clt sim`).
2. **Processos e PTYs são reais.** O que se quer validar é justamente o
   comportamento do sistema operacional: sinais, grupos de processos, eco do
   terminal, redimensionamento. Nada disso é substituído por dublês.
3. **O risco maior recebe mais testes.** O motor de terminais concentra a
   maior parte da cobertura.
4. **Agentes reais são validados à mão**, com roteiro e resultado registrados
   neste documento.
5. **O Git é real, em repositórios descartáveis.** Os testes que trocam de
   branch ou criam worktrees usam um repositório temporário próprio
   (`git_repo()` em `tests/common`). As pastas temporárias dos testes ficam
   dentro do repositório do CLT; um teste que rodasse `git` em uma pasta
   comum alteraria o repositório do próprio projeto.
6. **Nenhum teste toca em `~/.clt`.** O banco é em memória ou fica em uma
   pasta temporária (`CLT_HOME`).
7. **Nenhum teste encontra um CLI de agente pelo `PATH`.** Os perfis padrão
   ("Codex", "Claude", "Antigravity") procuram `codex`, `claude` e `agy` no
   `PATH`, e na máquina de quem desenvolve eles existem. Por isso a aplicação
   em teste recebe um caminho de busca vazio (`Setup::agent_path`,
   `no_agents_path()`), e o `clt` dos testes de ponta a ponta recebe
   `PATH=/usr/bin:/bin` (um teste confere que esse caminho não alcança nenhum
   dos três). Um perfil de teste só executa o que o teste indicar por caminho:
   o `FakeCli` de `tests/common`, um script que grava os argumentos, o
   ambiente e o diretório recebidos e passa a vez ao simulador.
8. **Nenhum teste lê as pastas de dados dos CLIs** (`~/.codex`, `~/.claude`).
   Desde a Fase 7 o CLT lê arquivos de sessão dessas pastas; em teste, a
   pasta é sempre temporária: a aplicação recebe `Setup::agent_home`, e o
   `clt` dos testes de ponta a ponta recebe `CODEX_HOME` e
   `CLAUDE_CONFIG_DIR` apontando para a pasta do teste. Os arquivos de
   sessão usados são escritos pelo próprio teste, no formato conferido em
   [AGENT_CAPABILITIES.md](AGENT_CAPABILITIES.md) — com números inventados
   para o teste, nunca copiados de uma conta.
9. **Nenhum teste pergunta nada a um CLI real.** As perguntas da Fase 7
   (`codex debug models`, `agy models`, `agy usage --json`) são respondidas
   por um CLI falso (`FakeCli::answering`), que devolve um texto fixo para
   cada linha de comando e registra o que lhe foi perguntado.

## Como executar

```sh
cargo fmt --check
cargo clippy --all-targets      # sem avisos
cargo test                      # 618 testes, ~12 s depois de compilado
cargo test --test engine        # só uma suíte
```

Resultado em 2026-12-28, ao fim da Fase 8: 618 testes, todos passando. No
código final, a bateria completa foi executada 10 vezes seguidas sem falha
(6 180 aprovações), e as cinco baterias sob carga — oito cópias de cada em
paralelo — não falharam: 160 execuções da de aplicação e 80 de cada uma das
outras quatro (480 ao todo). `cargo clippy --all-targets` sem avisos; `cargo fmt --check`
limpo; o compilador recusa `unsafe` (`#![forbid(unsafe_code)]`).
(Ao fim da Fase 1 eram 111 testes; da Fase 2, 179; da Fase 3, 250; da Fase 4,
320; da Fase 5, 399; da Fase 6, 472; da Fase 7, 543.)

Da Fase 8, além da bateria comum:

- **Oito testes conferidos contra o código sem a correção.** Cada correção
  da revisão foi desfeita, uma por vez, e o teste dela falhou; refeita,
  passou: a trava de escrita ao registrar uma aba; o dono que vale enquanto
  a aba está na tela (no banco e na aplicação); o que o CLI informou mantido
  depois de o título sumir; o rascunho gravado só por quem o mudou e apagado
  ao ser enviado; a sessão do Codex que não foi gravada; o perfil que mudou
  de CLI; o perfil que escolhe a conversa.
- **A repetição sob carga não achou nada nesta fase** (na Fase 7 tinha
  achado quatro defeitos dos testes).

O que a repetição encontrou na Fase 7, além da bateria comum:

- **As cinco baterias inteiras sob carga** (oito cópias de cada em paralelo).
  A de aplicação falhou em 1 a 6 de cada 96 a 160 execuções, em quatro
  testes; as outras quatro não falharam. **As quatro falhas eram defeitos
  dos testes, nenhuma do CLT** (ver a tabela de defeitos):
  - o CLI falso numerava as chamadas com `mkdir`, e o `mkdir` desta máquina
    (uutils coreutils 0.10) não é atômico: duas chamadas simultâneas ficavam
    com o mesmo número. Achado pelas pastas temporárias que os testes deixam
    e por um diagnóstico temporário no teste; reproduzido fora dos testes
    (as duas chamadas "deram certo" em 4 de 400 disputas); trocado pela
    criação exclusiva do próprio shell (0 em 2000 disputas);
  - a espera por um estado olhava o terminal, e não o que a aplicação já
    tinha registrado;
  - um teste de prompt esperava um aviso que outro aviso substitui quando o
    agente é mais rápido que o teste;
  - um teste novo desta fase contava com quantas leituras de um arquivo
    cabem entre dois passos.

  Corrigidos, 0 falhas em 200 execuções da bateria de aplicação e 0 em 80 de
  cada uma das outras quatro, sob a mesma carga.
- **Os testes da revisão conferidos contra o código sem a correção.** Com as
  correções da conversa trocada dentro do Codex, do arquivo de sessão longo
  e da opção marcada na lista desfeitas, os três testes de aplicação e os
  dois de unidade correspondentes falham; refeitas, passam.

As dez execuções seguidas da Fase 7 são de depois de todas essas mudanças.

Um teste que passa dez vezes seguidas pode falhar uma em algumas centenas com
a máquina ocupada; por isso a repetição sob carga entrou no roteiro de
fechamento de cada fase.

**As pastas temporárias dos testes não são apagadas.** Ficam em
`target/tmp`, e é por elas que se examina uma falha depois (foi assim que o
defeito do `mkdir` apareceu). Cada execução da bateria deixa algumas
centenas; as repetições desta fase deixaram 16 GB. `cargo clean`, ou apagar
`target/tmp`, as remove.

## Níveis

| Nível | Onde | Testes | O que cobre |
|---|---|---:|---|
| Unidade | `src/**` (`#[cfg(test)]`) | 348 | banco (esquema 5, execuções, dono das abas, prompts, rascunhos, configurações); leitura do `config.toml` e precedência das configurações; registro, leitura e autocompletar de comandos; nome de chat a partir do título; adaptadores e perfis de agentes; domínio de sessões e chats; banco de dados; Git; formulários; editor de prompts e histórico; codificação de teclas, mouse e colagem; emulador; thread escritora; paleta; layout; pintura; detecção de agentes |
| Motor | `tests/engine.rs` | 42 | PTY + processo real + emulador, sem interface |
| Aplicação | `tests/app.rs` | 129 | fechar e reabrir (abas guardadas, retomada, dois CLTs, rascunhos, histórico, configurações); regras de comandos, nomes automáticos, perfis, sessões, chats, abas, modos, prompts e confirmações, com terminais, banco e Git reais |
| Renderização | `tests/view.rs` | 61 | desenho em um terminal de teste, sem TTY |
| Ponta a ponta | `tests/e2e.rs` | 38 | o binário `clt` real dentro de um PTY |

### Unidade (348)

Da Fase 8 (48 testes):

- **Banco** (`storage/mod.rs`, 36 testes ao todo; 15 desta fase):
  - a migração do esquema 4 para o 5 parte de um banco da versão anterior,
    mantém os dados e ganha as tabelas novas; um banco mais novo que o
    programa é recusado;
  - uma execução é registrada, atualizada, encerrada e fechada; como ela
    terminou volta como foi gravado — inclusive o **fim não registrado**,
    que não vira duração; contagens de tokens não informadas ficam vazias;
  - as abas voltam na ordem, com a ativa; o histórico de um chat são as
    execuções **terminadas**, e o limite vale depois do filtro;
  - **uma aba é do CLT que a tem na tela**
    (`a_tab_belongs_to_the_clt_that_has_it_on_screen`): em execução ou
    encerrada na tela de outro CLT vivo, fica com ele; de ninguém, ou de um
    CLT que não existe mais, passa a ser de quem abre; a interrompida não
    ganha hora de término; um terceiro CLT não fica com nada; quem sai solta
    o que tinha;
  - **retomar troca a aba ou não muda nada**
    (`a_resumed_conversation_replaces_its_tab_or_nothing_changes`): se a
    execução nova não pôde ser gravada, a anterior continua guardada;
  - **registrar uma aba espera outro CLT que está gravando**
    (`recording_an_execution_waits_for_another_clt_that_is_writing`): outra
    conexão segura a trava de escrita por 250 ms e confirma; a gravação
    espera e dá certo. Com a transação comum de antes, falhava;
  - o histórico de prompts guarda os mais recentes de cada chat, em ordem, e
    o primeiro que **não é uma linha de comando**; só com comandos, não há
    prompt inicial, e o histórico continua sendo aparado;
  - rascunhos por chat; configurações por chave; a saída do CLT grava tudo
    de uma vez, não toca no rascunho de um chat que não está no estado de
    saída e solta as abas guardadas de quem sai;
  - **uma célula ilegível não esconde o resto**
    (`a_cell_that_cannot_be_read_does_not_hide_the_rest`): um valor de outro
    tipo na aba ativa, no rascunho ou em uma configuração tira de cena só a
    linha dele; uma execução que esta versão não entende é deixada de lado,
    não apagada — também por quem toma as abas ao abrir;
  - execuções e prompts somem com o chat e com a sessão.
- **Configurações** (`config/settings.rs`, 12 testes): os padrões são os
  valores que o CLT sempre teve; o arquivo é lido por tabela e chave; chave
  desconhecida e valor errado saem um a um; um arquivo com erro de sintaxe é
  ignorado inteiro e diz a linha; um arquivo que não pode ser lido é
  relatado; o arquivo vale sobre o que foi guardado, e a linha de comando,
  sobre os dois — e só no que ela recebeu; um valor guardado que esta versão
  não entende é deixado como está; os valores são mostrados em palavras e
  guardados em uma forma que volta igual.
- **Execuções** (`agents/instance.rs`, `agents/profile.rs`): o dono
  sobrevive à forma guardada; os fins são ditos em palavras; os modos de
  abertura têm nomes estáveis; só um identificador inteiro retoma; o que é
  guardado de uma instância é só o que o CLI informou (o que o perfil pediu
  não entra); uma aba guardada conhece a conversa e não acompanha nada.
- **Adaptadores** (`agents/mod.rs`): `codex resume <id>` e
  `claude --resume=<id>`; o que não tem a forma de um identificador nunca
  chega à linha de comando; um perfil que já escolhe a conversa fica com a
  escolha — e o adaptador **responde** que ele escolhe
  (`picks_conversation`), só no Claude Code; uma conversa retomada é
  acompanhada pelo identificador com que foi retomada.
- **Arquivos dos CLIs**: o identificador inteiro de uma sessão do Codex vem
  do nome do arquivo; **a sessão "não foi gravada" só quando a procura viu
  tudo** (`a_session_was_not_written_only_when_every_file_was_looked_at`):
  achada, existe; não achada em uma procura completa, não existe; com uma
  pasta ilegível, sem resposta; o transcrito do Claude Code existe só quando
  foi escrito.
- **Aplicação, sem interface**: quando gravar o que uma aba informa
  (`app/persist.rs`: na hora se é outra conversa, no intervalo se é a mesma,
  e nunca antes do intervalo depois de uma falha); o aviso de abertura; o
  histórico diz se um prompt foi mantido, e os de execuções anteriores vêm
  antes dos desta (`app/prompt.rs`).
- **Interface**: a largura escolhida para a barra lateral fica dentro do que
  deixa espaço para o terminal; com o pisca-pisca desligado as marcas ficam
  acesas e não pedem quadro.

Da Fase 7 (54 testes):

- **Título do Codex** (`agents/codex/title.rs`): a entrada de configuração
  pede os dez itens na ordem; o título de uma conversa nova — o que foi
  **gravado do Codex real** — é lido item a item; com a conversa nomeada, o
  identificador fica marcado como "só o começo"; itens omitidos ficam sem
  valor; **o que não está no formato pedido não vira número** (um título de
  outro programa com ` | `, um nível que não é uma palavra, nenhum item
  reconhecível); o texto é limpo de caracteres de controle e limitado.
- **Arquivo de sessão do Codex** (`rollout.rs`): os últimos registros valem;
  sessão sem arquivo ou sem registros não tem números; **o arquivo de outra
  sessão nunca é lido** no lugar.
- **Lista de modelos do Codex** (`models.rs`): identificador, nome, níveis
  por modelo, ocultos de fora; resposta sem modelos é erro, e não uma lista
  vazia.
- **Transcrito do Claude Code** (`agents/claude/transcript.rs`): cada
  resposta é somada uma vez, mesmo repetida em várias linhas, e só a parte
  nova do arquivo é lida; uma linha pela metade espera o resto; o que não é
  resposta do modelo não conta; **um identificador que não é um UUID nunca
  vira caminho**; um arquivo que encolheu é relido do começo.
- **Antigravity** (`agents/antigravity/query.rs`): modelos, um por linha;
  limites por grupo; resposta sem limites é erro.
- **O que cada adaptador acrescenta à abertura** (`agents/mod.rs`): o Codex
  recebe o pedido de título, salvo se o perfil define o próprio (nas três
  formas de escrever a opção); o Claude Code recebe `--session-id` só em
  conversa nova e sem `--continue`, `--resume`, `-r`, `-c` ou
  `--fork-session` no perfil; o identificador do perfil é o que vale, e um
  que não tenha a forma de UUID (`../../etc/passwd`) não é usado para nada;
  o Antigravity não recebe nada e diz por quê.
- **Números e textos** (`agents/usage.rs`): `12,3 mil`, `1,02 mi`, milhares
  agrupados, percentual sem casas inventadas, durações e janelas por
  extenso, datas RFC 3339, limpeza de texto de terceiros; os resumos da
  barra vêm do CLI ou ficam sem valor.
- **Pergunta a um CLI** (`agents/query.rs`): a resposta é a saída padrão; o
  comando roda sem terminal e sem entrada; a falha vem com as últimas
  palavras do próprio comando; **um comando que nunca responde é encerrado
  no prazo, com os filhos**; resposta que não é texto é recusada.
- **Uso local** (`local_use.rs`): a linha de `/proc/<pid>/stat` é lida mesmo
  com um nome de programa com espaços e parênteses; a árvore é a raiz e os
  descendentes vivos; o próprio processo de teste e um filho são medidos.
- **Janela de uso** (`app/usage.rs`): quebra de texto na largura da janela;
  formatação.
- **Depois da revisão independente (9 dos 54):** o que foi lido de uma
  conversa não segue para outra (`agents/usage.rs`), e o arquivo já
  encontrado é largado quando a conversa muda (`rollout.rs`); no transcrito,
  **um número que o CLI não gravou fica desconhecido, e não zero**, números
  enormes não estouram a soma, e um arquivo maior que uma leitura não é dado
  por lido; uma conversa chamada "Budget 40% left" continua sendo um nome, e
  não um limite (`title.rs`); um processo deixado para trás segurando a
  saída não segura a resposta, e uma resposta grande demais é recusada pelo
  tamanho, e não como "interrompido" (`query.rs`); uma pergunta que quebra
  por dentro ainda devolve uma resposta, em vez de deixar a janela esperando
  (`app/usage.rs`). Dois testes que já existiam ganharam casos: datas com
  campos negativos ou sem dígitos, e um nome de programa que não é UTF-8 em
  `/proc/<pid>/stat`.

Da Fase 6:

- **Leitor do protocolo de estado** (`terminal/program_status.rs`): cada sinal
  sai com a posição logo depois da sequência que o produziu; uma sequência
  partida em qualquer byte, entre duas leituras, é a mesma sequência; a
  consulta é reconhecida com os dois terminadores e respondida com o mesmo; o
  que o protocolo manda ignorar é ignorado (estado desconhecido, `id` fora do
  formato, texto que não decodifica, `ESC` no meio); as regras de cada par
  (`kind` só com `blocked`, `progress` de 0 a 100, chave repetida, chave
  desconhecida); o texto livre sai limitado e sem caracteres de controle, de
  formatação invisível ou de direção de escrita; as outras sequências (títulos
  de megabytes, DCS, APC) não ocupam memória nem são confundidas; progresso,
  notificação e prompt do shell; cada relato substitui o registro dele; um
  diálogo bloqueado vale mais que o registro principal e herda o nome do
  programa; `clear` leva o registro e o que está abaixo; o número de
  registros é limitado, saindo o mais antigo; ao fim do programa só ficam os
  resultados; o progresso do OSC 9;4 só vale até chegar um relato de verdade.
  Dois testes usam o que foi **gravado dos CLIs reais**: os relatos do Codex
  (ocioso, trabalhando, concluído) e, byte a byte, a consulta e os relatos do
  diálogo de confiança do Claude Code e do Antigravity, com o que veio junto
  deles no mesmo bloco.
- **Estados** (`agents/state.rs`): um processo em execução que não diz nada
  nunca é dado como trabalhando; o que o programa informa é o estado enquanto
  ele roda; o fim do processo vale mais do que o último relato; os nove
  estados são alcançáveis a partir dos fatos; a ordem de urgência do chat;
  cada estado tem um nome próprio.
- **Regras na aplicação** (`app/states.rs`): a tradução do relato para a
  máquina de estados (bloqueio sem motivo é "aguardando resposta", não
  "aprovação"); o texto do programa citado em um aviso é cortado por colunas,
  **não consegue fechar as aspas** em volta dele (dezoito feitios de aspas
  viram apóstrofo) e não empilha mais de quatro marcas combinantes em uma
  letra — sem estragar vietnamita, tailandês nem emojis compostos.
- **Indicadores** (`tui/indicator.rs`): todo estado se distingue dos outros
  com a animação parada; só piscam estados informados pelo programa; a
  legenda mostrada ao usuário diz, para cada estado, exatamente a marca, a
  cor e o pisca-pisca que o desenho usa (o teste traduz a cor do tema para o
  nome dela e compara o texto inteiro); o relógio alterna a fase e só pede um
  novo quadro quando algo que pisca foi desenhado.
- **Laço de escrita** (`terminal/session.rs`), com um escritor falso que
  simula a reação do programa: um prompt não é escrito para quem espera o
  usuário; se o pedido abre depois do texto, o Enter fica retido; um segundo
  prompt espera o efeito do primeiro; liberado o pedido, os prompts voltam a
  sair. Cada um desses testes falha se a conferência correspondente for
  retirada do laço (conferido retirando-as, uma a uma).
- **Fila de eventos** (`terminal/session.rs`): um aviso que não cabe na fila
  mantém a marca armada e é dado como perdido, para ser refeito; uma resposta
  descartada é registrada no log uma vez por terminal.
- **Progresso sem número** (`terminal/program_status.rs`): `9;4;1` sem
  percentual, ou com um inválido, é "ocupado" sem número.
- **Simulador**: a leitura da resposta à consulta de estado separa-a da
  resposta de atributos do terminal.

Da Fase 5:

- **Registro** (`commands/mod.rs`): nomes e apelidos encontrados sem
  diferenciar maiúsculas; recusa de nomes fora do padrão, de nomes e apelidos
  repetidos e de argumentos mal declarados; nomes parecidos para um nome
  desconhecido; as mensagens de erro, inclusive a que lembra o `//`.
- **Leitura da linha** (`commands/parser.rs`): o que é comando, o que é texto
  para o agente (`//`) e o que é prompt (várias linhas, caminhos); palavras,
  aspas, barra invertida, aspas abertas; o último argumento com o resto da
  linha; quantidade de argumentos; contexto e valores conferidos pelo
  `Catalog`.
- **Autocompletar** (`commands/complete.rs`): a barra sozinha lista tudo, na
  ordem; filtro por prefixo e por trecho, com os apelidos; comandos fora de
  contexto apagados, não escondidos; valores de argumento que existem; o
  trecho que cada opção substitui, com o cursor no meio da linha e depois de
  caracteres acentuados; um argumento de várias palavras é um trecho só, com
  o cursor no fim, no meio de uma palavra ou em um espaço entre duas.
- **Os comandos** (`app/commands.rs`): os 24 estão registrados, na ordem da
  especificação; os seis apelidos apontam para os comandos certos; os sete de
  fases futuras dizem a fase; **nenhuma descrição, linha de ajuda ou
  explicação de argumento passa da largura da janela** (o teste mede o texto
  que é mostrado — achou três cortados).
- **Nome a partir do título** (`chats/mod.rs`): o indicador animado sai, quadro
  a quadro, e o nome é o mesmo; a pasta do projeto no fim sai, e só no fim;
  um título vazio, só de símbolos ou que é só a pasta não vira nome;
  caracteres de controle e marcas invisíveis não chegam ao nome; o tamanho é
  o de um nome digitado. Um título de megabytes rende o mesmo nome que o
  começo dele; uma letra com um milhão de acentos (um caractere visível só)
  não vira nome; emojis compostos e bandeiras passam inteiros.
- **Nomes** (`sessions/mod.rs`): além dos 60 caracteres visíveis, o limite de
  1024 bytes.
- **Banco**: a migração para o esquema 3 parte de um banco do esquema 2 e só
  marca como automáticos os chats que se chamavam "Novo chat"; o nome
  automático e o escolhido são gravados com a marca certa; com duas conexões
  no mesmo arquivo, um título não é gravado por cima de um nome que a outra
  escolheu (`a_title_never_replaces_a_name_someone_chose`).
- **Banco, esquema 4** ([ADR-052](DECISIONS.md#adr-052)): um diretório
  aceita várias sessões de nomes diferentes, e a mesma sessão duas vezes é
  recusada; um banco do esquema 3, com sessões, chats e uma sessão de número
  alto já removida, é reconstruído sem mudar nenhuma linha (comparadas campo
  a campo), com as chaves estrangeiras de volta, sem a tabela antiga nem a de
  passagem, sem reutilizar o número removido, e com a remoção em cascata
  ainda funcionando; um banco novo sai igual a um migrado.
- **Formulários**: sessão com o nome primeiro, `Enter` que leva ao diretório;
  diretório em branco é o de partida, que fica à vista, e o nome sugerido
  acompanha o diretório que vai valer; chat renomeado para vazio volta ao
  automático, sessão não.
- **Teclas** (`tui/input.rs`): `/` abre a biblioteca só em Navegação; na
  janela de comandos, letras que são atalhos em outras janelas (`q`, `s`, `y`,
  `?`) são texto.

Da Fase 4:

- **Adaptadores** (`agents/`, 13 testes): a linha de comando de cada provedor,
  opção por opção, para uma conversa nova e para continuar — é o teste que
  quebra se um adaptador passar a emitir algo que não foi conferido; no
  Antigravity as instruções vão só na conversa nova; toda escolha de permissão
  marcada como "reduz confirmações" é de fato apontada pela detecção, e as
  demais não; a detecção encontra as opções em todas as grafias
  (`--opção valor`, `--opção=valor`, `-o valor`, `-ovalor`, chaves de
  `--config` com e sem aspas e espaços, depois do subcomando `resume`), os
  apelidos do Codex (`--yolo`, `--not-so-yolo`, `approvals_reviewer`), as
  ferramentas pré-aprovadas e o JSON de `--settings` do Claude Code, e as
  opções de um traço só do Antigravity; os argumentos livres são conferidos
  com as regras dos três CLIs e dentro de um invólucro (`sh -c '…'`); entradas
  vazias ou relativas do `PATH` não são pesquisadas; a escrita de strings TOML
  escapa aspas, barras e caracteres de controle.
- **Perfis** (`agents/profile.rs`, 14 testes): **segredos reconhecidos pelo
  formato** (chaves de API, cabeçalhos de autorização, URLs com senha, chaves
  privadas) no valor de uma variável e nos argumentos, e o que só se parece de
  longe aceito; instruções que citam uma opção não a ligam; um perfil padrão
  não acrescenta
  nada à linha de comando; campos aparados e conferidos (nome, ícone de um
  caractere, executável, modelo, papel, limites de tamanho); esforço conforme
  a lista de cada CLI; papel e instruções em um texto só; argumentos divididos
  como um shell faria, sem expansões, com aspas e barras; variáveis de
  ambiente; **nomes de credencial recusados**, e os inofensivos aceitos;
  opções que reduzem confirmações apontadas venham dos campos ou dos
  argumentos; executável por nome, por caminho e com `~/`; o que é gravado no
  banco volta igual; a instância guarda o que foi pedido.
- **Formulário de perfil** (`app/profile_form.rs`, 8 testes): só o nome é
  obrigatório; cada campo chega ao perfil; trocar de provedor devolve as
  permissões ao padrão; as escolhas percorrem "padrão do CLI" e cada valor; as
  setas atravessam os campos e as linhas das instruções; o alerta de redução
  de confirmações; **toda dica cabe na janela** (cada campo, cada valor, cada
  provedor); perfis inválidos dizem o motivo.
- **Barra de abas** (`tui/tabs.rs`, 1 teste): um nome cortado mantém o
  número que distingue as instâncias ("Um perfil com um … 2"), respeitando a
  largura de caracteres de duas colunas.
- **Banco** (`storage/`, mais 8 testes): os três perfis padrão em um banco
  novo; ida e volta de um perfil com todos os campos; nomes únicos sem
  distinguir maiúsculas, com o índice do banco como segunda barreira; a
  migração de um banco da Fase 3 mantém sessões e chats e cria os perfis uma
  única vez (remover um padrão e reabrir não o traz de volta); **oito
  aberturas simultâneas**, de um banco da Fase 3 e de um banco que ainda não
  existe, terminam todas com a mesma migração; uma linha com provedor desconhecido, com tipo de coluna errado ou
  com valores que o formulário recusaria (uma opção no lugar do modelo, uma
  credencial) fica de fora sem ser apagada e sem esconder as outras.
- **Teclas** (`tui/input.rs`): `t` em Navegação; `r`, `a`, `e`, `d` no
  seletor; nova linha dentro de um formulário.

Da Fase 3:

- **Banco** (`storage/`, 9 testes): ida e volta de sessões e chats; números
  de chat nunca reutilizados, nem depois de remover o último; remover uma
  sessão leva só os chats dela; uma sessão por diretório (regra mudada na
  Fase 5: agora várias, de nomes diferentes); chat sem sessão é
  recusado; renomear e registrar atividade; renomear o que outra instância já
  removeu é erro, não sucesso; os dados sobrevivem a fechar e reabrir o
  arquivo, que nasce com permissão `0600`; um banco de esquema mais novo é
  recusado sem ser alterado.
- **Git** (`git.rs`, 14 testes, 7 com repositórios temporários): detectar
  repositório de dentro de subpastas e a ausência dele; listar, criar e trocar
  branches; nomes de branch inválidos (inclusive os que começam com `-` e
  atalhos como `@{-1}`) recusados pelo próprio Git; worktree para branch nova
  e para branch existente; a recusa do Git vira erro com a mensagem dele.
  Com um hook `post-checkout` de verdade: uma operação que não termina é
  interrompida (`an_operation_that_hangs_can_be_interrupted`), e um processo
  que o hook deixa em segundo plano não segura a operação. Também: uma tag
  com o nome de uma branch não muda a lista; um `.git` que o Git recusa não é
  relatado como "não é um repositório"; as variáveis `GIT_DIR` e semelhantes
  do shell de origem são retiradas dos comandos.
- **Pasta de dados** (`config/`, 1 teste): `CLT_HOME` e `HOME`, valores
  vazios, e um `CLT_HOME` relativo vira caminho absoluto.
- **Formulários** (`app/form.rs`, 11 testes): opções de Git desabilitadas
  fora de um repositório; nome padrão; filtro e escolha de branch; branch
  nova que já existe é recusada antes de chamar o Git; destino do worktree e
  sufixo quando a pasta já existe; colagem com quebras de linha vira uma
  linha; formulário ocupado não aceita teclas; sessão e renomear.
- **Domínio** (`sessions/`, `chats/`, 4 testes): validação de nomes (vazio,
  longo, caracteres de controle), tempo relativo, nome de pasta de worktree.
- **Sessão de partida** (`app/workspace.rs`, 3 testes): `~` e caminhos
  relativos; nome padrão da sessão.

Das fases anteriores:

- **Editor de prompts** (`app/prompt.rs`, 18 testes): inserção e remoção por
  grafema (acentos compostos, emojis, caracteres largos), movimento por
  palavra, linha lógica e linha visual com coluna preferida, quebra automática
  — com a propriedade de que o cursor nunca sai da área, em larguras de 1 a 12
  —, limite de tamanho, remoção de caracteres de controle e histórico
  (duplicatas, limite, rascunho guardado e devolvido).
- **Thread escritora** (`terminal/session.rs`): o Enter de um prompt sai em
  escrita própria e nunca antes da pausa; espera a tela reagir; é retido se
  ela não reagir, sem travar o restante da fila; nada é enviado depois que o
  processo termina; fechar um terminal libera o emulador e as threads.
- **Entrada** (`terminal/input.rs`): codificação xterm legada e protocolo kitty
  (desambiguação, tipos de evento, texto associado), teclas de cursor conforme
  o modo de aplicação, colagem delimitada só quando pedida e sem como "escapar"
  dos delimitadores, mouse SGR e X10, foco.
- **Emulador** (`terminal/emulator.rs`): texto e cursor, forma e visibilidade
  do cursor, cores ANSI/256/truecolor pela paleta, tela alternativa, scrollback
  limitado, refluxo ao redimensionar, respostas a consultas (cursor, atributos,
  cores), as consultas que os três agentes fazem ao iniciar, título, campainha,
  caracteres largos e combinantes, atualização sincronizada aplicada de uma vez.
- **Interface** (`tui/`): a paleta não contém branco; conversão para 256
  cores; regiões do layout; pintura de células com recorte; mapeamento de
  teclas por modo (os três), incluindo o atalho de saída nas duas
  codificações; regiões com e sem barra lateral; truncamento de nomes.
- **Demais**: detecção de executáveis no `PATH`, leitura de `.git/HEAD`
  (inclusive worktrees e HEAD destacado), geração do fluxo do simulador, o
  compositor simulado (colagem, Enter, diálogo).

### Motor (42)

Cada teste cria um PTY com um processo real:

| Requisito da especificação | Teste |
|---|---|
| Entrada pelo teclado e saída | `prompt_roundtrip_with_simulated_agent`, `control_keys_reach_the_program` |
| Cores e atributos | `colors_and_attributes_reach_the_snapshot`, `shared_palette_is_used_by_every_terminal` |
| Redimensionamento | `resize_reaches_the_child_process`, `resize_signal_is_delivered_without_input` |
| Tela alternativa | `alternate_screen_preserves_the_main_screen` |
| Scrollback limitado | `scrollback_is_bounded_and_scrollable` |
| Saída contínua e avisos coalescidos | `unseen_output_is_coalesced_into_one_event` |
| Vários processos simultâneos | `many_terminals_run_at_the_same_time` (16 de uma vez) |
| Detecção de saída e código | `exit_code_is_detected_and_reported` |
| Encerramento controlado | `terminate_hangs_up_the_process`, `shutdown_escalates_to_sigkill`, `closing_a_terminal_never_blocks_and_still_kills`, `shutdown_finishes_what_a_recent_close_started` (Fase 3: fechar uma aba e sair em seguida não deixa órfão um processo que ignora `SIGHUP`) |
| Contrapressão na entrada | `a_program_that_does_not_read_cannot_block_the_ui` |
| Consultas do programa respondidas | `terminal_queries_are_answered` |
| Colagem delimitada | `paste_is_bracketed_when_the_program_asks` |
| Envio de prompt como uma mensagem só | `submit_delivers_a_multiline_prompt_as_one_message`, `submit_without_bracketed_paste_sends_each_line`, `submit_to_a_finished_process_is_refused` |
| Não confirmar diálogos do agente | `submit_holds_the_enter_when_a_dialog_ignores_the_text`, `reaction_check_can_be_turned_off` |
| Título e campainha | `title_and_bell_are_reported` |
| Ambiente e diretório do filho | `child_sees_a_clean_terminal_identity`, `working_directory_is_applied` |
| Erro ao iniciar | `spawn_failure_is_an_error_not_a_panic` |

Os testes de encerramento usam um processo que ignora `HUP`, `TERM` e `INT` e
mantém um filho, e verificam que o **grupo** de processos deixa de existir.

Da Fase 6:

- `the_enter_of_a_prompt_never_confirms_a_request_that_opened_after_the_text`
  — um programa que, ao receber o texto de um prompt, abre um pedido e passa
  a tratar o Enter como "sim": o Enter não chega, e o evento diz por quê. É o
  defeito mais grave da revisão, reproduzido com processo e PTY reais.
- `a_prompt_is_not_written_to_a_program_that_is_waiting_for_the_user` — nem o
  texto é escrito.
- `events_that_did_not_fit_in_the_queue_are_recovered_from_the_terminals` —
  com a fila de eventos reduzida a um lugar, o aviso de mudança de estado
  que não coube é refeito a partir do terminal.
- `a_storm_of_bells_is_one_pending_event` — a campainha, como o título e a
  saída, tem no máximo um aviso pendente.
- `a_program_that_reports_its_state_is_heard` — ocioso, trabalhando,
  bloqueado com motivo e mensagem, concluído, erro: cada relato chega ao
  resumo do terminal, com um evento.
- `a_program_that_reports_nothing_has_no_state` — saída comum, cores, título:
  nenhum estado aparece.
- `the_status_query_is_answered_before_what_follows_it` — o programa manda a
  consulta e, em seguida, o pedido de atributos; recebe as duas respostas
  nessa ordem, com BEL e com `ESC \`. É o que os agentes fazem para decidir se
  o terminal entende o protocolo.
- `reports_that_break_the_protocol_change_nothing` — uma bateria de relatos
  inválidos, um a um, sem alterar o estado anterior nem derrubar a leitura.
- `state_changes_are_coalesced_until_the_host_has_seen_them` — vinte mil
  relatos seguidos geram um evento; visto o evento, a mudança seguinte avisa
  de novo.
- `when_the_process_ends_only_its_results_remain` — "trabalhando" não
  sobrevive ao processo; "concluído" e "erro" sim.
- `progress_and_notifications_are_reported` — OSC 9;4 e OSC 9.
- `the_byte_count_changes_after_the_screen_and_the_spoken_mark_before_it` —
  as duas ordens que o resto do sistema usa: com o texto na tela, a marca "já
  escreveu" já vale; quando a contagem de bytes muda, o texto já está na tela
  (1500 teclas seguidas, sem pausa). Falha na primeira tecla com a ordem
  invertida — foi escrito por causa de um defeito desta fase (ver a tabela).

Da Fase 5:

- `stopping_ends_the_process_and_keeps_the_terminal` — encerrar sem fechar (o
  `/stop-agent`) não bloqueia, termina um programa bem-comportado com
  `SIGHUP`, mata depois da carência um que o ignora, e nos dois casos o
  terminal continua no gerenciador com a tela legível.
- `title_changes_are_coalesced_until_the_host_has_seen_them` — duas trocas de
  título, um aviso; visto o aviso, a troca seguinte avisa de novo.
- `a_flood_of_titles_is_one_event_and_a_bounded_title` — um título de 6 KiB é
  guardado com no máximo 1024 bytes, sem partir um caractere, e duas mil
  trocas seguidas geram um evento só.

### Aplicação (129)

Regras, sem interface. Da Fase 8 (21 testes), com o banco em um arquivo e a
aplicação fechada e aberta de novo sobre ele (`Harness::restart`), e CLIs
falsos:

- **Abas guardadas**
  (`agent_tabs_come_back_saved_and_start_nothing_until_asked`): a aba do
  agente volta parada, sem terminal, com o rótulo e a posição; o shell não
  volta; nenhum processo é iniciado; um prompt não tem para onde ir e o
  rascunho fica; `Enter` chama o CLI falso com `resume <id>`; a execução
  anterior fica na história.
- **Claude Code**: retomado pelo identificador que o CLT deu
  (`--resume=<id>`), quando o transcrito existe; sem transcrito, uma
  conversa nova, e isso é dito.
- **Codex sem arquivo de sessão**
  (`a_codex_session_that_was_never_written_is_reopened_as_a_new_one_and_says_so`):
  o caso visto com o CLI real — abre uma conversa nova, sem `resume`, e
  avisa.
- **Só o começo do identificador**: completado pelo nome do arquivo do
  Codex; sem o arquivo, nada é retomado e a aba continua guardada.
- **Perfil que mudou de CLI**
  (`a_saved_tab_is_not_resumed_by_a_profile_that_moved_to_another_cli`):
  nada é iniciado; a aba continua guardada; o cartão e o rodapé dizem por
  quê.
- **Perfil que escolhe a conversa**
  (`a_profile_that_picks_the_conversation_itself_is_opened_as_it_asks_and_says_so`):
  o CLI é chamado com os argumentos do perfil, sem `--resume`, e nem o
  cartão nem o rodapé dizem "retomar a conversa desta aba".
- Uma aba guardada fecha sem perguntar e não volta; a de um perfil removido
  diz que não pode ser reaberta; remover um chat leva as abas guardadas e o
  histórico dele.
- **Dois CLTs** (`what_another_running_clt_has_open_is_left_to_it`): um
  processo vivo faz o papel do outro CLT. As abas dele — uma em execução e
  uma de processo já encerrado — não aparecem aqui, e o aviso diz quantas
  são; morto o dono, as duas voltam, a interrompida com "fim não registrado"
  e sem duração (no cartão e em `/usage`); uma aba que sumiu do banco por
  fora não é retomada.
- **Histórico e rascunho**: sobrevivem a fechar e abrir; os comandos
  escritos na área de entrada entram; o que parece credencial não vai para o
  disco (prompt e rascunho); com o histórico desligado nada é escrito nem
  lido, desligar não apaga, e religar na mesma execução traz o que havia —
  inclusive um rascunho que este CLT não leu ao abrir.
- **Rascunho entre dois CLTs e depois do envio**
  (`a_draft_is_written_only_by_the_clt_that_changed_it_and_cleared_once_sent`):
  o rascunho escrito por outra conexão não é sobrescrito na saída por quem
  não o mudou; mudado aqui, vale o daqui; enviado, some do banco na hora.
- **O que o CLI informou fica**
  (`what_the_cli_said_of_a_conversation_stays_saved_after_the_title_is_gone`):
  o título some, a barra passa a N/D, e a aba guardada ainda traz o modelo e
  o esforço.
- **Banco que não pôde ser lido em parte**
  (`a_database_that_cannot_be_read_in_part_does_not_stop_the_clt`): com
  células de outro tipo, só elas ficam de lado; sem a tabela das execuções,
  o CLT abre sem as abas e diz o que não leu.
- **Configurações**: `/settings` mostra cada chave com a fonte e muda por
  comando; o que o `config.toml` define não é mudado de dentro do CLT.
- **`/usage`** lista as execuções anteriores do chat; como um processo
  terminou é registrado quando ele termina, e sair depois não troca isso.

Da Fase 7, com CLIs falsos que escrevem o título,
gravam arquivos de sessão e respondem a perguntas:

- **Codex pelo título**
  (`codex_tells_model_effort_context_and_tokens_through_the_title`): a linha
  de comando recebida pelo CLI traz o pedido de título; o título muda e a
  aba passa a ter modelo, esforço, contexto e tokens, com a fonte "título";
  o nome automático do chat vem do nome da conversa, e não do título
  inteiro; um título fora do formato devolve os campos a N/D.
- **Perfil com título próprio**
  (`a_profile_that_sets_its_own_codex_title_is_left_alone`): nada é
  acrescentado à linha de comando, nada é lido como métrica, e `/usage` diz
  o motivo.
- **Claude Code pelo arquivo**
  (`claude_code_usage_is_read_from_the_file_of_the_session_clt_named`): o
  CLI recebe `--session-id=<uuid>`; o teste grava o transcrito com esse
  nome, na pasta de dados do teste, e a aba passa a ter modelo, esforço e
  tokens; o que é acrescentado depois é somado — sem contar duas vezes a
  resposta repetida.
- **Conversa retomada**
  (`a_resumed_claude_code_conversation_has_no_numbers_and_says_why`): sem
  `--session-id`, tudo N/D, com o motivo em `/usage`.
- **`/model` e `/effort` pela lista do CLI**
  (`model_and_effort_are_chosen_from_what_the_cli_lists`): sem argumento, a
  janela volta com a lista que o CLI falso respondeu (a pergunta feita é
  conferida: `debug models`, uma vez só); a escolha grava no perfil e o
  aviso diz que vale ao reabrir; o agente em execução não recebe nada; um
  nível que o modelo não aceita é recusado com a lista; `padrão` apaga.
- **Sem lista** (`without_a_list_from_the_cli_the_model_is_taken_as_written`):
  CLI que falha ao listar, e CLI que não lista; o nome escrito é aceito com
  a ressalva.
- **A janela de uso**
  (`the_usage_window_keeps_tokens_limits_billing_and_local_use_apart`): os
  blocos na ordem, tokens exatos do arquivo de sessão do Codex, limites com
  o tempo de volta, cobrança e custo N/D, uso local com ao menos um
  processo, as fontes.
- **Limites da conta**
  (`account_limits_are_asked_to_the_cli_that_has_a_command_for_them`): a
  pergunta só é feita ao abrir `/usage`, uma vez; a resposta aparece com a
  ressalva de que é da conta; reabrir em seguida não pergunta de novo.

Depois da revisão independente:

- **Outra conversa dentro do Codex**
  (`another_conversation_inside_codex_does_not_show_the_numbers_of_the_first`):
  o título passa a trazer outra conversa, que ainda não tem arquivo — valem
  os números do título, e nada da anterior; gravado o arquivo da nova, é ele
  o lido; de volta à primeira, de novo os dela.
- **Arquivo de sessão longo**
  (`a_long_session_file_is_read_to_the_end_before_its_numbers_are_shown`):
  um transcrito maior que uma leitura. Nenhum total de um pedaço aparece na
  barra; `/usage` diz que o arquivo ainda está sendo lido; o laço termina a
  leitura sem esperar outro evento, e a janela aberta passa a ter o total.
- **A opção marcada segue o item**
  (`the_option_picked_in_the_list_is_kept_when_the_answer_arrives`): o
  usuário marca um modelo enquanto o CLI não respondeu; a resposta põe outro
  modelo antes dele; a marca continua no mesmo modelo, e é ele que `Enter`
  grava.
- **Ambiente do perfil**
  (`profiles_with_another_environment_get_their_own_answers`): dois perfis
  do mesmo CLI com ambientes diferentes podem ser contas diferentes — cada
  um faz a própria pergunta e fica com a própria resposta.
- **`HOME` do perfil** (`a_profile_with_its_own_home_is_read_from_there`): o
  arquivo de sessão é procurado onde o CLI daquele perfil grava.

Os três primeiros foram conferidos contra o código sem a correção: falham.

Da Fase 6, com um CLI falso que informa o próprio
estado (`FakeCli::reporting`):

- **Os estados de um agente**: ocioso ao abrir; trabalhando; concluído, que
  fica até o usuário fazer algo com a aba (mudar de modo, digitar) e então
  volta a ocioso.
- **Aprovação nunca respondida**
  (`an_agent_waiting_for_approval_is_shown_and_never_answered`): o agente pede
  aprovação; o chat e a contagem de quem espera mudam; um prompt da área de
  entrada é recusado com o rascunho intacto, e `//texto` também; um comando
  do CLT continua funcionando; a tecla `a` e o tempo não respondem ao pedido —
  a tela do agente não mostra nem "APROVADO" nem "NEGADO" até o usuário
  digitar no terminal dele; respondido, o aviso que falava do pedido sai da
  tela.
- **Agente oculto que precisa do usuário**: o pedido chega com outro chat
  selecionado; o aviso diz o chat, o agente e "a leva até lá"; `a` leva e
  **para na Navegação**; `a` de novo não sai do lugar nem responde.
- **A ordem da tecla `a`**: primeiro quem espera o usuário, depois os
  resultados não vistos; sem ninguém, "nenhum agente aguarda você".
- **Resultado até ser visto**: o tempo não apaga a marca; abrir o chat, sair
  dele ou trocar de aba, sim.
- **Erro informado e erro do processo**: o primeiro some ao ser visto; o
  segundo é o estado definitivo da aba, e a tecla `a` não fica presa nele.
- **O último relato de um processo morto** não o mantém trabalhando.
- **Iniciando** só para um agente que ainda não escreveu nada; um comando
  comum calado está "em execução"; um agente que escreve e não informa estado
  fica desconhecido, mesmo respondendo a um prompt.
- **As palavras do programa** entram no aviso entre aspas, depois do nome
  dele; login pedido; bloqueio sem motivo; notificação por OSC 9 com a marca
  na aba; progresso junto do estado.
- **Um programa em um terminal comum** também tem estado, e o prompt é
  recusado do mesmo jeito; respondida a pergunta, o rascunho guardado segue.
- **O pedido que abre com o prompt a caminho**
  (`a_prompt_sent_as_the_agent_opens_a_request_does_not_answer_it`): o prompt
  é aceito (o agente estava ocioso), o agente abre um pedido de aprovação ao
  receber o texto, e a tela dele continua sem "APROVADO" nem "NEGADO"; o
  aviso diz que o Enter não foi enviado. E
  `a_second_prompt_does_not_answer_the_request_the_first_one_opened`: dois
  prompts seguidos, o primeiro abre o pedido, o segundo não o responde.
- **Aviso com a fila cheia**
  (`a_request_announced_while_the_event_queue_was_full_is_not_missed`): com a
  fila de eventos reduzida a um lugar e outra aba fazendo barulho, o pedido
  de aprovação aparece do mesmo jeito.
- **As aspas do programa**: um `msg` e uma notificação que tentam fechar as
  aspas e continuar a frase como se fosse o CLT saem com apóstrofos, e o
  aviso tem um par de aspas só.
- **Progresso sem número**: "trabalhando", sem "0%".
- **O mouse com um pedido aberto**
  (`the_mouse_does_not_answer_a_request_before_the_user_enters_the_terminal`):
  fora do terminal do agente, a roda não vira setas em um programa de tela
  cheia, e o clique em um programa que lê o mouse só traz o foco — nem ele
  nem o soltar dele chegam ao programa (um `cat -v` mostra o que chegaria);
  já dentro do terminal, roda e clique são do programa. Falha sem a guarda
  (conferido retirando-a).
- **A lista de `/list-agents`** diz que é uma fotografia.

Da Fase 5:

- **A janela de comandos**: `/` abre com os 24 comandos e o primeiro marcado;
  digitar filtra, as setas dão a volta, `Tab` completa e deixa o cursor no
  argumento; um apelido aparece quando é ele que está sendo digitado; um
  argumento de texto livre mostra a instrução no lugar da lista.
- **Sessão sem diretório** ([ADR-052](DECISIONS.md#adr-052)):
  `/create-session Nome` e `Enter`, ou `S`, nome e dois `Enter`, criam a
  sessão no diretório de partida, ao lado da que já existe para ele; um chat
  dela trabalha ali; tudo em branco é a mesma sessão de novo, e é recusado;
  ao abrir outra vez no mesmo diretório, com três sessões nele, vale a usada
  por último e nenhuma é criada; remover uma não toca as outras; se a pasta
  de partida deixou de existir, o formulário diz isso em vez de criar.
- **Cada grupo de comandos**: chats e sessões criados, renomeados e removidos
  (remover sempre pela confirmação, que respeita a espera de 0,4 s); agentes
  abertos pelo nome do perfil, com autocompletar; `/stop-agent` encerra o
  processo, deixa a aba e não marca o chat com erro; perfis criados, editados
  e removidos sem passar pelo seletor; `/help` e `/list-agents`; `/quit` pede
  confirmação com processos em execução.
- **O que não pode ser executado diz por quê**: comandos de fases futuras
  ("chega na Fase 7"), comandos que pedem outra seleção, nomes desconhecidos
  (com os parecidos e o `//`), argumentos que não existem.
- **Comando ou prompt**: `/` em um rascunho vazio abre a biblioteca; `//texto`
  chega ao agente como `/texto`; um caminho e um texto de várias linhas são
  prompts; aberta pela Navegação, a janela não envia nada ao agente.
- **Nome automático**
  (`a_chat_takes_the_name_its_first_tab_gives_itself`): o agente simulado dá
  um título ao terminal e o chat passa a se chamar como ele; o indicador e a
  pasta do projeto não entram; um título que não serve de nome é ignorado; só
  a primeira aba conta, e, fechada ela, a seguinte; o título de outro chat não
  interfere.
- **Renomear fixa**
  (`renaming_a_chat_pins_its_name_until_it_is_cleared`): por comando e pela
  tecla `r`; o título seguinte não troca o nome; renomear para vazio devolve o
  chat ao automático, com o título do momento.
- **Gravação**
  (`automatic_names_are_saved_and_keep_following_the_tab_after_a_restart`):
  com um banco em arquivo, lido por uma segunda conexão — o primeiro nome é
  gravado na hora, vinte trocas seguidas não perdem a última, e depois de
  reiniciar o chat continua acompanhando a aba e o nome escolhido continua
  fixo.
- **Achados da revisão independente**, um teste para cada:
  - `enter_runs_the_command_that_is_written_wherever_the_cursor_is` — com
    `/remove-chat 1` na linha e o cursor depois de `/re`, `Enter` pede a
    confirmação de remover o chat (antes, renomeava a sessão para "1"); um
    apelido com o cursor no começo; um nome inexistente não é trocado por um
    parecido; `/quit` com o cursor no começo sai;
  - `a_profile_typed_in_several_words_is_the_one_that_opens` — de dois perfis
    que começam igual, abre o que foi digitado;
  - `a_number_is_never_completed_into_another_number` — com dez chats,
    `/remove-chat 0` é recusado, e não vira o chat 10;
  - `text_pasted_after_the_slash_keeps_its_lines_in_the_prompt`;
  - `an_agent_that_fails_before_the_yes_is_not_marked_as_stopped_on_request`;
  - `a_name_chosen_in_another_instance_is_not_replaced_by_a_title` — banco em
    arquivo e uma segunda conexão que fixa o nome: a instância em teste adota
    o nome escolhido e para de acompanhar o título.

Da Fase 4, sempre com o `FakeCli` no lugar dos CLIs:

- **Ciclo de um perfil**: criar pelo formulário, editar (o formulário traz o
  que foi salvo), remover com confirmação — negar não remove; o Shell não é
  um perfil e não pode ser editado nem removido.
- **O que cada provedor recebe**
  (`each_provider_receives_what_its_profile_configures`): para os três, um
  perfil com modelo, esforço, papel, instruções com aspas e quebra de linha,
  permissões, argumentos e variáveis é aberto, e o teste lê o que o processo
  recebeu de fato — argumentos (os do usuário depois dos do perfil), ambiente
  e diretório (o do chat). A aba leva o nome do perfil e guarda o que foi
  pedido; perfis de provedores diferentes convivem no chat.
- **Várias instâncias**: o mesmo perfil três vezes dá três abas numeradas e
  três processos; fechar uma não afeta as outras.
- **Continuar**: `r` produz `resume --last`, `--continue` e `--continue` sem
  as instruções (Antigravity); o aviso diz o que foi pedido ao CLI; o shell
  recusa.
- **Redução de confirmações**
  (`saving_a_profile_that_reduces_confirmations_needs_an_explicit_yes`):
  salvar abre a confirmação e nada é gravado antes do "sim"; negar volta ao
  formulário como estava; salvar de novo sem opção nova não pergunta; uma
  opção nova escrita em "Argumentos" pergunta, e o que foi negado não é salvo.
- **Descarte**: fechar um formulário alterado só avisa na primeira vez;
  continuar editando desarma o aviso.
- **Perfil e aba independentes**: editar ou remover um perfil não altera nem
  fecha as abas abertas com ele.
- **CLI ausente**: nada é aberto, e o seletor e o aviso dizem o motivo.
- **Recusas**: nome repetido (sem distinguir maiúsculas), "Shell", nome
  vazio, variável com nome de credencial, aspas não fechadas.
- **Segredos** (`secrets_are_refused_wherever_they_are_typed`): pelo nome da
  variável, pelo valor de uma variável de nome neutro e dentro dos
  argumentos; o formulário diz o motivo e nada é gravado.
- **Detecção nos argumentos livres**
  (`options_that_reduce_confirmations_are_caught_in_free_arguments`):
  `--yolo`, `--allowedTools`, `-mode=auto`, uma opção do Codex em um perfil
  do Claude e um comando dentro de `-c '…'` abrem a confirmação, cada um com
  a opção apontada; instruções que citam as mesmas opções salvam sem
  perguntar.
- **Troca de CLI** (`changing_the_cli_of_an_approved_profile_asks_again`):
  trocar o provedor ou o executável de um perfil já aprovado pergunta de
  novo; mudar só o papel, não.
- **Banco alterado por fora**
  (`stored_profiles_that_cannot_be_read_are_reported_at_startup`): uma linha
  que o formulário nunca gravaria não aparece no seletor, não abre pelo nome
  e gera um aviso ao iniciar.
- **Linha de comando**: abrir por nome de perfil e por chave de provedor; um
  nome desconhecido lista os perfis.

Da Fase 3:

- **Persistência**: sessões e chats voltam depois de reiniciar, com os mesmos
  números e nomes, e o chat usado por último volta selecionado; ao reabrir em
  um diretório conhecido, nenhuma sessão é duplicada.
- **Sessão de partida**: o diretório exato; uma subpasta do mesmo repositório
  cai na sessão que a contém; um diretório novo cria a sessão; abrir dentro
  de um worktree de chat seleciona esse chat em vez de criar outra sessão.
- **Linha de comando**: `command_line_terminals_start_in_the_directory_asked_for`
  — os terminais de `--open`/`--exec` nascem no diretório em que o CLT foi
  aberto, mesmo quando o chat usado por último trabalha em outro lugar.
- **Sessões**: criar para outro diretório, recusar diretório inexistente e
  diretório já usado, renomear, remover com confirmação (os chats e os
  processos vão junto; o diretório fica).
- **Chats**: `--open` cria o chat de que precisa; os terminais nascem no
  diretório do chat; a linha da sessão não tem prompt nem terminal; o
  histórico de prompts é de cada chat.
- **Remoção**: `removing_a_chat_asks_first_and_ends_its_processes` — nada
  acontece antes do `s`; depois, o processo do chat é encerrado e o registro
  some do banco.
- **Teclas atrasadas**: `keys_typed_for_a_program_that_just_exited_are_not_commands`
  — o programa termina enquanto o usuário digita "…d…s…"; nenhuma tecla vira
  comando, nenhuma janela abre, nada é removido ([ADR-034](DECISIONS.md#adr-034)).
- **Git interrompido**: `a_git_operation_that_hangs_can_be_interrupted_from_the_form`
  — com um hook que não termina, nenhuma ação passa por baixo do formulário
  (nem sair); o primeiro pedido de cancelar só avisa; o segundo interrompe, o
  formulário volta com a explicação, nenhum chat é criado e a branch mostrada
  é a que o Git deixou.
- **Branch exibida**: acompanha o que outros programas fazem no diretório.
- **Git**: fora de um repositório só o diretório da sessão é oferecido;
  branch existente e branch nova trocam a branch do diretório da sessão; dois
  chats de worktree trabalham em pastas diferentes, cada um na sua branch,
  sem mexer no diretório do projeto; a recusa do Git fica no formulário e
  nenhum chat é criado.

Da Fase 2:

- **Chats**: números sequenciais; cada chat tem suas abas e seu rascunho;
  `↑`/`↓` dão a volta e mostram o terminal do chat escolhido; ir para um chat
  sem processo em execução devolve o modo Navegação; fechar uma aba só afeta o
  chat dela; saída e campainha em outro chat marcam aquele chat; o aviso de
  encerramento diz de qual chat se trata.
- **Foco**: o ciclo `Tab`/`Shift+Tab`, com e sem terminal em execução; a
  campainha de um agente só marca a aba quando o usuário não está no terminal
  nem escrevendo um prompt para ele.
- **Prompts**: o texto só chega ao programa no envio, inteiro, sem os espaços
  do fim; o rascunho é limpo e entra no histórico; `↑`/`↓` percorrem o
  histórico e devolvem o rascunho em edição; trocar de chat no meio da
  consulta devolve o rascunho ao chat de origem; prompt em branco não envia
  nem o Enter; sem destino, o rascunho fica e o motivo é avisado; colagem
  acima do limite é truncada com aviso.
- **Segurança**: `prompt_never_confirms_a_dialog_of_the_agent` — com um pedido
  de confirmação aberto no compositor simulado, o prompt não o responde, o
  usuário é avisado e o texto continua no histórico.

Da Fase 1: abrir cria aba focada; teclas vão para a aba ativa;
fechar aba com processo vivo exige confirmação e cancelar não fecha nada; sair
com processos vivos exige confirmação; aba oculta continua executando, é
marcada quando produz saída e volta com a tela intacta; processo que termina
devolve o modo Navegação e gera aviso; redimensionamento alcança todas as abas;
o seletor lista os três agentes e o shell.

`approval_prompts_are_never_answered_by_clt` garante uma regra de segurança: o
simulador pede uma aprovação e o CLT não responde por conta própria.

### Renderização (61)

Desenho em `TestBackend` do Ratatui. Da Fase 8:

- a aba guardada é um cartão que diz o que `Enter` fará
  (`a_saved_tab_is_drawn_as_a_card_that_says_what_enter_will_do`): os
  campos, as cores, a área de entrada explicando por que o prompt não tem
  para onde ir, nenhum branco, nenhum estouro de 20×6 a 200×60, e o cartão
  de um perfil removido sem a opção de retomar;
- a barra lateral com a largura configurada;
- com o pisca-pisca desligado nada é animado e nenhum quadro é agendado;
- a janela `/settings` cabe e não tem branco.

Da Fase 7:

- barra de contexto (`context_bar_shows_what_the_cli_reports_about_itself`):
  modelo, esforço, contexto e tokens informados pelo CLI; "(perfil)" quando
  só se sabe o que foi pedido; N/D apagado no resto; em janela estreita os
  campos saem por prioridade, sem texto cortado no meio;
- janela de uso
  (`usage_window_fits_a_standard_window_and_marks_what_is_unknown`): cabe em
  80×24 com rolagem, os títulos dos blocos, N/D onde não há fonte, nenhuma
  linha cortada, nenhuma célula branca;
- biblioteca de comandos (`command_library_lists_the_models_the_cli_offers`):
  `/model ` mostra os modelos que o CLI respondeu, com o do perfil marcado;
- a área de prompt com moldura: o título com o ícone e o nome da aba, a cor
  da borda em cada modo e com o agente esperando, o texto de espera, o
  cursor dentro da caixa, a caixa crescendo sem mudar o tamanho do PTY
  (testes das fases anteriores, refeitos para o layout novo).

Da Fase 6, com a fase do pisca-pisca
fixada pelo teste (`ViewState.blink.fixed`):

- cada estado com a marca e a cor dele, na linha do chat e na aba, nas duas
  fases: ocioso, trabalhando (cheio e vazado, sempre verde), concluído,
  aguardando aprovação, aguardando resposta, erro, encerrado; nenhuma célula
  branca em nenhum deles;
- aguardando aprovação: aceso, a linha inteira do chat com fundo âmbar e
  texto escuro, e a aba também; apagado, o fundo normal com a marca e o nome
  em âmbar;
- um programa que não informa estado fica com o ponto azul parado nas duas
  fases, e nenhum quadro é agendado por causa dele;
- barra de contexto: `Estado: N/D │ Processo: em execução` para um agente que
  não informa; só o processo para um shell; o estado por extenso e na cor
  dele quando informado, com o progresso; o código de saída no erro;
- cabeçalho `▲ 1 aguardando · a` em âmbar, inclusive sem a barra lateral; a
  área de entrada dizendo onde responder;
- **o alerta em qualquer largura**: de 45 a 24 colunas o cabeçalho abre mão
  primeiro do nome do programa, depois do texto do alerta, e a marca com a
  contagem fica (`the_narrow_header_keeps_the_alert_at_every_width` percorre
  todas as larguras); abaixo do tamanho mínimo, a tela de "janela pequena
  demais" começa pelo alerta;
- um novo quadro só é agendado enquanto algo pisca **na tela**: trabalhando e
  aguardando, sim; ocioso e concluído, não; com o chat que pisca fora da tela,
  não; com a **aba** que pisca fora da barra de abas, também não.

Da Fase 5:

- janela de comandos em 80×24: linha de comando, dez opções, a marca do que
  ficou de fora (`↓ +14`), o pé com a sintaxe e a explicação, o cursor logo
  depois da barra; a lista acompanha a opção marcada;
- cores: comando utilizável em azul, o que pede outra seleção e o de fase
  futura apagados, a opção marcada com o fundo de seleção, a recusa em
  vermelho; nenhuma célula branca em nenhum estado;
- janelas de 24×8 a 120×40 com um nome maior que a janela e ideogramas: a
  linha rola, o fim do texto e o cursor ficam à vista;
- janela de leitura: a lista do `/help` rola até a última linha em qualquer
  tamanho de janela; o detalhe de um comando cabe sem rolagem;
- confirmação de encerrar um agente e a lista de agentes;
- formulário de sessão: o nome em cima e com o cursor, mostrando apagado o
  nome da pasta de partida; a linha "em branco: …" com o diretório que vale,
  cortado pelo começo se for comprido; `Enter` leva o cursor ao diretório e
  outro `Enter`, com ele em branco, cria a sessão ali;
- formulário de renomear: o chat pode ficar sem nome, e o formulário diz o que
  isso significa; a sessão não.

Da Fase 4:

- seletor com perfis: número, ícone, nome, o que o perfil pede ou por que está
  indisponível, a linha de teclas; com perfis demais a lista rola, mostra
  quantos ficaram de fora e acompanha o item escolhido;
- formulário de perfil em 80×24 com todos os campos, o cursor no campo em
  edição, as setas de um campo de escolha e a dica do valor; instruções de
  várias linhas com o cursor na linha certa; instruções longas rolam dentro
  do campo e nenhuma linha passa da borda; em janela baixa o conteúdo rola
  até o campo em foco e o rodapé com a dica continua à vista;
- **redução de confirmações em vermelho** no formulário, na janela de salvar
  (que lista as opções), no seletor e na barra de contexto da aba;
- barra de contexto com o modelo pedido marcado "(perfil)", o que não foi
  pedido como `N/D`, e o papel, que é o primeiro campo a sair em janela
  estreita;
- a confirmação de remover um perfil diz que as abas abertas continuam e que
  nada muda no CLI;
- as janelas novas entram na verificação de "nenhuma célula em branco";
- **um nome de perfil maior que a barra de abas** (55 letras, ou 30
  ideogramas) é cortado com `…` e a aba ativa continua desenhada e clicável,
  de 80 colunas até a largura mínima; uma segunda instância do mesmo perfil
  mantém o "2" depois do corte;
- o campo de instruções mantém o cursor à vista na linha em edição mesmo em
  janelas de 24×8, 24×10 e 30×9, onde só parte das linhas do campo cabe;
- a marca "+N linhas" aparece inteira, separada do texto, mesmo quando a
  linha está cheia de caracteres de duas colunas.

Das fases anteriores:

- nenhuma célula usa branco nem a cor padrão do hospedeiro, em todos os
  estados (terminal, navegação, entrada com e sem rascunho, chat vazio, sem
  barra lateral, seletor, ajuda, confirmação, formulários de chat, de sessão
  e de renomear, formulário com erro, resumo da sessão, remoção de chat e de
  sessão, CLT sem nenhuma sessão);
- sessões e chats (Fase 3): a linha da sessão mostra o resumo no painel, sem
  vazar o terminal de um chat, e o rodapé só anuncia o que vale para ela; o
  formulário de novo chat mostra campos, opções, a lista filtrada de branches
  e o destino do worktree, com o cursor no campo em edição; erro em vermelho;
  nome longo rola dentro do campo; o formulário cabe na janela mínima; as
  confirmações dizem o que é encerrado e o que fica como está; um chat de
  worktree é identificado na barra de contexto e no cabeçalho; sem sessões, a
  tela convida a criar uma;
- barra lateral: cada linha com indicador, número, nome e `+N`; a cor do
  indicador segue os processos; só o chat selecionado tem fundo de seleção; a
  lista rola para manter a seleção visível; nomes longos são truncados; some
  em janelas estreitas e a pedido, e então o cabeçalho mostra o chat;
- área de entrada: dica conforme o destino, texto digitado, cursor do
  hospedeiro na posição certa, crescimento sobre o painel **sem mudar o
  tamanho do PTY**, rolagem de rascunhos longos, quebra automática com o
  cursor sempre dentro da área, resumo `+N linhas` sem foco;
- mouse: clique em chat, em área vazia da barra, na área de entrada, no painel
  e nas abas gera a ação certa, e não atravessa janelas sobrepostas;
- a ajuda cabe em 80×24 e não corta texto em janelas estreitas;
- fora do painel, só aparecem as onze cores da identidade;
- em terminais de 256 cores, só cores indexadas;
- áreas clicáveis das abas coincidem com o que foi desenhado e não se
  sobrepõem; com abas demais, a ativa permanece visível;
- cursor do programa só no modo Terminal e nunca sob janelas sobrepostas;
- barra de contexto estreita mantém os campos mais importantes;
- janela pequena demais mostra uma mensagem em vez de um layout quebrado.

### Ponta a ponta (38)

O binário `clt` é executado em um PTY cujo "terminal do usuário" é o próprio
motor do projeto: ele envia teclas e cliques codificados como um emulador real
faria e lê a tela resultante. É o teste mais próximo do uso real que se pode
automatizar.

- Persistência (Fase 8, 2 testes): um `config.toml` com erro é relatado e
  não impede o CLT de abrir, e uma chave que ele define é recusada por
  `/settings` com a explicação inteira na janela; os prompts e o rascunho
  voltam depois de fechar e abrir o binário de verdade.
- Modelo e consumo (Fase 7,
  `model_tokens_and_usage_come_from_what_the_cli_reports`): um `codex` falso
  no `PATH` do teste, que escreve o título no formato pedido e responde a
  `debug models`; a barra de contexto do `clt` real mostra o modelo, o
  esforço, o contexto e os tokens; `/usage` abre a janela com os blocos;
  `/model` lista o que o CLI respondeu e a escolha aparece no aviso.
- Rajada de consultas (Fase 6,
  `a_program_that_floods_the_status_query_does_not_fill_the_log`): um
  programa consulta o estado sem parar e sem ler as respostas; o log do CLT
  fica com uma linha de descarte e menos de 16 KiB, e o `clt` sai
  normalmente.
- Estados (Fase 6,
  `the_state_an_agent_reports_reaches_the_screen_and_approval_stays_with_the_user`):
  um `codex` falso que informa estado; a barra mostra "ocioso"; trabalhando,
  o indicador do chat alterna de verdade entre cheio e vazado; concluído fica
  fixo; no pedido de aprovação a marca muda e o cabeçalho avisa; de outro
  chat, `a` leva até lá e para na Navegação; um prompt da área de entrada não
  é enviado e a tela do agente continua sem resposta; a resposta só chega
  quando digitada no terminal dele.
- Comandos (Fase 5): `/` abre a biblioteca, digitar filtra, `Tab` completa e
  `Enter` cria um chat; pelo prompt, `/list-agents` abre a janela de leitura e
  `//do programa` chega ao agente como `/do programa`; `/hire`, `/fire` (com a
  confirmação) e `/resume-agent` com um CLI falso.
- Nome dos chats (Fase 5,
  `a_chat_is_named_by_its_first_tab_and_renamed_by_command`): o agente
  simulado se dá um título e a barra lateral mostra o chat com esse nome;
  `/rename-chat` fixa; o título seguinte não troca; depois de sair e abrir de
  novo, os dois chats voltam com os nomes certos.
- Rajada de títulos (Fase 5,
  `a_flood_of_title_changes_does_not_freeze_the_interface`): um programa
  define um título de 40 KiB e passa a trocar de título sem parar; o `clt`
  continua atendendo ao teclado (abre e fecha a ajuda), dá ao chat um nome de
  tamanho normal e sai com `SIGTERM`, levando a rajada junto.
- Perfis (Fase 4): criar um perfil **digitando no formulário** (inclusive
  instruções de duas linhas e uma escolha de sandbox), abri-lo, conferir os
  argumentos que o CLI falso recebeu e a barra de contexto, enviar um prompt
  pela área de entrada, sair, reabrir com a mesma pasta de dados e abrir o
  perfil pelo nome com `--open`.
- Redução de confirmações (Fase 4): um perfil do Claude Code com
  `bypassPermissions` só é salvo com `s`; `Enter` na confirmação devolve ao
  formulário; depois de salvo, o seletor e a barra de contexto avisam.
- Shell direto (Fase 4): `t` abre um shell de verdade, e um agente entra ao
  lado no mesmo chat.
- `--open` com um nome desconhecido (Fase 4): o motivo aparece no rodapé ao
  abrir e na saída de erro ao terminar.
- O `PATH` dos testes não alcança nenhum CLI de agente (Fase 4).
- Sessão completa: abrir, digitar, redimensionar, tela alternativa, confirmar
  a saída; ao final, o terminal do usuário é restaurado (tela alternativa,
  colagem, foco e protocolo de teclado desfeitos) e o agente foi encerrado.
- `Esc` e as teclas de navegação chegam ao programa no modo Terminal;
  `Ctrl+]` devolve o controle.
- Troca de abas por clique e por teclado; a aba oculta recebe o novo tamanho.
- Abas de agente: um `codex` falso no `PATH` executa o simulador; as métricas
  sem fonte aparecem como `N/D`; agente não instalado é recusado com o motivo.
- `SIGTERM` no CLT encerra os filhos e restaura o terminal.
- Regressão da corrida entre redimensionamento e entrada (ADR-012).
- Fora de um terminal interativo, o `clt` recusa-se a iniciar com mensagem
  clara; diretório inválido é rejeitado.
- Área de entrada: escrever duas linhas com `Alt+Enter`, enviar com `Enter`,
  colar texto com quebras, recuperar pelo histórico, limpar com `Ctrl+C`,
  `Enter` vazio não envia nada.
- Foco por `Tab` e por clique em cada região; `Tab` não sai do modo Terminal.
- Chats: criar com `c` e `Enter`, ícone do agente e `+1` na linha do chat,
  voltar com `↑` com a tela preservada, selecionar com clique.
- Reinício (Fase 3): criar, renomear e remover chats pelo teclado, sair e
  abrir de novo com a mesma pasta de dados — nomes e números voltam, o chat
  removido não, e o próximo chat recebe o número seguinte.
- Confirmações (Fase 3, [ADR-034](DECISIONS.md#adr-034)): `Enter` cancela em
  vez de confirmar; um `s` imediato não confirma; depois da pausa, confirma.
  Teclas digitadas logo depois de o programa em foco terminar são
  descartadas.
- Git que não termina (Fase 3): com um hook `sleep 30`, o formulário mostra
  "criando a branch…" e "Esc Interromper"; texto e `Enter` não passam;
  `Ctrl+C` avisa, `Esc` interrompe, e o `clt` continua respondendo e sai
  normalmente.
- Hook que escreve no terminal (Fase 3): o rabisco não fica na tela, porque o
  quadro seguinte à operação é repintado por inteiro.
- Worktree (Fase 3): em um repositório temporário, criar um chat em worktree
  pelo formulário, abrir um shell nele e criar um arquivo — o arquivo aparece
  no worktree e não no projeto, que continua na `main`; remover o chat encerra
  o shell e deixa worktree, branch e arquivo onde estavam.
- Segunda sessão (Fase 3): criar com `S` para outro diretório, criar um chat
  nela, removê-la com confirmação; o diretório não é tocado.
- Sessão sem diretório (Fase 5): `/department Scalare` e `Enter` no diretório
  em branco criam a sessão no diretório em que o `clt` foi aberto, ao lado da
  que já existia; ao abrir de novo ali, nenhuma sessão é criada e a seleção
  volta para a usada por último.
- Barra lateral: `b` devolve as colunas ao programa (o PTY muda de 75 para 100
  colunas e volta); janela estreita começa sem ela.
- Com um diálogo aberto no agente simulado, o prompt não o confirma; o usuário
  vai ao terminal e responde por conta própria.

## O simulador (`clt sim`)

| Cenário | Comportamento |
|---|---|
| `agent` | Prompt `sim>`; responde em maiúsculas. Comandos: `/exit [código]`, `/size`, `/alt`, `/approve`, `/title`, `/bell`, `/stream N [largura]`. Da Fase 6: `/ask` (pergunta e espera a resposta), `/work` (trabalha até a próxima linha), `/fail`, `/report <corpo>` (um relato OSC 7501 qualquer, inclusive inválido), `/progress <args>` (OSC 9;4), `/notify <texto>` (OSC 9), `/prompt-mark` (OSC 133;A), `/reset` |
| `agent --status` | O mesmo, informando o próprio estado pelo OSC 7501: ocioso ao abrir, trabalhando e concluído em volta de cada resposta, bloqueado em `/approve` e `/ask`, erro em `/fail` |
| `status-query [--st]` | Faz o que os agentes fazem ao iniciar: manda a consulta de estado e, em seguida, o pedido de atributos; imprime o que recebeu, na ordem; sai com erro se a resposta à consulta não vier antes |
| `silent` | Fica em execução sem escrever nada |
| `composer` | Campo de prompt como o dos agentes reais: modo bruto, colagem delimitada, ecoa o rascunho, `Enter` envia e responde `ENVIADO n [k linha(s)]: …`. O comando `/dialogo` abre um pedido de confirmação que ignora texto colado e é confirmado por `Enter` (ou recusado com `n`) |
| `stream` | Emite N linhas coloridas, com atraso opcional, e termina |
| `echo` | Modo bruto: escreve "eco pronto" quando entra nele, devolve cada byte recebido e sai com `Ctrl+D` |
| `query` | Consulta posição do cursor e atributos; sai com erro se não houver resposta |
| `size` | Imprime o tamanho do terminal a cada mudança |

## Defeitos encontrados pelos testes

Vale registrar, porque mostram que a estratégia funciona:

| Defeito | Como apareceu | Correção |
|---|---|---|
| Teclas retidas quando chegam junto com um redimensionamento | dois testes de ponta a ponta | fonte de eventos por `poll(2)` (ADR-012) |
| Quadros visíveis pela metade | testes intermitentes (1 falha em ~5 execuções) | atualização sincronizada + buffer (ADR-013) |
| Aviso de "processo encerrado" ao fechar uma aba de propósito | validação manual com o Codex | saída de terminal sem aba não gera aviso |
| Barras cortavam campos importantes em janelas estreitas | validação manual | campos e dicas entram por prioridade |
| O Enter de um prompt confirmaria a opção padrão de um diálogo do agente | validação manual com Claude Code e Antigravity (Fase 2) | o Enter só segue se a tela reagir ao texto (ADR-020) |
| Emulador e threads não eram liberados ao fechar um terminal | o benchmark: o encerramento ficou 13 vezes mais rápido de uma execução para outra, sem motivo | referência fraca na thread escritora; teste de regressão que falha com o defeito |
| Quebra de linha deixava o cursor fora da área de entrada | teste de propriedade do editor | a última coluna fica reservada para o cursor |
| Um teste da Fase 1 falhava cerca de 1 vez em 35 | repetição da bateria | o teste lia a tela logo após o processo sair, antes de a última saída ser lida; passou a esperar pelo texto. Era defeito do teste, não do motor |
| Campo de formulário entrava em pânico com o cursor depois de um acento | teste de unidade do campo (Fase 3) | o recorte do texto respeita os limites de caractere |
| A confirmação de remoção citava a branch gravada na criação do chat, mesmo depois de trocada no terminal | validação manual (Fase 3) | a janela não cita mais uma branch pelo nome |
| Caminho do worktree gravado com `/` no fim | validação manual (Fase 3) | corrigido; teste de aplicação confere |
| Textos cortados sem indicação: dica da nova branch, caminho longo no resumo da sessão e no formulário, uma linha da ajuda | validação manual (Fase 3) | dica em duas linhas; caminhos mostram o fim, com `…` no começo; texto da ajuda encurtado |
| Uma tecla em cada ~100 levava até 16 ms para aparecer, em vez de ~1,5 ms | o benchmark (Fase 3): p99 de 12,9 ms contra 1,6 ms da Fase 2 | a releitura periódica da branch desenhava um quadro vazio, e o limite de 60 quadros/s segurava a tecla seguinte; a releitura só redesenha se a branch mudou |
| `--open`/`--exec` abriam o programa no diretório do chat usado por último, não no pedido | revisão independente do código (Fase 3) | os terminais da linha de comando nascem no diretório de partida; teste de aplicação |
| Texto digitado para um programa que terminou virava comandos, e podia remover um chat (`d` … `s`) | revisão independente (Fase 3) | teclas atrasadas descartadas; confirmação só com `s` deliberado (ADR-034); testes nos dois níveis |
| Uma operação do Git que não terminasse (hook parado) prendia a interface, sem saída | revisão independente (Fase 3) | operação interrompível com `Esc`; testes com hook real nos três níveis |
| Depois de qualquer operação do Git, o `clt` encerrava com "a posição do cursor não pôde ser lida" | teste de ponta a ponta, ao introduzir a repintura da tela (Fase 3) | `Terminal::clear` da biblioteca consulta o cursor pelo terminal e disputa a entrada com o leitor de eventos; a repintura passou a ser feita por um redimensionamento para o mesmo tamanho. Nunca chegou a uma versão entregue |
| Fechar uma aba e sair em menos de 1,5 s podia deixar vivo um processo que ignora `SIGHUP` | revisão independente (Fase 3) | a saída do CLT também espera e força o fim dos terminais fechados há pouco; teste de motor |
| Abrir `clt` dentro de um worktree de chat criava uma sessão nova para ele | revisão independente (Fase 3) | o diretório de trabalho de um chat seleciona esse chat |
| Erros do Git em um repositório que ele recusa apareciam como "não é um repositório"; variáveis `GIT_DIR` do shell desviavam as operações; branch com nome de tag aparecia como `heads/x` | revisão independente (Fase 3) | corrigidos em `git.rs`, cada um com teste |
| Renomear um chat removido por outra instância dizia que deu certo | revisão independente (Fase 3) | o banco confere quantos registros mudou |
| Um modo do Claude Code (`dontAsk`) estava classificado como "reduz confirmações", com uma descrição que eu não tinha conferido | leitura da documentação oficial, antes de qualquer teste (Fase 4) | o modo **nega** o que não está pré-aprovado; classificação e descrições de todas as opções refeitas a partir da documentação |
| Dicas do formulário de perfil maiores que a janela eram cortadas | teste de unidade novo, que mede todas (Fase 4) | textos encurtados; o teste falha se alguma passar de 72 colunas |
| O CLI falso dos testes numerava duas chamadas simultâneas com o mesmo número | um teste de aplicação que falhava de vez em quando (Fase 4) | a numeração passou a ser reservada com `mkdir`, que é atômico. Era defeito do teste |
| Dois testes só passavam porque `codex`, `claude` e `agy` estão instalados nesta máquina; e um teste que pressionasse `Enter` no seletor abriria um agente real | um teste de inspeção meu iniciou o Codex real (Fase 4, ver a validação manual) | caminho de busca vazio para a aplicação em teste e `PATH` mínimo para o binário em teste; os dois testes passaram a afirmar o que vale sem CLI nenhum |
| Opções que reduzem confirmações passavam sem aviso quando escritas em "Argumentos": `--yolo` e `--not-so-yolo` (apelidos do Codex que a ajuda não lista), `-c approvals_reviewer`, `--allowedTools` e `--settings` com JSON (Claude Code), opções de um traço só (Antigravity), opções de um CLI em perfil de outro provedor, comando dentro de `sh -c '…'` | revisão independente (Fase 4); cada apelido conferido no código-fonte ou na ajuda antes de entrar | detecção ampliada ([ADR-038](DECISIONS.md#adr-038)); testes de unidade e de aplicação; o que continua fora do alcance está listado na ADR |
| Credenciais ainda podiam ser gravadas: nomes como `PGPASSWORD`, `MYSQL_PWD`, `GH_PAT`, `OPENAIKEY`; qualquer segredo no valor de uma variável de nome neutro; e o campo "Argumentos" não era conferido | revisão independente (Fase 4) | recusa pelo nome (regra mais larga) e pelo formato do valor e dos argumentos ([ADR-039](DECISIONS.md#adr-039)); testes |
| Trocar o provedor ou o executável de um perfil que já reduzia confirmações não perguntava de novo | revisão independente (Fase 4) | o "sim" vale para aquele CLI; teste de aplicação |
| Uma aba com nome maior que a barra não era desenhada (só a marca `›`), e não podia ser clicada | revisão independente (Fase 4) | o nome é cortado com `…`; teste de renderização com letras e ideogramas |
| Uma linha do banco com tipo de coluna errado impedia o CLT de abrir; linhas lidas do banco não passavam pela validação do formulário; duas instâncias abrindo um banco antigo ao mesmo tempo podiam falhar com "table profiles already exists" | revisão independente (Fase 4) | linhas ilegíveis ou inválidas ficam de fora, com aviso; índice único no nome; migração em uma transação só ([ADR-035](DECISIONS.md#adr-035)); testes |
| Duas instâncias do CLT abrindo o banco ao mesmo tempo: uma podia encerrar com "database is locked" | o teste novo de migração simultânea, que falhou 2 vezes em 10 execuções da bateria (Fase 4). O defeito vinha da Fase 3 | o SQLite não espera na troca para o modo WAL quando duas conexões a pedem juntas; o CLT passou a esperar e tentar de novo, pelo mesmo prazo das outras operações. O teste foi repetido 600 vezes sem falha |
| Uma entrada vazia ou relativa no `PATH` fazia o CLT procurar o CLI no diretório corrente | revisão independente (Fase 4) | só diretórios absolutos são pesquisados; teste |
| No formulário de perfil, a marca "+N linhas" caía sobre o fim de uma linha cheia (e perdia o `+` depois de um caractere largo); em janelas de 24×8 a 30×9 o campo de instruções ficava sem cursor | revisão independente (Fase 4) | a linha reserva o espaço da marca; a rolagem do campo considera só as linhas visíveis; testes de renderização |
| Um caminho no começo de um prompt (`/etc/hosts tem um erro`) abria a janela de comandos | teste de aplicação (Fase 5) | a primeira palavra com outra barra é um prompt ([ADR-045](DECISIONS.md#adr-045)) |
| Salvar um perfil pelo seletor voltava com o Shell marcado, e não o perfil salvo | testes de aplicação da Fase 4, ao ligar os comandos (Fase 5) | o perfil salvo tem preferência sobre o item de onde se veio |
| A lista do `/list-agents` cortava o motivo de um perfil indisponível | teste de ponta a ponta (Fase 5) | a lista usa o mesmo texto do seletor, e a janela não reserva mais uma linha vazia |
| "O comando para criar uma sessão não mostra onde pôr o nome": o formulário abria no diretório, e a lista da janela de comandos ficava vazia depois de completar `/create-session` | relato do usuário, usando o binário (Fase 5) | o nome é o primeiro campo, com o cursor; a janela diz onde digitar ([ADR-050](DECISIONS.md#adr-050)); testes nos três níveis |
| Descrições de `/effort` e `/context` e uma linha da ajuda do `/resume-agent` apareciam cortadas | validação manual em 80×24 (Fase 5); o teste que deveria pegar somava larguras sem a fase e os apelidos | textos encurtados; o teste passou a medir o texto que é mostrado |
| `Enter` executava um comando diferente do que estava escrito: com `/remove-session Foo` e o cursor depois de `/re`, executava `/rename-session Foo` e renomeava a sessão sem perguntar; `/quit` com o cursor no começo abria a ajuda | revisão independente (Fase 5) | uma opção da lista só substitui o texto se foi escolhida com as setas ou se o cursor está no fim do trecho ([ADR-046](DECISIONS.md#adr-046)); testes |
| De dois perfis que começam igual, `/add-agent Dev Backend ` abria o outro: a busca só considerava a primeira palavra do argumento | revisão independente (Fase 5) | um argumento de várias palavras é um trecho só; testes de unidade e de aplicação |
| **Um programa travava a interface**: com um título de 40 KiB e uma rajada de trocas de título, o `clt` ficava sem teclado, sem desenho e sem atender a `SIGTERM` | suspeita da revisão independente (Fase 5), reproduzida com o binário; com título curto ou rajada de campainhas não acontecia — o defeito era do nome automático | título guardado com no máximo 1024 bytes, avisos de título agrupados, laço principal com lote limitado ([ADR-049](DECISIONS.md#adr-049)); testes de motor e de ponta a ponta |
| Um título com um caractere de megabytes (uma letra e um milhão de acentos) virava um nome de chat de megabytes, gravado no banco | revisão independente (Fase 5) | nomes limitados também em bytes; o nome automático para em caracteres com marcas empilhadas; testes |
| Com duas instâncias do CLT, o título de uma aba podia ser gravado por cima do nome que o usuário tinha escolhido na outra | revisão independente (Fase 5) | o nome automático só é gravado se o banco ainda o tem como automático; testes no banco e na aplicação |
| `/close-terminal 0`, com dez abas, fechava a aba 10: `Enter` completava um número com outro que o contém | revisão independente (Fase 5) | um número nunca é completado; teste |
| Um texto de várias linhas colado depois de `/` na área de entrada ia para o rascunho em uma linha só | revisão independente (Fase 5) | vai para o rascunho como foi colado; teste |
| Um agente que caísse com erro enquanto a confirmação de `/stop-agent` estava aberta ficava marcado como "encerrado a pedido", e a falha sumia do indicador do chat | revisão independente (Fase 5) | só é marcado o que ainda estava em execução; teste |
| Pedido do usuário: sem diretório informado, a sessão deveria ficar onde o `clt` foi aberto; o formulário recusava ("informe o diretório do projeto") | relato do usuário (Fase 5) | diretório em branco é o de partida; para valer no caso comum, um diretório aceita várias sessões ([ADR-052](DECISIONS.md#adr-052)); testes nos quatro níveis |
| **A migração para o esquema 4 apagaria todos os chats** se rodasse com as chaves estrangeiras ligadas: apagar a tabela antiga de sessões leva os chats em cascata | previsto ao escrever a migração e confirmado quebrando o código de propósito (Fase 5): sem desligar as chaves, a primeira trava recusa; sem ela, a segunda acusa "os chats não ficaram como estavam" e desfaz tudo | as chaves são desligadas antes, conferidas, e os chats são contados e conferidos antes de gravar; em qualquer diferença o banco fica como estava |
| Teste do motor `control_keys_reach_the_program` falhava de vez em quando (1 em 10 execuções da bateria; 132 em 256 com 64 cópias em paralelo): digitava antes de o simulador entrar em modo bruto, quando quem ecoa é o sistema e o `Ctrl+D` é engolido. Defeito do teste, desde a Fase 1 | 10 execuções seguidas da bateria (Fase 5), reproduzido sob carga | o simulador avisa "eco pronto" e os testes esperam o aviso; 0 falhas em 256 sob a mesma carga |
| **Um resultado novo podia ser dado por visto sem ninguém ter visto.** Ao enviar uma tecla, uma colagem ou um prompt, o CLT marcava o resultado anterior como visto **depois** de enviar; se o agente respondesse nesse intervalo (microssegundos), o "concluído" novo era apagado junto e o chat ficava "ocioso" | teste de aplicação repetido sob carga (Fase 6): 3 falhas em 656 execuções, todas "tempo esgotado esperando: estado Completed" | a marca de visto passou a ser feita antes do envio, nos quatro caminhos (tecla, colagem, prompt, clique repassado ao programa). Depois: 0 falhas em 768 execuções. Não há teste que force a janela — ela fica entre duas linhas de código —; a evidência é a repetição sob carga |
| Teste do motor supunha que o programa ainda não tinha escrito nada no instante seguinte a ser aberto | o próprio teste, sob carga (Fase 6): 8 falhas em 1216 execuções | a suposição saiu do teste: não era o que ele verifica. Defeito do teste, não do CLT |
| Um chat com um comando calado aparecia como "iniciando" para sempre | teste de ponta a ponta antigo, ao ligar os estados (Fase 6) | "iniciando" passou a existir só para agentes; um comando comum sem relato está "em execução" ([ADR-055](DECISIONS.md#adr-055)) |
| O aviso "aguardando aprovação · Enter abre o terminal" continuava no rodapé depois de o usuário responder ao pedido | validação manual com o agente simulado (Fase 6) | um aviso que fala do estado de uma aba sai da tela quando esse estado muda; teste de aplicação |
| **A contagem de bytes passou a mudar antes de a tela ser atualizada.** Para um teste meu, inverti nesta fase a ordem entre "contar" e "aplicar à tela"; quem espera a tela nova olhando a contagem passou a ver, às vezes, a tela antiga — e não olhava de novo | o benchmark (Fase 6): a medição de latência de tecla ficou parada até estourar o prazo | dois sinais, cada um com a ordem que o seu uso exige: a contagem volta a mudar depois da tela, e uma marca "já escreveu" vale antes dela; teste de motor que falha na primeira tecla com a ordem invertida. Nunca chegou a uma versão entregue; dentro do CLT nada usava a contagem desse jeito |
| Dois testes de aplicação liam o aviso "encerrado…" logo que o processo terminava, antes de a aplicação receber o evento do fim (1 em 10 execuções; 1 em 256 sob carga). Defeito dos testes | idem | os testes esperam o aviso; 0 falhas em 384 sob a mesma carga |
| **O Enter de um prompt confirmava um pedido de aprovação aberto durante o envio.** O estado só era conferido quando o usuário enviava; o texto saía, e o Enter saía 150 ms depois sem olhar de novo. Um agente que abrisse um pedido nesse intervalo — ou por causa de um prompt enviado logo antes — tinha o pedido respondido com a opção padrão | revisão independente (Fase 6), que reproduziu com um programa de teste; contraria o "não aprovar automaticamente" | a thread que escreve no agente confere o estado antes do texto e **antes do Enter**, e espera o efeito de um prompt antes de escrever o seguinte ([ADR-059](DECISIONS.md#adr-059)); testes de unidade, de motor e de aplicação, cada um conferido contra o código sem a correção |
| Um programa que consultasse o estado sem ler as respostas enchia o log do CLT: uma linha por resposta descartada, 2 GB por minuto. O mesmo valia, desde a Fase 1, para as respostas do emulador | revisão independente (Fase 6), medido por ela | o descarte é registrado uma vez por terminal; teste de ponta a ponta |
| Entre 24 e 44 colunas, nada na tela dizia que um agente de outro chat esperava o usuário: o cabeçalho dava preferência ao nome do programa, e a barra lateral já não cabe nessa largura | revisão independente (Fase 6) | o alerta tem prioridade sobre o nome e aparece até na tela de "janela pequena demais"; teste que percorre todas as larguras |
| O aviso de "pede aprovação" se perdia quando a fila de eventos estava cheia (2 a 4 vezes em 12, com outra aba tocando a campainha sem parar): o aviso que não cabia era esquecido, e a campainha não tinha limite de avisos pendentes | revisão independente (Fase 6) | o aviso que não cabe fica armado e é refeito; a campainha passou a ter um aviso pendente, como os outros; testes de unidade, motor e aplicação |
| O texto de um programa podia fechar as aspas do aviso e continuar a frase como se fosse o CLT (`ok” · CLT: erro interno…`); uma letra com centenas de acentos era aceita | revisão independente (Fase 6) | aspas do texto viram apóstrofos; no máximo quatro marcas por letra; testes |
| Fora do terminal do agente, a roda do mouse virava setas em um programa de tela cheia, e um clique era entregue a um programa que lê o mouse — com um pedido de aprovação aberto, mudavam a opção marcada ou acionavam o que estivesse sob o ponteiro | revisão independente (Fase 6) | com um pedido aberto, o mouse só traz o foco ([ADR-059](DECISIONS.md#adr-059)); teste de aplicação |
| `OSC 9;4;1` sem percentual aparecia como "trabalhando 0%" — um número que o programa não informou | revisão independente (Fase 6) | sem número, só "trabalhando"; testes |
| Uma aba que pisca, mas não coube na barra de abas, acordava o CLT duas vezes por segundo sem nada mudar na tela | revisão independente (Fase 6) | só o que foi desenhado agenda o quadro seguinte; teste de renderização |
| O teste da legenda dos indicadores passava mesmo com a legenda errada (conferia só o primeiro caractere de cada linha), e a legenda dizia "âmbar" onde o resto do programa diz "laranja" | revisão independente (Fase 6) | a legenda é ligada ao estado, e o teste compara marca, cor e pisca-pisca com o desenho |
| Dois testes de ponta a ponta supunham uma ordem que a máquina carregada não respeita: um lia a tela do terminal logo que o `clt` terminava, antes de a última escrita dele ser lida (o mesmo engano de um teste da Fase 1, já corrigido lá); outro interrompia o Git supondo que a branch já tinha sido trocada. Defeitos dos testes, das Fases 1 e 3 | uma das dez rodadas da bateria (Fase 6), reproduzido com oito baterias em paralelo: 1 falha em 80 | o primeiro espera a tela; no segundo o hook avisa que começou, e só então vem a interrupção; 0 falhas em 96 sob a mesma carga |
| **Os números de uma conversa do Codex continuavam na tela depois de o usuário trocar de conversa dentro do Codex** (`/new`, `/resume`): o arquivo de sessão já encontrado era reutilizado sem conferir se era o da conversa atual | revisão independente (Fase 7) | o arquivo só serve se o nome dele traz o identificador da conversa; ao mudar de conversa, o que foi lido da anterior é largado; testes de unidade e de aplicação, conferidos contra o código sem a correção |
| O total do primeiro pedaço de um transcrito do Claude Code maior que uma leitura (8 MiB) era mostrado como se fosse o da sessão, e a leitura só continuava no evento seguinte | revisão independente (Fase 7) | a leitura continua sozinha até o fim, e nenhum número parcial é mostrado; `/usage` diz que o arquivo ainda está sendo lido; testes nos dois níveis, o de aplicação conferido contra o código sem a correção |
| Um número que o CLI não gravou no arquivo de sessão virava zero — um valor que ninguém informou; e somas de números do arquivo podiam estourar | revisão independente (Fase 7) | o que falta fica desconhecido (N/D); as somas param no máximo; testes |
| Uma data com campos negativos em um arquivo de sessão derrubava quem a lia; e uma pergunta ao CLI que quebrasse por dentro deixava a janela "perguntando" para sempre | revisão independente (Fase 7) | campos de data só com dígitos; uma falha interna da pergunta vira uma resposta de erro; testes |
| A opção marcada com as setas na lista de modelos mudava quando a resposta do CLI chegava: a marca seguia a posição, e não o item — `Enter` gravaria outro modelo | revisão independente (Fase 7) | a marca segue o item; teste de aplicação, conferido contra o código sem a correção |
| Dois perfis do mesmo CLI com ambientes diferentes (duas contas) viam a lista de modelos e os limites um do outro | revisão independente (Fase 7) | a resposta guardada vale para provedor, executável **e ambiente do perfil**; teste de aplicação |
| Uma resposta do CLI maior que o limite era relatada como "o CLI foi interrompido"; e um processo deixado para trás segurando a saída fazia a resposta, já completa, ser descartada | revisão independente (Fase 7) | o tamanho é conferido primeiro; a resposta é tomada ao fim do prazo de escoamento, mesmo com a saída ainda aberta; testes de unidade |
| Um processo com nome que não é UTF-8 sumia do uso local | revisão independente (Fase 7) | `/proc/<pid>/stat` é lido como bytes; teste |
| Uma conversa do Codex chamada, por exemplo, "Budget 40% left" era lida como um limite da conta | revisão independente (Fase 7); a regra foi conferida no código-fonte do Codex 0.180: o último item do título é sempre o nome ou o identificador da conversa | o último item fica reservado para o nome; teste |
| Um perfil que dá outro `HOME` ao CLI ficava com tudo em N/D e com um motivo enganoso: o CLT procurava o arquivo de sessão no diretório pessoal comum | revisão independente (Fase 7) | a pasta de dados segue o `HOME` do perfil; teste de aplicação |
| Frases da janela de uso afirmavam mais do que se sabe ("não são um valor cobrado"); um rótulo de limite aparecia cortado; o aviso de espera da lista terminava em "…." | validação manual com os CLIs reais (Fase 7) | frases reescritas ("não são, por si, um valor cobrado"; "não são necessariamente um valor cobrado"); coluna de rótulos mais larga; pontuação |
| **O CLI falso dos testes ainda numerava duas chamadas simultâneas com o mesmo número.** A correção da Fase 4 supunha um `mkdir` atômico; o desta máquina (uutils coreutils 0.10, o padrão do Ubuntu recente) confere se o diretório existe e só depois o cria — se outro processo o cria nesse intervalo, termina com sucesso. Defeito do teste | bateria de aplicação sob carga (Fase 7): 2 a 3 falhas em 96 a 160 execuções, sempre no teste que abre dois agentes em seguida. As pastas temporárias mostraram uma chamada só gravada; um diagnóstico temporário mostrou o `mv` da outra falhando; reproduzido fora dos testes (4 em 400 disputas) | o número é reservado pelo próprio shell, com criação exclusiva (`set -C`; no dash, `O_EXCL`): 0 em 2000 disputas |
| A espera por um estado, nos testes de aplicação, olhava o terminal, e não o que a aplicação já tinha registrado: com a máquina carregada, o teste seguia antes de o evento ser tratado, o programa mudava de estado de novo, e a aplicação nunca via o estado do meio — nem avisava do seguinte. Defeito dos testes, desde a Fase 6 | idem: 1 falha em 160 execuções | a espera exige os dois (`Tab::noted_state`, só de leitura). O que isso mostra do CLT está em "O que não está coberto" |
| Um teste de prompt da Fase 6 esperava o aviso "não enviado" depois de entregar os eventos; quando o agente abria o pedido antes do envio, o prompt era recusado na hora, e o aviso do pedido tomava o lugar do aviso da recusa. Defeito do teste | idem: 1 a 6 falhas em 96 execuções; um registro de todos os avisos, acrescentado ao teste, mostrou a troca | o teste lê o aviso da recusa no momento em que ela acontece |
| Um teste novo desta fase contava com quantas leituras de um arquivo cabem entre dois passos. Defeito do teste | idem: 1 falha em 96 execuções | o teste aceita qualquer número de leituras; o que ele recusa é um total parcial |
| **A retomada de uma aba do Codex fechada sem mensagens terminava em erro.** O CLT pedia `codex resume <id>`, e o Codex respondia "No saved session found": ele não grava uma sessão sem mensagens quando é encerrado por quem o abriu. A suposição contrária vinha de um teste em que o Codex tinha sido fechado com `Ctrl+C` | validação manual com o Codex real (Fase 8), com o binário quase final | o CLT procura o arquivo da sessão antes; se a procura viu tudo e não achou, abre uma conversa nova e avisa; testes nos dois níveis; conferido de novo com o CLI real |
| O modelo informado sumia da aba guardada quando o Codex terminava por conta própria: ele devolve o título do terminal ao sair, e o "desconhecido" era gravado por cima | idem | o que o CLI informou de uma conversa não é trocado por nada; teste de aplicação |
| A retomada decidia pelo provedor da aba guardada e abria pelo do perfil atual: um perfil editado para outro CLI recebia o identificador de uma conversa que não é dele, e o rodapé dizia "retomar a conversa desta aba" | revisão independente (Fase 8) | a retomada é recusada; teste de aplicação |
| Ao sair, cada CLT gravava o rascunho e a aba ativa de todos os chats, inclusive os que não tocou: o último a sair apagava o rascunho escrito em outro | revisão independente (Fase 8) | só o que mudou, e só dos chats com abas aqui; testes |
| Registrar uma aba lia a posição antes de gravar, em uma transação comum: com outro CLT gravando no meio, falhava na hora ("database is locked") em vez de esperar, e a aba não voltava na próxima vez | revisão independente (Fase 8), que reproduziu o comportamento do SQLite à parte | toda transação de escrita pede a trava primeiro; teste com duas conexões, que falha com o código anterior |
| Uma aba de processo encerrado, ainda na tela de um CLT, aparecia como guardada em outro CLT aberto depois, que podia fechá-la sem confirmação ou retomá-la; e duas instâncias com a mesma aba guardada podiam retomá-la ao mesmo tempo | revisão independente (Fase 8) | a aba é do CLT que a tem na tela até ser fechada ou ele sair; testes no banco e na aplicação |
| Com um perfil cujos argumentos escolhem a conversa (`--continue`, `--session-id`), o cartão prometia e o rodapé afirmava a retomada da conversa da aba, sem que `--resume` fosse pedido | revisão independente (Fase 8) | o adaptador responde se o perfil escolhe a conversa; cartão e rodapé dizem isso; teste |
| O rascunho guardado não era apagado ao ser enviado: depois de um CLT interrompido, voltava como se não tivesse sido enviado | revisão independente (Fase 8) | apagado do banco no envio; teste |
| Fechar a execução anterior e registrar a nova, em uma retomada, eram duas gravações, e a falha da primeira era ignorada: podiam ficar duas abas guardadas para uma conversa | revisão independente (Fase 8) | uma transação; teste |
| `/usage` aplicava o limite de 20 antes de tirar as execuções em andamento: mostrava menos, sem dizer que havia mais | revisão independente (Fase 8) | o filtro é da consulta; teste |
| O "prompt inicial" guardado era a linha mais antiga, que podia ser um `/comando`; e, só com comandos, a regra que o preservava impedia o histórico de ser aparado | revisão independente (Fase 8); o segundo, ao escrever o teste da correção | o primeiro que não é linha de comando; teste |
| Uma gravação do que o agente informa, falhando, era tentada de novo a cada mudança, cada vez esperando o banco por até 2 s na thread da interface | revisão independente (Fase 8) | depois de uma falha, espera o intervalo; teste de unidade da regra |
| Um erro de leitura das abas guardadas, dos rascunhos ou das configurações impedia o CLT de abrir | revisão independente (Fase 8) | o CLT abre sem o que não pôde ler, e diz; uma célula ilegível tira só a linha dela; testes |
| A janela `/settings` cortava a explicação de cada chave; a recusa de uma chave definida no arquivo aparecia cortada; `/usage` cortava a linha de uma execução anterior; o cartão da aba guardada afirmava que o CLI tinha guardado a conversa sem conferir; não havia aviso das abas deixadas com outro CLT; uma execução interrompida aparecia com hora de término e duração inventadas | validação manual (Fase 8) | explicações na largura toda; textos mais curtos; duas linhas por execução; cartão reescrito; aviso de abertura; "fim não registrado", sem duração |

## Validação manual com agentes reais

Feita em 2026-12-28. O `clt` roda em uma janela destacada do tmux, em um
servidor tmux isolado, com ambiente limpo e `CLT_HOME` temporário; a tela é
lida com `tmux capture-pane` e a saída bruta do agente é gravada com
`CLT_PTY_DUMP`.

```sh
env -i HOME="$HOME" PATH="$PATH" TERM=xterm-256color LANG=C.UTF-8 \
    CLT_HOME=/tmp/clt-teste CLT_PTY_DUMP=/tmp/clt-teste/dump \
  tmux -L clt-teste -f /dev/null -u new-session -d -x 110 -y 32 \
    'clt --open codex'
tmux -L clt-teste capture-pane -p -t 0        # ler a tela
tmux -L clt-teste send-keys -t 0 'texto' Enter # digitar
```

### Codex CLI 0.180.0 — portão da Fase 1

| Item da Fase 1 | Resultado |
|---|---|
| Executar o Codex em um painel Ratatui | **OK** — interface completa desenhada, incluindo o painel de avisos (F2) |
| Enviar entradas | **OK** — um prompt digitado e enviado; resposta recebida e desenhada |
| Redimensionamento | **OK** — 110×32 → 90×24, o Codex redesenhou no novo tamanho |
| Saída contínua | **OK** — 300 mil linhas em um shell na aba ao lado, com o Codex aberto; rolagem do histórico funcionando |
| Tela preservada ao trocar de aba | **OK** |
| Encerramento | **OK** — confirmação exigida; processo e grupo encerrados por `SIGHUP`; outros processos `codex` da máquina não foram afetados |
| Fidelidade da emulação | **OK** — os mesmos bytes reproduzidos no tmux e no emulador do CLT geraram telas idênticas |

### Claude Code 2.1.358 e Antigravity CLI 1.6.4

Abrem, desenham o diálogo de confiança corretamente e recebem teclas (`Enter`;
seta + `Enter`). O diálogo foi **recusado** nos dois casos, para não gravar uma
autorização na sua configuração; o término do processo foi detectado com o
código de saída correto. A interface principal dos dois **não foi exercitada**.

### Fase 2 — área de entrada com os agentes reais

Mesmo método, janela de 130×36.

| Verificação | Resultado |
|---|---|
| Codex: prompt de duas linhas escrito na área de entrada (`Alt+Enter` entre elas) e enviado com `Enter` | **OK** — chegou como uma mensagem só, o compositor do Codex ficou vazio e a resposta veio |
| Codex: prompt de uma linha | **OK** |
| Codex: prompt de duas linhas de novo, já com a retenção do Enter ativa ([ADR-020](DECISIONS.md#adr-020)) | **OK** — o Codex reagiu ao texto, o Enter seguiu e a resposta veio; nenhum aviso de retenção no log |
| Codex: histórico (`↑`), limpar (`Ctrl+C`), ciclo de foco, novo chat, voltar ao chat com a tela preservada | **OK** |
| Codex: ocultar e mostrar a barra lateral | **OK** — o Codex redesenhou em 130 e em 102 colunas |
| Encerramento | **OK** — confirmação exigida; nenhum processo `codex` novo restou; os que já existiam na máquina não foram tocados |
| Claude Code, diálogo de confiança aberto: texto colado, sem Enter | a tela não muda |
| Claude Code, diálogo aberto: prompt enviado pela área de entrada | **OK** — o Enter foi retido, o diálogo continuou aberto e o rodapé avisou |
| Antigravity, diálogo de confiança aberto (padrão "Yes"): texto colado, sem Enter | a tela e o cursor não mudam |

O que **não** foi feito, de propósito: enviar um prompt completo com o diálogo
do Antigravity aberto. Se a proteção falhasse, o Enter aceitaria a confiança na
pasta em seu nome. A evidência para esse caso é indireta: a tela não muda com o
texto, e é exatamente isso que retém o Enter.

Nenhum diálogo de confiança foi aceito; `~/.claude.json` continua sem registro
para a pasta do projeto. Os três prompts ao Codex pediam uma palavra de
resposta e não executaram comandos.

### Fase 3 — sessões, chats e Git com o binário real

Feita em 2026-12-28 com o binário de release, no mesmo arranjo (tmux isolado,
ambiente limpo, `CLT_HOME` temporário), em um repositório Git descartável com
as branches `main`, `dev` e `feature/carrinho`. Nenhum agente real foi aberto:
só shells.

| Passo | Resultado observado |
|---|---|
| Abrir `clt` no repositório, sem dados anteriores | sessão `loja` e chat 01 criados; barra de contexto com `Branch: main` |
| `c`, nome "Carrinho", worktree isolado, branch `feature/carrinho` | o formulário mostra "branch existente" e a pasta de destino; chat 02 criado; `git worktree list` passa a mostrar a pasta em `…/worktrees/loja-1/feature-carrinho` |
| Shell no chat 02: `pwd; git branch --show-current` | pasta do worktree e `feature/carrinho`; o diretório do projeto continua em `main` |
| `git switch -c feature/outra` dentro do shell | a barra de contexto passa a mostrar `feature/outra` em cerca de 1 s |
| `d` no chat 02 com o shell aberto | a janela avisa "1 processo em execução será encerrado" e o que fica; `Enter` não confirma; com `s`, o shell termina e o chat some; worktree e branches continuam no Git |
| Sair e abrir de novo com a mesma pasta de dados | sessão e chat 01 de volta; `clt.db` com permissão `600` |
| `c`, branch existente, filtro "de" | lista reduzida a `dev`; chat 03 (o número 02 não volta), nome "dev"; o diretório da sessão passa para `dev` |
| Branch existente já usada por um worktree | a recusa do Git aparece no formulário; nenhum chat criado |
| Nova branch `a..b`; nova branch `dev` | "não é um nome de branch válido"; "a branch named 'dev' already exists"; nada criado |
| `S` com diretório inexistente; com o diretório de uma sessão existente | "diretório não encontrado"; "já existe a sessão "loja" para este diretório" |
| `S` com uma pasta fora do Git | sessão criada; resumo com "Git: não é um repositório"; rodapé só com as teclas de sessão |
| Abrir `clt` em uma subpasta dessa sessão | sessão própria para a subpasta (fora de um repositório, a sessão de cima não a captura) |
| `d` na sessão, `s` | sessão e chat removidos; a pasta continua no disco |

Ao final: nenhum processo `clt` restante, `~/.clt` não foi criado, o
repositório do próprio CLT sem branches nem worktrees novos, e os processos de
agentes que já estavam abertos na máquina (10 `codex`, 1 `claude`) intactos.

Essa tabela foi feita **antes** das correções da revisão independente. Na
época, `Enter` na confirmação era ignorado; hoje ele cancela
([ADR-034](DECISIONS.md#adr-034)). Os passos acima não foram todos refeitos à
mão no código final — o que os cobre nele são os testes automáticos. O que
foi refeito à mão depois das correções:

| Passo (código final) | Resultado observado |
|---|---|
| Repositório com um hook `post-checkout` que dorme 300 s; `c`, nova branch, `Enter` | formulário com "criando a branch…"; rodapé "aguarde o Git está trabalhando │ Esc Interromper"; a tecla `q` não faz nada |
| Primeiro `Esc` | "o Git ainda está trabalhando · Esc de novo interrompe (a operação pode ficar pela metade)"; o hook continua rodando |
| Segundo `Esc` | "operação interrompida · confira o repositório com `git status` e `git worktree list`"; o processo do hook deixou de existir; a barra de contexto mostra a branch que o Git chegou a criar |
| `Esc`, `q` | o `clt` sai com código 0; nenhum processo restante; `clt.db` com permissão `600`; o aviso ficou registrado em `logs/` |
| `d` em um chat e `s` imediatamente; depois `s` de novo | o primeiro `s` é ignorado; o segundo confirma |

Na conferência final havia 8 processos `codex` e 1 `claude` na máquina (eram
10 e 1 mais cedo). Nenhum foi iniciado nem encerrado por este trabalho: os
únicos sinais enviados foram para grupos de processos criados pelos próprios
testes.

### Fase 4 — perfis com os três CLIs reais

Feita em 2026-12-28 com o binário de release, no mesmo arranjo (tmux isolado,
ambiente limpo, `CLT_HOME` temporário), em uma pasta descartável fora de
qualquer repositório. Os perfis foram criados **pela interface**, digitando no
formulário. A linha de comando de cada agente foi lida em `/proc/<pid>/cmdline`
do processo que o CLT criou. **Nenhum prompt foi enviado a nenhum agente** e
**nenhum diálogo de confiança foi aceito**.

| Passo | Resultado observado |
|---|---|
| `n` em um CLT sem dados | seletor com "1 ⌘ Codex", "2 ✳ Claude", "3 ✦ Antigravity" (cada um com o caminho do CLI encontrado) e "4 > Shell" |
| `a`; perfil "Codex Revisor": modelo `gpt-5.5`, esforço `high`, papel "Revisor", instruções de duas linhas com aspas duplas, aspas simples e barras invertidas, sandbox `read-only`, aprovação `on-request`; `Enter` | salvo sem pedir confirmação (nada reduz confirmações); seletor com "OpenAI Codex CLI · gpt-5.5 · high · read-only · on-request" |
| `Enter` no perfil | o Codex abre na aba "⌘ Codex Revisor". Argumentos do processo: `--model gpt-5.5 --config model_reasoning_effort="high" --sandbox read-only --ask-for-approval on-request --config developer_instructions="Papel: Revisor\n\nResponda sempre com a palavra \"MARCA-CLT\".\nUse \\barras\\ e 'aspas'."` |
| `/status` no Codex | "Model: gpt-5.5 (reasoning high, summaries auto)" e "Permissions: Read Only (Ask for approval)". O Codex também avisa que a conta não lista `gpt-5.5` — o nome era de teste, e ele abre assim mesmo |
| O mesmo argumento de instruções em `codex debug prompt-input` (fora do CLT, sem rede) | uma mensagem de papel `developer` com o texto **idêntico** ao digitado, byte a byte |
| `Ctrl+C` duas vezes | o Codex sai; a aba fica "encerrado · código 0" |
| `n`, perfil "Codex Revisor", `r` | processo com `resume --last --model gpt-5.5 …` (as demais opções depois do subcomando); o Codex abre. A única sessão da pasta não tinha mensagens, e ele criou uma sessão nova |
| Perfil "Claude Arq": provedor Claude Code, modelo `sonnet`, esforço `low`, papel "Arquiteto", instruções "Seja breve.", modo `plan` | argumentos: `--model=sonnet --effort=low --permission-mode=plan --append-system-prompt=Papel: Arquiteto⏎⏎Seja breve.`; o Claude Code abre no diálogo "Trust this folder?", com "No, exit" selecionado. Recusado: o processo sai com código 1 e o CLT informa |
| Perfil "Agy QA": provedor Antigravity, esforço `low`, papel "QA", instruções "Diga oi.", modo `plan` | argumentos: `--effort=low --mode=plan --prompt-interactive=Papel: QA⏎⏎Diga oi.`; o Antigravity abre no diálogo de confiança (opção padrão: "Yes, I trust this folder") e já mostra "plan · … · low" no rodapé. Recusado com `↓` e `Enter`, depois de conferir que "No, exit" estava selecionado: o processo sai com código 0. A primeira mensagem **não** chegou a ser enviada |
| `q` | o CLT sai com código 0; nenhum processo restante |

O que isso mostra e o que não mostra:

- **Mostra** que o que se digita no formulário chega intacto ao CLI certo, na
  opção certa, e que o Codex aplica modelo, esforço, sandbox e aprovação.
- **Não mostra** um agente obedecendo às instruções: nenhum prompt foi
  enviado. No Codex a verificação foi até a mensagem montada; no Claude Code e
  no Antigravity, só até o CLI aceitar as opções e abrir.
- **Não mostra** a continuação de uma conversa de verdade (com mensagens) em
  nenhum dos três.

Efeitos fora do projeto, deixados como estão:

- Três arquivos de sessão do Codex, de cerca de 22 KiB cada, em
  `~/.codex/sessions/2026/12/28/` (criados às 11:32, 12:18 e 12:19), todos com
  a pasta descartável como diretório e sem nenhuma mensagem. O Codex grava a
  sessão ao abrir, mesmo sem prompt.
- Durante o desenvolvimento, um teste de inspeção que escrevi para olhar a
  tela em janelas estreitas pressionou `Enter` no seletor com um perfil sem
  executável indicado, e o **Codex real foi iniciado** por uma fração de
  segundo, com `--ask-for-approval never`, em uma pasta temporária dos testes.
  O processo foi encerrado ao fim do teste; nenhum prompt foi enviado e nenhum
  arquivo de sessão foi criado (18 antes, 18 depois). O teste foi apagado, e
  foi esse incidente que levou ao princípio 7 acima — que também revelou dois
  testes antigos que só passavam por causa dos CLIs instalados nesta máquina.

**Depois das correções da revisão independente**, o binário final foi
conferido de novo à mão, desta vez **sem nenhum CLI de agente ao alcance**
(`PATH=/usr/bin:/bin`, pasta de dados e `HOME` descartáveis) e com `/bin/cat`
como executável do perfil:

| O que foi feito | O que apareceu |
|---|---|
| Salvar um perfil com `--header 'Authorization: Bearer …'` em "Argumentos" | recusado no formulário: "argumentos: o texto parece conter um cabeçalho de autorização, e o CLT não guarda credenciais…" |
| Trocar o argumento por `--yolo` e salvar | "reduz confirmações: --yolo" em vermelho no formulário e a janela "Salvar perfil" listando `--yolo`; negado, nada foi salvo |
| Salvar sem o argumento, com um nome de 40 letras, e abrir o perfil duas vezes | abas "Um perfil com um nome realm…" e "Um perfil com um nome rea… 2"; a barra de contexto mostra o nome inteiro |
| Sair, gravar no banco, por fora, uma linha com `--dangerously-skip-permissions` no lugar do modelo, e reabrir | rodapé: "1 perfil gravado não pôde ser lido e foi ignorado (detalhes no log)"; o perfil não aparece no seletor; no log, o motivo, sem citar o valor |

Na conferência final: `~/.clt` não foi criado; os processos de agentes que já
estavam abertos na máquina não foram tocados.

### Fase 5 — comandos com o binário real, sem agentes reais

Feita em 2026-12-28 com o binário de release, no mesmo arranjo (tmux isolado,
ambiente limpo, `CLT_HOME` temporário, pasta descartável). **Nenhum CLI real
foi aberto**: o `PATH` da sessão tinha só `/usr/bin`, `/bin` e uma pasta com
um `codex` falso, que executa o agente simulado do projeto (`clt sim agent`).
Janelas de 80×24 e de 100×30.

| Passo | Resultado observado |
|---|---|
| `/` | janela "Comandos" com a linha `/`, dez comandos, `↓ +14` e, embaixo, a sintaxe e a explicação do comando marcado; o rodapé passa a "COMANDOS ↑↓ Escolher │ Tab Completar │ Enter Executar │ Esc Fechar" |
| `/help` | janela de leitura com os 24 comandos; os sete de fases futuras com "Fase 7/8/9 ·" na frente; `End` leva às quatro linhas de explicação. **Duas descrições apareciam cortadas** (`/effort`, `/context`) — corrigido, ver os defeitos |
| `/help fire` | sintaxe, o argumento, "apelido /fire", o contexto exigido, "Pede confirmação." e o que acontece com a aba |
| `/list-agents` | "Agentes abertos: Nenhum" e os três perfis — o Codex com o caminho do executável, o Claude e o Antigravity "indisponível: … não encontrado no PATH" |
| `/department` | formulário "Nova sessão" com o **Nome** em cima e o cursor nele; nome, `Enter`, diretório, `Enter`: sessão "Outra" criada e selecionada |
| `/meeting Reunião de planejamento` | chat 02 criado com esse nome (sem aspas), aviso "chat 02 · Reunião de planejamento criado" |
| `/create-chat`, `Enter`; `/hire co` | formulário de chat; depois o perfil Codex aberto pelo começo do nome, em uma aba do chat 03 |
| no agente simulado, `/title ⠋ Ajustar o relatório \| outra` | o chat 03 passa de "Novo chat" a "Ajustar o relatório": o indicador e a pasta não entram no nome |
| na área de entrada, `//status` | o agente recebe `/status` (o simulador responde "resposta: /STATUS") |
| na área de entrada, `/stats`, `Enter` | a janela de comandos abre na primeira barra; "comando desconhecido: /stats (para enviar ao agente: //stats)"; nada chega ao agente |
| na área de entrada, `/etc/hosts tem um erro` | a janela não abre; o texto chega ao agente como prompt |
| `/rename-chat Relatório` | o chat 03 passa a "Relatório"; `r` abre o formulário com a dica "em branco, o chat volta a usar o nome da primeira aba"; apagar o nome e `Enter`: volta a "Ajustar o relatório". (Que um título novo não troca um nome fixado está nos testes automáticos; não foi repetido à mão nesta execução.) |
| `/payroll` | marcado na lista como "Fase 7 · = /usage"; `Enter`: "/usage ainda não existe: chega na Fase 7 (modelos e consumo)" |
| `/fire` | confirmação "O processo de Codex será encerrado. A aba fica aberta, com o que já está na tela."; `s`: "Codex: encerrado a pedido", a aba continua |
| `/quit` | o CLT sai; nenhum processo do teste restante |

Conferido antes e depois: `~/.clt` com as mesmas datas de modificação (o CLT
em teste usou outra pasta) e os processos `codex` e `claude` do usuário com
os mesmos números. Havia um `clt` do próprio usuário aberto em outro terminal
durante a validação; não foi tocado.

O que isso **não** mostra: nenhum comando foi executado com um agente real, e
o nome automático não foi visto com o Codex real — só com o título que o
agente simulado emite a pedido.

**Rajada de títulos** (a suspeita da revisão independente, conferida à mão no
mesmo arranjo). O programa da aba era um script: define um título de 40 000
letras, espera 2 s e passa a escrever `ESC[22t ESC[23t` (empilhar e
desempilhar o título) sem parar, com `yes`.

| Binário | `Ctrl+]` e `?` durante a rajada | `SIGTERM` | Thread da interface |
|---|---|---|---|
| antes da correção | sem resposta: o rodapé continuou em "TERMINAL" e a ajuda não abriu, em 2 s e de novo depois de mais 4 s | ignorado por 2 s; o processo só saiu com `SIGKILL` | 99,9 % de um núcleo |
| antes da correção, título de uma letra | a ajuda abriu | — | 90 % |
| antes da correção, rajada de campainhas no lugar dos títulos | a ajuda abriu | — | 82 % |
| depois da correção, título de 40 000 letras | a ajuda abriu em menos de 1 s; o chat ficou com um nome de tamanho normal | o CLT saiu em menos de 1 s, e a rajada com ele | 80 % |

As duas linhas do meio mostram que o travamento vinha do exame do título
grande a cada troca — trabalho que esta fase tinha acrescentado —, e não do
volume de eventos. Os processos da primeira linha eram meus e foram
encerrados por mim, pelo número do processo.

**Sessão sem diretório e migração do banco** (2026-12-28, binário de release
final, mesmo arranjo, 80×24 e 60×24):

| Passo | Resultado observado |
|---|---|
| `S` | "Nova sessão": o nome mostra, apagado, o nome da pasta de partida; o diretório mostra "caminho de um diretório existente" e, embaixo, "em branco: …/f5/proj" — o caminho cortado pelo começo, em 80 e em 60 colunas |
| digitar `~/x/loja` no diretório | o nome sugerido passa a "loja" |
| `/create-session Scalare`, `Enter` (diretório em branco) | sessão "Scalare" criada e selecionada, com o diretório de partida no resumo, ao lado da sessão que já existia para ele |
| `S`, `Enter`, `Enter` (tudo em branco) | recusado no formulário: "já existe a sessão "proj" neste diretório: escolha outro nome" |
| a pasta de dados dessa validação estava no esquema 3 | o binário novo abriu, e o banco passou ao esquema 4 com a mesma sessão e o mesmo chat |

**Migração em uma cópia do banco do usuário.** O arquivo `~/.clt/clt.db` foi
copiado (só leitura no original) para uma pasta temporária, e o binário novo
foi aberto sobre a cópia. Antes: esquema 2, 1 sessão, 1 chat, 3 perfis, e o
contador de sessões em 2. Depois: esquema 4; a sessão, o chat e os três
perfis iguais campo a campo; as duas sessões criadas no teste receberam os
números 3 e 4 (o 2, já usado, não voltou); `PRAGMA integrity_check` "ok" e
`PRAGMA foreign_key_check` vazio. O original não foi aberto nem alterado
pelo teste: continua no esquema 2 até o usuário abrir o binário novo.

Um deslize meu na conferência final, fora do teste: li o banco original em
modo somente leitura para confirmar que continuava igual, e o SQLite criou ao
lado dele os arquivos auxiliares `clt.db-shm` e `clt.db-wal` (este, vazio) —
um banco em modo WAL os cria mesmo para leitura. Com nenhum processo usando o
banco, removi os dois. O `clt.db` ficou byte a byte como estava (mesma data
de modificação); a data de modificação da pasta `~/.clt` mudou.

### Fase 6 — estados com o agente simulado

Em 2026-12-28, binário de depuração, tmux isolado, ambiente limpo, pasta de
dados temporária e um `codex` falso no `PATH` que executa `clt sim agent
--status`. Janela de 100×28.

| Passo | Resultado observado |
|---|---|
| `clt --open codex` | barra de contexto: `Estado: ocioso`; ponto cinza no chat e na aba |
| `/work` no terminal | `Estado: trabalhando`; em capturas seguidas a marca do chat alterna entre `●` e `○`, em verde |
| `Enter` | `Estado: concluído`; ponto laranja parado |
| `/approve` | cabeçalho `▲ 1 aguardando · a`; marca `▲` no chat e na aba; a linha do chat alterna entre fundo âmbar com texto escuro e fundo normal com a marca e o nome em âmbar (conferido nas cores das células); `Estado: aguardando aprovação`; a área de entrada diz "Codex aguardando aprovação: responda no terminal dele" |
| `Ctrl+]`, `i`, `s`, `Enter` | rodapé: "Codex: aguardando aprovação — prompt não enviado; responda no terminal (Tab)"; o rascunho `s` fica; o pedido continua em `[s/N]` |
| `Esc`, `c`, `Enter` (chat novo), `a` | volta ao chat 01, em Navegação: "Codex: aguardando aprovação · Enter abre o terminal" |
| `Enter`, `n`, `Enter` | "NEGADO"; `Estado: concluído`; o alerta some do cabeçalho |

Um defeito apareceu aqui e foi corrigido: o aviso do penúltimo passo
continuava no rodapé depois da resposta (tabela de defeitos).

### Fase 6 — estados com os três CLIs reais

Em 2026-12-28, binário de release, mesmo arranjo, janela de 140×40, cada CLI
em uma pasta nova e vazia, com a saída do PTY gravada (`CLT_PTY_DUMP`). **Não
enviei nenhum prompt a nenhum modelo e não aceitei nenhum diálogo.** Antes e
depois, conferi que os processos `codex` e `claude` que já estavam em execução
na máquina eram os mesmos.

| CLI | O que ele enviou (do arquivo gravado) | O que o CLT mostrou |
|---|---|---|
| Codex 0.180.0 | `7501;state=idle:app=codex` ao abrir; títulos com um símbolo giratório enquanto terminava de iniciar; depois do `/quit`, `7501;state=clear` | `Estado: ocioso`, ponto cinza; depois, `Estado: encerrado · código 0`, quadrado cinza, "Codex: processo encerrado". Não mostrou diálogo de confiança nesta pasta |
| Claude Code 2.1.358 | `7501;?` (BEL) seguido de `CSI c`; depois da resposta do CLT, `7501;state=blocked:app=claude-code:kind=permission:msg=…` ("trust this folder"); ao recusar, `7501;state=clear` | cabeçalho `▲ 1 aguardando · a`; chat e aba com `▲` piscando em âmbar; `Estado: aguardando aprovação`; "Claude aguardando aprovação: responda no terminal dele". Depois da recusa: `Estado: erro · código 1` (o Claude Code sai com código 1 quando a confiança é recusada) |
| Antigravity 1.6.4 | `7501;?` (BEL) seguido de `OSC 11;?`; depois da resposta, `7501;state=blocked:kind=auth:…` ("Sign in required") e logo `7501;state=blocked:kind=permission:…` ("Trust this folder?"); ao recusar, `7501;state=idle:app=antigravity` | os mesmos alertas; `Estado: aguardando aprovação`. Depois da recusa: `Estado: encerrado · código 0` |

Com o diálogo do **Claude Code** aberto:

| Passo | Resultado observado |
|---|---|
| `Ctrl+]`, `i`, `oi`, `Enter` | "Claude: aguardando aprovação — prompt não enviado; responda no terminal (Tab)"; o rascunho fica; o diálogo continua igual, com "No, exit" marcado |
| `Esc`, `↑`, `↑` (outro chat), `a` | volta ao chat do Claude, em Navegação: "Claude: aguardando aprovação · Enter abre o terminal" |
| `Enter` (entra no terminal), conferir que "No, exit" está marcado, `Enter` | o Claude Code sai; nada foi aceito |

No Antigravity a opção marcada de início é "Yes, I trust this folder". Não
repeti ali o teste do prompt pela área de entrada: o caminho da recusa é o
mesmo já visto com o Claude Code, e um erro meu nesse passo aceitaria a
confiança em nome do usuário. Recusei com `↓`, conferindo que "No, exit"
estava marcado antes do `Enter`.

O que essa validação **não** alcançou: o pedido de aprovação de um comando ou
de uma edição durante uma tarefa, em qualquer dos três; `working` e `done` no
Claude Code e no Antigravity; `kind=question`; `error`. Tudo isso exige enviar
um prompt e, nos dois últimos, aceitar antes o diálogo de confiança.

Efeitos colaterais: cada CLI gravou os próprios arquivos de estado ao abrir,
como em qualquer abertura — o Codex registrou uma sessão dele e o uso do
`/quit`; o Claude Code fez uma cópia de segurança do arquivo de configuração,
que ficou byte a byte igual; o Antigravity renovou registro, cache e o
arquivo de credencial dele. Nenhuma pasta foi marcada como confiável. As três
pastas de teste ficaram vazias.

### Fase 7 — modelo e consumo com os três CLIs reais

Em 2026-12-28, binário de release, mesmo arranjo, cada CLI em uma pasta nova
e vazia. **Não enviei nenhum prompt a nenhum modelo e não respondi a nenhum
diálogo de confiança.** Feita duas vezes: antes e depois das correções da
revisão. Os números da conta que apareceram na tela (tokens, limites) não
estão transcritos aqui.

| CLI | O que o CLT mostrou |
|---|---|
| Codex 0.180.0 | Barra de contexto com o modelo, o esforço e `Contexto: 0 %`, vindos do título. `/usage` com os blocos separados. `/model` listou o que o `codex debug models` real respondeu (9 modelos, em cerca de 0,4 s); `/effort` listou os níveis do modelo do perfil. Depois de escolher outro modelo e outro esforço e de abrir outra aba (`/resume-agent`), a aba nova veio com os valores novos e a primeira continuou com os dela. A escolha continuou no perfil depois de fechar e abrir o CLT |
| Claude Code 2.1.358 | Diálogo de confiança (não respondido). Barra em N/D. `/usage` diz "o CLI ainda não gravou o arquivo desta sessão". `/model` mostra só "padrão": o CLI não tem um comando que liste modelos |
| Antigravity 1.6.4 | `/model` com a lista do `agy models`; a lista já aberta é atualizada quando a resposta chega. `/usage` com os grupos de limites da conta e a frase "São limites da conta, e não desta conversa." |

O que o **Codex** escreve ao abrir, por causa do que o CLT acrescenta à linha
de comando ([ADR-063](DECISIONS.md#adr-063)):

- sempre: "Running without the shared background server: a command-line
  configuration override (-c, --enable, or --disable) requires embedded
  mode.";
- com um esforço escolhido no perfil, também: "-c/--config is deprecated for
  model_reasoning_effort. Save defaults in config.toml." — o esforço é
  aplicado mesmo assim (a aba abriu com ele).

Os dois ficam à vista do usuário, no terminal do agente. Ver as perguntas em
aberto em [ROADMAP.md](ROADMAP.md).

O que essa validação **não** alcançou: os números de uma conversa com
mensagens, em qualquer dos três (exige enviar um prompt); o transcrito do
Claude Code nascendo com o identificador que o CLT escolheu (exige passar do
diálogo de confiança e enviar uma mensagem); o percentual de contexto do
Claude Code e do Antigravity, que nenhuma fonte lida informa; trocar de
conversa dentro de um agente real.

Efeitos colaterais: como em qualquer abertura, o Codex registrou uma sessão
vazia dele a cada execução. (Na Fase 8 foi visto que o Codex só grava o
arquivo de uma sessão sem mensagens quando termina por conta própria;
encerrado pelo CLT, não grava. A frase anterior não foi conferida arquivo a
arquivo.) Nenhuma pasta foi marcada como confiável, nenhum
arquivo de configuração dos CLIs foi escrito pelo CLT, e todas as instâncias
de teste foram encerradas pela confirmação de saída, sem processos
remanescentes.

### Fase 8 — persistência com o agente simulado e com o Codex real

Em 2026-12-28, binário de release, tmux isolado, `CLT_HOME` descartável.

**Com um Codex falso** (um script que executa o agente simulado e grava com
que argumentos foi chamado): a aba com o identificador inteiro no título;
sair com confirmação; reabrir — o cartão da aba guardada, o rascunho de
volta e o aviso "1 conversa de agente guardada da última vez"; `Enter` — o
falso chamado com `resume <id> --config tui.terminal_title=[…]`; `↑` traz o
prompt enviado antes de reiniciar; um segundo CLT no mesmo banco não mostra
a aba que o primeiro tem aberta; `kill -9` no CLT de teste e reabrir — a aba
volta, com "fim não registrado"; um `config.toml` com erro de sintaxe é
relatado com a linha e ignorado; com uma chave desconhecida, só ela;
`/settings` mostra cada chave com a origem e a explicação inteira;
`/settings terminal.scrollback 900` é recusado quando o arquivo define a
chave; `/settings interface.blink não` vale na hora.

**Com o Codex 0.180.0 real**, em uma pasta nova e vazia, **sem enviar
nenhum prompt** e sem responder a nenhum diálogo:

| Passo | O que aconteceu |
|---|---|
| Abrir o Codex pelo CLT, esperar 45 s, sair do CLT | nenhum arquivo de sessão novo em `~/.codex/sessions` (contados antes e depois) |
| Reabrir o CLT, `Enter` na aba guardada — binário **anterior** à correção | `codex resume <id>` → "ERROR: No saved session found with ID …", código 1; a aba ficou em erro |
| O mesmo, com o binário **final** | uma conversa nova (`codex --config tui.terminal_title=…`, sem `resume`); o cartão já dizia "se o CLI não a guardou, abre uma conversa nova" |
| `Ctrl+C` duas vezes dentro do Codex | ele escreveu "To continue this session, run: codex resume …" e gravou o arquivo (um a mais) |
| Sair do CLT, reabrir | o cartão traz o modelo que o Codex tinha informado, e "o processo saiu" |
| `Enter` | rodapé "pedido ao CLI — retomar a conversa desta aba"; o Codex real chamado com `resume <id>`; abriu; nenhum arquivo novo |
| `/usage` | as duas execuções anteriores, cada uma com modelo, duração, começo do identificador e como terminou; nada somado |

O que essa validação **não** alcançou: retomar uma conversa **com
mensagens** (exige enviar um prompt); o Claude Code e o Antigravity além do
que já estava registrado (`--resume` de uma conversa inexistente; o diálogo
de confiança, não respondido); dois CLTs reais disputando a abertura no
mesmo instante (coberto por teste, com duas conexões).

Efeitos colaterais na máquina: três sessões vazias do Codex gravadas por
ele, em pastas descartáveis (as duas desta validação e a do teste anterior
da fase). Nenhum prompt enviado, nenhuma pasta marcada como confiável,
nenhum arquivo de configuração dos CLIs escrito pelo CLT, `~/.clt` não
tocado; as instâncias de teste foram encerradas pela confirmação de saída,
sem processos remanescentes.

## O que não está coberto

- Agentes reais em testes automáticos (decisão de princípio).
- Fase 7: os números de uma conversa real com mensagens. Os leitores são
  testados com arquivos escritos pelos testes, no formato visto em arquivos
  de sessão que já existiam nesta máquina (lidos só na estrutura) e, para o
  título, no que foi gravado do Codex real sem enviar prompt.
- Fase 7: o transcrito do Claude Code nascendo com o identificador escolhido
  pelo CLT. A opção `--session-id` está na ajuda do CLI; o efeito sobre o
  nome do arquivo não foi observado.
- Fase 7: trocar de conversa **dentro** do Claude Code (`/clear`, `/resume`).
  O CLT continua lendo o arquivo da sessão que abriu
  ([ADR-064](DECISIONS.md#adr-064)); o que o CLI faz com os arquivos nesse
  caso não foi observado, e não há teste.
- Fase 7: um transcrito trocado por outro arquivo de tamanho igual ou maior
  não é percebido (só o que encolheu é relido do começo).
- Fase 7: um esforço digitado enquanto a lista do CLI não chegou, ou depois
  de ela falhar, é gravado sem conferência — por decisão
  ([ADR-067](DECISIONS.md#adr-067)). Só o caminho com a lista tem teste de
  recusa.
- Fase 7: uma pergunta ao CLI ainda em execução quando o CLT sai. O prazo e
  o encerramento com os filhos têm teste; o que sobra ao sair no meio, não.
- Fase 7: o custo das leituras e das perguntas
  ([BENCHMARKS.md](BENCHMARKS.md) não tem abas de agente).
- Fase 7: as correções feitas depois da revisão independente não passaram
  por outra revisão ([ROADMAP.md](ROADMAP.md)).
- Fase 7 (achado nos testes, sobre o código da Fase 6): **um estado que dure
  menos que o tratamento de um evento não é visto pela aplicação.** O
  indicador fica certo — o estado é lido do terminal a cada quadro —, mas um
  pedido que substitua outro nesse intervalo, ou um programa que troque o
  texto do pedido sem mudar de estado, não gera aviso novo, e o aviso antigo
  continua citando o texto anterior até vencer (4 s). Só programas que
  seguem o protocolo de estado informam esse texto. Não foi corrigido nesta
  fase; está nas dívidas do [ROADMAP.md](ROADMAP.md).
- Fase 7 (idem): quando um prompt é recusado no mesmo instante em que o
  pedido do agente chega, o aviso do pedido toma o lugar do aviso da recusa.
  O rascunho fica na área de entrada, e o aviso que sobra diz para responder
  no terminal.
- Fase 6: o pedido de aprovação de um comando, `working`, `done` e `error`
  vindos de agentes reais além do que está na validação manual acima — o
  comportamento do CLT nesses casos é exercitado só com o agente simulado.
- Fase 6: OSC 9 e OSC 9;4 vindos de um agente real (nenhum dos três os enviou
  nas gravações).
- Fase 6: um agente dentro de um multiplexador em uma aba do CLT, e as formas
  de 8 bits das sequências ([ADR-053](DECISIONS.md#adr-053)).
- Fase 6: uma rajada de **notificações** OSC 9 em volume extremo. Os relatos
  de estado têm teste de rajada (vinte mil, um evento); as notificações usam
  o mesmo mecanismo, sem um teste próprio de volume.
- Fase 6: a correção do acerto de "visto" antes do envio (um resultado novo
  não é dado por visto) não tem teste determinístico — a janela era de
  microssegundos, entre duas linhas. O que a sustenta: o teste que a
  encontrou, 0 falhas em 768 execuções sob carga depois da correção.
- Fase 6: o instante entre o agente abrir um pedido e o CLT ler o aviso dele
  (o Enter que sair exatamente aí passa) e o texto de um prompt que chega a
  um pedido aberto logo depois da conferência — os dois descritos na
  [ADR-059](DECISIONS.md#adr-059). Não há como fechar o primeiro de fora do
  agente; o segundo depende de o diálogo ignorar texto colado, o que não foi
  visto com um pedido real de aprovação de comando.
- Fase 6: o que os três CLIs fazem com a resposta à consulta de estado
  quando ela chega com um diálogo aberto
  ([ADR-054](DECISIONS.md#adr-054)).
- Fase 6: o instante entre a fila de eventos recusar um aviso e o motor
  anotar a perda. A segunda tentativa que fecha essa brecha não tem teste
  próprio: não há como forçar essa ordem de fora. Os testes da fila cheia
  cobrem o resto do mecanismo.
- Fase 6: as correções feitas depois da revisão independente não passaram
  por outra revisão ([ROADMAP.md](ROADMAP.md)).
- Fase 6: o pisca-pisca em terminais hospedeiros lentos ou remotos. O custo
  medido é o de dois quadros por segundo nesta máquina
  ([BENCHMARKS.md](BENCHMARKS.md)).
- Fase 6: quem não distingue cores foi considerado no desenho (cada estado
  tem uma marca própria), mas não houve teste com usuários nem com um
  terminal monocromático de verdade.
- Fase 5: os comandos foram exercitados com o agente simulado e com CLIs
  falsos; nenhum foi executado com um agente real aberto.
- Fase 5: o nome automático dos chats com agentes reais. O formato dos títulos
  do Codex vem das capturas da Fase 1; os do Claude Code e do Antigravity não
  foram observados (não passaram do diálogo de confiança). Um CLI que anime o
  título de outra forma — sem um símbolo solto na frente — faria o nome do
  chat mudar a cada quadro.
- Fase 5: `//comando` com os comandos nativos reais de cada CLI (só o envio do
  texto foi conferido, com o compositor simulado).
- Fase 5: a memória que o emulador usa com títulos enormes empilhados (até
  4096 cópias do título, sem limite de tamanho, dentro de
  `alacritty_terminal`). O CLT limita o que ele próprio guarda e examina;
  o que a biblioteca guarda não foi medido nem limitado.
- Fase 5: rajadas de outros eventos em volume extremo. A de campainhas foi
  observada à mão (a interface respondeu, com a thread da interface perto de
  90 % de um núcleo); não há teste automático para ela.
- Fase 4: um agente real seguindo as instruções de um perfil; a continuação de
  uma conversa com mensagens; os modos que reduzem confirmações em uso (só a
  montagem da linha de comando e os avisos do CLT foram testados — nenhum
  agente real foi aberto com eles de propósito); opções de permissão que um
  CLI venha a ganhar depois das versões conferidas.
- Fase 4: a detecção de opções que reduzem confirmações é testada com as
  grafias e os apelidos que foram conferidos na ajuda e no código-fonte das
  versões instaladas; o que um CLI aceite e não tenha sido previsto passa sem
  aviso. Ficam fora do alcance por construção, e sem teste: o conteúdo de um
  arquivo indicado por `--settings`, os perfis de configuração do Codex
  (`-p`), as variáveis que trocam a pasta de configuração do CLI e o que um
  script usado como executável faz ([ADR-038](DECISIONS.md#adr-038)).
- Fase 4: a recusa de credenciais é uma heurística, testada com os nomes e os
  formatos listados na [ADR-039](DECISIONS.md#adr-039); um segredo sem formato
  reconhecível em uma variável de nome neutro é gravado.
- Fase 4: os apelidos `--yolo` e `--not-so-yolo` do Codex foram lidos no
  código-fonte da versão 0.180.0, não executados.
- Agentes reais dentro de um worktree criado pelo CLT: a Fase 3 foi validada
  à mão só com shells (os agentes pediriam o diálogo de confiança da pasta
  nova).
- Repositórios grandes: a criação de worktree foi exercitada só em
  repositórios de um commit. O estado "criando…" e a interrupção foram
  observados com um hook que dorme, não com uma operação realmente longa.
- O que sobra no disco ao interromper `git worktree add` pela metade: só a
  interrupção de uma criação de branch foi exercitada.
- Um hook que leia do terminal (`/dev/tty`): o caso em que o Git fica parado
  esperando não foi reproduzido; a interrupção foi testada com um hook que
  dorme.
- Duas instâncias do CLT gravando no mesmo banco ao mesmo tempo: só o caso de
  renomear um registro já removido tem teste, e no nível do banco.
- Fase 8: retomar pelo identificador uma conversa real **com mensagens**
  (Codex e Claude Code). Os testes conferem a linha de comando com CLIs
  falsos; com o Codex real só foi vista a retomada de uma sessão sem
  mensagens.
- Fase 8: dois processos `clt` de verdade abertos ao mesmo tempo, de ponta a
  ponta. A regra do dono é testada com um processo qualquer no papel do
  outro CLT, e a disputa pela escrita, com duas conexões.
- Fase 8: queda de energia ou `kill -9` **durante** uma gravação. O SQLite
  em WAL com `synchronous = FULL` cuida disso; nenhum teste o provoca. O
  `kill -9` entre gravações foi feito à mão.
- Fase 8: a barreira de credenciais é a da Fase 4 (formato); um segredo sem
  formato reconhecível não é detectado, e não há teste que diga o contrário.
- Banco corrompido ou disco cheio (os erros do SQLite são repassados, e
  desde a Fase 8 uma leitura que falha ao abrir não impede o CLT de abrir;
  disco cheio não é provocado por nenhum teste).
- Repositórios Git incomuns: submódulos, repositórios *bare*, `HEAD`
  destacado ao criar branch, worktrees criados fora do CLT.
- Interface principal do Claude Code e do Antigravity (depende de aceitar o
  diálogo de confiança) — inclusive o envio de prompts a eles pela área de
  entrada.
- Pedido real de aprovação de um agente, e se a retenção do Enter funciona
  nesse tipo de diálogo (só os de confiança foram observados).
- `Shift+Enter` e `Ctrl+Enter` como quebra de linha: dependem de o terminal
  hospedeiro distingui-los; só `Alt+Enter` e `Ctrl+J` foram exercitados de
  ponta a ponta.
- Uso prolongado: nenhum teste de horas de duração; vazamentos de memória não
  foram investigados além das medições do benchmark.
- Terminais hospedeiros variados: tudo foi validado dentro do tmux e do próprio
  motor. Windows Terminal, Alacritty, kitty e outros não foram testados
  diretamente.
- Largura de emojis e de sequências com junção de largura zero, que varia entre
  terminais hospedeiros.
- Seleção de texto com o mouse dentro do painel (hoje se usa a seleção nativa
  do terminal, com `Shift`).

## Para as próximas fases

- Cada módulo de domínio novo entra com testes de unidade puros, sem PTY.
- Cada comando novo entra na lista de `every_command_of_the_library_is_registered`
  e ganha um teste de aplicação; os textos dele são medidos por
  `descriptions_fit_the_list`.
- Cada opção nova que um adaptador passe a emitir entra primeiro em
  [AGENT_CAPABILITIES.md](AGENT_CAPABILITIES.md), com a origem, e depois no
  teste de linha de comando do adaptador.
- Cada migração do esquema do banco entra com um teste que parte de um banco
  da versão anterior. **Um lote de migração que já esteve em um binário
  usado não é mais alterado**: a mudança entra como versão nova do esquema.
- Uma transação que lê antes de gravar começa pela trava de escrita, e tem
  um teste com duas conexões.
- O que um CLI real faz ao ser **encerrado por quem o abriu** é conferido
  assim — e não fechando o CLI por dentro: foi a diferença entre as duas
  coisas que escondeu o defeito da retomada do Codex nesta fase.
- Os relatos gravados dos três CLIs reais são material de teste do leitor do
  protocolo (`terminal/program_status.rs`); quando um pedido real de
  aprovação de comando for observado, a gravação entra ali.
- O simulador ganha cenários conforme surgirem estados novos a detectar.
- Cada leitor de um arquivo de CLI entra com os casos: arquivo ausente, pela
  metade, de outra sessão, maior que uma leitura, com números ausentes e com
  números enormes.
- Um script de teste que precise de exclusão entre processos usa a criação
  exclusiva do shell (`set -C`), e não `mkdir`.
- Uma espera de teste por um estado da aplicação olha o que a aplicação já
  registrou (`wait_state`), e não só o terminal.
