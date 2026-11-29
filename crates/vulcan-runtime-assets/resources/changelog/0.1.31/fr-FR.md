Vulcan Code 0.1.31 améliore le traitement des longues conversations et des requêtes comportant de nombreuses images, et met à jour la liste des modèles Alibaba Cloud Token Plan.

### Conversations et images

```ui-checklist
ok | Enregistrement de la réponse complète | La réponse est enregistrée même si une partie du raisonnement arrive après l’affichage des premiers mots. Elle reste disponible lorsque vous rouvrez la conversation.
ok | Conservation de la version de l’image lue par l’outil | Les requêtes suivantes et la compression du contexte peuvent réutiliser l’image telle qu’elle a été lue, même si le fichier source change entre-temps.
```

### Fournisseurs et modèles

```ui-checklist
ok | Vérification de la taille des requêtes de l’abonnement ChatGPT | Avant l’envoi, l’application vérifie que le JSON final respecte la limite locale de 64 Mio. Au-delà, compressez la conversation ou réduisez le nombre d’images. Une réponse HTTP 413 ne déclenche plus de nouvelle tentative automatique.
ok | Qwen4 Max dans Token Plan | L’entrée distincte Qwen4 Max Preview a été retirée de la liste Alibaba Cloud Token Plan. Si vous utilisiez Preview, choisissez Qwen4 Max (`qwen4-max`) dans la conversation.
```
