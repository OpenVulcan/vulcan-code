Vulcan Code 0.1.31 rend le mode économie accessible depuis la zone de saisie et améliore l’enregistrement des réponses, les messages d’erreur et les requêtes comportant de nombreuses images.

### Conversations et images

```ui-checklist
ok | Changer le mode d’utilisation depuis la zone de saisie | La barre d’une conversation standard ou d’un nouveau brouillon permet de choisir le mode standard ou le mode économie expérimental. La fenêtre d’historique se règle dans les paramètres de base, sous la longueur et la compression des conversations.
ok | Enregistrement de la réponse complète | La réponse est enregistrée même si une partie du raisonnement arrive après l’affichage des premiers mots. Elle reste disponible lorsque vous rouvrez la conversation.
ok | Conservation de la version de l’image lue par l’outil | Les requêtes suivantes et la compression du contexte peuvent réutiliser l’image telle qu’elle a été lue, même si le fichier source change entre-temps.
ok | État d’envoi plus précis en cas d’échec | Les détails de l’erreur s’appuient sur les traces de transport pour indiquer si la requête a été envoyée. Si l’envoi ne peut pas être confirmé, l’état est indiqué comme inconnu.
```

### Fournisseurs et modèles

```ui-checklist
ok | Correction des réponses en flux de l’abonnement Codex | Une réponse HTTP 200 sans `Content-Type` peut être lue comme un flux d’événements Codex si elle passe les vérifications habituelles.
ok | Les médias intégrés suivent leur limite d’envoi | Les téléversements intégrés validés sont comptés dans le quota de médias. Leur contenu ne fait plus dépasser par erreur la limite de taille d’un modèle JSON valide.
ok | Vérification de la taille des requêtes de l’abonnement ChatGPT | Avant l’envoi, l’application vérifie que le JSON final respecte la limite locale de 64 Mio. Au-delà, compressez la conversation ou réduisez le nombre d’images. Une réponse HTTP 413 ne déclenche plus de nouvelle tentative automatique.
ok | Qwen4 Max dans Token Plan | L’entrée distincte Qwen4 Max Preview a été retirée de la liste Alibaba Cloud Token Plan. Si vous utilisiez Preview, choisissez Qwen4 Max (`qwen4-max`) dans la conversation.
```
