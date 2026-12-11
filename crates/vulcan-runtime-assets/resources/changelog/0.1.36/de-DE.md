Vulcan Code 0.1.36 ergänzt optionalen LAN-Zugriff für den externen MCP-Dienst und verbessert lange Entwürfe, das Fortsetzen von Unterhaltungen und Bildeingaben.

### MCP-Dienst

```ui-checklist
ok | Verbindung aus einem vertrauenswürdigen LAN | Eine diesem Rechner zugewiesene private IP-Adresse aktiviert einen separaten MCP-Endpunkt. Im LAN gelten die konfigurierten Client-Token und Berechtigungen.
```

### Unterhaltungen

```ui-checklist
ok | Lange Entwürfe leichter scrollen | Die Bedienelemente der Eingabe bleiben erreichbar, wenn ein langer Entwurf eine neue Unterhaltung füllt. Scrollen ist auch im freien Bereich unter der Eingabe möglich.
ok | Werkzeugergebnisse beim Fortsetzen zuordnen | Endet eine Teilaufgabe während eines API-Aufrufs, bleiben Assistentenausgabe und Werkzeugergebnisse zusammen. Danach folgt das Ergebnis der Teilaufgabe. Speicherverweise werden an die neue Nachrichtenreihenfolge angepasst.
```

### Bildeingabe

```ui-checklist
ok | Bilder mit MiniMax M4 in OpenDesign verwenden | MiniMax M4 in OpenDesign nimmt jetzt Bilder im Chat an.
ok | Von GPT nicht unterstützte Bildformate lokal verarbeiten | Neue BMP-Anhänge können vor dem Senden konvertiert werden. Bei älteren BMP-Anhängen, die nicht erneut gesendet werden können, bleiben die Dateiinformationen erhalten.
```
