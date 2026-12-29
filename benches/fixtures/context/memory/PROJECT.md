# Sabiá Agenda

API de agendamento de consultas da rede de clínicas de fisioterapia Sabiá: 12 unidades, em
São Paulo e em Manaus. Atende o site de marcação, o aplicativo do paciente e o painel da
recepção. Repositório `sabia-agenda`; o painel web mora em outro repositório, `sabia-painel`.

## Escopo atual

- Dentro: marcar, remarcar e cancelar consultas, lista de espera, lembretes por SMS, sinal de
  reserva por Pix e relatório de ocupação.
- Fora: prontuário, faturamento de convênio e folha dos profissionais. Isso é do ERP da rede,
  com o qual só trocamos o cadastro de pacientes, uma vez por noite.

## Glossário

- **Encaixe**: consulta marcada pela recepção fora da grade normal do profissional.
- **Bloqueio**: período em que o profissional não atende (férias, curso, feriado local).
- **Sinal**: valor pago na reserva e abatido do preço da consulta.
- **Falta**: o paciente não apareceu e não cancelou. No painel aparece como "no-show".
- **Retorno**: consulta de quem já foi atendido pelo menos uma vez na rede.

## Regras de agendamento

- Consulta padrão de 40 minutos; avaliação inicial de 60.
- O paciente marca com no mínimo 2 horas de antecedência e no máximo 60 dias à frente.
- Cada paciente pode ter até 2 consultas futuras em aberto por especialidade.
- Encaixe ignora a antecedência mínima, mas nunca sobrepõe outra consulta.
- Sábado a agenda fecha às 13h; domingo e feriado nacional não têm grade.

## Cancelamento pelo paciente

Sem custo até 12 horas antes do horário marcado; depois disso o sinal fica retido. É feito
pelo aplicativo ou pelo link do SMS e libera o horário na hora para a lista de espera.
Cancelar três vezes no mesmo mês não bloqueia ninguém, só gera um alerta para a recepção.

## Cancelamento pela clínica

Pode acontecer a qualquer momento (profissional doente, sala interditada). O sinal é devolvido
inteiro em até 5 dias úteis e o paciente recebe um SMS com link para remarcar com prioridade.
A recepção é obrigada a informar o motivo, gravado em `consultas.motivo_cancelamento`.

## Sinal de reserva

A primeira consulta de cada paciente exige sinal de R$ 30,00 por Pix. A cobrança expira em
15 minutos: sem pagamento a reserva cai e o horário volta para a grade. Paciente de convênio
e consulta de retorno não pagam sinal.

## Faltas e restrição de marcação

Três faltas em 90 dias põem o paciente em restrição por 30 dias: nesse período ele só marca
no balcão da unidade, não pelo site nem pelo aplicativo. A contagem zera depois de uma
consulta comparecida. A data fica em `pacientes.restrito_ate`. A gestão da unidade pode levantar a
restrição antes do prazo, com justificativa.

## Ambientes

- Local: `http://localhost:8000`, com banco e Redis em containers.
- Homologação (hml): `https://agenda.hml.sabia.example`, integrações em modo de teste.
- Produção: `https://agenda.sabia.example`.

O banco de homologação é recriado toda madrugada, às 03h00, a partir de um dump anonimizado da
produção. Qualquer dado criado lá some no dia seguinte.
