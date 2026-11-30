Vulcan Code 0.1.32 corrige los borradores con capturas al cambiar o reabrir conversaciones y mejora la compactación de historiales cortos, el cambio de modelo y la reparación del navegador.

### Conversaciones y contexto

```ui-checklist
ok | Conserva las capturas en su borrador | Al cambiar o reabrir conversaciones, pegar o eliminar capturas solo afecta al borrador correspondiente. El texto y los demás adjuntos se conservan, y las capturas eliminadas no reaparecen.
ok | Compacta incluso las conversaciones breves | La compactación manual y la primera activación del modo de ahorro funcionan con un solo turno terminado. Se conservan el mensaje pendiente y sus adjuntos.
ok | Cambia de modelo durante una actualización del catálogo | Si se está actualizando el catálogo o consultando la cuota de la cuenta, la aplicación espera a que termine antes de guardar la selección con los datos al día. El borrador se conserva.
```

### Navegador integrado

```ui-checklist
ok | Repara un componente del navegador instalado | Si faltan archivos o están dañados, elige Reparar componente en la página del navegador. La aplicación comprueba el manifiesto firmado de la versión instalada y descarga solo los archivos necesarios.
```
