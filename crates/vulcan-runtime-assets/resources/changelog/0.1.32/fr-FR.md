Vulcan Code 0.1.32 corrige les brouillons avec captures d’écran lors du changement ou de la réouverture d’une conversation et améliore la compression des historiques courts, le changement de modèle et la réparation du navigateur.

### Conversations et contexte

```ui-checklist
ok | Conservation des captures dans le bon brouillon | Lorsque vous changez ou rouvrez une conversation, coller ou supprimer une capture ne modifie que le brouillon concerné. Le texte et les autres pièces jointes sont conservés, et les captures supprimées ne réapparaissent pas.
ok | Compression des conversations courtes | La compression manuelle et la première activation du mode économie fonctionnent dès qu’un tour est terminé. Le message en attente et ses pièces jointes sont conservés.
ok | Changement de modèle pendant l’actualisation du catalogue | Si le catalogue des modèles ou le quota du compte est en cours d’actualisation, l’application attend la fin de l’opération avant d’enregistrer votre choix à partir des données à jour. Le brouillon est conservé.
```

### Navigateur intégré

```ui-checklist
ok | Réparation d’un composant de navigateur installé | Si des fichiers du navigateur installé sont manquants ou endommagés, choisissez Réparer le composant dans la page du navigateur. L’application vérifie le manifeste signé de la version installée et ne télécharge que les fichiers à remplacer.
```
