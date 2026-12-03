Vulcan Code 0.1.33 permet d’installer ou de réinstaller le navigateur intégré dans l’application, ajoute Step 5, améliore le suivi de l’utilisation et corrige les limites d’entrée de certains modèles Qwen.

### Navigateur intégré

```ui-checklist
ok | Installation ou réinstallation dans l’application | La page du navigateur permet d’ajouter le composant à la version en cours d’exécution ou de le réinstaller. Les fichiers sont appliqués après vérification du manifeste signé.
ok | Conservation du navigateur lors des mises à jour | Une fois ajouté, le navigateur reste sélectionné lors des prochaines mises à jour. Une mise à jour déjà préparée est vérifiée à nouveau avec la nouvelle sélection de composants.
```

### Modèles et utilisation

```ui-checklist
ok | Ajout de la version stable de Step 5 | Step 5 est disponible via l’API standard et Step Plan de StepFun, en Chine et à l’international. Le suivi de l’utilisation en flux de Step Plan prend en compte le dernier relevé, même s’il arrive séparément après la réponse.
ok | Correction des limites d’entrée de Qwen | Le budget d’entrée des modèles Qwen concernés est désormais de 983 616 jetons, conformément à la limite en mode raisonnement.
```
