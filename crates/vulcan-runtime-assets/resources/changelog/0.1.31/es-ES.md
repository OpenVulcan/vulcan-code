Vulcan Code 0.1.31 mejora el manejo de las conversaciones largas y las solicitudes con muchas imágenes, y actualiza la lista de modelos de Alibaba Cloud Token Plan.

### Conversaciones e imágenes

```ui-checklist
ok | Guarda la respuesta completa | La respuesta se guarda aunque parte del razonamiento llegue después de que aparezca el texto. Sigue disponible al volver a abrir la conversación.
ok | Conserva la versión de la imagen que leyó la herramienta | Las solicitudes posteriores y la compactación del contexto pueden reutilizar la imagen tal como se leyó, aunque el archivo original cambie más adelante.
```

### Proveedores y modelos

```ui-checklist
ok | Comprueba el tamaño de las solicitudes del plan de ChatGPT | Antes de enviar, la aplicación comprueba que el JSON final no supere el límite local de 64 MiB. Si lo supera, compacta la conversación o incluye menos imágenes. Las respuestas HTTP 413 ya no provocan reintentos automáticos.
ok | Usa Qwen4 Max en Token Plan | La entrada independiente de Qwen4 Max Preview se ha eliminado de la lista de Alibaba Cloud Token Plan. Si usabas Preview, elige Qwen4 Max (`qwen4-max`) en la conversación.
```
