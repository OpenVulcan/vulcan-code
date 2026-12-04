Vulcan Code 0.1.34 korrigiert das Fortsetzen von Gesprächsrunden im ChatGPT-Tarif und das erneute Lesen von Bildern. Die Nutzungsstatistik enthält jetzt auch Richtpreise für GPT-6.2.

### ChatGPT-Tarif

```ui-checklist
ok | Routing beim Fortsetzen einer Gesprächsrunde beibehalten | Anfragen nach einem Tool-Aufruf und Wiederholungsversuche innerhalb derselben HTTP-Gesprächsrunde behalten ihren Routingstatus auch dann bei, wenn der Stream neu geöffnet wird.
```

### Bilder

```ui-checklist
ok | Prompt-Präfix beim erneuten Lesen unveränderter Bilder beibehalten | Das Bild bleibt an der Stelle, an der es zuerst gelesen wurde. Spätere Lesevorgänge fügen eine Textbestätigung hinzu. Wurde die Datei geändert, wird das neue Bild gesendet.
```

### Nutzungsstatistik

```ui-checklist
ok | Kosten für GPT-6.2 Sol und Astra schätzen | Die Statistik verwendet die neuen Richtpreise, um die Nutzungskosten für beide Modelle zu schätzen.
```
