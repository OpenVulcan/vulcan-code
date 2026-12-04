Vulcan Code 0.1.34 corrige la continuación de turnos del plan de ChatGPT y la relectura de imágenes, y añade precios de referencia de GPT-6.2 a las estadísticas de uso.

### Plan de ChatGPT

```ui-checklist
ok | Mantener el enrutamiento al continuar un turno | Las solicitudes tras ejecutar herramientas y los reintentos del mismo turno HTTP conservan su estado de enrutamiento, incluso si se vuelve a abrir el flujo.
```

### Imágenes

```ui-checklist
ok | Conservar el prefijo del prompt al releer una imagen sin cambios | La imagen permanece en el lugar de la primera lectura. Las lecturas posteriores añaden una confirmación de texto, y si el archivo cambia se envía la nueva imagen.
```

### Estadísticas de uso

```ui-checklist
ok | Estimar el coste de GPT-6.2 Sol y Astra | El panel de estadísticas utiliza los nuevos precios de referencia para estimar el coste de uso.
```
