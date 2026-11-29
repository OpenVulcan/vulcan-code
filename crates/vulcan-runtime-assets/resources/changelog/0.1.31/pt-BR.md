O Vulcan Code 0.1.31 traz o modo de economia para a caixa de mensagem e melhora o salvamento de respostas, os avisos de erro e as solicitações com muitas imagens.

### Conversas e imagens

```ui-checklist
ok | Alterne o modo de uso na caixa de mensagem | Na barra de uma conversa comum ou de um novo rascunho, escolha o modo padrão ou o modo de economia experimental. Ajuste a janela do histórico nas configurações básicas de duração e compactação da conversa.
ok | Salve a resposta completa | A resposta é salva mesmo quando parte do raciocínio chega depois que o texto começa a aparecer. Ela continua disponível ao reabrir a conversa.
ok | Preserve a versão da imagem lida pela ferramenta | Solicitações posteriores e a compactação do contexto podem reutilizar a imagem na versão que foi lida, mesmo se o arquivo original mudar depois.
ok | Status de envio mais preciso em caso de falha | Os detalhes do erro usam os registros de transporte para indicar se a solicitação foi enviada. Se não for possível confirmar, o status aparece como desconhecido.
```

### Provedores e modelos

```ui-checklist
ok | Correção das respostas em fluxo da assinatura do Codex | Uma resposta HTTP 200 sem `Content-Type` ainda pode ser lida como um fluxo de eventos do Codex se passar pela validação normal.
ok | Aplique o limite de upload às mídias incorporadas | Uploads incorporados já validados contam para o limite de mídia. Seu conteúdo não faz mais um modelo JSON válido ultrapassar o limite de tamanho.
ok | Verifique o tamanho das solicitações do plano ChatGPT | Antes de enviar, o aplicativo verifica o JSON final em relação ao limite local de 64 MiB. Se ultrapassá-lo, compacte a conversa ou inclua menos imagens. Respostas HTTP 413 não geram novas tentativas automáticas.
ok | Use Qwen4 Max no Token Plan | A entrada separada de Qwen4 Max Preview foi removida da lista do Alibaba Cloud Token Plan. Se você usava o Preview, selecione Qwen4 Max (`qwen4-max`) na conversa.
```
