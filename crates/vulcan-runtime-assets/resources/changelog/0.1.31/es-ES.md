Vulcan Code 0.1.31 lleva el modo de ahorro al cuadro de mensaje y mejora el guardado de respuestas, los avisos de error y las solicitudes con muchas imágenes.

### Conversaciones e imágenes

```ui-checklist
ok | Cambia el modo de uso desde el cuadro de mensaje | Elige el modo normal o el modo de ahorro experimental en la barra de una conversación normal o un borrador nuevo. La ventana de historial se configura en Ajustes básicos → Longitud y compactación de la conversación.
ok | Guarda la respuesta completa | La respuesta se guarda aunque parte del razonamiento llegue después de que aparezca el texto. Sigue disponible al volver a abrir la conversación.
ok | Conserva la versión de la imagen que leyó la herramienta | Las solicitudes posteriores y la compactación del contexto pueden reutilizar la imagen tal como se leyó, aunque el archivo original cambie más adelante.
ok | Estado de envío más preciso | Los detalles del error usan los registros de transporte para indicar si la solicitud fallida se envió. Si no se puede confirmar, el estado aparece como desconocido.
```

### Proveedores y modelos

```ui-checklist
ok | Corrige los flujos de la suscripción a Codex | Cuando una respuesta HTTP 200 carece de `Content-Type`, se puede leer un flujo de eventos de Codex que supere la validación habitual.
ok | Aplica el límite de carga a los archivos en línea | Los archivos en línea ya validados cuentan para el límite de medios. Su contenido ya no hace que una plantilla JSON válida supere el límite de tamaño.
ok | Comprueba el tamaño de las solicitudes del plan de ChatGPT | Antes de enviar, la aplicación comprueba que el JSON final no supere el límite local de 64 MiB. Si lo supera, compacta la conversación o incluye menos imágenes. Las respuestas HTTP 413 ya no provocan reintentos automáticos.
ok | Usa Qwen4 Max en Token Plan | La entrada independiente de Qwen4 Max Preview se ha eliminado de la lista de Alibaba Cloud Token Plan. Si usabas Preview, elige Qwen4 Max (`qwen4-max`) en la conversación.
```
