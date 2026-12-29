# Benchmark

Todas as medições abaixo são reais, feitas em 2026-12-28 e 2026-12-29
(hora local; as das Fases 8 e 9 são de 2026-12-29 em UTC) nesta máquina, com
os programas `benches/terminals.rs` e `benches/context.rs`. Nada aqui é
estimativa ou projeção; o que não foi medido está listado na seção
[Limitações](#limitações).

Os números são do código ao fim da **Fase 9** (memória). As medições da
memória do projeto — tokens, relevância da busca, latência, consumo —
estão em [Benchmark de contexto](#benchmark-de-contexto). As comparações
com as fases anteriores estão em
[Fase 8 × Fase 9](#fase-8--fase-9), [Fase 7 × Fase 8](#fase-7--fase-8),
[Fase 6 × Fase 7](#fase-6--fase-7), [Fase 5 × Fase 6](#fase-5--fase-6),
[Fase 4 × Fase 5](#fase-4--fase-5),
[Fase 3 × Fase 4](#fase-3--fase-4), [Fase 2 × Fase 3](#fase-2--fase-3) e
[Fase 1 × Fase 2](#fase-1--fase-2).

```sh
cargo bench --bench terminals                      # 1, 10, 30, 50 e 100 terminais (~3 min)
cargo bench --bench terminals -- --counts 1,10     # outra escala
cargo bench --bench context                        # a memória do projeto (~15 s)
```

## Resumo

| Pergunta | Resposta medida |
|---|---|
| Quanto de memória o CLT usa? | 8,2 MiB com 1 terminal; 40,7 MiB com 100 terminais ociosos |
| E com os históricos cheios? | ~5,96 MiB por terminal (2000 linhas × 120 colunas): 596 MiB com 100 |
| E os agentes? | À parte: um Codex ocioso ocupa 132 MiB (medido na Fase 1, quando o CLT que o hospedava ocupava 4,7 MiB) |
| CPU em repouso | 0,00 % de um núcleo, de 1 a 100 terminais |
| CPU com os indicadores piscando | 0,08–0,15 % de um núcleo, de 1 a 100 agentes "trabalhando" em silêncio |
| CPU com todos emitindo 50 linhas/s | 1,7–1,8 % (1 terminal) a 6,7–7,7 % (100 terminais) de um núcleo, nas duas execuções sem interferência nessa medida |
| Latência de uma tecla até a tela | mediana de 0,8 ms; pior caso de 4,3 ms |
| Latência de troca de aba | mediana de 0,7 ms; pior caso de 1,4 ms |
| Vazão | 128 MiB/s em um terminal; ~340–400 MiB/s com vários emitindo juntos |
| Inicialização | 2,2 ms até a primeira tela; 14,2 ms na primeira execução, que cria o banco; 2,7 ms com 20 sessões e 200 chats gravados |
| E reabrir com muita coisa guardada? | 6,0 ms até a primeira tela com 200 chats, 60 abas de agentes guardadas e 2 000 prompts no banco |
| Quanto custa gravar? | por acontecimento, com confirmação no disco: 1,5 ms um prompt enviado, 0,6 ms o que um agente informou, 1,4 ms abrir e fechar uma aba, 0,9 ms a saída inteira (medianas; pior caso visto em todas as medições: 22,3 ms, com o disco ocupado por outro programa) |
| Quanto custa a memória do projeto? | abrir um agente: menos de 10 µs a mais; `/memory search` inteiro: 0,5 ms (memória de 19 KB), 14 ms (624 KB), 0,10 s no tamanho máximo de 4 MiB; o aviso aos agentes: 653 a 949 bytes, uma vez por conversa |
| Saída do CLT | 5 a 27 ms, de 1 a 100 terminais ociosos |
| Tamanho do binário | 4,95 MiB |
| Estabilidade | 100 terminais criados, sobrecarregados e encerrados sem processos remanescentes |

Nenhuma dessas grandezas piora de forma perceptível entre 1 e 100 terminais,
exceto a memória, que cresce linearmente.

O que a Fase 9 custou em relação à Fase 8, com segurança: 0,16 MiB de
binário e 0,1–0,2 MiB de memória fixa. A CPU em repouso continua em 0,00 %.
Uma medida ficou abaixo da Fase 8 nas três execuções sem que eu saiba dizer
por quê — a vazão de um terminal sozinho, em um caminho que a fase não
toca; está descrita em [Fase 8 × Fase 9](#fase-8--fase-9), junto com o
estado da máquina, que **não estava parada** em nenhuma das três. As demais
ficaram dentro da variação já vista entre execuções.

**Ressalva.** O benchmark do binário abre abas de comando, que não são
registradas no banco, não têm consumo acompanhado e não recebem o aviso da
memória: **o que as Fases 7, 8 e 9 acrescentaram às abas de agente não
aparece nas medidas do binário**. Da Fase 9, a memória foi medida à parte,
com o código real ([Benchmark de contexto](#benchmark-de-contexto)). Da
Fase 8, as gravações foram medidas à parte, no banco em disco, e a abertura
com abas guardadas tem um cenário próprio; da Fase 7, a leitura do título e
dos arquivos de sessão, as perguntas aos CLIs e a janela de consumo
continuam sem medida — ver [Fase 6 × Fase 7](#fase-6--fase-7) e
[Limitações](#limitações). A dúvida que ficou da Fase 7 para a Fase 8 (a
CPU com 100 terminais emitindo, cerca de um ponto acima) continua como
estava, e a da Fase 5 para a Fase 6 (uma diferença pequena na CPU com saída
contínua e na latência de uma tecla, sempre para o mesmo lado) também: ver
[Fase 7 × Fase 8](#fase-7--fase-8) e [Fase 5 × Fase 6](#fase-5--fase-6).

## Método

- **Sem agentes reais.** Os terminais executam o simulador `clt sim`. Os
  números medem o custo do CLT, não o dos agentes.
- **Mesma área para os programas em todas as fases.** A janela medida é de
  148×43: descontadas a barra lateral (28 colunas) e as 8 linhas da interface,
  o painel fica com 120×35 — o mesmo tamanho que os programas tinham na Fase 1
  (janela de 120×40, sem barra lateral). Até a Fase 6 a janela tinha 41
  linhas; a moldura da área de entrada, da Fase 7, ocupa mais duas
  ([ADR-071](DECISIONS.md#adr-071)).
- **Um processo por medição.** O programa se reexecuta para cada cenário, de
  modo que a memória de um não contamine a do seguinte.
- **Dois níveis:**
  - *binário*: o `clt` real, compilado em release, hospedado em um PTY e medido
    de fora — memória e CPU lidas de `/proc`, latências observadas na tela que
    um terminal exibiria;
  - *motor*: a biblioteca usada dentro do processo de medição, com a
    renderização em um terminal de teste e o banco de dados em memória — para
    latências internas, vazão e memória do motor isolado.
- **Banco de dados em disco de verdade.** No nível do binário, a pasta de
  dados fica em `target/tmp` (ext4), não em `/tmp` (que aqui é memória): as
  gravações do SQLite pagam o custo real de confirmação no disco.
- **Memória:** `VmRSS` do processo. A memória dos processos filhos é medida à
  parte.
- **CPU:** tempo de CPU somado de todas as threads (`/proc/<pid>/task/*/schedstat`,
  resolução de nanossegundos) dividido pelo tempo decorrido, em uma janela de
  5 s. O percentual é de **um** núcleo.
- **Latência de tecla:** do envio da tecla até a tela do terminal hospedeiro
  mostrar o eco, com 25 ms de pausa entre teclas (ritmo de digitação), 200
  amostras. Inclui: leitura da tecla, envio ao PTY, eco, análise, quadro do
  CLT, escrita e análise pelo terminal hospedeiro. **Não** inclui o tempo de
  desenho de um emulador gráfico nem o do monitor.
- **Troca de aba:** da tecla até a barra de contexto mostrar a outra aba, com
  o painel inteiro redesenhado, 150 amostras.
- **Vazão:** todos os terminais emitem linhas coloridas de 100 colunas o mais
  rápido possível; mede-se o volume processado pelo tempo decorrido.
- **Carga contínua:** cada terminal emite 50 linhas por segundo,
  indefinidamente — ritmo de um agente em plena resposta, em **todos** os
  terminais ao mesmo tempo.
- **Indicadores piscando:** cada terminal informa `working` pelo protocolo
  de estado (OSC 7501) e fica parado. O ponto verde das abas visíveis e o do
  chat piscam a cada meio segundo; nada mais muda na tela. É o custo de um
  agente trabalhando em silêncio — o único caso em que o CLT redesenha sem
  ter recebido nada. Mesma janela de 5 s.
- **Inicialização** (20 amostras cada): com o banco já criado; em uma pasta de
  dados nova a cada vez (primeira execução); com 20 sessões e 200 chats
  gravados de antemão; e, desde a Fase 8, com 200 chats, **60 abas de agentes
  guardadas** e 2 000 prompts gravados — o CLT abre, toma as 60 abas para si
  (uma transação), desenha a primeira tela com o cartão de uma aba guardada,
  e não inicia processo nenhum.
- **Gravações no banco** (Fase 8; 400 amostras cada): com a biblioteca,
  fora do binário, em um banco em arquivo em `target/tmp` (ext4), no modo em
  que o CLT o usa (WAL, `synchronous = FULL`). Cada amostra é uma operação
  inteira, do pedido à confirmação no disco: guardar um prompt (com a poda
  do histórico); atualizar o que um agente informou; registrar uma aba e
  fechá-la (duas transações); e a gravação de saída de um CLT com 30 abas de
  agentes em 10 chats (uma transação). O banco tem 10 chats e 30 execuções;
  não é um banco grande.
- **Saída:** do `s` da confirmação até o processo terminar. O benchmark espera
  antes os 0,4 s que a confirmação exige
  ([ADR-034](DECISIONS.md#adr-034)); essa espera não entra na conta.

## Resultados

### Ambiente

- Data: 2026-12-29 05:13 UTC
- CPU: Intel(R) Core(TM) Ultra 9 275HX
- Núcleos lógicos: 24
- Memória total: 16071632 kB
- Kernel: 6.18.58.1-microsoft-standard-WSL2
- Compilador: rustc 1.101.0 (4fe83d837 2026-12-22)
- CLT: 0.1.0 (perfil de release, LTO)
- Janela: 148×43 (painel dos programas: 120×35) nas medições registradas
  aqui; desde o [ADR-107](DECISIONS.md#adr-107) a interface tem uma linha a
  mais, e o benchmark passou a usar 148×44 para manter o painel — nenhuma
  medição foi refeita depois disso; scrollback padrão: 2000 linhas
- Binário `clt`: 4.95 MiB

### Binário `clt` real (medido de fora, em um PTY)

#### Memória e CPU do processo do CLT

| Terminais | RSS em repouso (MiB) | RSS com saída contínua (MiB) | Threads | CPU em repouso (%) | CPU com indicadores piscando (%) | CPU com saída contínua (%) |
|---:|---:|---:|---:|---:|---:|---:|
| 1 | 8.2 | 10.9 | 5 | 0.00 | 0.08 | 1.77 |
| 10 | 11.3 | 39.0 | 32 | 0.00 | 0.09 | 2.42 |
| 30 | 17.8 | 101.6 | 92 | 0.00 | 0.10 | 3.57 |
| 50 | 24.2 | 164.0 | 152 | 0.00 | 0.11 | 4.94 |
| 100 | 40.7 | 319.9 | 302 | 0.00 | 0.15 | 7.66 |

#### Latência de ponta a ponta (ms)

| Terminais | Tecla→tela p50 | Tecla→tela p99 | Tecla→tela máx. | Troca de aba p50 | Troca de aba p99 | Troca de aba máx. | Encerramento |
|---:|---:|---:|---:|---:|---:|---:|---:|
| 1 | 0.79 | 1.58 | 3.03 | — | — | — | 4.52 |
| 10 | 0.74 | 1.58 | 4.27 | 0.65 | 1.24 | 1.35 | 10.78 |
| 30 | 0.77 | 1.42 | 1.73 | 0.64 | 1.15 | 1.23 | 14.71 |
| 50 | 0.79 | 1.51 | 1.77 | 0.71 | 1.34 | 1.34 | 13.38 |
| 100 | 0.80 | 1.25 | 1.50 | 0.69 | 1.15 | 1.30 | 27.01 |

### Motor (dentro do processo de medição)

#### Memória do motor

| Terminais | Criação de todos (ms) | RSS em repouso (MiB) | RSS com scrollback cheio (MiB) | Por terminal, scrollback cheio (MiB) | Threads | Descritores | RSS dos simuladores (MiB) |
|---:|---:|---:|---:|---:|---:|---:|---:|
| 1 | 1.55 | 4.4 | 10.1 | 10.06 | 4 | 7 | 1.9 |
| 10 | 9.51 | 7.5 | 63.6 | 6.36 | 31 | 34 | 19.0 |
| 30 | 74.62 | 14.1 | 181.9 | 6.06 | 91 | 94 | 57.0 |
| 50 | 142.95 | 20.7 | 300.4 | 6.01 | 151 | 154 | 95.0 |
| 100 | 466.27 | 37.1 | 596.1 | 5.96 | 301 | 304 | 189.9 |

#### Vazão com todos os terminais emitindo ao mesmo tempo

| Terminais | Volume (MiB) | Tempo (s) | Vazão (MiB/s) | CPU do CLT (s) |
|---:|---:|---:|---:|---:|
| 1 | 42.3 | 0.41 | 104.4 | 0.40 |
| 10 | 42.3 | 0.12 | 338.9 | 0.73 |
| 30 | 63.5 | 0.17 | 379.5 | 1.96 |
| 50 | 105.9 | 0.26 | 400.4 | 2.54 |
| 100 | 211.7 | 0.60 | 354.4 | 5.66 |

#### Latências internas (ms)

| Terminais | Quadro (média) | Troca de aba p50 | Troca de aba p99 | Tecla→quadro p50 | Tecla→quadro p99 | Tecla→quadro sob carga p50 | Tecla→quadro sob carga p99 |
|---:|---:|---:|---:|---:|---:|---:|---:|
| 1 | 0.12 | 0.12 | 0.28 | 0.22 | 0.46 | — | — |
| 10 | 0.15 | 0.14 | 0.37 | 0.26 | 0.63 | 0.35 | 2.12 |
| 30 | 0.14 | 0.14 | 0.27 | 0.23 | 0.51 | 0.29 | 4.41 |
| 50 | 0.15 | 0.18 | 0.63 | 0.28 | 0.85 | 1.45 | 8.59 |
| 100 | 0.19 | 0.18 | 0.41 | 0.32 | 0.74 | 1.33 | 8.62 |

#### Encerramento

| Terminais | Tempo para encerrar todos (ms) | Processos remanescentes |
|---:|---:|---:|
| 1 | 0.30 | 0 |
| 10 | 10.22 | 0 |
| 30 | 29.01 | 0 |
| 50 | 62.23 | 0 |
| 100 | 110.09 | 0 |

### Um terminal

| Medição | Resultado |
|---|---:|
| Emulador isolado, sem PTY (MiB/s) | 221 |
| Emulador isolado (linhas/s) | 2090451 |
| PTY + emulador, um processo emitindo (MiB/s) | 128 |
| PTY + emulador (linhas/s) | 1206459 |
| `clt --version`, mediana (ms) | 0.61 |
| Início até a primeira tela, mediana (ms) | 2.20 |
| Início até a primeira tela, pior caso (ms) | 2.62 |
| Primeira execução (cria o banco) até a primeira tela, mediana (ms) | 14.17 |
| Início com 20 sessões e 200 chats gravados, mediana (ms) | 2.69 |
| Início até o prompt de um programa, mediana (ms) | 6.56 |
| Início com 200 chats, 60 abas guardadas e 2 000 prompts gravados, mediana (ms) | 6.02 |

### Gravações no banco (arquivo em disco, uma por evento)

| Gravação | Mediana (ms) | p99 (ms) | Pior caso (ms) |
|---|---:|---:|---:|
| Prompt enviado (histórico do chat) | 1.53 | 2.49 | 4.12 |
| O que o agente informou (modelo, tokens) | 0.62 | 1.84 | 2.40 |
| Aba de agente aberta e fechada | 1.44 | 3.00 | 6.24 |
| Saída do CLT (30 abas, 10 chats, rascunhos) | 0.92 | 2.44 | 5.08 |

Modo de sincronização do SQLite nestas medições: `synchronous = FULL`.

## Leitura dos resultados

**Memória.** O custo fixo é de 8,2 MiB e cada terminal ocioso acrescenta cerca
de 0,3 MiB. O que pesa é o histórico: o emulador guarda 24 bytes por célula e
aloca cada linha na largura inteira, o que dá ~5,96 MiB por terminal com 2000
linhas cheias a 120 colunas. O histórico é alocado conforme a saída chega, e
programas de tela cheia que usam a tela alternativa (como o Codex) não o
preenchem. A coluna "RSS com saída contínua" mostra um ponto intermediário:
cerca de 8 s de saída, com o histórico ainda enchendo. Fórmula prática:
`colunas × (linhas visíveis + scrollback) × 24 bytes` por terminal, no pior
caso. Os registros de estado de cada terminal são limitados (64 por
terminal, textos de até 256 caracteres) e não aparecem na medida.

**CPU.** Em repouso o processo não acorda — não há temporizador, nem para
conferir a branch exibida ([ADR-030](DECISIONS.md#adr-030)). Com um indicador
piscando na tela, o CLT desenha dois quadros por segundo e gasta
0,08–0,15 % de um núcleo; sem nada piscando, volta a zero
([ADR-058](DECISIONS.md#adr-058)). O prazo de leitura dos arquivos de sessão,
da Fase 7, só é armado por um evento de uma aba de agente acompanhada
([ADR-069](DECISIONS.md#adr-069)): com as abas paradas, nada acorda o
processo. A persistência da Fase 8 não tem temporizador: o banco é gravado
quando algo acontece ([ADR-077](DECISIONS.md#adr-077)). A memória da Fase 9
também não: a pasta não é observada, e os arquivos só são lidos quando um
agente é aberto ou quando o usuário usa `/memory`
([ADR-087](DECISIONS.md#adr-087)). Sob carga, o custo
vem da análise da saída
(em paralelo, uma thread por terminal) e do redesenho da aba visível,
limitado a 60 quadros por segundo. As abas ocultas não geram trabalho na
interface.

**Latência.** A tecla chega à tela em menos de 1 ms na mediana, sem depender do
número de terminais. O limite de 60 quadros/s impõe um teto diferente: uma
saída que chega logo depois de um quadro espera até 16 ms pelo próximo.

**Latência sob carga.** Com todos os outros terminais emitindo no máximo, a
mediana interna sobe de 0,2 ms para 1,3 ms com 100 terminais, e o percentil 99
para 8,6 ms (5,0 e 15,5 ms, e 2,8 e 27,9 ms, nas outras duas execuções desta
fase). É a medida mais instável do conjunto: nas execuções completas das
fases 3 a 8 a mediana ficou entre 1,0 e 8,8 ms e o percentil 99 entre 11,9 e
33,9 ms. O cenário é extremo: 99 terminais despejando saída sem pausa,
mais threads do que núcleos.

**Vazão.** Um terminal processa 128 MiB/s de ponta a ponta nesta execução
(221 MiB/s só o emulador) — abaixo dos 143–148 MiB/s da Fase 8, por um
motivo que não sei apontar ([Fase 8 × Fase 9](#fase-8--fase-9)). Com vários
terminais, as threads leitoras trabalham em paralelo e a vazão agregada
fica em ~340–400 MiB/s nesta máquina de 24 núcleos. Em uma máquina com
menos núcleos a vazão agregada será menor.

**Inicialização.** 2,2 ms até a primeira tela com o banco já criado, e
2,7 ms com 200 chats gravados: carregar sessões, chats, perfis e
configurações não pesa nessa escala. A primeira execução leva 14,2 ms porque
cria o banco e grava os três perfis padrão, a primeira sessão e o primeiro
chat, com confirmação no disco. A memória do projeto não é lida ao abrir o
CLT.

**Reabrir com abas guardadas.** Com 200 chats, 60 abas de agentes guardadas
e 2 000 prompts no banco, a primeira tela sai em 6,0 ms — cerca de 3,8 ms a
mais que o início comum. O que entra nessa diferença: uma transação gravada
(as 60 abas passam a ser deste CLT, [ADR-076](DECISIONS.md#adr-076)), a
leitura das 60 execuções e o primeiro quadro com o cartão de uma aba
guardada. Os prompts não entram: o histórico de um chat só é lido quando o
chat é usado. Nenhum processo é iniciado
([ADR-074](DECISIONS.md#adr-074)); com 60 agentes reabertos sozinhos, o
custo seria o de 60 CLIs, não o do CLT.

**Gravações no banco.** Cada uma é confirmada no disco antes de voltar
(`synchronous = FULL`, [ADR-073](DECISIONS.md#adr-073)) e acontece na thread
da interface, em um acontecimento — nunca por quadro nem por tecla
([ADR-077](DECISIONS.md#adr-077)). Na tabela: 1,5 ms para um prompt enviado,
0,6 ms para o que um agente informou (no máximo uma vez a cada 30 s por aba,
fora a primeira vez que o identificador da conversa aparece), 1,4 ms para
abrir e fechar uma aba, 0,9 ms para a saída de um CLT com 30 abas. São
medianas de 400 gravações; o percentil 99 fica entre 1,8 e 3,0 ms e o pior
caso entre 2,4 e 6,2 ms. Um quadro a 60 por segundo dura 16,7 ms: nesta
execução nenhuma gravação chegou a um quadro. **Essas medidas dependem do
disco e do que mais a máquina grava no momento**: na execução das 05:17
desta fase, com o disco ocupado por outro programa, as medianas subiram
para 0,8–2,4 ms e uma gravação levou 22,3 ms — mais que um quadro. As
faixas vistas em cada fase estão em [Fase 8 × Fase 9](#fase-8--fase-9) e
[Fase 7 × Fase 8](#fase-7--fase-8).

**Encerramento.** Sair do CLT leva de 5 a 27 ms com os terminais ociosos.
Encerrar 100 terminais que estão todos emitindo leva 110 ms no motor, sem
deixar processos; boa parte desse tempo é a liberação da memória dos
históricos.

## Fase 8 × Fase 9

A Fase 8 são as três execuções de 02:00, 02:03 e 02:09 UTC de 2026-12-29 (a
das 02:09 é a do código final daquela fase). A Fase 9 foi medida por inteiro
três vezes, às 05:10, 05:13 e 05:17 UTC do mesmo dia, todas no código
final. **A das 05:13 é a das tabelas acima.**

**Nenhuma das três foi feita com a máquina parada.** Outros programas do
usuário estavam abertos, e a máquina tinha pouca memória livre e de 2,9 a
4,0 GB em troca de disco (swap) durante as medições; antes da primeira, o
`vmstat` mostrava de 89 a 99 % de ociosidade, não os 99–100 % da Fase 8.
Durante as duas primeiras, esta mesma sessão de trabalho editava a
documentação (scripts curtos de texto e, durante a primeira, a leitura de
um arquivo grande). A terceira rodou sem mais nada desta sessão, mas
terminou com o disco ocupado por outro programa: o `vmstat` logo depois
mostrava dezenas de MB/s de leitura e de escrita. Os sinais aparecem nas
medidas — na primeira, a CPU com 50 e 100 terminais emitindo (7,4 % e
16,5 %) e um percentil 99 de tecla de 10,8 ms; na terceira, os cenários de
início (4,8 ms até a primeira tela, contra 2,2–2,5) e as gravações. A
segunda não tem nenhum desses sinais, e por isso é a das tabelas. Não
descartei as outras: mostram quanto as medidas variam nesta máquina.

| Medida | Fase 8 (02:00 / 02:03 / 02:09) | Fase 9 (05:10 / 05:13 / 05:17) |
|---|---:|---:|
| RSS com 1 terminal (MiB) | 7,9 / 8,0 / 8,0 | 8,2 / 8,2 / 8,1 |
| RSS com 100 terminais ociosos (MiB) | 40,3 / 40,4 / 40,5 | 40,6 / 40,7 / 40,6 |
| Por terminal, histórico cheio (MiB) | 5,96 / 5,96 / 5,96 | 5,96 / 5,96 / 5,96 |
| CPU em repouso (%) | 0,00 / 0,00 / 0,00 | 0,00 / 0,00 / 0,00 |
| CPU com indicadores piscando (%) | 0,08–0,11 / 0,08–0,11 / 0,08–0,12 | 0,09–0,15 / 0,08–0,15 / 0,08–0,12 |
| CPU com 1 terminal emitindo (%) | 1,59 / 2,03 / 1,62 | 2,26 / 1,77 / 1,72 |
| CPU com 10 terminais emitindo (%) | 2,54 / 2,80 / 2,06 | 2,58 / 2,42 / 2,14 |
| CPU com 30 terminais emitindo (%) | 3,51 / 4,30 / 3,05 | 3,74 / 3,57 / 3,12 |
| CPU com 50 terminais emitindo (%) | 11,17 / 5,55 / 3,98 | 7,41 / 4,94 / 4,21 |
| CPU com 100 terminais emitindo (%) | 17,56 / 8,25 / 7,95 | 16,54 / 7,66 / 6,74 |
| Tecla→tela, mediana (ms) | 0,79–0,89 / 0,70–0,85 / 0,76–0,87 | 0,74–0,90 / 0,74–0,80 / 0,74–0,88 |
| Tecla→tela, percentil 99 (ms) | 1,55–2,76 / 1,16–2,32 / 1,42–1,66 | 1,33–10,84 / 1,25–1,58 / 1,46–1,93 |
| Tecla→tela, pior caso (ms) | 18,63 / 7,09 / 2,89 | 12,03 / 4,27 / 2,20 |
| Troca de aba, mediana (ms) | 0,62–0,84 / 0,63–0,73 / 0,66–0,70 | 0,64–0,83 / 0,64–0,71 / 0,64–0,76 |
| Troca de aba, pior caso (ms) | 2,00 / 5,20 / 2,57 | 10,10 / 1,35 / 2,12 |
| Quadro completo, média (ms) | 0,12–0,15 / 0,13–0,17 / 0,12–0,16 | 0,13–0,16 / 0,12–0,19 / 0,12–0,16 |
| Tecla→quadro, mediana interna (ms) | 0,21–0,30 / 0,21–0,28 / 0,20–0,25 | 0,19–0,25 / 0,22–0,32 / 0,19–0,24 |
| Tecla→quadro sob carga, 100 terminais, p50 (ms) | 5,4 / 1,0 / 4,7 | 5,0 / 1,3 / 2,8 |
| Tecla→quadro sob carga, 100 terminais, p99 (ms) | 23,4 / 16,4 / 13,5 | 15,5 / 8,6 / 27,9 |
| Emulador isolado, sem PTY (MiB/s) | 226 / 214 / 231 | 219 / 221 / 228 |
| Vazão, PTY + emulador, um processo (MiB/s) | 143 / 146 / 148 | 122 / 128 / 126 |
| `clt --version`, mediana (ms) | 0,57 / 0,57 / 0,56 | 0,59 / 0,61 / 0,56 |
| Início até a primeira tela, mediana (ms) | 2,32 / 2,25 / 2,26 | 2,49 / 2,20 / 4,83 |
| Primeira execução, que cria o banco (ms) | 13,75 / 13,75 / 13,73 | 14,09 / 14,17 / 14,29 |
| Início com 20 sessões e 200 chats (ms) | 2,41 / 2,55 / 2,44 | 2,48 / 2,69 / 2,60 |
| Início até o prompt de um programa, mediana (ms) | 6,48 / 6,51 / 6,83 | 6,53 / 6,56 / 9,66 |
| Início com 200 chats, 60 abas guardadas e 2 000 prompts (ms) | 7,00 / 6,54 / 5,91 | 6,26 / 6,02 / 9,54 |
| Saída do CLT, 1 terminal (ms) | 5,3 / 7,9 / 4,8 | 6,1 / 4,5 / 4,8 |
| Saída do CLT, 100 terminais (ms) | 25,1 / 24,1 / 23,2 | 41,9 / 27,0 / 27,2 |
| Encerrar 100 terminais emitindo, no motor (ms) | 142,6 / 103,7 / 103,6 | 100,6 / 110,1 / 131,5 |
| Binário (MiB) | 4,79 / 4,79 / 4,79 | 4,95 / 4,95 / 4,95 |

Gravações no banco, nas três execuções:

| Gravação | Mediana (ms): 05:10 / 05:13 / 05:17 | p99, as três | Pior caso, as três |
|---|---:|---:|---:|
| Prompt enviado | 1,43 / 1,53 / 2,11 | 2,25–6,39 | 3,93–10,11 |
| O que o agente informou | 0,67 / 0,62 / 0,79 | 1,80–2,87 | 2,12–16,40 |
| Aba aberta e fechada | 1,94 / 1,44 / 2,42 | 3,00–6,71 | 6,24–22,27 |
| Saída do CLT (30 abas, 10 chats) | 0,93 / 0,92 / 1,65 | 2,44–4,42 | 5,08–5,88 |

Leitura honesta dessas tabelas:

- **O que a Fase 9 custou, com segurança:**
  - binário: de 5 026 912 para 5 194 592 bytes (167 680 bytes a mais): o
    módulo da memória (arquivos, seções, busca, aviso), as janelas e os
    textos. Nenhuma biblioteca nova;
  - memória fixa: 8,1–8,2 MiB com um terminal, contra 7,9–8,0; 40,6–40,7
    contra 40,3–40,5 MiB com 100. No motor isolado, 4,4–4,6 MiB com um
    terminal e 36,8–37,1 com 100 (eram 4,3 e 36,8–36,9). A diferença é
    fixa, não por terminal.
- **CPU em repouso: 0,00 %, como antes.** A memória não tem temporizador e
  não observa a pasta.
- **CPU com 100 terminais emitindo: 7,66 e 6,74 %** nas duas execuções sem
  sinal de interferência nessa medida — dentro da faixa da Fase 8 (seis
  medidas entre 6,35 e 8,25 %). **A dúvida que ficou da Fase 8 continua
  como estava**: o centro segue cerca de um ponto acima da Fase 7, e
  continua faltando o binário antigo para medir lado a lado.
- **Vazão de um terminal sozinho (PTY + emulador): 122, 128 e 126 MiB/s,
  contra 143, 146 e 148 na Fase 8 — e não sei dizer por quê.** O emulador
  isolado ficou igual (219–228 contra 214–231 MiB/s), e a vazão com 10 a
  100 terminais também (339–440 contra ~380–426 MiB/s). A Fase 9 não toca
  nesse caminho — leitura do PTY, emulador, thread escritora. O que mudou
  entre as duas medições foi a máquina, com pouca memória livre e troca em
  disco nas três execuções desta fase; **não verifiquei que seja essa a
  causa**. Sem o binário da Fase 8 para medir no mesmo momento, não dá para
  separar: fica registrado como diferença a conferir quando houver
  histórico no Git.
- **Primeira execução, que cria o banco: 14,1–14,3 ms, contra 13,7–13,8.**
  Cerca de meio milissegundo a mais, nas três. Nada da Fase 9 é gravado na
  criação do banco; pode ser o binário maior ou o disco. Não medi as
  partes.
- **Latência de uma tecla, troca de aba, quadro, emulador, `clt --version`,
  início com 200 chats, saída do CLT:** dentro da variação já vista. Na
  execução das 05:13, a tecla teve mediana de 0,74–0,80 ms e pior caso de
  4,3 ms. Primeira tela, início até o prompt de um programa e reabrir com
  abas guardadas ficaram como na Fase 8 nas duas primeiras execuções (2,2 e
  2,5 ms; 6,5 e 6,6 ms; 6,0 e 6,3 ms) e bem acima na terceira (4,8, 9,7 e
  9,5 ms), a do disco ocupado.
- **Gravações:** as execuções das 05:10 e 05:13 ficaram nas faixas da
  Fase 8; a das 05:17, acima em todas, com o pior caso do conjunto
  (22,3 ms em "aba aberta e fechada"). O código das gravações não mudou
  nesta fase.
- **Encerrar 100 terminais emitindo, no motor: 101, 110 e 131 ms**, contra
  104–143 na Fase 8. Oscila entre execuções; nada desta fase está nesse
  caminho.
- **O que este benchmark não exercita da Fase 9: nada da memória.** Os
  terminais são abas de comando — não recebem o aviso —, e nenhum cenário
  usa `/memory`, `/context` ou `/clear`. O custo da memória foi medido à
  parte, com o código real, no
  [Benchmark de contexto](#benchmark-de-contexto): abrir um agente paga
  menos de 10 µs pela listagem da pasta e pelo aviso (75 µs com 64
  arquivos), e `/memory search` roda na thread da interface, de 0,5 ms a
  0,10 s conforme o tamanho da memória (0,19 s na pior forma construída).
  **Não medido**: o efeito de uma busca de 0,1–0,2 s sobre a interface com
  agentes emitindo; `/clear`, que custa encerrar e iniciar um CLI; a janela
  `/memory` com a memória no tamanho máximo dentro do binário (a leitura
  foi medida com a biblioteca: 5 a 13 ms).

## Fase 7 × Fase 8

A Fase 7 são as duas execuções das 22:50 e 22:53 UTC de 2026-12-28. A Fase 8
foi medida por inteiro três vezes, às 02:00, 02:03 e 02:09 UTC de
2026-12-29. **A das 02:09 é a das tabelas acima e é a única no código
final**; as duas primeiras são de antes de duas mudanças pequenas — uma
instrução preparada uma vez só ao tomar as abas guardadas, e uma regra do
rascunho na saída do CLT (que o programa de medição não exercita). A coluna
da Fase 8 mostra as três, nessa ordem.

**A máquina não parece ter estado igualmente parada nas três.** Antes da
primeira o `vmstat` mostrava 99–100 % de ociosidade, e as três rodaram em
seguida. Há sinais de que outros programas trabalharam durante as duas
primeiras: arquivos de outro programa, de outras pastas, foram modificados
pela última vez às 02:07 UTC, entre a segunda e a terceira. E aparece nas
medidas: a CPU com 50 e 100 terminais
emitindo, de 11,2 % e 17,6 % na primeira; a vazão com 100, de 117,5 MiB/s na
segunda (contra 391–393 nas outras); o pior caso de uma tecla, de 18,6 ms na
primeira. A terceira não tem nenhum desses sinais. Não descartei as duas
primeiras: mostram quanto as medidas variam quando a máquina não está
parada, e nas medidas em que as três concordam a conclusão fica mais firme.

| Medida | Fase 7 (22:50 / 22:53) | Fase 8 (02:00 / 02:03 / 02:09) |
|---|---:|---:|
| RSS com 1 terminal (MiB) | 7,8 / 7,8 | 7,9 / 8,0 / 8,0 |
| RSS com 100 terminais ociosos (MiB) | 40,2 / 40,2 | 40,3 / 40,4 / 40,5 |
| Por terminal, histórico cheio (MiB) | 5,96 / 5,96 | 5,96 / 5,96 / 5,96 |
| CPU em repouso (%) | 0,00 / 0,00 | 0,00 / 0,00 / 0,00 |
| CPU com indicadores piscando (%) | 0,09–0,14 / 0,08–0,13 | 0,08–0,11 / 0,08–0,11 / 0,08–0,12 |
| CPU com 1 terminal emitindo (%) | 1,65 / 1,75 | 1,59 / 2,03 / 1,62 |
| CPU com 10 terminais emitindo (%) | 2,17 / 2,15 | 2,54 / 2,80 / 2,06 |
| CPU com 30 terminais emitindo (%) | 3,07 / 3,02 | 3,51 / 4,30 / 3,05 |
| CPU com 50 terminais emitindo (%) | 3,84 / 3,95 | 11,17 / 5,55 / 3,98 |
| CPU com 100 terminais emitindo (%) | 6,05 / 6,67 | 17,56 / 8,25 / 7,95 |
| Tecla→tela, mediana (ms) | 0,73–0,83 / 0,72–0,90 | 0,79–0,89 / 0,70–0,85 / 0,76–0,87 |
| Tecla→tela, percentil 99 (ms) | 1,45–1,82 / 1,42–1,80 | 1,55–2,76 / 1,16–2,32 / 1,42–1,66 |
| Tecla→tela, pior caso (ms) | 3,73 / 3,21 | 18,63 / 7,09 / 2,89 |
| Troca de aba, mediana (ms) | 0,61–0,68 / 0,63–0,72 | 0,62–0,84 / 0,63–0,73 / 0,66–0,70 |
| Troca de aba, pior caso (ms) | 4,23 / 1,63 | 2,00 / 5,20 / 2,57 |
| Quadro completo, média (ms) | 0,12–0,16 / 0,12–0,16 | 0,12–0,15 / 0,13–0,17 / 0,12–0,16 |
| Tecla→quadro, mediana interna (ms) | 0,22–0,26 / 0,21–0,22 | 0,21–0,30 / 0,21–0,28 / 0,20–0,25 |
| Tecla→quadro sob carga, 100 terminais, p50 (ms) | 6,2 / 2,8 | 5,4 / 1,0 / 4,7 |
| Tecla→quadro sob carga, 100 terminais, p99 (ms) | 21,3 / 12,5 | 23,4 / 16,4 / 13,5 |
| Emulador isolado, sem PTY (MiB/s) | 236 / 230 | 226 / 214 / 231 |
| Vazão, PTY + emulador, um processo (MiB/s) | 146 / 146 | 143 / 146 / 148 |
| `clt --version`, mediana (ms) | 0,54 / 0,54 | 0,57 / 0,57 / 0,56 |
| Início até a primeira tela, mediana (ms) | 2,29 / 2,32 | 2,32 / 2,25 / 2,26 |
| Primeira execução, que cria o banco (ms) | 13,54 / 13,13 | 13,75 / 13,75 / 13,73 |
| Início com 20 sessões e 200 chats (ms) | 2,26 / 2,35 | 2,41 / 2,55 / 2,44 |
| Início até o prompt de um programa, mediana (ms) | 6,03 / 5,78 | 6,48 / 6,51 / 6,83 |
| Início com 200 chats, 60 abas guardadas e 2 000 prompts (ms) | — | 7,00 / 6,54 / 5,91 |
| Saída do CLT, 1 terminal (ms) | 6,5 / 8,2 | 5,3 / 7,9 / 4,8 |
| Saída do CLT, 100 terminais (ms) | 26,7 / 22,9 | 25,1 / 24,1 / 23,2 |
| Encerrar 100 terminais emitindo, no motor (ms) | 88,5 / 95,1 | 142,6 / 103,7 / 103,6 |
| Binário (MiB) | 4,48 / 4,48 | 4,79 / 4,79 / 4,79 |

Gravações no banco (só existem na Fase 8), nas três execuções completas e em
mais cinco repetições só desse cenário, feitas depois, no código final:

| Gravação | Mediana (ms): 02:00 / 02:03 / 02:09 | Mediana, cinco repetições | p99, as oito | Pior caso, as oito |
|---|---:|---:|---:|---:|
| Prompt enviado | 1,49 / 1,54 / 1,43 | 1,34–1,44 | 1,82–2,75 | 3,28–7,16 |
| O que o agente informou | 0,64 / 0,67 / 0,60 | 0,59–0,64 | 1,35–2,03 | 1,46–5,85 |
| Aba aberta e fechada | 2,01 / 1,99 / 1,30 | 1,33–1,91 | 2,35–5,22 | 4,34–8,05 |
| Saída do CLT (30 abas, 10 chats) | 1,77 / 1,94 / 0,87 | 0,90–1,06 | 1,91–5,68 | 2,61–9,13 |

Leitura honesta dessas tabelas:

- **O que a Fase 8 custou, com segurança:**
  - binário: de 4 698 592 para 5 026 912 bytes (328 320 bytes a mais): a
    biblioteca `toml` e as que ela traz, as tabelas e consultas novas, as
    configurações, o cartão da aba guardada, os textos;
  - memória fixa: 7,9–8,0 MiB com um terminal, contra 7,8; 40,3–40,5 contra
    40,2 MiB com 100. No motor isolado, 4,3 MiB com um terminal e
    36,8–36,9 com 100 (eram 4,3 e 36,5–36,7): a diferença é fixa, não por
    terminal;
  - as gravações: antes desta fase o CLT só gravava nas operações sobre
    sessões, chats e perfis. Agora grava também nos acontecimentos da
    segunda tabela.
- **CPU em repouso: 0,00 %, como antes.** A fase não acrescentou
  temporizador nenhum.
- **CPU com 100 terminais emitindo: acima da Fase 7, e não sei dizer por
  quê.** Na execução das 02:09, 7,95 %; na das 02:03, 8,25 %; em mais quatro
  repetições só desse cenário, feitas depois com a máquina parada, 7,13,
  6,35, 7,62 e 7,62 %. São seis medidas entre 6,35 e 8,25 %, contra 6,05 e
  6,67 % nas duas da Fase 7 (e 6,68 % na da Fase 6). As faixas se tocam, mas
  o centro desta fase é cerca de um ponto mais alto. Com 1, 10, 30 e 50
  terminais a execução das 02:09 coincide com a Fase 7 (1,62, 2,06, 3,05 e
  3,98 %). O que posso afirmar: o código desta fase não faz nada por evento
  de saída em uma aba de comando — a gravação do que um agente informa só é
  chamada para abas de agente, e só quando o que ele informa muda. O que não
  posso: descartar um efeito indireto, ou atribuir a diferença à máquina,
  **sem o binário da Fase 7 para medir lado a lado no mesmo momento**. O
  projeto ainda não tem nenhum commit; com um histórico, essa comparação
  passa a ser possível.
- **Início até o prompt de um programa: 6,5–6,8 ms, contra 5,8–6,0 na
  Fase 7 e 6,6 na Fase 6.** Uma aba de comando não é registrada no banco, e
  a primeira tela sai no mesmo tempo de antes (2,25–2,32 ms); a diferença
  está em iniciar o programa e receber a saída dele. Fica dentro do que as
  fases anteriores mostraram entre si, e não sei atribuí-la.
- **Início com 20 sessões e 200 chats: 2,41–2,55 ms, contra 2,26–2,35.**
  Um ou dois décimos de milissegundo a mais, nas três execuções. É coerente
  com o que a abertura passou a fazer — ler as abas guardadas, as abas
  ativas, os rascunhos e as configurações, e tomar as abas para si —, mas
  não medi cada parte. Com o banco quase vazio (a primeira tela comum) a
  diferença não aparece.
- **Reabrir com 60 abas guardadas: 5,9 ms**, e 6,0, 6,3 e 6,5 ms em três
  repetições só desse cenário, no código final. As duas primeiras execuções
  completas (7,0 e 6,5 ms) são de antes de a instrução que marca o dono
  passar a ser preparada uma vez, e não a cada aba.
- **Gravações: as medianas de "aba aberta e fechada" e de "saída" mudaram
  entre execuções mais do que as outras** — 2,0 e 1,8–1,9 ms nas duas
  primeiras; 1,30 e 0,87 ms na terceira; 1,33–1,91 e 0,90–1,06 ms nas cinco
  repetições. O código dessas duas gravações é o mesmo nas oito medições. A
  explicação mais provável é o disco, dividido com o que mais a máquina
  gravava — as duas primeiras execuções são as mesmas que mostram
  interferência nas outras medidas —, mas **não foi verificada**. Para
  dimensionar, vale a
  faixa: de 0,6 a 2,0 ms na mediana, conforme a gravação e o momento, e até
  9,1 ms no pior caso visto em 3 200 gravações de cada tipo.
- **`synchronous = NORMAL` foi medido uma vez, à parte**, antes de escolher
  o modo: a mediana de um prompt caiu para 0,02 ms, e o pior caso ficou em 6
  a 9 ms (os pontos de verificação do WAL). Não está nas tabelas porque não
  é o modo que o CLT usa ([ADR-073](DECISIONS.md#adr-073)).
- **Latência de uma tecla, troca de aba, quadro, emulador, vazão de um
  terminal, `clt --version`, primeira tela, primeira execução, saída do
  CLT:** dentro da variação já vista. Na execução das 02:09, a tecla teve
  mediana de 0,76–0,87 ms e pior caso de 2,9 ms.
- **Encerrar 100 terminais emitindo, no motor: 104 ms nas duas últimas,
  143 na primeira**, contra 89–95 na Fase 7 e 118 na Fase 6. Oscila entre
  fases e entre execuções; nada desta fase está nesse caminho (o motor do
  benchmark usa o banco em memória e não registra as abas).
- **O que este benchmark não exercita da Fase 8:**
  - as gravações **dentro do binário**: os terminais do benchmark são abas
    de comando, que não são registradas. O custo de cada gravação foi medido
    com a biblioteca, sozinho; o efeito de uma gravação de 1 a 2 ms sobre o
    quadro seguinte, com a interface desenhando, não foi;
  - **dois CLTs gravando no mesmo banco**. Uma gravação espera a outra por
    até 2 s, na thread da interface; os testes conferem que espera e dá
    certo, não quanto custa;
  - **um banco grande**: as medidas usam 10 chats e 30 execuções (gravações)
    e 200 chats, 60 abas e 2 000 prompts (abertura). Milhares de execuções
    guardadas — que hoje se acumulam sem limite — não foram medidos;
  - a leitura do histórico de um chat (feita no primeiro uso do chat), a
    janela `/usage` com execuções anteriores e a janela `/settings`;
  - a retomada de uma aba guardada, que inclui procurar o arquivo de sessão
    do CLI (no Codex, uma procura em pastas, com limite de trabalho);
  - a leitura do `config.toml` (está dentro das medidas de início, com o
    arquivo ausente).

## Fase 6 × Fase 7

A Fase 6 é a execução das 20:23 UTC (a terceira daquela fase, no código
final, com a máquina parada). A Fase 7 foi medida por inteiro duas vezes, às
22:50 e às 22:53, as duas no código final e com a máquina parada antes de
começar (conferido com `vmstat`: 100 % e 99 % de ociosidade). A das 22:50 é a
das tabelas acima. A coluna da Fase 7 mostra as duas, nessa ordem.

**A janela mudou; o painel, não.** A moldura da área de entrada
([ADR-071](DECISIONS.md#adr-071)) ocupa duas linhas a mais. Para os programas
continuarem com 120×35 — a regra deste documento desde a Fase 1 —, a janela
medida passou de 148×41 para 148×43. O CLT desenha, portanto, duas linhas a
mais por quadro do que na Fase 6 (a moldura); os programas recebem o mesmo
espaço.

| Medida | Fase 6 (20:23) | Fase 7 (22:50 / 22:53) |
|---|---:|---:|
| RSS com 1 terminal (MiB) | 7,5 | 7,8 / 7,8 |
| RSS com 100 terminais ociosos (MiB) | 39,8 | 40,2 / 40,2 |
| Por terminal, histórico cheio (MiB) | 5,96 | 5,96 / 5,96 |
| CPU em repouso (%) | 0,00 | 0,00 / 0,00 |
| CPU com indicadores piscando (%) | 0,08–0,12 | 0,09–0,14 / 0,08–0,13 |
| CPU com 1 terminal emitindo (%) | 1,56 | 1,65 / 1,75 |
| CPU com 10 terminais emitindo (%) | 2,07 | 2,17 / 2,15 |
| CPU com 30 terminais emitindo (%) | 3,16 | 3,07 / 3,02 |
| CPU com 50 terminais emitindo (%) | 4,13 | 3,84 / 3,95 |
| CPU com 100 terminais emitindo (%) | 6,68 | 6,05 / 6,67 |
| Tecla→tela, mediana (ms) | 0,79–0,84 | 0,73–0,83 / 0,72–0,90 |
| Tecla→tela, percentil 99 (ms) | 1,46–1,68 | 1,45–1,82 / 1,42–1,80 |
| Tecla→tela, pior caso (ms) | 2,00 | 3,73 / 3,21 |
| Troca de aba, mediana (ms) | 0,63–0,66 | 0,61–0,68 / 0,63–0,72 |
| Troca de aba, pior caso (ms) | 2,77 | 4,23 / 1,63 |
| Quadro completo, média (ms) | 0,12–0,15 | 0,12–0,16 / 0,12–0,16 |
| Tecla→quadro, mediana interna (ms) | 0,19–0,25 | 0,22–0,26 / 0,21–0,22 |
| Tecla→quadro sob carga, 100 terminais, p50 (ms) | 4,0 | 6,2 / 2,8 |
| Tecla→quadro sob carga, 100 terminais, p99 (ms) | 17,2 | 21,3 / 12,5 |
| Emulador isolado, sem PTY (MiB/s) | 231 | 236 / 230 |
| Vazão, PTY + emulador, um processo (MiB/s) | 144 | 146 / 146 |
| `clt --version`, mediana (ms) | 0,53 | 0,54 / 0,54 |
| Início até a primeira tela, mediana (ms) | 2,27 | 2,29 / 2,32 |
| Primeira execução, que cria o banco (ms) | 12,82 | 13,54 / 13,13 |
| Início com 20 sessões e 200 chats (ms) | 2,24 | 2,26 / 2,35 |
| Início até o prompt de um programa, mediana (ms) | 6,59 | 6,03 / 5,78 |
| Saída do CLT, 1 terminal (ms) | 5,1 | 6,5 / 8,2 |
| Saída do CLT, 100 terminais (ms) | 28,8 | 26,7 / 22,9 |
| Encerrar 100 terminais emitindo, no motor (ms) | 117,7 | 88,5 / 95,1 |
| Binário (MiB) | 4,21 | 4,48 / 4,48 |

Leitura honesta dessa tabela:

- **O que a Fase 7 custou, com segurança:**
  - binário: de 4 419 040 para 4 698 592 bytes (279 552 bytes a mais): o
    `serde_json`, os leitores do título e dos arquivos de sessão, a lista de
    modelos, a janela de consumo, os textos;
  - memória fixa: 7,8 MiB com um terminal, contra 7,5; 40,2 contra 39,8 MiB
    com 100. No motor isolado, 4,3 contra 4,1 MiB com um terminal e
    36,5–36,7 contra 36,4 com 100: a diferença é fixa, não por terminal.
- **CPU em repouso: 0,00 %, como antes.** A fase acrescentou ao laço um
  prazo para ler os arquivos de sessão
  ([ADR-069](DECISIONS.md#adr-069)), mas ele só é armado por um evento de uma
  aba de agente acompanhada. Vale a ressalva do último item: o benchmark não
  tem abas assim.
- **CPU com saída contínua: dentro da variação.** As duas execuções ficaram
  um pouco acima da Fase 6 com 1 e 10 terminais (0,08 a 0,19 ponto), abaixo
  com 30 e 50 (0,09 a 0,29 ponto) e igual ou abaixo com 100. A variação
  entre execuções do mesmo binário, medida na Fase 6, é de uns ±0,2 ponto.
  **Não há sinal de piora nem de melhora**, e duas execuções de cada lado
  não permitem afirmar diferenças desse tamanho.
- **Latência de uma tecla: mediana de 0,72–0,90 ms, contra 0,79–0,84 ms.**
  Ora abaixo, ora acima. O percentil 99 ficou em 1,42–1,82 ms (era
  1,46–1,68). O pior caso, de 3,7 e 3,2 ms, é maior que o da execução das
  20:23 (2,0 ms) e está dentro do que as outras duas execuções da Fase 6
  mostraram (3,1 e 4,3 ms): é uma amostra em 200.
- **Quadro completo:** 0,12–0,16 ms, contra 0,12–0,15 (e 0,12–0,16 nas
  outras execuções da Fase 6). As duas linhas a mais da moldura e a barra de
  contexto com mais campos não aparecem na medida.
- **Tecla sob carga extrema, 100 terminais:** mediana de 6,2 e 2,8 ms e
  percentil 99 de 21,3 e 12,5 ms — as duas execuções desta fase diferem mais
  entre si do que da Fase 6. É a medida mais instável do conjunto.
- **O que não mudou:** memória por terminal, emulador isolado, vazão,
  `clt --version`, inicialização (a primeira execução ficou em 13,1–13,5 ms,
  dentro dos 12,6 a 15,5 ms já vistos).
- **A dúvida da fase anterior continua.** A diferença pequena e de sinal
  constante entre a Fase 5 e a Fase 6 não foi esclarecida aqui: continua sem
  o binário da Fase 5 para medir lado a lado
  ([Fase 5 × Fase 6](#fase-5--fase-6)).
- **Dois ajustes no programa de medição, os dois por causa da moldura:** a
  altura da janela (acima) e a linha em que a medição de troca de aba procura
  a barra de contexto, que subiu duas linhas. Os dois foram feitos lendo o
  código, antes de qualquer número deste documento ser colhido; um ensaio com
  1 e 10 terminais confirmou que a medição funcionava.
- **O que este benchmark não exercita da Fase 7 — que é quase tudo o que a
  fase acrescentou.** Os terminais do benchmark são abas de comando
  (`--exec`), sem consumo acompanhado. **Não foram medidos:**
  - a leitura do título de um Codex a cada troca de título;
  - a leitura do arquivo de sessão de um Claude Code. Os testes fixam os
    limites dela — no máximo uma leitura a cada 2 s por aba, só quando a aba
    produz eventos, e no máximo 8 MiB por leitura —, mas não o custo;
  - as perguntas aos CLIs (`codex debug models`, `agy models`,
    `agy usage --json`), que rodam em outra thread e só a pedido;
  - a janela `/usage`, com a leitura de `/proc` para o uso local;
  - a barra de contexto com modelo, esforço e contexto preenchidos (no
    benchmark ela mostra N/D).

## Fase 5 × Fase 6

Registro histórico, como publicado ao fim da Fase 6. A Fase 5 é a execução
das 17:46 UTC. Mesma máquina, mesma janela (148×41). As tabelas completas da
Fase 6 não estão mais neste documento.

A Fase 6 foi medida por inteiro três vezes:

- às 19:15, antes das correções da revisão independente, começando
  trinta segundos depois de uma rodada da bateria de testes e de uma
  compilação, sem conferir se a máquina já estava parada;
- às 20:17, depois das correções, com a máquina parada (conferido com
  `vmstat` antes de começar);
- às 20:23, no código final, também com a máquina parada — era esta a das
  tabelas completas. Entre a segunda e a terceira o código mudou em um ramo que
  só roda com a fila de eventos cheia.

A coluna da Fase 6 mostra as três execuções, nessa ordem.

| Medida | Fase 5 | Fase 6 (19:15 / 20:17 / 20:23) |
|---|---:|---:|
| RSS com 1 terminal (MiB) | 7,3 | 7,5 / 7,4 / 7,5 |
| RSS com 100 terminais ociosos (MiB) | 39,6 | 39,9 / 39,8 / 39,8 |
| Por terminal, histórico cheio (MiB) | 5,95 | 5,96 / 5,96 / 5,96 |
| CPU em repouso (%) | 0,00 | 0,00 / 0,00 / 0,00 |
| CPU com indicadores piscando (%) | não existia | 0,09–0,12 / 0,08–0,13 / 0,08–0,12 |
| CPU com 1 terminal emitindo (%) | 1,43 | 2,01 / 1,67 / 1,56 |
| CPU com 30 terminais emitindo (%) | 2,91 | 4,73 / 3,38 / 3,16 |
| CPU com 100 terminais emitindo (%) | 6,62 | 9,38 / 6,08 / 6,68 |
| Tecla→tela, mediana (ms) | 0,68–0,75 | 0,81–0,88 / 0,81–0,86 / 0,79–0,84 |
| Tecla→tela, percentil 99 (ms) | 1,20–1,41 | 1,32–2,23 / 1,60–1,97 / 1,46–1,68 |
| Tecla→tela, pior caso (ms) | 1,61 | 3,11 / 4,33 / 2,00 |
| Troca de aba, mediana (ms) | 0,57–0,65 | 0,68–0,74 / 0,60–0,76 / 0,63–0,66 |
| Troca de aba, pior caso (ms) | 3,75 | 3,43 / 1,80 / 2,77 |
| Quadro completo, média (ms) | 0,12–0,14 | 0,13–0,16 / 0,12–0,16 / 0,12–0,15 |
| Tecla→quadro, mediana interna (ms) | 0,21–0,22 | 0,21–0,27 / 0,20–0,26 / 0,19–0,25 |
| Tecla→quadro sob carga, 100 terminais, p50 (ms) | 3,2 | 8,8 / 3,7 / 4,0 |
| Tecla→quadro sob carga, 100 terminais, p99 (ms) | 33,9 | 29,6 / 16,4 / 17,2 |
| Emulador isolado, sem PTY (MiB/s) | 226 | 227 / 230 / 231 |
| Vazão, PTY + emulador, um processo (MiB/s) | 148 | 142 / 145 / 144 |
| `clt --version`, mediana (ms) | 0,53 | 0,56 / 0,57 / 0,53 |
| Início até a primeira tela, mediana (ms) | 2,19 | 2,35 / 2,26 / 2,27 |
| Primeira execução, que cria o banco (ms) | 12,56 | 13,69 / 15,14 / 12,82 |
| Início com 20 sessões e 200 chats (ms) | 2,27 | 2,38 / 2,13 / 2,24 |
| Início até o prompt de um programa, mediana (ms) | 6,58 | 6,46 / 6,05 / 6,59 |
| Saída do CLT, 1 terminal (ms) | 4,6 | 7,9 / 4,7 / 5,1 |
| Saída do CLT, 100 terminais (ms) | 24,1 | 33,1 / 28,5 / 28,8 |
| Binário (MiB) | 4,14 (código final) | 4,20 / 4,21 / 4,21 |

Leitura honesta dessa tabela:

- **O que a Fase 6 custou, com segurança:**
  - binário: de 4 340 064 bytes para 4 419 040 bytes (o leitor do protocolo, os
    estados, os indicadores, os textos);
  - memória fixa: 7,5 MiB com um terminal, contra 7,3–7,4 MiB;
  - **um custo que não existia:** com um indicador piscando na tela, o CLT
    deixa de ficar parado e gasta 0,08–0,13 % de um núcleo (dois quadros
    por segundo). Sem agente trabalhando nem esperando, continua em 0,00 %.
- **CPU com saída contínua: a primeira medição assustou; as outras duas,
  não.** Em % de um núcleo, por número de terminais:

  | Execução | 1 | 10 | 30 | 50 | 100 |
  |---|---:|---:|---:|---:|---:|
  | Fase 5, 17:46 | 1,43 | 1,91 | 2,91 | 3,87 | 6,62 |
  | Fase 6, 19:15, máquina ocupada | 2,01 | 2,79 | 4,73 | 6,39 | 9,38 |
  | Fase 6, 20:17, máquina parada | 1,67 | 2,27 | 3,38 | 4,01 | 6,08 |
  | Fase 6, 20:23, máquina parada, código final | 1,56 | 2,07 | 3,16 | 4,13 | 6,68 |

  Esse caminho ganhou código nesta fase — cada bloco lido passa pelo leitor
  do protocolo, e a cada aviso de saída a aplicação confere o estado da
  aba —, então, depois da primeira medição, fui medir:
  - repeti o cenário de um terminal várias vezes com o mesmo binário:
    1,68 a 1,94 %. A variação entre execuções é de uns ±0,2 ponto;
  - medi por thread, com 30 terminais emitindo: a thread da interface fica
    com cerca de 2 % e cada leitora com cerca de 0,1 %; o CLT desenha os
    mesmos 50 quadros por segundo de antes;
  - **comparei lado a lado**, alternando as execuções, o binário de então e
    uma variante **sem** o leitor, **sem** a conferência de estado a cada
    saída e com o estado das abas fixo, com 30 terminais emitindo: 5,13,
    4,95 e 5,23 % (média 5,10) para o binário; 4,87, 5,36 e 5,26 % (média
    5,16) para a variante. **O código novo desse caminho não aparece na
    medida.**

  As duas medições com a máquina parada mostram que a primeira foi, em boa
  parte, a máquina: ela saiu de 41 a 65 % acima da Fase 5, e as outras
  duas ficaram acima da Fase 5 com 1, 10, 30 e 50 terminais (de 0,13 a 0,47 ponto); ora acima, ora abaixo com 100.

  O que **não** dá para dizer: que não houve piora. O que sobra com até 50
  terminais (4 a 19 %) é da mesma ordem da diferença entre as duas
  medições com a máquina parada (0,11 a 0,22 ponto nessas escalas), mas tem
  sempre o mesmo sinal. Pode ser um custo pequeno do código novo que o
  experimento lado a lado não alcançou; pode ser a máquina, duas horas e
  meia depois, com outros programas do usuário rodando. **Não sei**, e não tenho
  mais o binário da Fase 5 para medir os dois na mesma hora. **Fica como
  pendência: medir as duas versões lado a lado quando houver histórico de
  versões** (o projeto ainda não tem commits).
- **Latência de uma tecla: mediana de 0,79–0,84 ms, contra 0,68–0,75 ms.**
  De 0,09 a 0,13 ms acima nas três. A diferença é pequena e
  **consistente** — apareceu igual com a máquina ocupada e parada —, o que
  aponta mais para o código do que para a máquina: o caminho da tecla
  ganhou, nesta fase, a marca de "resultado visto" (uma consulta ao estado
  da aba ativa antes de enviar) e o cálculo do estado de cada aba e de cada
  chat a cada quadro. Mas a medida interna, sem o terminal hospedeiro,
  quase não mudou (0,21–0,22 contra 0,19–0,25 ms), nem o tempo de um
  quadro (0,12–0,14 contra 0,12–0,15 ms) — então **não sei dizer em que
  ponto do caminho ela está**. O percentil 99 ficou em 1,46–1,68 ms (era
  1,20–1,41).
- **Vazão de um terminal:** 142 / 145 / 144 MiB/s contra 148 (e 146–148 nas
  execuções das fases 4 e 5). É onde o leitor do protocolo deveria
  aparecer, porque todo byte passa por ele: alguns por cento a menos são
  compatíveis com isso, e também com a variação já vista nessa medida (132
  a 148 MiB/s na Fase 4).
- **Tecla sob carga extrema, 100 terminais:** mediana de 8,8 / 3,7 / 4,0 ms e
  percentil 99 de 29,6 / 16,4 / 17,2 ms, contra 2,6–3,6 ms e 11,9–33,9 ms nas
  execuções das fases 3 a 5. É a medida mais instável do conjunto.
- **O que não mudou:** memória por terminal, CPU em repouso, emulador
  isolado (226 contra 227 / 230 / 231 MiB/s), `clt --version`,
  inicialização (dentro da variação já vista: 12,6 a 15,5 ms na primeira
  execução).
- **Um defeito que o benchmark encontrou nesta fase.** A primeira execução
  completa parou na medição de latência e estourou o prazo de 120 s. Para um
  teste, eu tinha invertido a ordem entre "contar os bytes lidos" e
  "aplicar à tela"; o programa de medição, que espera a tela nova olhando
  essa contagem, passou a ver a tela antiga e não olhava de novo. Corrigido
  antes de qualquer número deste documento ser colhido, com um teste que
  falha se a ordem for invertida de novo ([TESTING.md](TESTING.md)).
- **Uma lição de método.** A primeira medição começou trinta segundos
  depois de uma rodada de testes e de uma compilação, e saiu de 20 a 59 %
  acima das outras no cenário de saída contínua. As medições seguintes só
  começaram com a máquina parada (`vmstat` mostrando ~100 % de ociosidade).
  As medições das fases anteriores não tiveram essa conferência.
- **O que este benchmark não exercita da Fase 6:** um programa que informa
  estado continuamente; os avisos; a tecla `a`; muitos chats com estados
  diferentes na barra lateral; a consulta de capacidades (acontece uma vez
  por programa); os prompts da área de entrada, que ganharam uma espera
  entre um e outro.

## Fase 4 × Fase 5

Registro histórico, como publicado ao fim da Fase 5. A Fase 4 é a execução
das 15:55 UTC. A Fase 5 foi medida por inteiro duas vezes: às 17:25, antes
das correções da revisão independente, e às 17:46, no código final. Mesma
máquina, mesma janela. A coluna da Fase 5 mostra as duas execuções, nessa
ordem. As tabelas completas da Fase 5 não estão mais neste documento.

| Medida | Fase 4 | Fase 5 (17:25 / 17:46) |
|---|---:|---:|
| RSS com 1 terminal (MiB) | 7,1 | 7,3 / 7,3 |
| RSS com 100 terminais ociosos (MiB) | 39,4 | 39,7 / 39,6 |
| Por terminal, histórico cheio (MiB) | 5,95 | 5,95 / 5,95 |
| CPU em repouso (%) | 0,00 | 0,00 / 0,00 |
| CPU com 100 terminais emitindo (%) | 6,1 | 7,4 / 6,6 |
| Tecla→tela, mediana (ms) | 0,71–0,81 | 0,70–0,81 / 0,68–0,75 |
| Tecla→tela, percentil 99 (ms) | 1,24–1,53 | 1,16–1,52 / 1,20–1,41 |
| Tecla→tela, pior caso (ms) | 2,17 | 5,53 / 1,61 |
| Troca de aba, mediana (ms) | 0,60–0,70 | 0,60–0,67 / 0,57–0,65 |
| Troca de aba, pior caso (ms) | 1,86 | 1,75 / 3,75 |
| Quadro completo, média (ms) | 0,12–0,14 | 0,12–0,14 / 0,12–0,14 |
| Tecla→quadro sob carga, 100 terminais, p50 (ms) | 3,0 | 2,6 / 3,2 |
| Tecla→quadro sob carga, 100 terminais, p99 (ms) | 27,5 | 33,5 / 33,9 |
| Vazão, PTY + emulador, um processo (MiB/s) | 146 | 147 / 148 |
| Início até a primeira tela, mediana (ms) | 2,38 | 2,32 / 2,19 |
| Primeira execução, que cria o banco (ms) | 12,62 | 12,82 / 12,56 |
| Início com 20 sessões e 200 chats (ms) | 2,35 | 2,25 / 2,27 |
| Início até o prompt de um programa, mediana (ms) | 5,88 | 5,80 / 6,58 |
| Saída do CLT, 1 terminal (ms) | 8,5 | 4,8 / 4,6 |
| Saída do CLT, 100 terminais (ms) | 30,2 | 23,9 / 24,1 |
| Binário (MiB) | 3,99 | 4,13 / 4,13 |

Leitura honesta dessa tabela:

- **O que a Fase 5 custou, com segurança:** cerca de 0,14 MiB de binário, de
  4 186 720 para 4 335 200 bytes (o registro de comandos, a leitura da linha,
  o autocompletar, as duas janelas e os textos de ajuda). As correções da
  revisão independente respondem por 4,4 KiB disso.
- **Memória fixa:** 7,3 MiB com um terminal nas duas execuções, contra 7,1 MiB;
  com 100 terminais, 39,6–39,7 contra 39,4 MiB. Uma diferença de 0,2 MiB,
  pequena mas igual nas duas execuções — coerente com o binário maior.
- **Saída do CLT:** 4,6 e 4,8 ms com um terminal, contra 8,4 e 8,5 ms nas duas
  execuções da Fase 4; com 100 terminais, 24 contra 25–30 ms. A diferença se
  repetiu, então não parece variação — mas **a causa não foi isolada**. Nada
  nesta fase foi feito para a saída ficar mais rápida. O programa de medição
  hospeda o CLT com o mesmo motor do projeto, de modo que também não sei
  dizer se o CLT sai mais cedo ou se a medição percebe a saída mais cedo.
- **Percentil 99 da tecla sob carga extrema:** 33,5 e 33,9 ms, os dois valores
  mais altos já medidos (as quatro execuções anteriores deram de 11,9 a
  27,5 ms). A mediana não mudou (2,6–3,2 ms). O caminho de uma tecla ganhou
  nesta fase uma conferência por ação e por evento (há nome de chat esperando
  para ser gravado?), que é um teste de uma marca por chat; não medi o custo
  dela isoladamente, e ele não explica dezenas de milissegundos. O cenário
  tem mais threads do que núcleos e a medida sempre oscilou muito. **Não dá
  para afirmar uma piora, nem para descartá-la.**
- **CPU com 100 terminais emitindo:** 7,4 e 6,6 %, contra 6,0–6,5 % nas fases
  3 e 4. Pode ser variação; não foi investigado.
- **O que não mudou:** memória por terminal, CPU em repouso, latências de
  tecla e de troca de aba sem carga, vazão, tempo de quadro e inicialização.
  O pior caso de uma tecla foi de 5,5 ms em uma execução e 1,6 ms na outra; o
  de troca de aba, 1,8 e 3,8 ms: valores isolados em centenas de amostras.
- **O que este benchmark não exercita da Fase 5:** nenhum comando é
  executado, a janela de comandos não é aberta, e os programas medidos não
  definem título — o nome automático dos chats não entra em nenhum número.
  O autocompletar recalcula a lista a cada tecla a partir de 24 comandos e
  dos chats, sessões, perfis e abas existentes; o custo disso com centenas de
  chats não foi medido. O efeito de uma rajada de títulos foi observado à
  mão, não por este programa (ver [TESTING.md](TESTING.md)).

### Depois da medição completa

Depois das 17:46 entrou mais uma mudança da Fase 5: a sessão sem diretório
informado e a reconstrução da tabela de sessões (esquema 4,
[ADR-052](DECISIONS.md#adr-052)). Ela mexe no formulário de sessão e na
criação do banco, não nos caminhos de teclas, quadros e saída dos programas.
**A medição completa não foi repetida.** Repeti só a parte de um terminal, às
18:17 UTC, que é onde a criação do banco aparece:

| Medida | 17:46 | 18:17, código final |
|---|---:|---:|
| Binário (bytes) | 4 335 200 | 4 340 064 |
| Início até a primeira tela, mediana (ms) | 2,19 | 2,24 |
| Primeira execução, que cria o banco (ms) | 12,56 | 13,05 |
| Início com 20 sessões e 200 chats (ms) | 2,27 | 2,62 |
| RSS com 1 terminal (MiB) | 7,3 | 7,4 |

A primeira execução agora cria a tabela de sessões e a reconstrói em seguida,
e 0,5 ms a mais é compatível com isso — mas as execuções anteriores já
variaram de 12,6 a 15,5 ms entre si, de modo que uma execução só não separa
uma coisa da outra. O início com 20 sessões e 200 chats ficou 0,35 ms acima do
valor das 17:46; a leitura das sessões não mudou, e não investiguei. As
tabelas publicadas ao fim da Fase 5 eram as das 17:46.

## Fase 3 × Fase 4

Registro histórico, como publicado ao fim da Fase 4. A Fase 3 é a execução
das 13:54 UTC. A Fase 4 foi medida por inteiro duas vezes: às 15:32, antes
das correções da revisão independente, e às 15:55, no código final. Mesma
máquina, mesma janela. A
coluna da Fase 4 mostra as duas execuções, nessa ordem, para dar a medida da
variação.

| Medida | Fase 3 | Fase 4 (15:32 / 15:55) |
|---|---:|---:|
| RSS com 1 terminal (MiB) | 6,9 | 7,0 / 7,1 |
| RSS com 100 terminais ociosos (MiB) | 39,4 | 39,5 / 39,4 |
| Por terminal, histórico cheio (MiB) | 5,95 | 5,95 / 5,95 |
| CPU em repouso (%) | 0,00 | 0,00 / 0,00 |
| CPU com 100 terminais emitindo (%) | 6,5 | 6,0 / 6,1 |
| Tecla→tela, mediana (ms) | 0,72–0,76 | 0,70–0,79 / 0,71–0,81 |
| Tecla→tela, percentil 99 (ms) | 1,44–1,78 | 1,26–1,65 / 1,24–1,53 |
| Tecla→tela, pior caso (ms) | 1,90 | 1,90 / 2,17 |
| Troca de aba, mediana (ms) | 0,58–0,67 | 0,60–0,69 / 0,60–0,70 |
| Troca de aba, pior caso (ms) | 1,76 | 5,78 / 1,86 |
| Quadro completo, média (ms) | 0,12–0,15 | 0,12–0,13 / 0,12–0,14 |
| Tecla→quadro sob carga, 100 terminais, p50 (ms) | 3,6 | 3,1 / 3,0 |
| Tecla→quadro sob carga, 100 terminais, p99 (ms) | 21,8 | 11,9 / 27,5 |
| Vazão, PTY + emulador, um processo (MiB/s) | 147 | 132 / 146 |
| Início até a primeira tela, mediana (ms) | 2,28 | 2,29 / 2,38 |
| Primeira execução, que cria o banco (ms) | 13,77 | 15,51 / 12,62 |
| Início com 20 sessões e 200 chats (ms) | 2,18 | 2,23 / 2,35 |
| Início até o prompt de um programa, mediana (ms) | 6,14 | 6,57 / 5,88 |
| Saída do CLT, 1 terminal (ms) | 7,7 | 8,4 / 8,5 |
| Saída do CLT, 100 terminais (ms) | 32,4 | 25,0 / 30,2 |
| Binário (MiB) | 3,85 | 3,97 / 3,99 |

Leitura honesta dessa tabela:

- **O que a Fase 4 custou, com segurança:** cerca de 0,14 MiB de binário,
  de 3,85 para 3,99 MiB (adaptadores, perfis, formulário). As correções da
  revisão independente respondem por 25 KiB disso: o binário passou de
  4 161 376 para 4 186 720 bytes entre as duas execuções.
- **Memória fixa:** 7,0 e 7,1 MiB com um terminal, contra 6,9 MiB. A diferença
  é de 0,1 a 0,2 MiB, no limite da resolução da medida; com 100 terminais os
  números são os mesmos.
- **Primeira execução:** 15,5 ms às 15:32 e 12,6 ms às 15:55, contra 13,8 ms
  na Fase 3. A Fase 4 acrescentou a criação da tabela de perfis e a gravação
  dos três perfis padrão; entre as duas execuções, a criação do banco passou
  a caber em uma transação só (era uma por versão do esquema), o que tira uma
  confirmação no disco. Os números são coerentes com isso, mas a explicação
  vem da leitura do código: não foi isolada por um experimento, e uma
  variação desse tamanho entre execuções também não está descartada. A
  primeira execução acontece uma vez por instalação.
- **O que não mudou:** a memória por terminal, a CPU em repouso e o início com
  o banco já criado — os perfis são três linhas a mais para ler.
- **O que não dá para concluir:** se as latências, a CPU sob carga, a vazão ou
  a saída do CLT mudaram. Nessas medidas a diferença entre as duas execuções
  da Fase 4 é do mesmo tamanho que a diferença para a Fase 3, ou maior (o
  percentil 99 sob carga extrema foi de 11,9 e 27,5 ms). Nada no caminho de
  uma tecla ou da saída de um programa foi alterado nesta fase; é o que se
  esperava ver, e o benchmark não contradiz.
- **O que este benchmark não exercita da Fase 4:** os terminais são abertos
  com `--exec`, sem passar por um perfil. O custo de montar a linha de
  comando de um perfil e de examiná-la não foi medido; acontece uma vez por
  abertura de aba e ao salvar um perfil, nunca durante a digitação.

## Fase 2 × Fase 3

Registro histórico, como publicado ao fim da Fase 3. A Fase 2 é a execução das
12:28 UTC. A Fase 3 foi medida por inteiro duas vezes: às 13:26, **antes** de
uma correção de latência descrita abaixo, e às 13:54, no código final. Mesma
máquina, mesma janela. As tabelas completas da Fase 3 não estão mais neste
documento; os números dela usados na comparação com a Fase 4 são os da
execução das 13:54.

| Medida | Fase 2 | Fase 3 (código final) |
|---|---:|---:|
| RSS com 1 terminal (MiB) | 4,8 | 6,9 |
| RSS com 100 terminais ociosos (MiB) | 37,1 | 39,4 |
| Por terminal, histórico cheio (MiB) | 5,94 | 5,95 |
| CPU em repouso (%) | 0,00 | 0,00 |
| CPU com 100 terminais emitindo (%) | 5,4 | 6,5 |
| Tecla→tela, mediana (ms) | 0,74–0,80 | 0,72–0,76 |
| Tecla→tela, percentil 99 (ms) | 1,26–1,68 | 1,44–1,78 |
| Tecla→tela, pior caso (ms) | 2,55 | 1,90 |
| Troca de aba, mediana (ms) | 0,59–0,68 | 0,58–0,67 |
| Quadro completo, média (ms) | 0,11–0,14 | 0,12–0,15 |
| Tecla→quadro sob carga, 100 terminais, p50 / p99 (ms) | 2,8 / 13,7 | 3,6 / 21,8 |
| Vazão, PTY + emulador, um processo (MiB/s) | 126 | 147 |
| Início até a primeira tela, mediana (ms) | 1,63 | 2,28 |
| Início até o prompt de um programa, mediana (ms) | 20,0 | 6,1 |
| Saída do CLT, 1 / 10 / 100 terminais (ms) | 0,8 / 2,1 / 20,1 | 7,7 / 6,4 / 32,4 |
| Binário (MiB) | 1,96 | 3,85 |

Leitura honesta dessa tabela:

- **O que a Fase 3 custou, com segurança:** ~2,1 MiB de memória fixa e
  1,9 MiB de binário — o SQLite embutido. A memória por terminal não mudou.
- **Início:** 0,65 ms a mais para abrir o banco e carregar sessões e chats.
- **Saída:** 4 a 12 ms a mais. Uma medição à parte, de 15 amostras neste
  disco, deu ~2 ms para fechar o banco e ~3 ms para cada gravação (a
  confirmação no disco). O fechamento explica uma parte da diferença; o
  restante não foi investigado.
- **"Início até o prompt" melhorou por um efeito colateral, não por
  otimização.** Abrir uma aba grava a atividade do chat no banco (os ~3 ms
  acima) antes do primeiro quadro. Com isso, quando o primeiro quadro sai, o
  programa já escreveu o prompt dele. Na Fase 2 o primeiro quadro saía vazio
  em 1,6 ms e o prompt esperava o quadro seguinte, 16 ms depois. Essa
  explicação vem da leitura do código e da medição das gravações; não foi
  isolada por um experimento próprio.
- **Cada gravação custa ~3 ms na thread da interface.** Acontece ao criar,
  renomear ou remover, ao abrir uma aba e ao enviar um prompt — ações do
  usuário, nunca durante a digitação ou a saída dos programas. Não aparece
  nas latências de tecla medidas aqui.
- **O que não dá para concluir:** se a latência sob carga extrema piorou. As
  duas execuções da Fase 3 deram 13,2 e 21,8 ms no percentil 99; as três da
  Fase 2, de 9,3 a 20,9 ms. A variação dentro de cada fase é maior do que a
  diferença entre elas. A CPU com 100 terminais emitindo (6,5 % e 7,6 % nas
  duas execuções da Fase 3, contra 5,4–6,5 % na Fase 2) está na mesma
  situação.

**Um defeito encontrado pelo benchmark.** Na execução das 13:26 a mediana da
tecla até a tela estava normal (0,8 ms), mas o percentil 99 tinha subido de
cerca de 1,5 para 10–15 ms e o pior caso para 16 ms; a troca de aba, de cerca
de 1,3 para cerca de 9,8 ms no percentil 99. A causa: a conferência periódica da branch exibida
desenhava um quadro mesmo sem nada de novo, e o limite de 60 quadros/s então
segurava a tecla seguinte por até 16 ms. A conferência deixou de desenhar
quando a branch não mudou. Nenhum teste automático acusava o problema — os
testes conferem o que aparece, não em quanto tempo.

## Fase 1 × Fase 2

Registro histórico, como publicado ao fim da Fase 2. A Fase 1 foi medida uma
vez (11:03 UTC); a Fase 2, três vezes (12:21, 12:25 e 12:28 UTC). Mesma
máquina, mesmo painel de 120×35 para os programas. As tabelas completas da
Fase 2 não estão mais neste documento; os números dela usados na comparação
com a Fase 3 são os da execução das 12:28.

| Medida | Fase 1 | Fase 2 (3 execuções) |
|---|---:|---:|
| RSS com 1 terminal (MiB) | 4,6 | 4,8 |
| RSS com 100 terminais ociosos (MiB) | 35,6 | 37,1–37,2 |
| Por terminal, histórico cheio (MiB) | 5,92 | 5,93–5,94 |
| CPU em repouso (%) | 0,00 | 0,00 |
| CPU com 100 terminais emitindo (%) | 6,9 | 5,4–6,5 |
| Tecla→tela, mediana (ms) | 0,72–0,87 | 0,73–0,85 |
| Tecla→tela, pior caso (ms) | 1,86 | 2,55–4,93 |
| Troca de aba, mediana (ms) | 0,59–0,68 | 0,57–0,68 |
| Quadro completo, média (ms) | 0,10–0,12 | 0,11–0,14 |
| Tecla→quadro sob carga, 100 terminais, p50 / p99 (ms) | 2,1 / 7,9 | 2,8–5,1 / 9,3–20,9 |
| Vazão de um terminal (MiB/s) | 148 | 126–149 |
| Binário (MiB) | 1,90 | 1,96 |

Leitura honesta dessa tabela:

- **O que a Fase 2 custou, com segurança:** ~0,2 MiB de memória fixa, 0,06 MiB
  de binário e cerca de 0,02 ms por quadro (há mais interface para desenhar:
  barra lateral, área de entrada e uma janela 28 colunas mais larga).
- **O que não dá para concluir:** se a latência sob carga extrema piorou. A
  Fase 1 tem uma única amostra (7,9 ms no percentil 99) e as três da Fase 2
  variam mais entre si (9,3 a 20,9 ms) do que a diferença para ela. Fica
  registrado como ponto a acompanhar, com medições repetidas, quando houver
  uma versão anterior guardada para comparar lado a lado.
- **Piores casos isolados** (um 4,93 ms em 200 teclas, em uma das execuções)
  são amostras únicas; as medianas não se moveram.

**Um defeito encontrado pelo benchmark.** Na primeira execução da Fase 2 o
encerramento de 100 terminais levou 7 ms em vez de 96 ms. Rápido demais: a
memória dos históricos não estava sendo liberada. A verificação de reação do
envio de prompts ([ADR-020](DECISIONS.md#adr-020)) tinha criado um ciclo de
referências entre a thread escritora e o emulador. Corrigido antes das medições
publicadas aqui, com um teste de regressão. Das três execuções da tabela, a
primeira é anterior à correção; o defeito só alterava o tempo de encerramento,
que por isso não entra na comparação.

## Benchmark de contexto

A especificação pede, antes de adotar uma estratégia de memória, medir as
consideradas em cinco pontos: quantidade de tokens inseridos, relevância do
contexto recuperado, latência, consumo de memória e qualidade da
continuidade entre sessões (§16). Esta seção são essas medições, feitas em
2026-12-29 nesta máquina (a mesma do [ambiente](#ambiente) acima), com o
programa `benches/context.rs`, em perfil de release. As decisões que saíram
daqui estão em [ADR-087](DECISIONS.md#adr-087) e
[ADR-092](DECISIONS.md#adr-092); a pesquisa, em [MEMORY.md](MEMORY.md).

```sh
cargo bench --bench context              # tudo (cerca de 15 s)
cargo bench --bench context -- exemplo   # só um corpo
cargo bench --bench context -- limite    # só o tamanho máximo
```

**Quatro das cinco medidas são diretas. A quinta não é**: a qualidade da
continuidade só se mede vendo um agente de verdade responder com e sem a
memória, e isso exige enviar prompts — gastando a cota do usuário, o que os
testes e os benchmarks deste projeto não fazem. No lugar dela há um
indicador indireto, dito como tal ([abaixo](#continuidade-um-indicador-indireto)).

### Os dados

| Corpo | O que é | Arquivos | Bytes | Seções | Consultas |
|---|---|---:|---:|---:|---:|
| `exemplo` | A memória de um projeto **fictício** (uma API de agendamento de clínicas), nos seis arquivos padrão, escrita como notas de trabalho: decisões datadas, convenções, regras de negócio, problemas conhecidos | 6 | 18 708 | 58 | 50 |
| `docs` | Uma **cópia** da documentação deste projeto, congelada no meio da Fase 9 (`README.md` e `docs/*.md`, sem o `MEMORY.md`). Não é uma memória típica: é 33,4 vezes maior que o outro corpo, e está aqui para ver o que acontece quando a memória cresce muito | 8 | 624 362 | 223 | 50 |

Os arquivos são copiados para uma pasta `.clt/memory` temporária e lidos
pelo mesmo código que o CLT usa (`memory::list`, `read`, `sections`): o
benchmark mede o caminho real, não uma cópia dele.

Cada consulta é uma pergunta com **uma** seção rotulada como a que responde.
São dez de cada tipo, por corpo:

| Tipo | O que testa |
|---|---|
| `direta` | pergunta com os termos das próprias notas |
| `parafrase` | a mesma necessidade com outras palavras |
| `flexao` | sem acentos, ou com outra flexão (plural, outro tempo verbal) |
| `ingles` | pergunta em inglês sobre nota em português, ou o contrário |
| `curta` | uma ou duas palavras |

**De onde vieram os dados, e o que isso limita.** A memória fictícia e as
cem consultas foram escritas por um agente de IA que não leu o código da
busca, para as perguntas não serem moldadas ao que ela acha. Mesmo assim:

- não são perguntas de usuários reais, e os rótulos não foram conferidos
  por uma segunda pessoa;
- antes de terminar as consultas sobre a documentação (as da memória
  fictícia já estavam prontas), o agente viu os **títulos** do `MEMORY.md` e
  dos ADRs desta fase — inclusive o que diz que a busca adotada é lexical;
- seis das dez consultas `curta` sobre a documentação procuram um
  identificador raro (`termwiz`, `DECRQM`, `BEGIN IMMEDIATE`…): são fáceis
  para qualquer busca por palavras;
- em 29 das 100 consultas, o próprio autor aponta outra seção que também
  responderia, ao menos em parte. **O benchmark conta como acerto só a
  seção rotulada**: os percentuais abaixo são um piso do que seria útil a
  quem procura, não a taxa de "achou algo que serve".

O detalhe está em
[`benches/fixtures/context/README.md`](../benches/fixtures/context/README.md).

**Metade para escolher, metade para conferir.** As consultas de posição
ímpar em cada tipo (50, dos dois corpos) serviram para escolher os
parâmetros da busca; as outras 50 são a **metade de conferência**. A
comparação entre buscas que vale é a da metade de conferência; as tabelas
com todas as consultas estão aqui para o detalhe por corpo e por tipo.

**Medidas de relevância**: em que posição a seção rotulada aparece entre os
10 primeiros resultados — "1º", "entre 3", "entre 5" e a média do inverso
da posição (MRR; 1 quando vem sempre em primeiro, 0 quando nunca aparece).
Com 50 consultas, **2 pontos percentuais são uma consulta**; com 25, quatro.

**Tokens**: todos os números de tokens das tabelas são a **estimativa** do
CLT (bytes ÷ 3,5), ao lado dos bytes, que são exatos. A contagem real dos
mesmos textos, com dois tokenizadores, está na
[calibragem](#calibragem-da-estimativa-de-tokens).

### Escolha dos parâmetros da busca

40 combinações avaliadas na metade de ajuste (50 consultas, os dois corpos). As dez melhores, a busca sem ajustes e a que o CLT usa:

| Combinação | Ajuste: 1º | entre 3 | entre 5 | MRR | Conferência: 1º | entre 3 | entre 5 | MRR |
|---|---|---|---|---|---|---|---|---|
| título ×1, começo de 5 letras, sem palavras comuns |  62,0 % |  74,0 % |  76,0 % | 0,685 |  68,0 % |  76,0 % |  82,0 % | 0,737 |
| título ×2, começo de 5 letras, sem palavras comuns |  62,0 % |  72,0 % |  76,0 % | 0,683 |  70,0 % |  76,0 % |  82,0 % | 0,748 |
| título ×5, começo de 5 letras, sem palavras comuns |  62,0 % |  72,0 % |  76,0 % | 0,680 |  70,0 % |  74,0 % |  82,0 % | 0,743 |
| título ×3, começo de 5 letras, sem palavras comuns |  62,0 % |  72,0 % |  76,0 % | 0,680 |  70,0 % |  76,0 % |  84,0 % | 0,748 |
| título ×1, começo de 5 letras, com palavras comuns |  56,0 % |  72,0 % |  74,0 % | 0,645 |  64,0 % |  72,0 % |  78,0 % | 0,695 |
| título ×1, começo de 4 letras, sem palavras comuns |  58,0 % |  72,0 % |  74,0 % | 0,644 |  68,0 % |  80,0 % |  86,0 % | 0,751 |
| título ×5, começo de 6 letras, sem palavras comuns |  58,0 % |  70,0 % |  76,0 % | 0,662 |  70,0 % |  76,0 % |  80,0 % | 0,738 |
| título ×1, começo de 6 letras, sem palavras comuns |  58,0 % |  70,0 % |  76,0 % | 0,659 |  66,0 % |  74,0 % |  78,0 % | 0,710 |
| título ×3, começo de 6 letras, sem palavras comuns |  58,0 % |  70,0 % |  76,0 % | 0,659 |  70,0 % |  76,0 % |  80,0 % | 0,738 |
| título ×2, começo de 6 letras, sem palavras comuns |  58,0 % |  70,0 % |  76,0 % | 0,659 |  70,0 % |  74,0 % |  78,0 % | 0,734 |
| sem ajustes (título ×1, palavra inteira, com palavras comuns) |  48,0 % |  58,0 % |  68,0 % | 0,566 |  58,0 % |  68,0 % |  74,0 % | 0,643 |
| em uso no CLT (título ×1, começo de 5 letras, sem palavras comuns) |  62,0 % |  74,0 % |  76,0 % | 0,685 |  68,0 % |  76,0 % |  82,0 % | 0,737 |
| em uso no CLT, sem a regra do plural |  58,0 % |  74,0 % |  76,0 % | 0,665 |  66,0 % |  78,0 % |  84,0 % | 0,729 |

Melhor na metade de ajuste: título ×1, começo de 5 letras, sem palavras comuns.

A regra do plural (o "s" do fim sai; "-ões" e "-ães" viram "-ão") não entrou na grade: vale em todas as combinações. É uma correção — sem ela "sessão" não encontra "sessões" —, conferida por testes de unidade; a última linha mostra o que ela muda nestas consultas.

A regra de escolha foi escrita no programa antes de as consultas da
documentação existirem, e não mudou depois: mais acertos entre os 3
primeiros; no empate, a maior MRR; no empate, a combinação mais simples (a
grade vai da mais simples para a mais ajustada). O programa **falha** se a
combinação que a regra escolhe não for a que o CLT usa. A metade de
conferência não entrou na escolha — mas a saída mostra as duas lado a lado,
e eu as vi durante o trabalho.

- **A escolha é fraca**: as dez primeiras ficam, nas 50 consultas de
  ajuste, a 2 consulta(s) umas das outras no critério da escolha (entre
  3) e a 3 em "1º". Na metade de conferência a ordem entre elas muda.
- **O que as duas metades sustentam é mais simples**: descartar palavras
  comuns e comparar pelo começo da palavra ajuda — a busca sem ajustes fica
  de 8 a 16 pontos atrás em "1º", "entre 3" e "entre 5", nas duas
  metades. O peso extra dos títulos não faz diferença consistente.
- **A regra do plural mexe pouco nestas consultas, e para os dois lados**:
  em consultas, na ordem das colunas da tabela (sem a MRR) — ajuste:
  +2, igual, igual; conferência: +1, −1, −1. Ela entrou
  depois das consultas, por um defeito apontado na revisão ("sessão" não
  achava "sessões"), e **estes dados não a justificam nem a condenam**: o
  que a sustenta são os testes de unidade.

Uma variante foi medida e descartada no caminho, em uma execução anterior:
contar, além do começo, a palavra inteira como um termo a mais (para um
identificador como `TerminalEvent` não se perder entre as palavras que
começam por "termi"). Com ela a grade tinha 72 combinações; a melhor pela
regra continuou sendo a mesma, sem a variante, que saiu do código.

### Tokens inseridos

O que cada estratégia poria no contexto de um agente, e quando.

#### Corpo `exemplo`

| Estratégia | Quando | Bytes | ≈ tokens |
|---|---|---|---|
| Tudo em cada prompt | a cada prompt | 18708 | 5346 |
| Aviso de onde a memória está | uma vez por conversa | 949 | 272 |
| Aviso + índice de títulos | uma vez por conversa | 4578 | 1308 |
| 1 trecho(s) da busca, inteiros (média) | a cada prompt | 370 | 106 |
| 1 trecho(s) da busca, inteiros (maior) | a cada prompt | 484 | 139 |
| 3 trecho(s) da busca, inteiros (média) | a cada prompt | 989 | 283 |
| 3 trecho(s) da busca, inteiros (maior) | a cada prompt | 1309 | 374 |
| 5 trecho(s) da busca, inteiros (média) | a cada prompt | 1514 | 433 |
| 5 trecho(s) da busca, inteiros (maior) | a cada prompt | 2062 | 590 |
| 1 referência(s) a trechos (média) | quando o usuário cita | 90 | 26 |
| 3 referência(s) a trechos (média) | quando o usuário cita | 244 | 70 |
| O trecho certo, lido pelo agente (média) | quando ele lê | 298 | 86 |
| O arquivo certo inteiro, lido pelo agente (média) | quando ele lê | 3151 | 901 |

O aviso escreve a pasta como `.clt/memory` (o agente trabalha no diretório do projeto) e só leva o nome dos arquivos iniciais; os trechos levam uma linha dizendo de onde vieram.

#### Corpo `docs`

| Estratégia | Quando | Bytes | ≈ tokens |
|---|---|---|---|
| Tudo em cada prompt | a cada prompt | 624362 | 178390 |
| Aviso de onde a memória está | uma vez por conversa | 653 | 187 |
| Aviso + índice de títulos | uma vez por conversa | 24575 | 7022 |
| 1 trecho(s) da busca, inteiros (média) | a cada prompt | 2227 | 637 |
| 1 trecho(s) da busca, inteiros (maior) | a cada prompt | 21323 | 6093 |
| 3 trecho(s) da busca, inteiros (média) | a cada prompt | 8790 | 2512 |
| 3 trecho(s) da busca, inteiros (maior) | a cada prompt | 29139 | 8326 |
| 5 trecho(s) da busca, inteiros (média) | a cada prompt | 15433 | 4410 |
| 5 trecho(s) da busca, inteiros (maior) | a cada prompt | 42076 | 12022 |
| 1 referência(s) a trechos (média) | quando o usuário cita | 102 | 30 |
| 3 referência(s) a trechos (média) | quando o usuário cita | 300 | 86 |
| O trecho certo, lido pelo agente (média) | quando ele lê | 1623 | 464 |
| O arquivo certo inteiro, lido pelo agente (média) | quando ele lê | 115966 | 33134 |

O aviso escreve a pasta como `.clt/memory` (o agente trabalha no diretório do projeto) e só leva o nome dos arquivos iniciais; os trechos levam uma linha dizendo de onde vieram.

- **O aviso não cresce com o conteúdo, e tem teto.** São 949 bytes para
  a memória fictícia (5,1 % do que ela tem; os seis arquivos são os
  iniciais, e cada um ganha uma linha) e 653 para a documentação
  (0,10 %; só dois dos oito arquivos têm nome inicial, e os outros
  seis são contados em uma linha). Com os seis arquivos iniciais e outros
  58, um teste de unidade garante menos de 1 100 bytes. É pago uma vez por
  conversa. É o que o CLT faz ([ADR-085](DECISIONS.md#adr-085)).
- **Pôr tudo em cada prompt** custaria ≈ 5 346 tokens por prompt na
  memória pequena e ≈ 178 390 na grande.
- **O índice de títulos junto com o aviso** multiplicaria o custo fixo por
  4,8 e por 37,6: cresce com o número de seções — e poria no canal
  de instruções texto escrito por quem escreveu os arquivos. Não adotado.
- **Trechos inteiros da busca** têm custo imprevisível: a média dos 3
  primeiros é de 989 bytes em um corpo de seções curtas, e de 8 790
  bytes (até 29 139) em um de seções longas. Uma **referência** custa
  cerca de 90 a 102 bytes, qualquer que seja o tamanho do trecho. É o que
  `/memory cite` põe no prompt ([ADR-088](DECISIONS.md#adr-088)).
- **O custo que o CLT não controla** é o da leitura que o agente faz
  depois: ler só a seção certa custa, em média, 298 e 1 623 bytes;
  ler o arquivo inteiro, 3 151 e 115 966. Qual das duas um agente
  real faz não foi visto.

### Relevância do contexto recuperado

A busca do CLT (BM25 em processo) e o SQLite FTS5, nas mesmas consultas.
**Estes números descrevem `/memory search`, que é uma ferramenta do
usuário**: os agentes leem a memória com as ferramentas deles, que este
benchmark não mede.

Posição da seção rotulada entre os 10 primeiros resultados. A comparação entre as buscas é a da metade de conferência — as consultas que não participaram da escolha dos parâmetros; as tabelas com todas as consultas incluem a metade de ajuste, em que a busca do CLT foi escolhida por ser a melhor.

Nas linhas do FTS5, o texto entra no índice como está e o tokenizador é o `unicode61`. "Começo de N letras" é a consulta por prefixo do FTS5 (`"abcde"*`): vale também para palavras da consulta com menos de N letras, e as palavras comuns não são descartadas. Na última linha, o texto e a consulta passam antes pelo mesmo tratamento de palavras do CLT (sem acentos, singular, começo, sem palavras comuns): o que sobra de diferença é do motor. O FTS5 não junta seções de texto igual.

#### Metade de conferência, os dois corpos (50 consultas)

| Busca | 1º | entre 3 | entre 5 | MRR |
|---|---|---|---|---|
| BM25 em processo, em uso no CLT |  68,0 % |  76,0 % |  82,0 % | 0,737 |
| BM25 em processo, sem ajustes |  58,0 % |  68,0 % |  74,0 % | 0,643 |
| FTS5, as palavras como digitadas (sem acentos) |  58,0 % |  68,0 % |  74,0 % | 0,643 |
| FTS5, as palavras como digitadas, com acentos |  60,0 % |  66,0 % |  72,0 % | 0,645 |
| FTS5, título ×3 |  60,0 % |  70,0 % |  74,0 % | 0,659 |
| FTS5, começo de 5 letras |  62,0 % |  72,0 % |  76,0 % | 0,677 |
| FTS5, título ×3 + começo de 5 letras |  62,0 % |  74,0 % |  80,0 % | 0,687 |
| FTS5 com as palavras tratadas como no CLT |  68,0 % |  74,0 % |  78,0 % | 0,724 |

#### Corpo `exemplo`

##### Metade de conferência (25 consultas)

| Busca | 1º | entre 3 | entre 5 | MRR |
|---|---|---|---|---|
| BM25 em processo, em uso no CLT |  76,0 % |  84,0 % |  84,0 % | 0,793 |
| BM25 em processo, sem ajustes |  68,0 % |  72,0 % |  76,0 % | 0,710 |
| FTS5, as palavras como digitadas (sem acentos) |  68,0 % |  72,0 % |  76,0 % | 0,710 |
| FTS5, as palavras como digitadas, com acentos |  68,0 % |  72,0 % |  76,0 % | 0,710 |
| FTS5, título ×3 |  68,0 % |  72,0 % |  76,0 % | 0,710 |
| FTS5, começo de 5 letras |  72,0 % |  84,0 % |  84,0 % | 0,771 |
| FTS5, título ×3 + começo de 5 letras |  72,0 % |  84,0 % |  88,0 % | 0,777 |
| FTS5 com as palavras tratadas como no CLT |  76,0 % |  84,0 % |  84,0 % | 0,793 |

##### Todas as consultas (50), metade de ajuste incluída

| Busca | 1º | entre 3 | entre 5 | MRR |
|---|---|---|---|---|
| BM25 em processo, em uso no CLT |  72,0 % |  80,0 % |  80,0 % | 0,760 |
| BM25 em processo, sem ajustes |  64,0 % |  70,0 % |  76,0 % | 0,687 |
| FTS5, as palavras como digitadas (sem acentos) |  64,0 % |  70,0 % |  74,0 % | 0,683 |
| FTS5, as palavras como digitadas, com acentos |  62,0 % |  68,0 % |  74,0 % | 0,669 |
| FTS5, título ×3 |  64,0 % |  68,0 % |  74,0 % | 0,683 |
| FTS5, começo de 5 letras |  68,0 % |  78,0 % |  80,0 % | 0,730 |
| FTS5, título ×3 + começo de 5 letras |  68,0 % |  76,0 % |  82,0 % | 0,731 |
| FTS5 com as palavras tratadas como no CLT |  72,0 % |  78,0 % |  80,0 % | 0,758 |

Por tipo de consulta (todas), com a busca em uso no CLT:

| Tipo | Consultas | 1º | entre 3 | entre 5 | MRR |
|---|---|---|---|---|---|
| direta | 10 | 100,0 % | 100,0 % | 100,0 % | 1,000 |
| parafrase | 10 |  10,0 % |  30,0 % |  30,0 % | 0,204 |
| flexao | 10 | 100,0 % | 100,0 % | 100,0 % | 1,000 |
| ingles | 10 |  60,0 % |  70,0 % |  70,0 % | 0,662 |
| curta | 10 |  90,0 % | 100,0 % | 100,0 % | 0,933 |

Consultas em que a seção certa não apareceu entre os 10 primeiros: 7.
- (parafrase) a ficha médica do paciente fica guardada neste sistema?
- (parafrase) como evitamos avisar o paciente de uma marcação que acabou não sendo salva no banco
- (parafrase) qual foi a justificativa para não exigir pagamento antecipado de pacientes antigos
- (parafrase) dados pessoais do paciente podem aparecer nos registros da aplicação?
- (parafrase) o paciente precisa criar uma conta para agendar pela internet?
- (ingles) how long is a waitlist offer valid
- (ingles) point-in-time recovery window for the production database

#### Corpo `docs`

##### Metade de conferência (25 consultas)

| Busca | 1º | entre 3 | entre 5 | MRR |
|---|---|---|---|---|
| BM25 em processo, em uso no CLT |  60,0 % |  68,0 % |  80,0 % | 0,680 |
| BM25 em processo, sem ajustes |  48,0 % |  64,0 % |  72,0 % | 0,576 |
| FTS5, as palavras como digitadas (sem acentos) |  48,0 % |  64,0 % |  72,0 % | 0,576 |
| FTS5, as palavras como digitadas, com acentos |  52,0 % |  60,0 % |  68,0 % | 0,580 |
| FTS5, título ×3 |  52,0 % |  68,0 % |  72,0 % | 0,608 |
| FTS5, começo de 5 letras |  52,0 % |  60,0 % |  68,0 % | 0,583 |
| FTS5, título ×3 + começo de 5 letras |  52,0 % |  64,0 % |  72,0 % | 0,597 |
| FTS5 com as palavras tratadas como no CLT |  60,0 % |  64,0 % |  72,0 % | 0,655 |

##### Todas as consultas (50), metade de ajuste incluída

| Busca | 1º | entre 3 | entre 5 | MRR |
|---|---|---|---|---|
| BM25 em processo, em uso no CLT |  58,0 % |  70,0 % |  78,0 % | 0,662 |
| BM25 em processo, sem ajustes |  42,0 % |  56,0 % |  66,0 % | 0,523 |
| FTS5, as palavras como digitadas (sem acentos) |  40,0 % |  56,0 % |  64,0 % | 0,512 |
| FTS5, as palavras como digitadas, com acentos |  42,0 % |  58,0 % |  66,0 % | 0,528 |
| FTS5, título ×3 |  42,0 % |  60,0 % |  66,0 % | 0,531 |
| FTS5, começo de 5 letras |  50,0 % |  64,0 % |  72,0 % | 0,576 |
| FTS5, título ×3 + começo de 5 letras |  52,0 % |  68,0 % |  74,0 % | 0,599 |
| FTS5 com as palavras tratadas como no CLT |  58,0 % |  68,0 % |  74,0 % | 0,652 |

Por tipo de consulta (todas), com a busca em uso no CLT:

| Tipo | Consultas | 1º | entre 3 | entre 5 | MRR |
|---|---|---|---|---|---|
| direta | 10 |  70,0 % |  90,0 % |  90,0 % | 0,783 |
| parafrase | 10 |  10,0 % |  40,0 % |  60,0 % | 0,300 |
| flexao | 10 |  90,0 % |  90,0 % | 100,0 % | 0,920 |
| ingles | 10 |  30,0 % |  30,0 % |  40,0 % | 0,355 |
| curta | 10 |  90,0 % | 100,0 % | 100,0 % | 0,950 |

Consultas em que a seção certa não apareceu entre os 10 primeiros: 8.
- (direta) quais eventos existem em TerminalEvent
- (parafrase) por que não embutir uma biblioteca para falar com o controle de versão
- (parafrase) por que o agente não percebe que o CLT está rodando dentro do tmux
- (parafrase) o CLT precisa de algum servidor em segundo plano ou de internet para funcionar?
- (parafrase) como copio um trecho da tela usando o mouse
- (ingles) why isn't an unknown slash command forwarded to the agent
- (ingles) what happens if the codex --config option goes away
- (ingles) how to run the benchmark with a custom number of terminals

- **Na metade de conferência, a busca do CLT põe a seção certa em primeiro
  em 68 % das consultas e entre as 3 primeiras em 76 %**; a mesma busca
  sem os ajustes, em 58 % e 68 %; o FTS5 com as palavras como digitadas,
  em 58 % e 68 %.
- **Com as palavras tratadas do mesmo jeito, o FTS5 empata**: 68 % e
  74 % — no máximo 2 consulta(s) de diferença em 50, em qualquer coluna. O
  que melhora a busca é o **tratamento das palavras** (acentos, singular,
  começo, palavras comuns), não o motor. **A relevância não é motivo para
  preferir um ao outro.**
- **Só com as opções do próprio FTS5** (prefixo e peso de coluna), ele
  chega a 62 % e 74 %: recupera parte da diferença, não toda.
- **Onde a busca por palavras falha é nas paráfrases**: a seção certa vem em
  primeiro em 1 de cada 10 na memória fictícia e em 1 de cada 10 na
  documentação. É a "lacuna lexical" descrita na literatura
  ([MEMORY.md](MEMORY.md)), e é o limite desta busca.
- **Perguntas em inglês sobre texto em português** (6 e 3 de cada 10 em
  primeiro) dependem de os termos técnicos coincidirem.
- **O corpo grande é mais difícil**: mais seções disputando as mesmas
  palavras, e seções longas.

### Latência

Dentro do processo de medição, com os arquivos em disco (já no cache do
sistema). Mediana, percentil 99 e maior valor das rodadas indicadas. As
linhas do FTS5 medem três formas de guardá-lo: só em memória; em arquivo
**como cache** (sem diário e sem `fsync` — serve para um arquivo que pode
ser refeito a qualquer hora); e em arquivo com o diário e o `fsync` que o
SQLite usa por padrão.

#### Corpo `exemplo`

| Operação | Mediana | p99 | Maior | Rodadas |
|---|---|---|---|---|
| Abrir um agente: listar a pasta e montar o aviso | 7,2 µs | 87,5 µs | 256,7 µs | 200 |
| Ler todos os arquivos do disco | 23,7 µs | 35,0 µs | 36,9 µs | 200 |
| Dividir em seções | 17,9 µs | 71,0 µs | 258,0 µs | 200 |
| Montar o índice em processo | 443,1 µs | 808,5 µs | 839,6 µs | 200 |
| Uma busca no índice em processo | 1,5 µs | 4,0 µs | 59,3 µs | 2000 |
| `/memory search` inteiro: ler, dividir, indexar e buscar | 534,7 µs | 1,11 ms | 1,38 ms | 200 |
| FTS5: criar o índice em memória | 482,7 µs | — | 903,5 µs | 30 |
| FTS5: criar o índice em arquivo, como cache (sem diário, sem fsync) | 613,6 µs | — | 1,25 ms | 30 |
| FTS5: criar o índice em arquivo, com diário e fsync (o padrão do SQLite) | 10,31 ms | — | 22,67 ms | 30 |
| FTS5: uma busca, com o índice em arquivo já aberto | 71,3 µs | 245,0 µs | 554,7 µs | 2000 |
| FTS5 em arquivo, nada mudou: conferir a pasta, abrir o índice e buscar | 163,9 µs | 447,3 µs | 614,5 µs | 200 |
| FTS5: atualizar o índice quando o maior arquivo muda (cache) | 188,4 µs | — | 561,6 µs | 30 |
| FTS5: atualizar o índice quando o maior arquivo muda (diário e fsync) | 8,23 ms | — | 13,10 ms | 30 |

Índice FTS5 em arquivo: 69632 bytes com o texto guardado (o padrão) e 45056 bytes só com o índice (`content=''`), para 18708 bytes de texto. "—" no p99: são poucas rodadas, e o percentil seria o maior valor.

#### Corpo `docs`

| Operação | Mediana | p99 | Maior | Rodadas |
|---|---|---|---|---|
| Abrir um agente: listar a pasta e montar o aviso | 8,3 µs | 36,7 µs | 63,9 µs | 200 |
| Ler todos os arquivos do disco | 303,1 µs | 544,2 µs | 711,1 µs | 200 |
| Dividir em seções | 461,2 µs | 739,0 µs | 776,7 µs | 200 |
| Montar o índice em processo | 12,71 ms | 17,75 ms | 18,02 ms | 200 |
| Uma busca no índice em processo | 7,1 µs | 11,3 µs | 94,3 µs | 2000 |
| `/memory search` inteiro: ler, dividir, indexar e buscar | 13,57 ms | 17,38 ms | 18,40 ms | 200 |
| FTS5: criar o índice em memória | 6,22 ms | — | 7,12 ms | 30 |
| FTS5: criar o índice em arquivo, como cache (sem diário, sem fsync) | 6,25 ms | — | 7,66 ms | 30 |
| FTS5: criar o índice em arquivo, com diário e fsync (o padrão do SQLite) | 16,68 ms | — | 22,86 ms | 30 |
| FTS5: uma busca, com o índice em arquivo já aberto | 368,4 µs | 1,60 ms | 2,10 ms | 2000 |
| FTS5 em arquivo, nada mudou: conferir a pasta, abrir o índice e buscar | 393,4 µs | 1,69 ms | 4,82 ms | 200 |
| FTS5: atualizar o índice quando o maior arquivo muda (cache) | 5,36 ms | — | 6,79 ms | 30 |
| FTS5: atualizar o índice quando o maior arquivo muda (diário e fsync) | 14,36 ms | — | 18,03 ms | 30 |

Índice FTS5 em arquivo: 1142784 bytes com o texto guardado (o padrão) e 372736 bytes só com o índice (`content=''`), para 624362 bytes de texto. "—" no p99: são poucas rodadas, e o percentil seria o maior valor.

- **Abrir um agente** paga a listagem da pasta e a montagem do aviso:
  7 µs e 8 µs — nada perto de se perceber.
- **`/memory search`, do disco ao resultado**, leva 0,53 ms na memória
  pequena e 13,6 ms na grande (p99: 1,1 ms e 17,4 ms), quase tudo
  montando o índice. É feito na thread da interface, a pedido do usuário.
- **O FTS5 é mais rápido que o código do CLT no corpo grande.** Montar o
  índice: 6,2 ms em memória e 6,2 ms em arquivo de cache, contra 12,7 ms
  do índice em processo (no corpo pequeno, 0,48 ms e 0,61 ms contra 0,44 ms). E
  com um índice já gravado e ainda válido, a busca inteira — conferir a
  pasta, abrir o índice e buscar — leva 0,39 ms, contra 13,6 ms de refazer
  tudo: cerca de 34 vezes menos.
- **O que encarece o FTS5 em arquivo é a durabilidade, não o índice**: com
  diário e `fsync`, criar custa 10,3 ms e 16,7 ms, e atualizar quando o maior
  arquivo muda, 8,2 ms e 14,4 ms; como cache, 0,19 ms e 5,4 ms.
- **O arquivo do índice** ocupa 69 632 bytes com o texto guardado e
  45 056 só com o índice, para 18 708 bytes de texto; no corpo
  grande, 1 142 784 e 372 736 para 624 362.
- **Em resumo**: um índice FTS5 guardado seria mais rápido, e a diferença
  só aparece em memórias grandes. O CLT não o adotou porque os tempos da
  busca em processo já são curtos para um comando que a pessoa dispara, e
  um índice guardado é estado a manter em dia — o argumento inteiro está na
  [ADR-087](DECISIONS.md#adr-087).

### No tamanho máximo

A memória de um projeto tem limites de tamanho — 64 arquivos, 512 KiB por
arquivo, 4 MiB ao todo — e de forma — títulos cortados em 160 caracteres,
16 384 seções ao todo e, na busca, 64 palavras de títulos por seção
([ADR-084](DECISIONS.md#adr-084)). Este cenário enche a memória até o
total, primeiro com texto comum e depois com duas formas construídas para
custar caro.

64 arquivos, 4192192 bytes ao todo (o máximo é 4194304; ≈ 1197770 tokens), 12746 seções. É o texto da memória fictícia repetido, com os títulos numerados.

| Operação | Mediana | Maior | Rodadas |
|---|---|---|---|
| Abrir um agente: listar a pasta e montar o aviso | 75,4 µs | 143,2 µs | 7 |
| `/memory`: ler tudo e contar as seções | 8,30 ms | 9,14 ms | 7 |
| `/memory search` inteiro: ler, dividir, indexar e buscar | 99,72 ms | 101,94 ms | 7 |

Memória residente de um processo próprio: 2912 kB antes e 17972 kB com os arquivos lidos, divididos em seções e indexados (15060 kB a mais).

#### Formas feitas para custar caro

8 arquivos de 524288 bytes — o máximo de cada um, e juntos o máximo da memória. Não são textos plausíveis: são o que um repositório clonado poderia trazer para deixar o CLT lento. Os limites que valem aqui: títulos cortados em 160 caracteres, no máximo 16384 seções na memória inteira e, na busca, no máximo 64 palavras de títulos por seção.

**Um título de meio arquivo (262 144 letras) e, depois, seções de uma linha** — 4194296 bytes, 16391 seções.

| Operação | Mediana | Maior | Rodadas |
|---|---|---|---|
| Abrir um agente: listar a pasta e montar o aviso | 8,9 µs | 10,8 µs | 7 |
| `/memory`: ler tudo e contar as seções | 13,00 ms | 13,23 ms | 7 |
| `/memory search` inteiro: ler, dividir, indexar e buscar | 24,29 ms | 24,88 ms | 7 |

Memória residente de um processo próprio: 3032 kB antes e 15084 kB com os arquivos lidos, divididos em seções e indexados (12052 kB a mais).

**Seis níveis de títulos no tamanho máximo, de palavras todas diferentes, em cada seção** — 4193704 bytes, 16386 seções.

| Operação | Mediana | Maior | Rodadas |
|---|---|---|---|
| Abrir um agente: listar a pasta e montar o aviso | 8,2 µs | 11,1 µs | 7 |
| `/memory`: ler tudo e contar as seções | 4,64 ms | 5,77 ms | 7 |
| `/memory search` inteiro: ler, dividir, indexar e buscar | 192,53 ms | 212,15 ms | 7 |

Memória residente de um processo próprio: 2916 kB antes e 30300 kB com os arquivos lidos, divididos em seções e indexados (27384 kB a mais).

- **Com texto comum**, `/memory search` inteiro leva 100 ms no
  tamanho máximo, com 15 MB de memória residente a mais.
- **Nas formas hostis**, 24 ms (12 MB) e 193 ms (27 MB). A segunda é um
  atraso que se nota, na thread da interface, mas curto e só em uma memória
  construída para isso; abrir um agente continua na casa dos microssegundos.
- **O limite do total veio desta medição.** Só com os limites por arquivo
  cabiam 32 MiB (64 arquivos de 512 KiB), e a primeira versão deste cenário
  mediu isso: `/memory search` inteiro levava 780 ms na mediana, com 119 MB
  de memória residente a mais.
- **Os limites de forma vieram da revisão**, que mostrou que os de tamanho
  não bastavam: cada seção carregava uma cópia do caminho de títulos
  inteiro. E o limite de palavras de títulos por seção veio da primeira
  medição da forma "seis níveis de títulos", que ainda dava 649 ms e 53 MB
  com os outros dois limites já valendo.

### Consumo de memória

#### Corpo `exemplo`

Memória residente de um processo próprio, antes e depois de montar 200 índices que ficam vivos ao mesmo tempo; a última coluna é a diferença dividida por 200.

| Índice | Antes (kB) | Depois (kB) | Por índice (kB) |
|---|---|---|---|
| BM25 em processo (só o índice) | 3272 | 25600 | 111,6 |
| SQLite FTS5 em memória, só o índice | 3160 | 33668 | 152,5 |
| SQLite FTS5 em memória, com o texto guardado | 3248 | 39300 | 180,3 |

Texto do corpo: 18708 bytes. Para mostrar um resultado, a busca em processo precisa também das seções na memória (16894 bytes de texto, fora os títulos) — elas não entram na linha do BM25, como o texto não entra na do FTS5 "só o índice".

#### Corpo `docs`

Memória residente de um processo próprio, antes e depois de montar 20 índices que ficam vivos ao mesmo tempo; a última coluna é a diferença dividida por 20.

| Índice | Antes (kB) | Depois (kB) | Por índice (kB) |
|---|---|---|---|
| BM25 em processo (só o índice) | 4444 | 18480 | 701,8 |
| SQLite FTS5 em memória, só o índice | 4356 | 18968 | 730,6 |
| SQLite FTS5 em memória, com o texto guardado | 4412 | 35908 | 1574,8 |

Texto do corpo: 624362 bytes. Para mostrar um resultado, a busca em processo precisa também das seções na memória (612769 bytes de texto, fora os títulos) — elas não entram na linha do BM25, como o texto não entra na do FTS5 "só o índice".

O índice em processo ocupa 111,6 kB para a memória pequena e 701,8 kB
para a grande; o do FTS5 em memória, 152,5 e 730,6 kB só com o índice, e
180,3 e 1574,8 kB com o texto guardado. Índice contra índice, os dois
ficam próximos. **No CLT esse custo é passageiro**: o índice e as seções
existem durante a busca e são descartados; o que fica são os até 8
resultados mostrados. O aviso de abertura não guarda nada.

### Continuidade: um indicador indireto

**Isto não mede a resposta de nenhum agente.** Mede uma condição
necessária para a continuidade: o trecho que responde chega ao agente
gastando, naquele prompt, até um certo orçamento de tokens (estimados)? As
linhas marcadas "medido" são mecânicas: saem da busca e do tamanho dos
textos. As duas últimas **supõem** que o agente acerta sozinho o que abrir
— é justamente o que não se pôde ver.

#### Corpo `exemplo`

| Estratégia | ≤ 250 | ≤ 500 | ≤ 1000 | ≤ 2000 | ≤ 4000 |
|---|---|---|---|---|---|
| Tudo em cada prompt | 0 % | 0 % | 0 % | 0 % | 0 % |
| Trechos da busca, inteiros, até chegar ao certo (medido) | 74 % | 80 % | 84 % | 86 % | 86 % |
| Referência ao 1º resultado + o agente lê esse trecho (medido; vale quando o 1º é o certo) | 72 % | 72 % | 72 % | 72 % | 72 % |
| Referências aos 3 primeiros + o agente lê os três trechos (medido) | 16 % | 80 % | 80 % | 80 % | 80 % |
| Aviso + o agente abre o arquivo certo (suposto: ele acerta o arquivo) | 0 % | 0 % | 82 % | 100 % | 100 % |
| Índice de títulos + o agente lê o trecho certo (suposto: ele acerta o trecho) | 100 % | 100 % | 100 % | 100 % | 100 % |

#### Corpo `docs`

| Estratégia | ≤ 250 | ≤ 500 | ≤ 1000 | ≤ 2000 | ≤ 4000 |
|---|---|---|---|---|---|
| Tudo em cada prompt | 0 % | 0 % | 0 % | 0 % | 0 % |
| Trechos da busca, inteiros, até chegar ao certo (medido) | 14 % | 38 % | 56 % | 72 % | 74 % |
| Referência ao 1º resultado + o agente lê esse trecho (medido; vale quando o 1º é o certo) | 14 % | 36 % | 52 % | 58 % | 58 % |
| Referências aos 3 primeiros + o agente lê os três trechos (medido) | 0 % | 4 % | 12 % | 46 % | 66 % |
| Aviso + o agente abre o arquivo certo (suposto: ele acerta o arquivo) | 0 % | 0 % | 0 % | 0 % | 0 % |
| Índice de títulos + o agente lê o trecho certo (suposto: ele acerta o trecho) | 26 % | 62 % | 90 % | 100 % | 100 % |

- **"Tudo em cada prompt" não cabe em nenhum dos orçamentos** porque os
  dois corpos passam de 4 000 tokens estimados. Uma memória menor que isso
  caberia — e aí a razão para não injetá-la deixa de ser o custo e passa a
  ser a outra: texto de arquivo no canal de instruções
  ([ADR-093](DECISIONS.md#adr-093)).
- **O teto das estratégias com busca é a relevância da busca**: elas nunca
  passam da parcela de consultas em que a seção certa foi encontrada.
- **Citar um resultado só serve quando o primeiro é o certo** (72 % e
  58 % das consultas, com 4 000 tokens). **Citar os três primeiros
  compra acerto com tokens**: chega a 80 % e 66 %, mas o agente lê três
  trechos — com 500 tokens, 80 % e 4 %. Quem escolhe o que citar em
  `/memory cite` é o usuário, olhando a lista.
- **Com o aviso, tudo depende de como o agente lê**: se abrir o arquivo
  inteiro, a memória pequena cabe em 2 000 tokens e a grande não cabe em
  4 000 em nenhuma consulta; se for direto à seção, 2 000 tokens bastam em
  todas as consultas dos dois corpos. A referência de `/memory cite` leva
  os números das linhas justamente para permitir a leitura curta.

### Calibragem da estimativa de tokens

Os textos que o benchmark mede foram gravados em disco
(`CLT_BENCH_DUMP=<pasta>`) e contados com os dois tokenizadores públicos da
OpenAI, pela biblioteca `tiktoken-rs` 0.7, em um programa à parte — a
biblioteca não é dependência do CLT. As três últimas colunas comparam a
estimativa do CLT com cada contagem.

| Texto | Bytes | Tokens `o200k_base` | bytes/token | Tokens `cl100k_base` | bytes/token | Estimativa do CLT (÷ 3,5) | contra `o200k_base` | contra `cl100k_base` |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| **Os 14 arquivos dos dois corpos** | 643 070 | 179 022 | 3,59 | 198 291 | 3,24 | 183 735 | +2,6 % | −7,3 % |
| Documentação (8 arquivos) | 624 362 | 174 072 | 3,59 | 192 765 | 3,24 | 178 390 | +2,5 % | −7,5 % |
| Memória fictícia (6 arquivos) | 18 708 | 4 950 | 3,78 | 5 526 | 3,39 | 5 346 | +8,0 % | −3,3 % |
| O arquivo com menos bytes por token (`BENCHMARKS.md`) | 62 636 | 21 572 | 2,90 | 23 145 | 2,71 | 17 896 | −17,0 % | −22,7 % |
| O arquivo com mais bytes por token (`PROJECT.md`) | 3 093 | 762 | 4,06 | 871 | 3,55 | 884 | +16,0 % | +1,5 % |
| Aviso de abertura — memória fictícia | 949 | 246 | 3,86 | 283 | 3,35 | 272 | +10,6 % | −3,9 % |
| Aviso de abertura — documentação | 653 | 165 | 3,96 | 189 | 3,46 | 187 | +13,3 % | −1,1 % |
| Aviso + índice de títulos — memória fictícia | 4 578 | 1 341 | 3,41 | 1 457 | 3,14 | 1 308 | −2,5 % | −10,2 % |
| Aviso + índice de títulos — documentação | 24 575 | 6 787 | 3,62 | 7 574 | 3,24 | 7 022 | +3,5 % | −7,3 % |
| Trechos devolvidos pela busca (todas as consultas) — memória fictícia | 49 487 | 13 035 | 3,80 | 14 513 | 3,41 | 14 140 | +8,5 % | −2,6 % |
| Trechos devolvidos pela busca (todas as consultas) — documentação | 439 541 | 121 418 | 3,62 | 134 369 | 3,27 | 125 584 | +3,4 % | −6,5 % |
| Referências a trechos (todas as consultas) — memória fictícia | 12 217 | 3 905 | 3,13 | 4 029 | 3,03 | 3 491 | −10,6 % | −13,4 % |
| Referências a trechos (todas as consultas) — documentação | 15 041 | 4 858 | 3,10 | 5 015 | 3,00 | 4 298 | −11,5 % | −14,3 % |

- No conjunto, a estimativa fica **+2,6 % em relação ao `o200k_base`
  e −7,3 % em relação ao `cl100k_base`**: o valor 3,5 foi escolhido para
  ficar entre os dois (3,59 e 3,24 bytes por token).
- **Arquivo a arquivo o erro é maior**: tabelas e números rendem mais tokens
  por byte que prosa.
- **Textos curtos e cheios de caminhos saem subestimados**: as referências
  a trechos, −11,1 % e −13,9 % nos dois tokenizadores (os dois corpos
  juntos). São dezenas de tokens por referência, mas o sinal do erro é
  sempre o mesmo.
- **Não foi medido**: nenhum modelo Claude nem do Antigravity (não há
  tokenizador deles que rode sem rede), nem com que tokenizador os modelos
  mais novos da OpenAI contam. Ver [ADR-092](DECISIONS.md#adr-092).

O programa que contou (um projeto Cargo à parte, com a dependência
`tiktoken-rs = "0.7"`; recebe os arquivos como argumentos):

```rust
// Conta tokens de arquivos de texto com os tokenizadores públicos da OpenAI.
use std::fs;
fn main() {
    let o200k = tiktoken_rs::o200k_base().expect("o200k_base");
    let cl100k = tiktoken_rs::cl100k_base().expect("cl100k_base");
    println!("arquivo\tbytes\tchars\to200k\tbytes/o200k\tcl100k\tbytes/cl100k");
    for path in std::env::args().skip(1) {
        let text = fs::read_to_string(&path).expect("ler");
        let a = o200k.encode_ordinary(&text).len();
        let b = cl100k.encode_ordinary(&text).len();
        let name = path.rsplit('/').next().unwrap_or(&path);
        println!(
            "{name}\t{}\t{}\t{a}\t{:.3}\t{b}\t{:.3}",
            text.len(),
            text.chars().count(),
            text.len() as f64 / a.max(1) as f64,
            text.len() as f64 / b.max(1) as f64
        );
    }
}
```

### O que este benchmark não diz

- **Nada sobre o que um agente real faz com a memória**: se lê o aviso, se
  abre o arquivo, se lê a seção ou o arquivo inteiro, se responde melhor.
- **Nada sobre buscas de usuários reais**: cem consultas escritas por um
  agente de IA, com um rótulo por consulta, em dois corpos. Diferenças de
  poucos pontos percentuais são uma ou duas consultas.
- **Nada sobre outras línguas**, além de português com um pouco de inglês.
- **Uma execução, uma máquina, um disco**; as latências são de arquivos já
  no cache do sistema, e as linhas com `fsync` dependem do disco (aqui, o
  disco virtual do WSL2).
- **O FTS5 foi medido como referência**, com o tokenizador `unicode61` e
  as opções indicadas; outras configurações (o tokenizador `trigram`, por
  exemplo) não foram tentadas. O custo de conferir se um índice guardado
  ainda vale foi medido como uma listagem da pasta (tamanho e data de cada
  arquivo), que é a conferência mais barata — e não pega uma edição que
  mantenha os dois.
- **As formas hostis são duas**, as que a revisão e eu soubemos construir;
  não são prova de que não exista outra pior.
- **Embeddings e busca híbrida não foram medidos**: exigiriam um modelo
  local ou um serviço externo, que a especificação manda não introduzir sem
  necessidade comprovada.

## Limitações

O que estes números **não** dizem:

- **A Fase 10 (orquestração) não foi medida por este benchmark, e ele não
  foi repetido nela.** Os números deste documento são do código até a
  Fase 9. A fase mexeu no caminho de escrita de um prompt (cada prompt
  passou a ter um número, e o Enter anota uma marca) e acrescentou uma
  conferência do plano por segundo, só enquanto um plano tem tarefa em
  andamento. A única medida feita foi pontual, à mão, e está em
  [TESTING.md](TESTING.md#fase-10--orquestração-com-clis-falsos): com um
  plano à espera do usuário, 2 centésimos de segundo de CPU em 30 s; sem
  plano, zero — uma execução, com o binário de antes das correções da
  revisão. Um plano com muitas tarefas, vários planos ao mesmo tempo e o
  custo de cada mudança de estado de um agente durante um plano **não
  foram medidos**.
- **Uma única execução por cenário** nas tabelas (e duas ou três execuções
  completas por fase, nas comparações; na Fase 8, mais algumas repetições de
  três cenários, ditas onde aparecem). Não há intervalo de confiança; variações de alguns por cento entre execuções são esperadas, e
  bem maiores nas medidas sob carga extrema.
- **Uma única máquina**, com 24 núcleos e em WSL2. Em hardware mais modesto, a
  vazão agregada e a latência sob carga serão piores; a memória será igual.
- **Um único disco.** Os custos de gravação e de fechamento do banco dependem
  do disco e do sistema de arquivos; foram medidos só neste (ext4, em WSL2).
  Desde a Fase 8 isso pesa mais: cada prompt enviado é uma confirmação no
  disco. Em um disco lento ou em uma pasta de rede, as gravações de 1 a 2 ms
  daqui podem ser de dezenas de milissegundos, e acontecem na thread da
  interface.
- **A máquina não é só do benchmark.** As medições são feitas com ela
  parada no começo, quando dá, não isolada: outros programas do usuário
  podem trabalhar no meio de uma execução, como aconteceu em duas das três
  da Fase 8. **Na Fase 9 ela não estava parada em nenhuma das três**, e
  tinha pouca memória livre.
- **Não há comparação lado a lado entre fases.** Cada fase é medida com o
  binário dela, em horas diferentes. Uma diferença pequena entre fases não
  pode ser separada da variação da máquina (é o caso da CPU com 100
  terminais emitindo, na Fase 8, e da vazão de um terminal, na Fase 9).
- **Simuladores, não agentes.** Os agentes reais emitem sequências mais
  variadas (posicionamento de cursor, truecolor, quadros sincronizados). O
  custo de analisá-las não foi medido em escala; só o caso de linhas coloridas.
- **Agentes reais em escala não foram medidos.** Há uma única medição avulsa,
  com um Codex, da Fase 1. Dez ou cem agentes reais consumiriam cota e memória
  da ordem de gigabytes — dos agentes, não do CLT.
- **Latência percebida.** As medições terminam quando os bytes chegam ao
  terminal hospedeiro. O tempo de desenho do emulador gráfico e do monitor não
  entra.
- **Estabilidade de longa duração não foi medida.** Não houve teste de horas
  nem investigação sistemática de vazamento de memória. O que existe: a
  bateria de 690 testes passou 10 vezes seguidas, e o
  benchmark criou, sobrecarregou e encerrou 100 terminais sem falhas nem
  processos remanescentes.
- **A área de entrada não foi medida.** O envio de prompts tem um atraso fixo
  e deliberado de 150 ms ([ADR-019](DECISIONS.md#adr-019)); a latência de
  digitação no editor não entra neste benchmark.
- **Perfis não foram medidos em escala.** O banco do benchmark tem os três
  perfis padrão; a inicialização com dezenas de perfis, o seletor e o
  formulário não entram nas medições. Os terminais do benchmark são abertos
  com `--exec`, não por um perfil.
- **A memória do projeto foi medida à parte, não em uso.** O benchmark de
  contexto mede o código real da memória com a biblioteca; nenhum terminal
  do benchmark do binário é um agente que recebe o aviso. O que ele não diz
  está em [O que este benchmark não diz](#o-que-este-benchmark-não-diz).
- **A persistência foi medida em partes, não em uso.** As gravações, com a
  biblioteca; a abertura, com um banco preparado. O que não foi medido está
  listado em [Fase 7 × Fase 8](#fase-7--fase-8): gravações com a interface
  desenhando, dois CLTs no mesmo banco, um banco com milhares de execuções,
  a leitura do histórico, a retomada de uma aba.
- **O consumo acompanhado não foi medido.** Nenhum terminal do benchmark é
  uma aba de agente com modelo, tokens ou limites acompanhados: a leitura do
  título, a dos arquivos de sessão, as perguntas aos CLIs e a janela `/usage`
  ficam fora das medições. Detalhes em [Fase 6 × Fase 7](#fase-6--fase-7).
- **Estados em escala não foram medidos.** O cenário dos indicadores tem
  todos os terminais em um chat, informando um estado só, uma vez. Não foram
  medidos: um programa que informa estado sem parar (o custo por relato),
  muitos chats piscando na barra lateral ao mesmo tempo, nem o percurso que
  calcula o estado de cada chat a cada quadro com centenas de abas. O leitor
  do protocolo foi comparado só pelo experimento A/B descrito em
  [Fase 5 × Fase 6](#fase-5--fase-6), não por uma medida isolada.
- **Muitos chats: só a inicialização foi medida** (200 chats em 20 sessões).
  O desenho da barra lateral e a navegação com essa quantidade não foram;
  todos os terminais do benchmark ficam em um único chat.
- **Operações do Git não foram medidas.** Criar branches e worktrees depende
  do repositório; os testes usam repositórios de um commit.
- **Comparação entre emuladores não foi feita** (`alacritty_terminal` contra
  `vt100`): só o emulador adotado foi medido.
