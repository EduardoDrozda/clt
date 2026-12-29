# Benchmark

Todas as medições abaixo são reais, feitas em 2026-12-28 (hora local; as da
Fase 8 já são 2026-12-29 em UTC) nesta máquina, com o programa
`benches/terminals.rs`. Nada aqui é estimativa ou projeção; o que não foi
medido está listado na seção [Limitações](#limitações).

Os números são do código ao fim da **Fase 8** (persistência). As
comparações com as fases anteriores estão em
[Fase 7 × Fase 8](#fase-7--fase-8),
[Fase 6 × Fase 7](#fase-6--fase-7), [Fase 5 × Fase 6](#fase-5--fase-6),
[Fase 4 × Fase 5](#fase-4--fase-5),
[Fase 3 × Fase 4](#fase-3--fase-4), [Fase 2 × Fase 3](#fase-2--fase-3) e
[Fase 1 × Fase 2](#fase-1--fase-2).

```sh
cargo bench --bench terminals                      # 1, 10, 30, 50 e 100 terminais (~3 min)
cargo bench --bench terminals -- --counts 1,10     # outra escala
```

## Resumo

| Pergunta | Resposta medida |
|---|---|
| Quanto de memória o CLT usa? | 8,0 MiB com 1 terminal; 40,5 MiB com 100 terminais ociosos |
| E com os históricos cheios? | ~5,96 MiB por terminal (2000 linhas × 120 colunas): 596 MiB com 100 |
| E os agentes? | À parte: um Codex ocioso ocupa 132 MiB (medido na Fase 1, quando o CLT que o hospedava ocupava 4,7 MiB) |
| CPU em repouso | 0,00 % de um núcleo, de 1 a 100 terminais |
| CPU com os indicadores piscando | 0,08–0,12 % de um núcleo, de 1 a 100 agentes "trabalhando" em silêncio |
| CPU com todos emitindo 50 linhas/s | 1,6 % (1 terminal) a 6,4–8,3 % (100 terminais) de um núcleo |
| Latência de uma tecla até a tela | mediana de 0,8 ms; pior caso de 2,9 ms |
| Latência de troca de aba | mediana de 0,7 ms; pior caso de 2,6 ms |
| Vazão | 148 MiB/s em um terminal; ~380–426 MiB/s com vários emitindo juntos |
| Inicialização | 2,3 ms até a primeira tela; 13,7 ms na primeira execução, que cria o banco; 2,4 ms com 20 sessões e 200 chats gravados |
| E reabrir com muita coisa guardada? | 5,9 ms até a primeira tela com 200 chats, 60 abas de agentes guardadas e 2 000 prompts no banco |
| Quanto custa gravar? | por acontecimento, com confirmação no disco: 1,4 ms um prompt enviado, 0,6 ms o que um agente informou, 1,3 ms abrir e fechar uma aba, 0,9 ms a saída inteira (medianas; pior caso visto em todas as medições: 9,1 ms) |
| Saída do CLT | 5 a 23 ms, de 1 a 100 terminais ociosos |
| Tamanho do binário | 4,79 MiB |
| Estabilidade | 100 terminais criados, sobrecarregados e encerrados sem processos remanescentes |

Nenhuma dessas grandezas piora de forma perceptível entre 1 e 100 terminais,
exceto a memória, que cresce linearmente.

O que a Fase 8 custou em relação à Fase 7, com segurança: 0,31 MiB de
binário, 0,2–0,3 MiB de memória fixa e as gravações da tabela, que antes não
existiam. A CPU em repouso continua em 0,00 %. Uma medida ficou acima da
Fase 7 sem que eu saiba dizer por quê — a CPU com 100 terminais emitindo
ao mesmo tempo; está descrita em [Fase 7 × Fase 8](#fase-7--fase-8). As
demais ficaram dentro da variação já vista entre execuções.

**Ressalva.** O benchmark do binário abre abas de comando, que não são
registradas no banco nem têm consumo acompanhado: **o que as Fases 7 e 8
acrescentaram às abas de agente não aparece nas medidas do binário**. Da
Fase 8, as gravações foram medidas à parte, no banco em disco, e a abertura
com abas guardadas tem um cenário próprio; da Fase 7, a leitura do título e
dos arquivos de sessão, as perguntas aos CLIs e a janela de consumo
continuam sem medida — ver [Fase 6 × Fase 7](#fase-6--fase-7) e
[Limitações](#limitações). E a dúvida que ficou da Fase 5 para a Fase 6 (uma
diferença pequena na CPU com saída contínua e na latência de uma tecla,
sempre para o mesmo lado) continua em aberto: ver
[Fase 5 × Fase 6](#fase-5--fase-6).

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

- Data: 2026-12-29 02:09 UTC
- CPU: Intel(R) Core(TM) Ultra 9 275HX
- Núcleos lógicos: 24
- Memória total: 16071632 kB
- Kernel: 6.18.58.1-microsoft-standard-WSL2
- Compilador: rustc 1.101.0 (4fe83d837 2026-12-22)
- CLT: 0.1.0 (perfil de release, LTO)
- Janela: 148×43 (painel dos programas: 120×35); scrollback padrão: 2000 linhas
- Binário `clt`: 4.79 MiB

### Binário `clt` real (medido de fora, em um PTY)

#### Memória e CPU do processo do CLT

| Terminais | RSS em repouso (MiB) | RSS com saída contínua (MiB) | Threads | CPU em repouso (%) | CPU com indicadores piscando (%) | CPU com saída contínua (%) |
|---:|---:|---:|---:|---:|---:|---:|
| 1 | 8.0 | 10.8 | 5 | 0.00 | 0.08 | 1.62 |
| 10 | 11.1 | 39.0 | 32 | 0.00 | 0.09 | 2.06 |
| 30 | 17.6 | 101.4 | 92 | 0.00 | 0.11 | 3.05 |
| 50 | 24.2 | 163.9 | 152 | 0.00 | 0.12 | 3.98 |
| 100 | 40.5 | 319.9 | 302 | 0.00 | 0.12 | 7.95 |

#### Latência de ponta a ponta (ms)

| Terminais | Tecla→tela p50 | Tecla→tela p99 | Tecla→tela máx. | Troca de aba p50 | Troca de aba p99 | Troca de aba máx. | Encerramento |
|---:|---:|---:|---:|---:|---:|---:|---:|
| 1 | 0.76 | 1.52 | 1.73 | — | — | — | 4.79 |
| 10 | 0.82 | 1.59 | 1.69 | 0.66 | 1.40 | 1.54 | 9.17 |
| 30 | 0.87 | 1.66 | 2.89 | 0.67 | 1.11 | 1.13 | 13.61 |
| 50 | 0.81 | 1.51 | 1.82 | 0.70 | 1.85 | 2.53 | 15.97 |
| 100 | 0.79 | 1.42 | 1.54 | 0.66 | 2.11 | 2.57 | 23.23 |

### Motor (dentro do processo de medição)

#### Memória do motor

| Terminais | Criação de todos (ms) | RSS em repouso (MiB) | RSS com scrollback cheio (MiB) | Por terminal, scrollback cheio (MiB) | Threads | Descritores | RSS dos simuladores (MiB) |
|---:|---:|---:|---:|---:|---:|---:|---:|
| 1 | 1.42 | 4.3 | 10.0 | 9.99 | 4 | 7 | 1.9 |
| 10 | 9.32 | 7.3 | 63.3 | 6.33 | 31 | 34 | 19.0 |
| 30 | 83.73 | 14.0 | 181.8 | 6.06 | 91 | 94 | 57.0 |
| 50 | 147.27 | 20.5 | 300.2 | 6.00 | 151 | 154 | 95.0 |
| 100 | 359.60 | 36.8 | 596.1 | 5.96 | 301 | 304 | 190.0 |

#### Vazão com todos os terminais emitindo ao mesmo tempo

| Terminais | Volume (MiB) | Tempo (s) | Vazão (MiB/s) | CPU do CLT (s) |
|---:|---:|---:|---:|---:|
| 1 | 42.3 | 0.37 | 113.0 | 0.37 |
| 10 | 42.3 | 0.11 | 380.2 | 0.68 |
| 30 | 63.5 | 0.15 | 425.5 | 1.48 |
| 50 | 105.9 | 0.27 | 399.2 | 2.46 |
| 100 | 211.7 | 0.54 | 390.9 | 5.03 |

#### Latências internas (ms)

| Terminais | Quadro (média) | Troca de aba p50 | Troca de aba p99 | Tecla→quadro p50 | Tecla→quadro p99 | Tecla→quadro sob carga p50 | Tecla→quadro sob carga p99 |
|---:|---:|---:|---:|---:|---:|---:|---:|
| 1 | 0.12 | 0.12 | 0.29 | 0.20 | 0.43 | — | — |
| 10 | 0.14 | 0.13 | 0.35 | 0.21 | 0.49 | 0.34 | 1.93 |
| 30 | 0.14 | 0.14 | 0.32 | 0.22 | 0.48 | 0.28 | 2.13 |
| 50 | 0.14 | 0.14 | 0.36 | 0.21 | 0.51 | 0.94 | 13.73 |
| 100 | 0.16 | 0.16 | 0.37 | 0.25 | 0.56 | 4.72 | 13.49 |

#### Encerramento

| Terminais | Tempo para encerrar todos (ms) | Processos remanescentes |
|---:|---:|---:|
| 1 | 0.32 | 0 |
| 10 | 7.22 | 0 |
| 30 | 29.23 | 0 |
| 50 | 49.23 | 0 |
| 100 | 103.64 | 0 |

### Um terminal

| Medição | Resultado |
|---|---:|
| Emulador isolado, sem PTY (MiB/s) | 231 |
| Emulador isolado (linhas/s) | 2181027 |
| PTY + emulador, um processo emitindo (MiB/s) | 148 |
| PTY + emulador (linhas/s) | 1399141 |
| `clt --version`, mediana (ms) | 0.56 |
| Início até a primeira tela, mediana (ms) | 2.26 |
| Início até a primeira tela, pior caso (ms) | 2.52 |
| Primeira execução (cria o banco) até a primeira tela, mediana (ms) | 13.73 |
| Início com 20 sessões e 200 chats gravados, mediana (ms) | 2.44 |
| Início até o prompt de um programa, mediana (ms) | 6.83 |
| Início com 200 chats, 60 abas guardadas e 2 000 prompts gravados, mediana (ms) | 5.91 |

Referência com agente real (medição avulsa da Fase 1, fora do programa de
benchmark, não refeita): `clt --open codex`, 8 s após abrir, sem enviar
prompt — CLT com 4,7 MiB; processos iniciados pelo Codex com 132 MiB (2
processos). O Codex também usa um servidor compartilhado em segundo plano, não
contado aqui. Com o código atual o CLT ocuparia pouco mais de 3 MiB a mais.

### Gravações no banco (arquivo em disco, uma por evento)

| Gravação | Mediana (ms) | p99 (ms) | Pior caso (ms) |
|---|---:|---:|---:|
| Prompt enviado (histórico do chat) | 1.43 | 2.12 | 3.91 |
| O que o agente informou (modelo, tokens) | 0.60 | 1.65 | 5.85 |
| Aba de agente aberta e fechada | 1.30 | 2.65 | 4.74 |
| Saída do CLT (30 abas, 10 chats, rascunhos) | 0.87 | 2.02 | 2.61 |

Modo de sincronização do SQLite nestas medições: `synchronous = FULL`.

## Leitura dos resultados

**Memória.** O custo fixo é de 8,0 MiB e cada terminal ocioso acrescenta cerca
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
0,08–0,12 % de um núcleo; sem nada piscando, volta a zero
([ADR-058](DECISIONS.md#adr-058)). O prazo de leitura dos arquivos de sessão,
da Fase 7, só é armado por um evento de uma aba de agente acompanhada
([ADR-069](DECISIONS.md#adr-069)): com as abas paradas, nada acorda o
processo. A persistência da Fase 8 não tem temporizador: o banco é gravado
quando algo acontece ([ADR-077](DECISIONS.md#adr-077)). Sob carga, o custo
vem da análise da saída
(em paralelo, uma thread por terminal) e do redesenho da aba visível,
limitado a 60 quadros por segundo. As abas ocultas não geram trabalho na
interface.

**Latência.** A tecla chega à tela em menos de 1 ms na mediana, sem depender do
número de terminais. O limite de 60 quadros/s impõe um teto diferente: uma
saída que chega logo depois de um quadro espera até 16 ms pelo próximo.

**Latência sob carga.** Com todos os outros terminais emitindo no máximo, a
mediana interna sobe de 0,2 ms para 4,7 ms com 100 terminais, e o percentil 99
para 13,5 ms (5,4 e 23,4 ms, e 1,0 e 16,4 ms, nas outras duas execuções desta
fase). É a medida mais instável do conjunto: nas execuções completas das
fases 3 a 7 a mediana ficou entre 2,6 e 8,8 ms e o percentil 99 entre 11,9 e
33,9 ms. O cenário é extremo: 99 terminais despejando saída sem pausa,
mais threads do que núcleos.

**Vazão.** Um terminal processa 148 MiB/s de ponta a ponta nesta execução
(231 MiB/s só o emulador). Com vários terminais, as threads leitoras trabalham
em paralelo e a vazão agregada fica em ~380–426 MiB/s nesta máquina de 24
núcleos. Em uma máquina com menos núcleos a vazão agregada será menor.

**Inicialização.** 2,3 ms até a primeira tela com o banco já criado, e
2,4 ms com 200 chats gravados: carregar sessões, chats, perfis e
configurações não pesa nessa escala. A primeira execução leva 13,7 ms porque
cria o banco e grava os três perfis padrão, a primeira sessão e o primeiro
chat, com confirmação no disco.

**Reabrir com abas guardadas.** Com 200 chats, 60 abas de agentes guardadas
e 2 000 prompts no banco, a primeira tela sai em 5,9 ms — cerca de 3,6 ms a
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
([ADR-077](DECISIONS.md#adr-077)). Na tabela: 1,4 ms para um prompt enviado,
0,6 ms para o que um agente informou (no máximo uma vez a cada 30 s por aba,
fora a primeira vez que o identificador da conversa aparece), 1,3 ms para
abrir e fechar uma aba, 0,9 ms para a saída de um CLT com 30 abas. São
medianas de 400 gravações; o percentil 99 fica entre 1,7 e 2,7 ms e o pior
caso entre 2,6 e 5,9 ms. Um quadro a 60 por segundo dura 16,7 ms: nenhuma
gravação medida chegou a um quadro. Essas medidas dependem do disco e do
que mais a máquina grava no momento: repetidas mais cinco vezes no mesmo
código, as medianas ficaram em 1,34–1,44, 0,59–0,64, 1,33–1,91 e
0,90–1,06 ms, e o pior caso chegou a 7,4 ms; nas duas execuções completas
anteriores, abrir e fechar uma aba ficou em 2,0 ms e a saída em 1,8–1,9 ms,
com pior caso de 9,1 ms (detalhes em
[Fase 7 × Fase 8](#fase-7--fase-8)).

**Encerramento.** Sair do CLT leva de 5 a 23 ms com os terminais ociosos.
Encerrar 100 terminais que estão todos emitindo leva 104 ms no motor, sem
deixar processos; boa parte desse tempo é a liberação da memória dos
históricos.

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

## Limitações

O que estes números **não** dizem:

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
  parada no começo, não isolada: outros programas do usuário podem trabalhar
  no meio de uma execução, como aconteceu em duas das três da Fase 8.
- **Não há comparação lado a lado entre fases.** Cada fase é medida com o
  binário dela, em horas diferentes. Uma diferença pequena entre fases não
  pode ser separada da variação da máquina (é o caso da CPU com 100
  terminais emitindo, na Fase 8).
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
  bateria de 618 testes passou 10 vezes seguidas, e o
  benchmark criou, sobrecarregou e encerrou 100 terminais sem falhas nem
  processos remanescentes.
- **A área de entrada não foi medida.** O envio de prompts tem um atraso fixo
  e deliberado de 150 ms ([ADR-019](DECISIONS.md#adr-019)); a latência de
  digitação no editor não entra neste benchmark.
- **Perfis não foram medidos em escala.** O banco do benchmark tem os três
  perfis padrão; a inicialização com dezenas de perfis, o seletor e o
  formulário não entram nas medições. Os terminais do benchmark são abertos
  com `--exec`, não por um perfil.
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
