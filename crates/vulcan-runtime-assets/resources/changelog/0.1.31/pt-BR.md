O Vulcan Code 0.1.31 melhora o processamento de conversas longas e de solicitações com muitas imagens e atualiza a lista de modelos do Alibaba Cloud Token Plan.

### Conversas e imagens

```ui-checklist
ok | Salve a resposta completa | A resposta é salva mesmo quando parte do raciocínio chega depois que o texto começa a aparecer. Ela continua disponível ao reabrir a conversa.
ok | Preserve a versão da imagem lida pela ferramenta | Solicitações posteriores e a compactação do contexto podem reutilizar a imagem na versão que foi lida, mesmo se o arquivo original mudar depois.
```

### Provedores e modelos

```ui-checklist
ok | Verifique o tamanho das solicitações do plano ChatGPT | Antes de enviar, o aplicativo verifica o JSON final em relação ao limite local de 64 MiB. Se ultrapassá-lo, compacte a conversa ou inclua menos imagens. Respostas HTTP 413 não geram novas tentativas automáticas.
ok | Use Qwen4 Max no Token Plan | A entrada separada de Qwen4 Max Preview foi removida da lista do Alibaba Cloud Token Plan. Se você usava o Preview, selecione Qwen4 Max (`qwen4-max`) na conversa.
```
