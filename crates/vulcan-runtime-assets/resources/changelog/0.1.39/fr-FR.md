Vulcan Code 0.1.39 corrige la réception des résultats des sous-agents et la reprise du travail après une interruption de la conversation principale.

### Collaboration avec les sous-agents

```ui-checklist
ok | Conserver les résultats tardifs | Si une requête au modèle échoue dans la conversation principale, les résultats reçus ensuite restent associés au tour d’origine. Au redémarrage, les résultats enregistrés sont récupérés sans relancer automatiquement la requête.
ok | Moins d’attente dans les longues conversations | Quand plusieurs sous-agents répondent, la conversation réutilise les résultats déjà répertoriés pour éviter de recharger tout l’historique à chaque réponse.
ok | Arrêter les tâches imbriquées | L’option « Arrêter aussi les agents » arrête également les tâches déléguées par les sous-agents. Elles restent à l’arrêt lorsque vous reprenez la conversation principale.
```

### Reprise et file d’attente

```ui-checklist
ok | Retrouver le bouton « Continuer » | Si vous cliquez sur « Continuer » puis arrêtez l’opération avant l’envoi de la requête, le bouton réapparaît pour les tours qui peuvent reprendre.
ok | Préserver l’ordre des messages | À la reprise, les messages prioritaires déjà en attente précèdent vos nouvelles instructions. Si le tour initial ne peut pas reprendre, le message en attente ouvre un nouveau tour et n’est envoyé qu’une fois.
```
