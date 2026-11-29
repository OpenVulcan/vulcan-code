Vulcan Code 0.1.31 verbessert die Verarbeitung langer Unterhaltungen und Anfragen mit vielen Bildern und aktualisiert die Modellliste von Alibaba Cloud Token Plan.

### Unterhaltungen und Bilder

```ui-checklist
ok | Vollständige gestreamte Antworten speichern | Die vollständige Antwort wird gespeichert, auch wenn Teile der Überlegungen erst nach Beginn der Antwort eintreffen. Sie bleibt beim erneuten Öffnen der Unterhaltung verfügbar.
ok | Die vom Werkzeug gelesene Bildversion behalten | Folgeanfragen und die Kontextkomprimierung können das Bild in der eingelesenen Version weiterverwenden, auch wenn sich die Quelldatei später ändert.
```

### Anbieter und Modelle

```ui-checklist
ok | Anfragegröße beim ChatGPT-Tarif vor dem Senden prüfen | Vor dem Senden prüft die App das endgültige JSON gegen das lokale Limit von 64 MiB. Bei Überschreitung können Sie die Unterhaltung komprimieren oder weniger Bilder anhängen. HTTP 413 löst keine automatischen Wiederholungsversuche mehr aus.
ok | Qwen4 Max in Token Plan verwenden | Der separate Eintrag Qwen4 Max Preview wurde aus der Liste von Alibaba Cloud Token Plan entfernt. Wählen Sie stattdessen Qwen4 Max (`qwen4-max`) in der Unterhaltung aus.
```
