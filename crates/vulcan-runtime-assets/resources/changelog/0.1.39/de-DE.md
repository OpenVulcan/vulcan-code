Vulcan Code 0.1.39 behebt Probleme beim Empfang von Ergebnissen der Subagenten und beim Fortsetzen einer unterbrochenen Hauptunterhaltung.

### Zusammenarbeit mit Subagenten

```ui-checklist
ok | Späte Ergebnisse der ursprünglichen Runde zuordnen | Schlägt eine Modellanfrage in der Hauptunterhaltung fehl, bleiben später eintreffende Ergebnisse der ursprünglichen Runde zugeordnet. Nach einem Neustart werden gespeicherte Ergebnisse wiederhergestellt, ohne die fehlgeschlagene Anfrage automatisch zu wiederholen.
ok | Weniger Wartezeit in langen Unterhaltungen | Wenn mehrere Subagenten Ergebnisse liefern, werden bereits gelesene Einträge wiederverwendet. So muss der vollständige Verlauf seltener geladen werden.
ok | Verschachtelte Aufgaben stoppen | „Agenten ebenfalls stoppen“ beendet auch Aufgaben, die Subagenten weitergegeben haben. Sie bleiben gestoppt, wenn du die Hauptunterhaltung fortsetzt.
```

### Fortsetzen und Nachrichtenwarteschlange

```ui-checklist
ok | „Fortsetzen“ wieder anzeigen | Wenn du nach einem Klick auf „Fortsetzen“ den Vorgang vor dem Senden der Anfrage stoppst, erscheint die Schaltfläche für fortsetzbare Runden erneut.
ok | Nachrichtenreihenfolge beibehalten | Beim Fortsetzen kommen frühere Prioritätsnachrichten vor neu hinzugefügten Anweisungen. Lässt sich die ursprüngliche Runde nicht fortsetzen, wird die Nachricht aus der Warteschlange einmalig in einer neuen Runde gesendet.
```
