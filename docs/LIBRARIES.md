# Pesquisa das bibliotecas

Versões consultadas no crates.io em 2026-12-28. Cada linha diz também **como**
a informação foi obtida: o que foi compilado e exercitado neste projeto e o que
vem apenas da documentação.

## Resumo

A stack preferida foi mantida. Houve um único ajuste: o `crossterm` é usado com
o recurso `use-dev-tty`, por causa de um defeito encontrado nos testes
([ADR-012](DECISIONS.md#adr-012)). Na Fase 2 entraram duas dependências diretas
(`unicode-segmentation` e `unicode-width`), que já faziam parte do grafo por
causa do Ratatui; nenhuma biblioteca nova foi baixada. Na Fase 3 entrou o
`rusqlite`, com o SQLite embutido ([ADR-025](DECISIONS.md#adr-025)). Na Fase 7
entrou o `serde_json`, para ler o que os CLIs gravam e respondem
([ADR-070](DECISIONS.md#adr-070)). Na Fase 8 entrou o `toml`, para ler o
`config.toml` ([ADR-080](DECISIONS.md#adr-080)).

| Função | Biblioteca | Versão | Licença | Situação |
|---|---|---|---|---|
| Interface | `ratatui` | 0.30.2 | MIT | em uso |
| Terminal hospedeiro (entrada, modos) | `crossterm` | 0.29.0 | MIT | em uso, com `event-stream` e `use-dev-tty` |
| Laço de eventos | `tokio` | 1.55.1 | MIT | em uso (`rt`, `macros`, `sync`, `time`, `signal`) |
| PTY e processos | `portable-pty` | 0.9.0 | MIT | em uso |
| Emulação de terminal | `alacritty_terminal` | 0.26.0 | Apache-2.0 | em uso |
| Sinais, tamanho do terminal, página de memória e tiques do relógio | `rustix` | 1.1.7 | Apache-2.0/MIT | em uso (`process`, `termios`; `param` desde a Fase 7) |
| Linha de comando | `clap` | 4.6.10 | MIT/Apache-2.0 | em uso |
| Logs | `tracing` + `tracing-subscriber` | 0.1.45 / 0.3.24 | MIT | em uso |
| Erros | `thiserror` / `anyhow` | 2.0.27 / 1.0.105 | MIT/Apache-2.0 | em uso (biblioteca / binário) |
| Texto do editor de prompts (grafemas, largura) | `unicode-segmentation` / `unicode-width` | 1.14.0 / 0.2.3 | MIT/Apache-2.0 | em uso desde a Fase 2 |
| Banco de dados | `rusqlite` (`bundled`) | 0.44.0 | MIT; SQLite 3.55.0 é de domínio público | em uso desde a Fase 3 |
| Leitura de JSON dos CLIs | `serde_json` | 1.0.157 | MIT/Apache-2.0 | em uso desde a Fase 7 |
| Leitura do `config.toml` | `toml` (`std`, `serde`, `parse`; sem os recursos padrão) | 1.2.3 | MIT/Apache-2.0 | em uso desde a Fase 8, só para ler |
| Serialização | `serde` | 1.0.230 | MIT/Apache-2.0 | validada na Fase 1; **não foi necessária** como dependência direta: o `config.toml` é lido para uma tabela genérica, sem `derive` |

O grafo completo tem 182 dependências (diretas e transitivas, de todas as
plataformas); eram 161 antes do `rusqlite`, 173 antes do `serde_json` e 175
antes do `toml`. Todas têm licença permissiva: MIT
e/ou Apache-2.0 na quase totalidade, mais Zlib, BSD-2-Clause, BSL-1.0,
Unlicense e Unicode-3.0 como alternativas ou complementos. Nenhuma licença
copyleft. Conferido com `cargo metadata`.

O binário de release tem 4,79 MiB (LTO, símbolos removidos). Eram 1,90 MiB ao
fim da Fase 1, 1,96 MiB ao fim da Fase 2, 3,85 MiB ao fim da Fase 3, 3,99 MiB
ao fim da Fase 4, 4,14 MiB ao fim da Fase 5, 4,21 MiB ao fim da Fase 6 e
4,48 MiB ao fim da Fase 7: o
SQLite embutido, que entrou na Fase 3, responde por quase toda a diferença
até ali. A Fase 5 não acrescentou nenhuma biblioteca: os comandos, o
autocompletar e a leitura da linha são código do projeto. A Fase 6 também
não: o leitor do protocolo de estado é código do projeto, inclusive a
decodificação de base64 dos textos `title` e `msg` (umas trinta linhas, para
entradas de no máximo 2732 bytes) — um crate só para isso não se justificava.
A Fase 7 acrescentou 0,27 MiB (279 552 bytes): o `serde_json` e o código da
fase — os leitores do título e dos arquivos de sessão, a lista de modelos, a
janela de consumo. Quanto desse total é da biblioteca não foi medido em
separado. A Fase 8 acrescentou 0,31 MiB (328 320 bytes): o `toml` com as
bibliotecas que ele traz e o código da fase — as tabelas e consultas novas,
as configurações, as abas guardadas. Também sem medida em separado.

## Avaliação por biblioteca

### ratatui 0.30.2

- MSRV 1.88, que passou a ser a do projeto. A versão 0.30 dividiu a biblioteca
  em `ratatui-core`, `ratatui-widgets` e `ratatui-crossterm`; o projeto usa a
  fachada `ratatui` sem os recursos padrão, só com o backend `crossterm`.
- Desenha por diferença entre dois buffers, o que casa com o motor: o CLT pinta
  as células do terminal no buffer e só o que mudou vai para a tela.
- `TestBackend` permite testar a renderização sem TTY (`tests/view.rs`).
- **Observado:** o Ratatui não envolve os quadros em atualização sincronizada
  nem agrupa a escrita. Com a saída padrão sem buffer próprio, um observador
  via quadros pela metade (foi o que tornou dois testes instáveis). O CLT
  resolve com um `BufWriter` de 64 KiB e as sequências do modo 2026
  ([ADR-013](DECISIONS.md#adr-013)).

### crossterm 0.29.0

- Última publicação em 2025-04-05. É o backend padrão do Ratatui.
- Fornece modo bruto, tela alternativa, captura de mouse, colagem delimitada,
  relatório de foco e o protocolo de teclado kitty no hospedeiro.
- **Defeito encontrado e reproduzido:** a fonte de eventos padrão (baseada em
  `mio`, com notificação por borda) trata o sinal de redimensionamento e
  retorna sem ler o descritor do terminal quando os dois ficam prontos na
  mesma chamada. A entrada fica retida até a tecla seguinte. O recurso
  `use-dev-tty` troca a fonte por uma baseada em `poll(2)`, por nível, sem o
  problema. Há um teste de regressão
  (`input_is_not_lost_when_it_races_with_a_resize`).
- Efeito colateral de `use-dev-tty`: `mio` e `signal-hook-mio` continuam sendo
  compilados (o recurso `events` os exige), mas não são usados em execução.

### tokio 1.55.1

- Usado no mínimo necessário: runtime de uma thread para o laço da interface,
  canal `mpsc` limitado, temporizador e sinais do Unix.
- O motor de terminais depende apenas de `tokio::sync::mpsc` (um canal), não
  do runtime: as threads dos terminais são threads de sistema comuns.

### portable-pty 0.9.0

- Mantida no repositório do WezTerm; última publicação em 2025-02-11.
- Cria o PTY, inicia o processo como líder de sessão e de grupo (`setsid`), e
  oferece redimensionamento e espera pelo término.
- **Armadilha observada:** ao ser descartado, o escritor do lado mestre envia
  `"\n"` e fim de arquivo para o PTY. Descartá-lo com o processo vivo injeta
  uma linha vazia no programa. No CLT a thread escritora só descarta o
  escritor depois que o processo terminou.
- Traz `nix 0.28` e `filedescriptor` como dependências transitivas.
- O envio de sinais ao grupo de processos não usa a API de `portable-pty`
  (que só mata o processo direto), e sim `rustix::process::kill_process_group`.

### alacritty_terminal 0.26.0

- Publicada em 2026-04-06; MSRV 1.85. É o núcleo de emulação do Alacritty,
  distribuído como biblioteca.
- Recursos confirmados em testes do projeto: cores ANSI/256/truecolor,
  atributos, cursor e forma do cursor, tela alternativa, scrollback com
  rolagem, refluxo no redimensionamento, respostas a DSR (posição do cursor),
  DA1 e consultas de cor (OSC 10/11), protocolo de teclado kitty, colagem
  delimitada, relatório de mouse e de foco, atualização sincronizada.
- Custo medido: 24 bytes por célula, com as linhas do histórico alocadas na
  largura inteira. A 120 colunas e 2000 linhas de scrollback são ~5,9 MiB por
  terminal com o histórico cheio (ver [BENCHMARKS.md](BENCHMARKS.md)). O
  histórico é alocado sob demanda: um terminal sem saída custa uma fração
  disso.
- Não trata OSC 7501, OSC 9 nem OSC 9;4 — as sequências com que os agentes
  informam estado e progresso — e descarta, sem avisar, os OSCs que não
  conhece. Desde a Fase 6 um leitor próprio acompanha o mesmo fluxo de bytes
  só para essas sequências (`terminal/program_status.rs`,
  [ADR-053](DECISIONS.md#adr-053)); o emulador não foi alterado.
- A API não é estável entre versões menores; por isso nenhum tipo dela
  atravessa a fronteira do módulo `terminal/`.

### rusqlite 0.44.0

- Em uso desde a Fase 3, restrito ao módulo `storage/`: nenhum tipo dele
  aparece fora dali.
- Recurso `bundled`: o SQLite 3.55.0 é compilado junto (`libsqlite3-sys`
  0.41.0). O CLT não depende do SQLite instalado no sistema, e todos os
  usuários têm a mesma versão. Em troca, compilar o CLT exige um compilador C
  e o binário cresce 1,9 MiB. A alternativa — ligar ao SQLite do sistema —
  exigiria os cabeçalhos de desenvolvimento (`libsqlite3-dev`) e deixaria a
  versão por conta de cada máquina.
- Exige Rust 1.89: a MSRV do projeto subiu de 1.88 para 1.89.
- O grafo ganhou 12 pacotes (de 161 para 173): os de execução
  (`libsqlite3-sys`, `hashlink`, `fallible-iterator`,
  `fallible-streaming-iterator`), os de compilação (`cc`, `pkg-config`,
  `vcpkg`) e os que só valem para outras plataformas.
- Só o necessário é usado: conexão, transações, consultas preparadas e
  `PRAGMA`s. Sem FTS, sem extensões, sem `serde`.
- Nesta máquina o SQLite foi compilado pelo Zig, usado como compilador C
  (ver o fim deste documento): primeira compilação em 9,8 s.

### serde_json 1.0.157

- Em uso desde a Fase 7, restrito aos leitores de formato de cada CLI
  (`agents/codex/`, `agents/claude/`, `agents/antigravity/`): nenhum tipo
  dele aparece fora dali.
- Usado só para **ler**, e só para `Value`: cada leitor busca os campos de
  que precisa, e um campo ausente ou de outro tipo vira "sem valor". Não há
  `derive` nem estruturas espelhando o formato de um CLI — os formatos são
  de terceiros e mudam entre versões.
- O grafo ganhou 2 pacotes (de 173 para 175): `serde_json` e `zmij` (MIT). As
  outras dependências dele (`itoa`, `memchr`, `serde_core`) já estavam no
  grafo.
- Entradas grandes: o CLT não entrega ao `serde_json` uma linha de mais de
  1 MiB de um arquivo de sessão, nem uma resposta de comando de mais de
  16 MiB.
- Alternativa descartada: um leitor próprio de JSON — mais código e mais
  risco do que uma biblioteca madura, para ler dados que o CLT não controla.

### rustix — recurso `param` (Fase 7)

- `page_size()` e `clock_ticks_per_second()`, para converter os números de
  `/proc/<pid>/stat` em bytes e segundos (`local_use.rs`). Sem `unsafe` e
  sem a `libc` direta.
- Alternativa descartada: `sysinfo` — uma dependência grande para ler três
  campos de um arquivo de texto.

### toml 1.2.3 (Fase 8)

- Lê o `~/.clt/config.toml` para uma tabela genérica (`toml::Table`), de
  onde o CLT busca as chaves que conhece. Uma chave desconhecida ou um valor
  de tipo errado é um aviso sobre aquela chave; um erro de sintaxe recusa o
  arquivo inteiro, com a linha ([ADR-079](DECISIONS.md#adr-079),
  [ADR-080](DECISIONS.md#adr-080)).
- Recursos: `std`, `serde` e `parse`, sem os padrão. O recurso de
  **escrita** (`display`) fica desligado: o CLT não escreve o arquivo.
- Traz para a compilação `toml_parser`, `toml_datetime`, `serde_spanned` e
  `winnow`. O grafo ganhou sete pacotes; `toml_writer` está entre eles e não
  é compilado. MSRV 1.85, abaixo da do projeto (1.88).
- O arquivo tem limite de 256 KiB antes de chegar à biblioteca.
- A mensagem de um erro de sintaxe vem da biblioteca, em inglês; o CLT diz
  a linha e que o arquivo foi ignorado.
- Exercitado: os testes de `config/settings.rs` leem arquivos válidos,
  quebrados, grandes demais, com chaves desconhecidas e com valores errados;
  a validação manual fez o mesmo com o binário.
- Alternativa descartada: ler o formato à mão — cobriria mal tabelas,
  cadeias com escapes e comentários, e um arquivo aceito pela metade é pior
  que um recusado. **Outras bibliotecas de TOML não foram avaliadas.**

### serde 1.0.230 (não adicionada)

- Validada em um projeto descartável na Fase 1: compilou e executou.
- A Fase 8 não precisou dela como dependência direta: o `config.toml` é lido
  para uma tabela genérica e o banco é escrito coluna a coluna. O `toml` e o
  `serde_json` usam o `serde_core` por dentro.

### candle 0.11, tokenizers 0.22, pulseaudio 0.3, sha2 0.10, rayon (ditado)

Para o ditado ([ADR-129](DECISIONS.md#adr-129)). `candle-core`, `candle-nn` e
`candle-transformers` (MIT/Apache) rodam o Whisper em Rust puro;
`tokenizers` (Apache) com `fancy-regex`, para não compilar C++;
`pulseaudio` (MIT) fala o protocolo do servidor de áudio sem `libpulse`;
`sha2` confere o modelo; `rayon` limita os núcleos usados. Nenhuma traz
código C. Alternativas descartadas: `whisper-rs` (whisper.cpp, exige cmake e
C++) e `cpal` (exige `libasound`).

## Alternativas avaliadas

| Alternativa | Avaliação | Como foi avaliada |
|---|---|---|
| `vt100` 0.18.1 (+ `tui-term` 0.3.4) | Mais simples e menor. Pela documentação, não gera respostas às consultas do programa (DSR, DA, cores) nem acompanha o protocolo de teclado kitty — e os três agentes fazem essas consultas ao iniciar (observado nesta fase). Seria preciso escrever isso no CLT. | `vt100` compila no ambiente; comparação funcional feita pela documentação. **Não** foi feito protótipo nem medição comparativa. `tui-term` não foi testado. |
| `wezterm-term` | Emulador completo do WezTerm. | Não está publicado no crates.io; dependeria de uma dependência por Git. Descartado por isso. |
| `termwiz` | Voltado a construir aplicações de terminal, não a hospedar outras. | Só documentação. |
| Fonte de eventos `mio` do `crossterm` (padrão) | Descartada pelo defeito descrito acima. | Reproduzido em teste. |
| `tui-textarea` 0.7.0 (editor de texto) | Última versão de out/2024; exige `ratatui` 0.29, incompatível com o 0.30. | Metadados do crates.io. |
| `tui-input` 0.15.6 | Campo de uma linha; o CLT precisa de várias. | Metadados e documentação. |
| `edtui` 0.11.11 | Editor modal ao estilo Vim; muito além do necessário. | Documentação. |
| `ratatui-textarea` 0.9.5 (MIT, MSRV 1.86) | Compatível e com quebra de linha, mas o estado do editor é um tipo da interface; o rascunho e o histórico pertencem à aplicação. Preferiu-se um editor próprio e pequeno ([ADR-018](DECISIONS.md#adr-018)). | Código-fonte lido (~6 mil linhas); **não** foi feito protótipo. |

## Dependências duplicadas

`cargo tree -d` aponta três duplicações, todas herdadas e sem impacto funcional:
`signal-hook` 0.3 (crossterm) e 0.4 (alacritty_terminal); `thiserror` 1
(`filedescriptor`) e 2; `syn` 2 e 3 (macros, só em tempo de compilação).

## Riscos a acompanhar

| Risco | Mitigação atual |
|---|---|
| `alacritty_terminal` muda a API entre versões | versão fixada; tipos confinados a `terminal/emulator.rs` |
| O emulador e o leitor do protocolo de estado leem o mesmo fluxo com regras próprias: uma sequência malformada pode ser entendida de um jeito por um e de outro pelo outro | o leitor é o mais rígido dos dois (na dúvida, descarta); o que ele aceita não muda a tela, e o que o emulador aceita não muda o estado |
| O protocolo de estado (OSC 7501) está na revisão 0.4 e pode mudar; os CLIs podem deixar de emiti-lo | chaves desconhecidas são ignoradas; sem relato, o estado é N/D — nada quebra, mas a informação some ([ADR-061](DECISIONS.md#adr-061)) |
| `portable-pty` e `crossterm` com publicações pouco frequentes | uso restrito a poucos pontos; `rustix` cobre sinais e `ioctl` diretamente |
| Custo de memória do scrollback | limite configurável (`--scrollback`); valor medido e documentado |
| Compilar o CLT exige compilador C (`rusqlite` `bundled`) | documentado no README; a alternativa do SQLite do sistema continua possível trocando um recurso do Cargo |
| Os formatos que o CLT lê dos CLIs (título do Codex, arquivos de sessão, respostas de comandos) não são contratos públicos e podem mudar | cada leitor aceita só o que reconhece e devolve "sem valor" no resto: a interface mostra N/D, não um número errado ([ADR-072](DECISIONS.md#adr-072)); versões conferidas em [AGENT_CAPABILITIES.md](AGENT_CAPABILITIES.md) |
| `codex --config` é descrito como obsoleto pela ajuda da versão 0.180.0 e força o "modo embutido" | o CLT depende dele para esforço, instruções ([ADR-037](DECISIONS.md#adr-037)) e título ([ADR-063](DECISIONS.md#adr-063)); se a opção sumir, o Codex recusa a linha de comando e a aba mostra o erro |
| Esquema do banco evolui a cada fase | versão em `PRAGMA user_version`; banco mais novo que o programa é recusado, não alterado |

## Ambiente de compilação desta máquina

A máquina de desenvolvimento não tem compilador C (`gcc`/`clang`) e a instalação
de pacotes exige senha de administrador. O Rust precisa de um linker e, desde
a Fase 3, o SQLite embutido precisa de um compilador C. Solução adotada,
**fora do repositório**:

- Rust 1.101.0 instalado com `rustup` em `~/.cargo` e `~/.rustup`.
- Zig 0.17.1 em `~/.local/clt-toolchain`, usado como linker e como compilador
  C por meio de um pequeno script (`bin/zig-cc`), configurado em
  `~/.cargo/config.toml` (`linker` e a variável `CC`).

Isso é uma particularidade da máquina, não um requisito do projeto. Com
`sudo apt install build-essential`, basta apagar `~/.cargo/config.toml` e a
pasta `~/.local/clt-toolchain`.
