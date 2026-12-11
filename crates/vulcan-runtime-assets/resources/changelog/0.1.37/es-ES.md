Vulcan Code 0.1.37 actualiza el catálogo de OpenCode Go y corrige problemas al continuar conversaciones ramificadas y al guardar la memoria VMM.

### OpenCode Go

```ui-checklist
ok | Añadir dos modelos al catálogo | Se añaden Muse Ember 1.1 Free y SubQ Savant 1.4 Free con entrada de imágenes y PDF. La disponibilidad depende de OpenCode Go y de los permisos de la cuenta.
ok | Sincronizar el catálogo y los límites | Se retiran Hy3 y Hy4 Preview del catálogo Go y se actualizan límites de entrada o salida de GPT Luna, Hy4, Kimi y MiniMax M3.1 Flash.
```

### Conversaciones

```ui-checklist
ok | Corregir la continuación de conversaciones ramificadas | Las nuevas ramas conservan sus puntos de control de reproducción. Las ramas anteriores que cumplan las condiciones pueden recuperar los puntos faltantes al enviar un mensaje o reanudar.
ok | Completar la compactación tras un retroceso del reloj | Si el reloj del sistema retrocede durante la compactación, el turno de mantenimiento puede cerrarse normalmente.
```

### Memoria VMM

```ui-checklist
ok | Recuperar escrituras grandes de vectores | Las escrituras grandes se dividen en lotes. Tras reiniciar, VMM puede completar una escritura interrumpida con el registro de recuperación. Si el registro del vector sigue igual, se omite la escritura.
ok | Reducir la transferencia de datos durante la recuperación | La biblioteca nativa lee y puntúa los vectores por lotes y devuelve a Core los identificadores y las puntuaciones de los candidatos. Se conservan las puntuaciones exactas y el orden de los resultados.
```
