Vulcan Code 0.1.37 aktualisiert den Katalog von OpenCode Go und behebt Fehler beim Fortsetzen verzweigter Unterhaltungen und beim Speichern des VMM-Gedächtnisses.

### OpenCode Go

```ui-checklist
ok | Zwei Modelle zum Katalog hinzufügen | Muse Ember 1.1 Free und SubQ Savant 1.4 Free unterstützen Bild- und PDF-Eingaben. Die Verfügbarkeit hängt von OpenCode Go und den Kontoberechtigungen ab.
ok | Katalog und Modellgrenzen synchronisieren | Hy3 und Hy4 Preview wurden aus dem Go-Katalog entfernt. Die Eingabe- oder Ausgabegrenzen für GPT Luna, Hy4, Kimi und MiniMax M3.1 Flash wurden aktualisiert.
```

### Unterhaltungen

```ui-checklist
ok | Verzweigte Unterhaltungen fortsetzen | Neue Zweige behalten ihre Wiedergabeprüfpunkte. Geeignete ältere Zweige können fehlende Prüfpunkte beim Senden einer Nachricht oder beim Fortsetzen wiederherstellen.
ok | Kontextkomprimierung nach einer Zeitkorrektur abschließen | Wird die Systemuhr während der Komprimierung zurückgestellt, kann der Wartungsvorgang trotzdem abgeschlossen werden.
```

### VMM-Gedächtnis

```ui-checklist
ok | Große Vektorschreibvorgänge wiederherstellen | Große Schreibvorgänge werden in Batches aufgeteilt. Nach einem Neustart kann VMM einen unterbrochenen Schreibvorgang mithilfe des Wiederherstellungsprotokolls abschließen. Unveränderte Vektordatensätze werden übersprungen.
ok | Weniger Datenübertragung beim Abruf | Die native Bibliothek liest und bewertet Vektoren in Batches und gibt Kandidaten-IDs und Bewertungen an Core zurück. Exakte Bewertungen und Ergebnisreihenfolge bleiben erhalten.
```
