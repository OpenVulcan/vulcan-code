Vulcan Code 0.1.39 corrige problemas al recibir resultados de los subagentes y reanudar el trabajo tras una interrupción de la conversación principal.

### Colaboración con subagentes

```ui-checklist
ok | Conservar los resultados que llegan tarde | Si falla una solicitud al modelo en la conversación principal, los resultados posteriores se guardan en el turno original. Al reiniciar, se recuperan los resultados guardados sin volver a enviar automáticamente la solicitud fallida.
ok | Menos esperas en conversaciones largas | Cuando varios subagentes responden, se reutilizan los registros de resultados anteriores para evitar cargar todo el historial con cada respuesta.
ok | Detener tareas anidadas | La opción «Detener también los agentes» incluye las tareas que los propios subagentes hayan delegado. Estas siguen detenidas al reanudar la conversación principal.
```

### Reanudación y cola de mensajes

```ui-checklist
ok | Recuperar el botón «Continuar» | Si pulsas «Continuar» y detienes la operación antes de que se envíe la solicitud, el botón vuelve a aparecer en los turnos que se pueden reanudar.
ok | Mantener el orden de los mensajes | Al reanudar, los mensajes prioritarios anteriores preceden a las nuevas instrucciones. Si el turno original no se puede reanudar, el mensaje en cola inicia un nuevo turno y se envía una sola vez.
```
