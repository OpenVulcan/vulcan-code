O Vulcan Code 0.1.39 corrige problemas ao receber resultados dos subagentes e retomar o trabalho após uma interrupção na conversa principal.

### Colaboração com subagentes

```ui-checklist
ok | Preservar resultados que chegam depois | Se uma solicitação ao modelo falhar na conversa principal, os resultados recebidos depois continuam vinculados ao turno original. Ao reiniciar, o aplicativo recupera os resultados salvos sem reenviar automaticamente a solicitação que falhou.
ok | Menos espera em conversas longas | Quando vários subagentes retornam resultados, a conversa reutiliza os registros já lidos para evitar recarregar todo o histórico a cada resposta.
ok | Parar tarefas aninhadas | A opção “Parar também os agentes” inclui tarefas delegadas pelos próprios subagentes. Elas permanecem paradas quando você retoma a conversa principal.
```

### Retomada e fila de mensagens

```ui-checklist
ok | Restaurar o botão “Continuar” | Se você clicar em “Continuar” e interromper a operação antes do envio da solicitação, o botão reaparecerá nos turnos que podem ser retomados.
ok | Manter a ordem das mensagens | Ao retomar, as mensagens prioritárias anteriores vêm antes das novas instruções. Se não for possível retomar o turno original, a mensagem na fila inicia outro turno e é enviada apenas uma vez.
```
