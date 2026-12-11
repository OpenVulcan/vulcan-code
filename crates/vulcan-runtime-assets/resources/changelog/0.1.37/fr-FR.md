Vulcan Code 0.1.37 actualise le catalogue OpenCode Go et corrige la reprise des branches de conversation ainsi que le stockage de la mémoire VMM.

### OpenCode Go

```ui-checklist
ok | Ajouter deux modèles au catalogue | Muse Ember 1.1 Free et SubQ Savant 1.4 Free sont ajoutés avec la prise en charge des images et des PDF en entrée. La disponibilité dépend d’OpenCode Go et des droits du compte.
ok | Synchroniser le catalogue et les limites | Hy3 et Hy4 Preview sont retirés du catalogue Go. Les limites d’entrée ou de sortie de GPT Luna, Hy4, Kimi et MiniMax M3.1 Flash sont mises à jour.
```

### Conversations

```ui-checklist
ok | Reprendre une branche de conversation | Les nouvelles branches gardent leurs points de reprise. Les anciennes branches admissibles peuvent rétablir les points manquants lors de l’envoi d’un message ou de la reprise.
ok | Terminer la compaction après un recul de l’horloge | Si l’horloge système recule pendant la compaction, le tour de maintenance peut se terminer normalement.
```

### Mémoire VMM

```ui-checklist
ok | Récupérer les écritures volumineuses de vecteurs | Les écritures volumineuses sont réparties en lots. Après un redémarrage, VMM peut terminer une écriture interrompue à partir du journal de récupération. Une écriture est évitée si l’enregistrement du vecteur reste identique.
ok | Réduire les transferts de données lors du rappel | La bibliothèque native lit et évalue les vecteurs par lots, puis renvoie à Core les identifiants et les scores des candidats. Les scores exacts et l’ordre des résultats sont conservés.
```
