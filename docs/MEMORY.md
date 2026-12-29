# Memória do projeto e economia de contexto

Este documento responde ao que a especificação pede antes de implementar a
memória (§16): pesquisar as abordagens para reduzir o consumo de tokens,
medir as estratégias consideradas e documentar os trade-offs. As decisões
estão em [DECISIONS.md](DECISIONS.md#adr-084) (ADR-084 a ADR-094); os números
completos, em [BENCHMARKS.md](BENCHMARKS.md#benchmark-de-contexto); o que
cada CLI oferece, em
[AGENT_CAPABILITIES.md](AGENT_CAPABILITIES.md#9-instruções-memória-e-contexto).

Pesquisa feita em 2026-12-29. **Como ler as fontes**: cada frase entre aspas
foi conferida, palavra por palavra, contra uma cópia da página baixada
naquele dia. O que uma fonte afirma sobre os próprios produtos ou avaliações
vem marcado como **afirmação do fornecedor** — não foi reproduzido aqui. O
que é conclusão minha vem dito como tal.

## O que foi decidido, em uma página

1. A memória são arquivos Markdown em `<projeto>/.clt/memory/`, criados só a
   pedido do usuário ([ADR-084](DECISIONS.md#adr-084)).
2. **Divulgação progressiva**: ao abrir um agente, o CLT pede ao CLI que
   leve a ele um aviso curto — onde a memória está e para que servem os
   arquivos iniciais. O conteúdo nunca é copiado para instruções ou
   prompts; o agente lê o que precisar
   ([ADR-085](DECISIONS.md#adr-085), [ADR-086](DECISIONS.md#adr-086)).
3. **Recuperação seletiva**: `/memory search` procura por palavras nas
   seções, em processo, sem índice em disco; `/memory cite` põe no prompt a
   referência ao trecho, não o trecho
   ([ADR-087](DECISIONS.md#adr-087), [ADR-088](DECISIONS.md#adr-088)).
4. Sem resumo automático, sem compactação feita pelo CLT, sem servidor MCP,
   sem embeddings, sem banco vetorial e sem chamadas de modelo: nenhum deles
   se mostrou necessário para o tamanho que uma memória de projeto tem.
5. A pasta pode vir pronta em um repositório clonado: o que sai dela para
   as instruções de um agente é quase nada (quais dos seis nomes fixos
   existem, contagens e tamanhos), e há limites de tamanho e de forma
   ([ADR-084](DECISIONS.md#adr-084), [ADR-093](DECISIONS.md#adr-093)).

## As doze abordagens investigadas

Para cada item da lista da especificação: o que é, o que as fontes dizem, e
o que o CLT faz com ele nesta fase.

### 1. Divulgação progressiva (*progressive disclosure*) — **adotada**

Pôr no contexto um índice barato (nomes, descrições, caminhos) e carregar o
corpo só quando a tarefa pede. É o desenho das *Agent Skills* da Anthropic:
os metadados de cada habilidade custam "~100 tokens per Skill" [S3], e essa
é "the first level of progressive disclosure: it provides just enough
information for Claude to know when each skill should be used without
loading all of it into context" [S2].

**No CLT**: é o aviso de abertura. O risco conhecido da técnica é o
silêncio: se a descrição não convence, o modelo não abre o arquivo e ninguém
fica sabendo. Por isso cada arquivo padrão tem um propósito escrito pelo
CLT, e `/memory cite` existe para o usuário apontar o trecho ele mesmo.

### 2. Compactação de contexto (*context compaction*) — **deixada com os CLIs**

"Compaction is the practice of taking a conversation nearing the context
window limit, summarizing its contents, and reinitiating a new context
window with the summary" [S1]. O risco: "overly aggressive compaction can
result in the loss of subtle but critical context" [S1]; a documentação do
Claude Code avisa que "detailed instructions from early in the conversation
may be lost" [S38].

**No CLT**: compactar age sobre o histórico da conversa, que pertence ao
CLI, e exige um modelo. Os três CLIs têm `/compact` próprio e compactação
automática; o CLT não compacta nada. O que ele oferece é o que deve
**sobreviver** à compactação — a memória em disco — e `/clear`, que recomeça
a conversa ([ADR-091](DECISIONS.md#adr-091)).

### 3. Sumarização — **só a pedido do usuário, feita pelo agente**

Trocar um texto longo por um resumo. A Anthropic descreve subagentes que
devolvem "a condensed, distilled summary of its work (often 1,000-2,000
tokens)" [S1], mas relata que indexar por resumos gerados teve resultado
ruim nos testes dela: "summary-based indexing (we evaluated and saw low
performance)" [S5] (afirmação do fornecedor).

**No CLT**: um resumo gerado é uma chamada de modelo, perde detalhe e
envelhece. `SUMMARY.md` é um arquivo que alguém mantém; `/memory
consolidate` prepara o pedido para o agente que tem o contexto, e o usuário
decide se envia ([ADR-089](DECISIONS.md#adr-089)). O substituto
determinístico que o CLT usa é o caminho de títulos de cada seção.

### 4. Memória hierárquica — **dois níveis**

O MemGPT separa "main context (analogous to main memory/physical
memory/RAM)" de um contexto externo, análogo ao disco [S13]. O Claude Code
faz algo parecido com a memória automática dele: "the first 200 lines or
25KB of `MEMORY.md`, whichever comes first, load at session start" [S22], e
o resto é lido sob demanda.

**No CLT**: dois níveis bastam para o tamanho em questão (conclusão minha):
o aviso, sempre presente, e os arquivos, lidos sob demanda. No MemGPT quem
move dados entre os níveis é o próprio modelo; aqui, ninguém move nada.

### 5. Recuperação seletiva de contexto — **adotada, por referência**

Agentes que "maintain lightweight identifiers (file paths, stored queries,
web links, etc.) and use these references to dynamically load data into
context at runtime using tools" [S1]. A medição da Chroma com 18 modelos
relata que "Across all models, we see significantly higher performance on
focused prompts compared to full prompts", e que "Even a single distractor
reduces performance relative to the baseline" [S15].

**No CLT**: as referências são caminhos de arquivo e intervalos de linhas.
A segunda frase da Chroma pesa contra inserir vários trechos "para
garantir": seções parecidas atrapalham.

### 6. SQLite FTS5 — **medido e não adotado**

A tabela de texto completo do SQLite, com índice invertido e `bm25()`. O
que a documentação diz e importa aqui [S12]:

- "k1 and b are both constants, hard-coded at 1.2 and 0.75 respectively" —
  só os pesos das colunas são ajustáveis;
- o tokenizador `unicode61` remove acentos ("By default, diacritics are
  removed from all Latin script characters"), mas o único radicalizador
  embutido, `porter`, é "designed for use with English language terms only";
- no código-fonte [S12b], quando um termo aparece em mais da metade das
  linhas o IDF ficaria negativo, e é trocado por quase zero
  (`if( idf<=0.0 ) idf = 1e-6;`): em um corpo pequeno, palavras comuns do
  projeto deixam de contar;
- um índice sobre conteúdo externo precisa ser mantido em dia por quem o
  usa: "It is still the responsibility of the user to ensure that the
  contents of an external content FTS5 table are kept up to date".

**No CLT**: o FTS5 está disponível no SQLite que o CLT já embute (conferido
criando uma tabela). Foi medido lado a lado com a busca em processo — ver
[o que foi medido](#o-que-foi-medido). **Empata em relevância** quando
recebe as palavras tratadas do mesmo jeito, **e é mais rápido**: indexa o
corpo maior na metade do tempo, e com um índice guardado e ainda válido
responde em 0,4 ms contra 14 ms. Não foi adotado por outros motivos: a
busca em processo já é curta para um comando que a pessoa dispara; um
índice guardado é estado derivado de arquivos que mudam por fora do CLT
(editor, agentes, `git`), a conferir e refazer; e, para empatar em
relevância, o índice teria de guardar as palavras já tratadas pelo CLT. É
a primeira decisão a rever se o uso mostrar memórias grandes e buscas
frequentes ([ADR-087](DECISIONS.md#adr-087)).

### 7. Busca lexical (BM25) — **adotada**

Pontuação por palavras: raridade do termo, saturação da frequência e
normalização pelo tamanho. "BM25 is a robust baseline" [S18] — no mesmo
trabalho, os métodos lexicais sofrem do "lexical gap": só acham documentos
que contêm as palavras da consulta. A Anthropic nota que o BM25 é
"particularly effective for queries that include unique identifiers or
technical terms" [S5].

**No CLT**: BM25 por seção, com `k1 = 1,2` e `b = 0,75`, em memória. Para o
português: acentos e maiúsculas são ignorados, palavras muito comuns são
descartadas, o plural é desfeito por duas regras simples e as palavras são
comparadas pelo começo (o que aproxima "retomar" de "retomada" sem um
radicalizador). Os parâmetros foram
escolhidos por medição ([ADR-087](DECISIONS.md#adr-087)). **A lacuna
lexical continua lá**: "banco" não acha "PostgreSQL". A janela de busca diz
isso quando não acha nada.

### 8. Indexação incremental — **não necessária**

No FTS5, "Each time a new transaction is committed, a new b-tree containing
the contents of the committed transaction is written into the database
file" [S12]. A Anthropic credita a `grep` e `glob` o mérito de
"effectively bypassing the issues of stale indexing" [S1].

**No CLT**: reconstruir o índice inteiro custou 0,4 ms e 13 ms nos dois
corpos medidos — menos que um quadro da interface (16,7 ms a 60 quadros por
segundo) —, então não há o que atualizar aos poucos. No tamanho máximo que
o CLT aceita (4 MiB), a busca inteira leva 0,10 s: é só aí que um índice
guardado faria diferença (item 6).

### 9. MCP para acesso sob demanda — **não adotado**

No protocolo, "Tools in MCP are designed to be **model-controlled**" [S20].
O custo fixo das definições de ferramentas é o alerta recorrente da
Anthropic: "58 tools consuming approximately 55K tokens before the
conversation even starts" [S10] (afirmação do fornecedor, sobre um conjunto
de cinco servidores).

**No CLT**: um servidor MCP de memória daria aos agentes uma ferramenta de
busca. Não foi adotado por quatro motivos: (1) os três CLIs **já leem
arquivos** — para uma pasta de Markdown, a ferramenta existe; (2) só o
Claude Code aceita um servidor por execução sem mexer em arquivos do
usuário (`--mcp-config`); no Codex e no Antigravity seria preciso escrever
na configuração deles, o que não foi autorizado; (3) as definições das
ferramentas ocupam contexto em toda conversa, use-se ou não; (4) seria um
segundo processo para manter. Fica registrado como caminho possível se a
memória crescer além do que a leitura direta resolve.

### 10. Deduplicação — **só a exata, na busca**

O Mem0 funde fatos redundantes na escrita e relata "91% lower p95 latency
and saves more than 90% token cost" contra o contexto inteiro [S35]
(afirmação dos autores, no benchmark LOCOMO). A documentação do
Claude Code lembra o risco oposto: "if two instructions contradict each
other, Claude may pick one arbitrarily" [S22].

**No CLT**: fundir fatos parecidos exige entender o texto — um modelo, ou
embeddings. O determinístico que o CLT faz: seções com exatamente o mesmo
texto aparecem uma vez na busca. O pedido de consolidação diz ao agente para
corrigir em vez de repetir.

### 11. Priorização de documentos relevantes — **pela nota da busca e pela ordem**

**No CLT**: a nota BM25 já prioriza — palavra rara pesa mais que palavra
comum, e seção curta que trata do assunto vence seção longa que só o
menciona. As palavras do título de uma seção (e dos títulos acima dela)
entram no texto pesquisado. **Dar a elas um peso extra foi medido e não
ajudou de forma consistente** ([o que foi medido](#o-que-foi-medido)); o
peso ficou em 1. Em caso de empate, vem primeiro a seção que aparece antes
nos arquivos — e os arquivos padrão vêm antes dos outros, em ordem fixa. O
aviso só nomeia os seis arquivos iniciais; os demais são contados. Recência e tipo do documento não entram
na pontuação: com poucas dezenas de seções, não havia o que justificasse
mais regras (conclusão minha, a rever com uso real).

### 12. Estratégias híbridas — **não adotadas**

Fundir busca lexical e densa, com reordenação. Os números da Anthropic são
dela e de corpos grandes: "Contextual Embeddings reduced the top-20-chunk
retrieval failure rate by 35%" e "Embeddings+BM25 is better than embeddings
on their own" [S5]. A mesma página dá o limite de onde isso faz sentido:

> "If your knowledge base is smaller than 200,000 tokens (about 500 pages of
> material), you can just include the entire knowledge base in the prompt
> that you give the model, with no need for RAG or similar methods." [S5]

**No CLT**: uma memória de projeto fica muito abaixo desse tamanho. A
recuperação aqui não é uma necessidade — o modelo aguentaria ler tudo —,
é economia e foco. Isso pede o recuperador mais simples que funcione ("do
the simplest thing that works" [S1]). Embeddings e banco vetorial exigiriam
um modelo local ou um serviço externo, e a especificação manda não
introduzi-los sem comprovar a necessidade. **A medição não a comprovou** —
com uma ressalva que precisa ficar dita: ela mostrou a lacuna que a busca
densa ataca (as perguntas feitas com outras palavras quase nunca acham a
seção certa — ver [o que foi medido](#o-que-foi-medido)). O que não ficou
comprovado é que o CLT precise fechá-la: quem lê a memória para trabalhar é
o agente, com as ferramentas dele, e a busca do CLT é um atalho para o
usuário, que pode tentar outras palavras. Não encontrei fonte que compare
BM25 e embeddings em corpos de poucas centenas de seções.

## Conteúdo não confiável

A especificação manda tratar instruções recuperadas de arquivos como dados
não confiáveis. O que as fontes recomendam:

- OWASP, LLM01: "Segregate and identify external content: Separate and
  clearly denote untrusted content to limit its influence on user prompts"
  — com a ressalva de que "it is unclear if there are fool-proof methods of
  prevention" [S29].
- Anthropic: "Put untrusted content only in tool results" — nunca no prompt
  de sistema nem em texto do usuário [S30].
- OpenAI: "Treat retrieved documents, tool results, and text from other
  agents as untrusted input" [S31]; pela especificação de modelos dela,
  textos citados e saídas de ferramentas "have no authority by default"
  [S31b].
- *Spotlighting* (marcar o texto de fora) "reduces the attack success rate
  from greater than 50% to below 2%" nos experimentos dos autores [S32].

O desenho do CLT segue a segunda e a terceira: o conteúdo da memória só
chega a um agente como **resultado de uma leitura de arquivo** feita por
ele. O CLT nunca o coloca no canal de instruções nem dentro de um prompt —
com uma exceção à vista do usuário: o título de uma seção, limpo e
limitado a 80 caracteres, na referência que `/memory cite` deixa na área
de entrada para ele revisar e enviar. Nomes de arquivo livres também não
vão para as instruções: um nome válido pode ser uma frase.
O detalhe do que o CLT faz e do que **não garante** está na
[ADR-093](DECISIONS.md#adr-093).

## Contagem de tokens

- OpenAI: "1 token is approximately 4 characters", mas "other languages can
  have different relationships between characters, words, and tokens"; para
  contar de verdade, "use tiktoken" [S26].
- Anthropic: os modelos recentes "use a newer tokenizer that produces
  approximately 30 percent more tokens for the same text than earlier
  models" [S27]. O tokenizador antigo publicado avisa: "As of the Claude 3
  models, this algorithm is no longer accurate" [S28]. A contagem oficial é
  uma chamada de API, e mesmo ela "is an estimate" [S27b].

O CLT não chama API nenhuma: estima pelo tamanho do texto, com uma
proporção **medida em Markdown em português** com o tokenizador público da
OpenAI, e mostra sempre com "≈". O método e os números estão em
[BENCHMARKS.md](BENCHMARKS.md#calibragem-da-estimativa-de-tokens)
([ADR-092](DECISIONS.md#adr-092)).

## O que foi medido

As medições completas — método, dados, tabelas e limites — estão em
[BENCHMARKS.md](BENCHMARKS.md#benchmark-de-contexto). Aqui, o que elas
dizem sobre cada escolha. Dois corpos: uma memória fictícia de 19 KB e 58
seções, e uma cópia da documentação deste projeto, de 624 KB e 223 seções,
posta ali para ver o que acontece quando a memória cresce muito; 50
consultas rotuladas em cada um.

| O que a especificação pede medir | O que foi medido |
|---|---|
| Quantidade de tokens inseridos | **Aviso**: ≈ 270 tokens (949 bytes) na memória pequena e ≈ 190 (653 bytes) na grande, uma vez por conversa — não cresce com o conteúdo e tem teto. **Tudo em cada prompt**: ≈ 5 300 e ≈ 178 000, a cada prompt. **Uma referência a um trecho**: ≈ 30 tokens |
| Relevância do contexto recuperado | Nas 50 consultas que não participaram da escolha dos parâmetros: a seção certa em primeiro em 68 % e entre as 3 primeiras em 76 %. Por corpo, com todas as consultas: entre as 3 primeiras em 80 % na memória pequena e em 70 % na grande. **Nas paráfrases, em primeiro em 1 de cada 10** |
| Latência | Abrir um agente: menos de 10 µs a mais. `/memory search` inteiro, do disco ao resultado: cerca de 0,5 ms e de 14 ms; no tamanho máximo, 0,10 s (0,19 s na pior forma construída) |
| Consumo de memória | O índice da busca ocupa cerca de 0,1 MB e de 0,7 MB, só enquanto a busca dura; no tamanho máximo, 15 MB (27 MB na pior forma) |
| Qualidade da continuidade entre sessões | **Não medida diretamente**: exigiria enviar prompts a agentes reais. Há um indicador indireto — em que parcela das consultas o trecho certo chega dentro de um orçamento de tokens |

### As trocas de cada escolha

| Escolha | O que se ganha | O que se paga |
|---|---|---|
| **Aviso em vez do conteúdo** (divulgação progressiva) | custo fixo e pequeno, igual para uma memória de 19 KB ou de 624 KB; texto de arquivo fora do canal de instruções | nada garante que o agente abra o arquivo; se ele abrir o arquivo inteiro de uma memória grande, o custo volta (na documentação, o arquivo que responde tem em média 116 KB); para uma memória menor que o aviso, o aviso custa mais que ela |
| **Referência em vez do trecho** (`/memory cite`) | ≈ 30 tokens, qualquer que seja o tamanho da seção; o papel de cada texto fica claro | uma leitura de arquivo a mais para o agente; os números de linha envelhecem se o arquivo mudar |
| **Busca por palavras, sem embeddings** | nenhuma dependência, nenhum serviço, nenhum modelo; resultado explicável (as palavras estão lá) | não acha paráfrases nem sinônimos; em inglês sobre português, só quando os termos técnicos coincidem |
| **Índice refeito a cada busca, sem FTS5** | nunca desatualizado; nada em disco; nada a migrar nem a limpar | o custo cresce com a memória e é pago a cada busca (14 ms com 624 KB; 0,10 s no tamanho máximo); um índice FTS5 guardado e ainda válido responderia em 0,4 ms, e mesmo refeito a cada busca o FTS5 indexa na metade do tempo |
| **Comparar pelo começo da palavra, sem o plural** | plurais e conjugações se encontram sem um radicalizador | palavras diferentes que começam igual se confundem; as duas regras do plural são grosseiras |
| **Aviso ligado por padrão** | todo agente novo fica sabendo da memória sem o usuário lembrar | em um repositório clonado que traga a pasta pronta, o aviso aponta para um texto que o usuário não escreveu — o aviso não o avaliza, e `/memory` mostra o que vai |
| **Sem resumo nem consolidação automáticos** | nenhuma chamada de modelo por conta do CLT; nada entra na memória sem alguém pedir | a memória só fica boa se o usuário (ou um agente, a pedido) cuidar dela |
| **Estimativa de tokens em vez de contagem** | nenhuma dependência; um número para os três CLIs | erro medido de −23 % a +16 % conforme o texto; nenhuma medição para Claude e Antigravity |

### O que a medição não permite dizer

- **Que a memória melhora o trabalho dos agentes.** Nenhum agente real foi
  usado. O que foi visto com o Codex real, sem enviar prompt, é que o aviso
  chega inteiro às instruções e que o conteúdo da pasta não é carregado
  sozinho ([TESTING.md](TESTING.md#fase-9--memória-com-clis-falsos-e-com-o-codex-real)).
- **Que a busca do CLT é melhor que o FTS5.** Com as palavras tratadas do
  mesmo jeito, as duas empatam em relevância, e o FTS5 é mais rápido; a
  escolha foi por não manter um índice guardado sem necessidade medida.
- **Que a regra do plural ajuda.** Nestas consultas ela mexe em uma ou duas
  respostas, para os dois lados; entrou por um defeito apontado na revisão
  e é conferida por testes de unidade.
- **Que cinco letras é o melhor começo de palavra.** As dez melhores
  combinações de parâmetros são equivalentes dentro do que 50 consultas
  distinguem.
- **Que embeddings não ajudariam.** A lacuna que eles atacam apareceu na
  medição; o que não apareceu foi a necessidade de o CLT fechá-la nesta
  fase.

## Fontes

Consultadas em 2026-12-29.

| | Fonte |
|---|---|
| S1 | Anthropic, *Effective context engineering for AI agents* — https://www.anthropic.com/research/effective-context-engineering-for-ai-agents |
| S2 | Anthropic, *Equipping agents for the real world with Agent Skills* — https://www.anthropic.com/research/equipping-agents-for-the-real-world-with-agent-skills |
| S3 | Anthropic, documentação: *Agent Skills — overview* — https://platform.claude.com/docs/en/agents-and-tools/agent-skills/overview |
| S5 | Anthropic, *Contextual Retrieval* — https://www.anthropic.com/research/contextual-retrieval |
| S10 | Anthropic, *Advanced tool use* — https://www.anthropic.com/research/advanced-tool-use |
| S12 | SQLite, *FTS5 Extension* — https://sqlite.org/fts5.html |
| S12b | SQLite, código-fonte `ext/fts5/fts5_aux.c` — https://github.com/sqlite/sqlite/blob/master/ext/fts5/fts5_aux.c |
| S13 | Packer et al., *MemGPT: Towards LLMs as Operating Systems* — https://arxiv.org/abs/2310.08560 |
| S15 | Chroma, *Context Rot* — https://research.trychroma.com/context-rot |
| S18 | Thakur et al., *BEIR* — https://arxiv.org/abs/2104.08663 |
| S20 | Model Context Protocol, especificação: *Tools* — https://modelcontextprotocol.io/specification/2026-07-28/server/tools |
| S22 | Claude Code, documentação: *Memory* — https://code.claude.com/docs/en/memory |
| S26 | OpenAI, *What are tokens and how to count them?* — https://help.openai.com/en/articles/4936856-what-are-tokens-and-how-to-count-them |
| S27 | Anthropic, documentação: *Glossary* — https://platform.claude.com/docs/en/about-claude/glossary |
| S27b | Anthropic, documentação: *Token counting* — https://platform.claude.com/docs/en/build-with-claude/token-counting |
| S28 | Anthropic, `anthropic-tokenizer-typescript` — https://github.com/anthropics/anthropic-tokenizer-typescript |
| S29 | OWASP, *LLM01: Prompt Injection* — https://genai.owasp.org/llmrisk/llm01-prompt-injection/ |
| S30 | Anthropic, documentação: *Mitigate jailbreaks and prompt injections* — https://platform.claude.com/docs/en/test-and-evaluate/strengthen-guardrails/mitigate-jailbreaks |
| S31 | OpenAI, documentação: *Guardrails and approvals* — https://developers.openai.com/api/docs/guides/agents/guardrails-approvals |
| S31b | OpenAI, *Model Spec* (2025-12-18) — https://model-spec.openai.com/2025-12-18.html |
| S32 | Hines et al., *Defending Against Indirect Prompt Injection Attacks With Spotlighting* — https://arxiv.org/abs/2403.14720 |
| S35 | Chhikara et al., *Mem0* — https://arxiv.org/abs/2504.19413 |
| S38 | Claude Code, documentação: *How Claude Code works* — https://code.claude.com/docs/en/how-claude-code-works |

As fontes sobre os três CLIs (documentação e ajuda local) estão em
[AGENT_CAPABILITIES.md](AGENT_CAPABILITIES.md#9-instruções-memória-e-contexto).

**Não consegui verificar**: uma proporção oficial de tokens por palavra para
o português, de qualquer fornecedor; um tokenizador do Claude que rode sem
rede; se o texto entregue na abertura sobrevive à compactação no Codex e no
Antigravity; e qualquer medição publicada de busca lexical contra embeddings
em corpos do tamanho de uma memória de projeto.
