# Convenções

Valem para pessoas e para agentes de código. Se uma regra daqui atrapalhar, abra um PR mudando
a regra em vez de ignorá-la.

## Branches e commits

Branch sempre a partir de `main`: `feat/...`, `fix/...` ou `chore/...`, com o número do cartão,
como em `fix/AG-412-lembrete-duplicado`. Mensagem de commit no imperativo, em português, com
até 72 caracteres na primeira linha. Ninguém faz commit direto em `main`.
Exemplo: `corrige arredondamento do relatório de ocupação`.

## Criar uma migração

Alembic, uma migração por PR. Migração já aplicada em produção nunca é editada.

```sh
alembic revision --autogenerate -m "adiciona restrito_ate em pacientes"
alembic upgrade head
```

Coluna nova nasce aceitando `NULL`; o `NOT NULL` vem em outra migração, depois do preenchimento.

## Reverter uma migração

No ambiente local e em homologação: `alembic downgrade -1`. Em produção **não se reverte**:
escreve-se uma migração nova que desfaz a anterior, porque o `downgrade` pode apagar dados
gravados depois do deploy. Mesmo assim toda migração precisa ter o `downgrade()` escrito.

## Testes

`pytest` com PostgreSQL de verdade em container; nada de SQLite nem de mock do banco. Cada
teste roda dentro de uma transação desfeita no final. Os dados saem das fábricas de
`tests/fabricas.py`. Cobertura mínima de 85% em `app/agenda/` e em `app/pagamentos/`, cobrada
no CI. Tudo: `make test`. Um arquivo só: `pytest tests/agenda/test_sobreposicao.py -x`.

## Erros da API

Todo erro sai no mesmo formato: `{"codigo": "ERR_...", "mensagem": "...", "detalhes": {}}`.
O `codigo` é estável e é por ele que o aplicativo decide o que mostrar; a `mensagem` pode
mudar a qualquer momento. Código novo entra em `app/erros.py` e na documentação do painel no
mesmo PR.

## Logs

JSON, uma linha por evento, sempre com `request_id` e, quando existir, `consulta_id`. CPF,
telefone e e-mail nunca vão para o log: use `mascarar()`, de `app/comum/privacidade.py`.
Nível `INFO` em produção; `DEBUG` só por unidade, com a flag `log_detalhado`.

## Variáveis de ambiente

Toda configuração entra por variável com o prefixo `AGENDA_` (exceções antigas:
`SMS_TIMEOUT_MS` e `PAGAMENTO_TIMEOUT_MS`) e é declarada em `app/config.py`. Variável nova
precisa de valor em `.env.exemplo`. Segredo fica no cofre do cluster, nunca no repositório.

## Deploy em homologação

Automático a cada merge em `main`: o CI monta a imagem, aplica as migrações e reinicia a API e
os workers. Não precisa de aprovação nem de janela. Para forçar à mão:

```sh
make deploy-hml
```

## Deploy em produção

Só por tag e só na janela de terça e quinta, das 10h às 16h, com aprovação de quem está de
plantão.

```sh
git tag v2026.05.19-1 && git push origin v2026.05.19-1
make deploy-prod TAG=v2026.05.19-1
```

Rollback: `make rollback-prod` volta para a imagem anterior em cerca de 2 minutos.

## Datas e horas no código

Todo horário é gravado em UTC, em colunas `timestamptz`, e convertido para o fuso da unidade só
na borda da API. Nunca gravar nem comparar horário local.

Use `agora_utc()`, de `app/comum/tempo.py`. `datetime.now()` sem fuso é barrado pelo lint
(regra `DTZ005`).
