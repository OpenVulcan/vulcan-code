Vulcan Code 0.1.36 añade acceso opcional por LAN al servicio MCP externo y mejora la edición de borradores largos, la continuación de conversaciones y la entrada de imágenes.

### Servicio MCP

```ui-checklist
ok | Conectar desde una LAN de confianza | Configura una IP privada asignada a este equipo para habilitar un punto de conexión MCP independiente. El acceso por LAN aplica los tokens y permisos de cliente configurados.
```

### Conversaciones

```ui-checklist
ok | Desplazarse por borradores largos | Los controles de escritura siguen accesibles cuando un borrador largo llena una conversación nueva. También puedes desplazarte sobre el espacio vacío debajo del editor.
ok | Mantener juntos los resultados de herramientas al continuar | Si una subtarea termina durante una llamada API, se conserva junta la respuesta del asistente con sus resultados de herramientas y después se añade el resultado de la subtarea. Las referencias de memoria se ajustan al nuevo orden de los mensajes.
```

### Entrada de imágenes

```ui-checklist
ok | Usar imágenes con MiniMax M4 en OpenDesign | MiniMax M4 en OpenDesign ya acepta imágenes en el chat.
ok | Procesar localmente los formatos que GPT no admite | Los nuevos archivos BMP pueden convertirse antes del envío. Los BMP antiguos que no pueden volver a enviarse conservan la información del adjunto.
```
