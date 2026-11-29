Vulcan Code 0.1.31 macht den Sparmodus im Eingabefeld zugänglich und verbessert die Speicherung gestreamter Antworten, Fehlermeldungen und Anfragen mit vielen Bildern.

### Unterhaltungen und Bilder

```ui-checklist
ok | Nutzungsmodus im Eingabefeld wechseln | In der Symbolleiste einer normalen Unterhaltung oder eines neuen Entwurfs stehen der Standardmodus und der experimentelle Sparmodus zur Auswahl. Das Verlaufsfenster lässt sich in den Grundeinstellungen unter Gesprächslänge und Komprimierung anpassen.
ok | Vollständige gestreamte Antworten speichern | Die vollständige Antwort wird gespeichert, auch wenn Teile der Überlegungen erst nach Beginn der Antwort eintreffen. Sie bleibt beim erneuten Öffnen der Unterhaltung verfügbar.
ok | Die vom Werkzeug gelesene Bildversion behalten | Folgeanfragen und die Kontextkomprimierung können das Bild in der eingelesenen Version weiterverwenden, auch wenn sich die Quelldatei später ändert.
ok | Genauerer Sendestatus bei Fehlern | Die Fehlerdetails zeigen anhand der Transportdaten, ob eine fehlgeschlagene Anfrage gesendet wurde. Ohne Bestätigung wird der Status als unbekannt angezeigt.
```

### Anbieter und Modelle

```ui-checklist
ok | Streaming-Antworten des Codex-Abos korrigiert | Bei einer HTTP-200-Antwort ohne `Content-Type` kann ein Codex-Ereignisstrom gelesen werden, wenn er die bisherigen Prüfungen besteht.
ok | Inline-Medien zählen zum Upload-Limit | Geprüfte Inline-Uploads werden dem Medienlimit zugerechnet. Ihr Inhalt führt nicht mehr dazu, dass eine gültige JSON-Vorlage das Größenlimit überschreitet.
ok | Anfragegröße beim ChatGPT-Tarif vor dem Senden prüfen | Vor dem Senden prüft die App das endgültige JSON gegen das lokale Limit von 64 MiB. Bei Überschreitung können Sie die Unterhaltung komprimieren oder weniger Bilder anhängen. HTTP 413 löst keine automatischen Wiederholungsversuche mehr aus.
ok | Qwen4 Max in Token Plan verwenden | Der separate Eintrag Qwen4 Max Preview wurde aus der Liste von Alibaba Cloud Token Plan entfernt. Wählen Sie stattdessen Qwen4 Max (`qwen4-max`) in der Unterhaltung aus.
```
