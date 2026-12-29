# Dados do benchmark de contexto

Usados por `cargo bench --bench context` (ver
[docs/BENCHMARKS.md](../../../docs/BENCHMARKS.md#benchmark-de-contexto)).

| Caminho | O que é |
|---|---|
| `memory/` | A memória de um projeto **fictício** (uma API de agendamento de clínicas), escrita como notas de trabalho reais: decisões datadas, convenções, regras de negócio, problemas conhecidos. Não descreve o CLT. |
| `memory-queries.tsv` | 50 perguntas sobre essa memória, cada uma com a seção que a responde. |
| `docs/` | Uma **cópia** da documentação do CLT (`README.md` e `docs/*.md`, menos `MEMORY.md`) como estava em 2026-12-29, no meio da Fase 9. É uma cópia para os números do benchmark não mudarem a cada edição da documentação. **Não é a documentação atual**: não a edite nem a consulte como referência. Depois de copiada, recebeu um único conserto (um link que um erro de edição tinha estragado, no corpo de uma seção); nenhum título mudou. |
| `docs-queries.tsv` | 50 perguntas sobre essa cópia, com a seção que responde a cada uma. |

Formato dos `.tsv`: UTF-8, campos separados por tabulação, a primeira linha é
o cabeçalho `categoria`, `consulta`, `arquivo`, `titulo`. O título é o texto
exato do título da seção, sem as cerquilhas. As categorias, dez consultas de
cada por arquivo:

| Categoria | O que testa |
|---|---|
| `direta` | pergunta com os termos das próprias notas |
| `parafrase` | a mesma necessidade com outras palavras |
| `flexao` | sem acentos, ou com outra flexão (plural, outro tempo verbal) |
| `ingles` | pergunta em inglês sobre nota em português, ou o contrário |
| `curta` | uma ou duas palavras |

**Quem escreveu.** A memória fictícia e as cem perguntas foram escritas por
um agente de IA que **não leu o código da busca** (`src/memory/`), para as
perguntas não serem moldadas ao que a busca acha. Um script conferiu que
cada linha aponta para exatamente uma seção existente, com texto próprio.
Metade das perguntas (as de posição ímpar em cada categoria) serviu para
escolher os parâmetros da busca; a outra metade, só para conferir a escolha.

**Ressalvas, ditas pelo próprio agente que escreveu os dados:**

- Não são perguntas de usuários reais, e os rótulos não foram conferidos
  por uma segunda pessoa.
- Antes de terminar as perguntas sobre a documentação (as da memória
  fictícia já estavam prontas), ele viu os **títulos** de `docs/MEMORY.md` e
  dos ADR-084 a ADR-093 — entre eles, o que diz que a busca adotada é
  lexical (BM25). Não leu o corpo desses textos, e nenhuma pergunta trata da
  memória do CLT.
- Seis das dez perguntas `curta` sobre a documentação procuram um
  identificador raro (`termwiz`, `SGR 5`, `capture-pane`, `winnow`,
  `DECRQM`, `BEGIN IMMEDIATE`): são fáceis para qualquer busca por palavras.
- Na documentação, a procura por outra seção que também respondesse foi
  feita por palavras, não lendo os 620 KB inteiros: pode existir uma seção
  melhor que usa outras palavras.
- Em 29 das 100 perguntas (13 da memória fictícia, 16 da documentação) ele
  mesmo aponta outra seção que também responderia, ao menos em parte. O
  benchmark conta como acerto só a seção rotulada.
- A memória fictícia tem dois parágrafos repetidos, palavra por palavra, em
  seções diferentes; nenhuma pergunta é respondida por eles.
- As perguntas foram escritas antes de a busca tratar o plural, e não
  foram feitas para exercitar essa regra: poucas dependem de um plural
  curto em "-ões" contra o singular ("sessões" e "sessão"). O que a regra
  muda nestes dados está na tabela de escolha dos parâmetros de
  `docs/BENCHMARKS.md` — uma ou duas respostas, para os dois lados; o que a
  confere são testes de unidade. Os 100 % da categoria `flexao` na memória
  fictícia **não** medem a robustez a flexões em geral.

Mudar qualquer arquivo daqui muda os números publicados: refaça o benchmark
e atualize `docs/BENCHMARKS.md`.
