Vulcan Code 0.1.34 corrige la reprise des tours avec un forfait ChatGPT et la relecture des images, et ajoute les tarifs de référence de GPT-6.2 aux statistiques d’utilisation.

### Forfait ChatGPT

```ui-checklist
ok | Conserver le routage lors de la reprise d’un tour | Les requêtes qui suivent un appel d’outil et les nouvelles tentatives du même tour HTTP conservent son état de routage, même si le flux est rouvert.
```

### Images

```ui-checklist
ok | Préserver le préfixe de l’invite lors de la relecture d’une image inchangée | L’image reste à l’emplacement de sa première lecture. Les lectures suivantes ajoutent une confirmation textuelle. Si le fichier a changé, la nouvelle image est envoyée.
```

### Statistiques d’utilisation

```ui-checklist
ok | Estimer le coût de GPT-6.2 Sol et Astra | Le tableau de statistiques utilise les nouveaux tarifs de référence pour estimer les coûts d’utilisation.
```
