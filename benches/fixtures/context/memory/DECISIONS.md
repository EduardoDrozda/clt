# Decisões

Uma entrada por decisão, com a data, o motivo e o que foi descartado. Decisão revista não é
apagada: ganha uma nota com a data da revisão. As mais novas ficam no fim do arquivo.

## 2025-04-02 — Conflito de horário resolvido por restrição no banco

A primeira versão travava a grade do profissional com `SELECT ... FOR UPDATE` e mesmo assim
deixou passar duas consultas iguais no teste de carga com 50 marcações simultâneas. Trocamos
por uma restrição de exclusão. Motivo: a regra passa a valer para qualquer caminho de escrita,
inclusive script avulso e importação. O detalhe da restrição está em ARCHITECTURE.md.

## 2025-05-20 — Celery com Redis em vez de RabbitMQ

O time já operava Redis por causa do cache; um broker a mais seria mais um serviço para
monitorar de madrugada. Aceitamos o risco de perder tarefas em uma queda do Redis porque o
outbox reenfileira tudo o que não foi marcado como publicado. Descartada também a fila em
tabela do próprio PostgreSQL, pelo volume: cerca de 9 mil lembretes por dia.

## 2025-06-17 — Lembrete por SMS, não por e-mail

Na pesquisa feita nas unidades, 71% dos pacientes acima de 60 anos não leem e-mail no celular.
O SMS custa R$ 0,08 por mensagem e chega sem internet. E-mail ficou só para o comprovante do
sinal. Mensagem por aplicativo de conversa foi adiada: exige aprovar cada modelo de texto.

## 2025-08-05 — Sinal obrigatório só na primeira consulta

A taxa de falta na primeira consulta era de 23%, contra 6% nos retornos. Cobrar de todos
derrubava a conversão do site; cobrar só de quem nunca veio atacou o problema onde ele estava.
Revisão em 2026-02-10: a falta em primeira consulta caiu para 9%. Mantido.

## 2025-10-14 — Paciente não é apagado, é anonimizado

Um pedido de exclusão (LGPD) troca nome, CPF, telefone e e-mail por valores vazios e preenche
`pacientes.anonimizado_em`. As consultas ficam, porque a ocupação e o financeiro dependem
delas. Apagar a linha quebraria as chaves estrangeiras de `consultas` e de `cobrancas`.

## 2026-01-13 — Paginação por cursor nas listagens

O `OFFSET` ficou lento na listagem de consultas das unidades maiores (mais de 400 mil linhas)
e pulava itens quando entrava consulta nova no meio. As listagens passaram a receber
`depois_de` (cursor opaco) e `limite` (máximo de 100). O painel foi adaptado na mesma semana.

## 2026-02-24 — Feature flags em tabela própria

Tabela `flags` (nome, ligada, unidades), lida com cache de 30 segundos. Um serviço externo era
caro para o pouco que usamos (hoje são 6 flags) e seria mais uma dependência no caminho da
marcação. Flag ligada para todas as unidades há mais de 90 dias vira código fixo e é removida.

## 2026-04-07 — Identificadores públicos em ULID

O `id` sequencial aparecia na URL do link de remarcação e deixava adivinhar a consulta do
vizinho. Consulta, paciente e cobrança ganharam `id_publico` (ULID, 26 caracteres), o único
identificador que sai pela API. É ordenável por tempo, ao contrário do UUID v4.
Nota de 2026-04-21: os links já enviados com o `id` antigo valem até 2026-07-01.
