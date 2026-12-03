Vulcan Code 0.1.33 permite instalar o reinstalar el navegador integrado desde la aplicación, incorpora Step 5 y mejora el registro de uso, y corrige los límites de entrada de algunos modelos Qwen.

### Navegador integrado

```ui-checklist
ok | Instala o reinstala el navegador en la aplicación | En la página del navegador puedes añadir el componente a la versión en ejecución o reinstalarlo. Los archivos se aplican después de verificarlos con el manifiesto firmado.
ok | Conserva el navegador al actualizar | Después de añadirlo, las futuras actualizaciones conservan el navegador seleccionado. Si ya se había preparado una actualización, se comprueba de nuevo con los componentes actuales.
```

### Modelos y uso

```ui-checklist
ok | Usa la versión estable de Step 5 | Step 5 ya está en la API estándar y Step Plan de StepFun, tanto en China como en las rutas internacionales. El uso en streaming de Step Plan recoge también el último informe separado que llega al finalizar la respuesta.
ok | Corrige los límites de entrada de Qwen | El presupuesto de entrada de los modelos Qwen afectados pasa a 983.616 tokens, el límite con el razonamiento activado.
```
