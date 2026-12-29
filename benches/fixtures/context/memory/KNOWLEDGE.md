# Conhecimento prático

Problemas que já custaram tempo, com a causa e o contorno. Antes de investigar algo estranho,
procure aqui pela mensagem de erro. Entradas escritas por agentes de código são revisadas por
alguém do time antes do merge.

## Subir o ambiente local

```sh
cp .env.exemplo .env
# sobe PostgreSQL e Redis em containers
docker compose up -d banco redis
make migrar && make dev
```

A API responde em `http://localhost:8000`, com a documentação interativa em `/docs`.

## Lembretes duplicados depois de reiniciar o worker

Sintoma: o paciente recebe o mesmo SMS duas ou três vezes. Causa: tarefa agendada com `eta`
além do `visibility_timeout` do Redis (1 hora por padrão) é entregue de novo a outro worker.
Contorno em vigor: `visibility_timeout` de 12 horas e a trava `lembretes.enviado_em`,
conferida antes de cada envio. Visto pela última vez em 2026-01-08, antes da trava.

## Webhook chega antes de a cobrança existir

No log: `cobranca nao encontrada para txid=...`, e o pagamento fica sem reconhecimento. O
gateway às vezes avisa antes de a nossa transação de criação terminar. Contorno: a tarefa
`processar_webhook` tenta de novo em 5, 15 e 60 segundos antes de desistir. Foram 14 casos em
abril de 2026 e nenhum depois do contorno.

## Tela de disponibilidade lenta

A busca de horários livres passava de 2 segundos nas unidades grandes. Faltava o índice
`idx_consultas_profissional_inicio`; com ele caiu para perto de 40 ms. Para investigar de novo:
`EXPLAIN (ANALYZE, BUFFERS)` na consulta que o log marca com `lenta=true` (acima de 500 ms).

## SMS não chega em Manaus

Celulares do DDD 92 importados do ERP vinham sem o nono dígito; o provedor respondia `202` e
descartava a mensagem em silêncio. A importação agora normaliza para E.164 (`+5592...`) e
rejeita celular com menos de 11 dígitos. Para conferir um envio: painel do provedor, aba
"Entregas".

## Redis cheio em homologação

Erro: `OOM command not allowed when used memory > 'maxmemory'`. O Redis de homologação tem só
256 MB e enche quando um teste de carga deixa tarefas na fila. Contorno:
`make purgar-filas-hml`, que esvazia as três filas. Em produção são 4 GB, política
`noeviction` e alerta em 70%.

## Backup e restauração em homologação

`pg_dump` diário, guardado por 7 dias. Qualquer pessoa do time pode restaurar:

```sh
make restaurar-hml DATA=2026-05-18
```

O banco de homologação é recriado toda madrugada, às 03h00, a partir de um dump anonimizado da
produção. Qualquer dado criado lá some no dia seguinte.

## Backup e restauração em produção

Backup contínuo (arquivamento de WAL), com recuperação para qualquer instante dos últimos
14 dias, mais um dump completo por semana, guardado por 1 ano. Restaurar exige duas pessoas e
um chamado aberto. O ensaio é trimestral; o último levou 38 minutos. O passo a passo está em
`docs/runbooks/restauracao-prod.md`.

## Reprocessar um pagamento

Quando o paciente pagou e a consulta continua `aguardando_pagamento`:

```sh
python -m app.pagamentos.reprocessar --consulta <id_publico>
```

O comando busca a situação da cobrança no gateway e reaplica o evento. Pode rodar mais de uma
vez sem efeito colateral.
