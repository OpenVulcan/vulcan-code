Vulcan Code 0.1.33 ermöglicht die Installation und Neuinstallation des integrierten Browsers in der App, ergänzt Step 5, verbessert die Nutzungsstatistik und korrigiert Eingabelimits einiger Qwen-Modelle.

### Integrierter Browser

```ui-checklist
ok | Browser in der App installieren oder neu installieren | Auf der Browserseite lässt sich die Komponente zur laufenden Version hinzufügen oder neu installieren. Die Dateien werden nach Prüfung anhand des signierten Manifests übernommen.
ok | Browser bei Updates behalten | Nach der Installation bleibt der Browser bei künftigen App-Updates ausgewählt. Bereits vorbereitete Updates werden mit der neuen Komponentenauswahl erneut geprüft.
```

### Modelle und Nutzung

```ui-checklist
ok | Stabile Version von Step 5 hinzugefügt | Step 5 ist in China und international über die Standard-API und Step Plan von StepFun verfügbar. Die Streaming-Nutzungsstatistik berücksichtigt auch den separaten letzten Bericht nach dem Ende der Antwort.
ok | Eingabelimits für Qwen korrigiert | Für die betroffenen Qwen-Modelle gilt nun ein Eingabebudget von 983.616 Token. Das entspricht dem Limit bei aktiviertem Denkmodus.
```
