# Resumo das entregas

O que já está em produção, do mais antigo para o mais novo. Uma seção curta por entrega;
o detalhe fica no PR e no arquivo de decisões.

## Marcação pelo site

Junho de 2025. O paciente escolhe unidade, especialidade, profissional e horário e confirma
com um código de 6 dígitos recebido por SMS. Sem login e sem senha. Começou em 3 unidades
piloto e foi aberta para as 12 em agosto. PRs #41 a #87.

## Lembrete de 24 horas

SMS enviado na véspera, entre 9h e 20h no fuso da unidade, com link para confirmar ou cancelar.
Quem confirma passa a `confirmada`; quem não responde continua `agendada`. As faltas caíram de
14% para 9% no primeiro trimestre. Tarefa `enviar_lembrete_vespera`.

## Lembrete de 2 horas

Segundo SMS, só para quem **não** confirmou o da véspera. Vai sem link de cancelamento: a essa
altura o sinal já não é devolvido. Não sai para consulta antes das 8h, para não acordar
ninguém. Tarefa `enviar_lembrete_do_dia`, atrás da flag `lembrete_2h`.

## Remarcação pelo link

O link do SMS abre uma página sem login, válida até 12 horas antes da consulta, com os próximos
horários do mesmo profissional. Remarcar mantém o sinal já pago. Limite de 2 remarcações por
consulta; a terceira pede contato com a recepção. Entregue em setembro de 2025.

## Lista de espera

Quando um horário vaga, os 3 primeiros da fila daquele profissional recebem SMS ao mesmo tempo
e quem clicar primeiro leva. A oferta vale 20 minutos; sem resposta, passa para os 3 seguintes.
Entre 21h e 8h nenhuma oferta é enviada: o horário espera a manhã. Entregue em novembro de
2025 (PR #164).

## Estorno automático do sinal

Cancelamento pela clínica dispara a devolução do Pix sem ninguém da recepção pedir. Tarefa
`estornar_sinal`, na fila `pagamentos`. Se o gateway recusar, abre um alerta para o financeiro
e tenta de novo a cada 6 horas, por 3 dias. Em produção desde março de 2026.

## Em andamento

- AG-498: confirmação de presença por totem na unidade. Em homologação desde 2026-05-12.
- AG-503: trocar a carga noturna do ERP por eventos. Parado, esperando o time do ERP.
- AG-511: segundo provedor de SMS, como reserva do Recadinho.
- AG-517: relatório de ocupação por sala, e não só por profissional. Em revisão.
