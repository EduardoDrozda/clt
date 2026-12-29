# Arquitetura

Monólito modular em Python 3.12 com FastAPI, mais workers Celery para tudo que não precisa
responder na hora. O PostgreSQL 16 é a única fonte de verdade; o Redis serve de broker e de
cache e pode ser apagado sem perda de dados de negócio.

## Banco de dados

Tabelas principais: `pacientes`, `profissionais`, `unidades`, `consultas`, `bloqueios_agenda`,
`lista_espera`, `cobrancas`, `lembretes` e `outbox_eventos`. A chave primária interna é
`bigint`; para fora da API só sai o identificador público. Pool de 20 conexões por instância
da API (`AGENDA_DB_POOL=20`) e de 5 por worker. Leitura pesada de relatório vai para a
réplica (`AGENDA_DB_REPLICA_URL`), nunca para o primário.

## Consultas sobrepostas

Quem impede duas consultas no mesmo horário é o banco, não a aplicação: a restrição de exclusão
`consultas_sem_sobreposicao` (índice GiST sobre `profissional_id` e o intervalo `tstzrange`).
A violação chega como SQLSTATE `23P01` e a API responde `409` com o código
`ERR_HORARIO_INDISPONIVEL`. Consulta cancelada fica fora da restrição.

## Fila de tarefas

Celery com Redis como broker. Três filas: `lembretes`, `pagamentos` e `padrao`. Cada fila tem
o próprio processo, para um pico de lembretes não atrasar a confirmação de um pagamento.
Toda tarefa é idempotente e recebe só identificadores, nunca o objeto inteiro.
Hoje são 4 processos para `lembretes` e 2 para cada uma das outras.

## Outbox de eventos

Toda mudança de estado de uma consulta grava uma linha em `outbox_eventos` na mesma transação.
Um publicador lê a tabela a cada 5 segundos, enfileira as tarefas e só então preenche
`publicado_em`. Assim nenhum SMS sai para uma consulta cuja transação foi desfeita.

## Integração com o provedor de SMS

Provedor: Recadinho (HTTP). Timeout de 4 segundos por chamada (`SMS_TIMEOUT_MS=4000`) e até
3 tentativas, com espera exponencial de 2, 8 e 32 segundos. Depois da terceira falha o
lembrete fica com status `falhou` e aparece no painel da recepção. O remetente é o número
curto 27722.

## Integração com o gateway de pagamento

Gateway: Lumipag (HTTP). Timeout de 10 segundos (`PAGAMENTO_TIMEOUT_MS=10000`) e **nenhuma**
tentativa automática ao criar a cobrança: o paciente vê o erro e tenta de novo. Toda criação
leva o cabeçalho `Idempotency-Key` com o identificador da consulta, para nunca gerar dois Pix.

## Webhook de pagamento

O gateway avisa o pagamento em `POST /webhooks/lumipag`. A assinatura vem no cabeçalho
`X-Lumipag-Assinatura` (HMAC-SHA256 do corpo); requisição sem assinatura válida recebe `401`.
O endpoint só grava o evento e responde `200`: o processamento acontece na fila `pagamentos`.
Sem o `200`, o gateway reenvia por até 24 horas.

## Cache de disponibilidade

A grade livre de cada profissional fica no Redis, na chave `disp:{profissional_id}:{data}`,
por 60 segundos. Qualquer escrita em `consultas` ou em `bloqueios_agenda` apaga as chaves do
dia afetado. O cache nunca decide uma marcação: quem decide é o banco.

## Fuso horário

Todo horário é gravado em UTC, em colunas `timestamptz`, e convertido para o fuso da unidade só
na borda da API. Nunca gravar nem comparar horário local.

As unidades de São Paulo usam `America/Sao_Paulo`; as de Manaus, `America/Manaus` (uma hora a
menos). O fuso de cada uma está em `unidades.fuso`.

## Autenticação

- Aplicativo do paciente: token de acesso (JWT) de 15 minutos e refresh token de 7 dias.
- Painel da recepção: igual, com o papel (`recepcao` ou `gestor`) dentro do token.
- Integrações, como o ERP: chave por unidade no cabeçalho `X-Chave-Unidade`.
- A chave que assina os tokens é trocada a cada 90 dias, sem derrubar quem está logado.
