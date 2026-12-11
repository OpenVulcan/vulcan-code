Vulcan Code 0.1.36 ajoute un accès facultatif par réseau local au service MCP externe et améliore la saisie de longs brouillons, la reprise des conversations et l’envoi d’images.

### Service MCP

```ui-checklist
ok | Se connecter depuis un réseau local de confiance | Indiquez une adresse IP privée attribuée à cette machine pour activer un point d’accès MCP distinct. Cet accès applique les jetons et autorisations configurés pour les clients.
```

### Conversations

```ui-checklist
ok | Faire défiler les brouillons longs | Les commandes de saisie restent accessibles lorsqu’un long brouillon remplit une nouvelle conversation. Le défilement fonctionne aussi dans l’espace vide sous la zone de saisie.
ok | Conserver les résultats d’outils lors de la reprise | Si une sous-tâche se termine pendant un appel API, la réponse de l’assistant et ses résultats d’outils restent groupés avant le résultat de la sous-tâche. Les références de mémoire sont ajustées au nouvel ordre des messages.
```

### Entrée d’images

```ui-checklist
ok | Utiliser des images avec MiniMax M4 dans OpenDesign | MiniMax M4 dans OpenDesign accepte désormais les images dans le chat.
ok | Traiter localement les formats non pris en charge par GPT | Les nouveaux fichiers BMP peuvent être convertis avant l’envoi. Les anciens BMP qui ne peuvent pas être renvoyés conservent les informations de la pièce jointe.
```
