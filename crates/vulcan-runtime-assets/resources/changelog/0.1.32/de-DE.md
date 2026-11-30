Vulcan Code 0.1.32 korrigiert Entwürfe mit Screenshots beim Wechseln oder erneuten Öffnen von Unterhaltungen und verbessert die Komprimierung kurzer Verläufe, den Modellwechsel und die Browserreparatur.

### Unterhaltungen und Kontext

```ui-checklist
ok | Screenshots dem richtigen Entwurf zuordnen | Beim Wechseln oder erneuten Öffnen von Unterhaltungen wirkt sich das Einfügen oder Entfernen von Screenshots nur auf den betreffenden Entwurf aus. Text und andere Anhänge bleiben erhalten. Entfernte Screenshots erscheinen nicht erneut.
ok | Auch kurze Unterhaltungen komprimieren | Die manuelle Komprimierung und das erstmalige Aktivieren des Sparmodus funktionieren bereits mit einer abgeschlossenen Gesprächsrunde. Die ausstehende Nachricht und ihre Anhänge bleiben erhalten.
ok | Modellwechsel bei laufender Katalogaktualisierung | Wenn der Katalog oder das Kontingent des Kontos aktualisiert wird, wartet die App auf den Abschluss und speichert Ihre Auswahl anhand der aktuellen Informationen. Ihr Entwurf bleibt erhalten.
```

### Integrierter Browser

```ui-checklist
ok | Installierte Browserkomponente reparieren | Wenn Dateien der installierten Browserkomponente fehlen oder beschädigt sind, wählen Sie auf der Browserseite Komponente reparieren. Die App prüft das signierte Manifest der installierten Version und lädt nur die erforderlichen Dateien herunter.
```
