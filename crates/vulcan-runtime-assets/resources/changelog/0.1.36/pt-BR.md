O Vulcan Code 0.1.36 adiciona acesso opcional pela rede local ao serviço MCP externo e melhora a edição de rascunhos longos, a continuação de conversas e a entrada de imagens.

### Serviço MCP

```ui-checklist
ok | Conectar por uma rede local confiável | Defina um IP privado atribuído a este computador para habilitar um endpoint MCP separado. O acesso pela rede local usa os tokens e as permissões configurados para cada cliente.
```

### Conversas

```ui-checklist
ok | Rolar rascunhos longos | Os controles de edição continuam acessíveis quando um rascunho longo preenche uma nova conversa. A rolagem também funciona na área vazia abaixo do editor.
ok | Manter os resultados das ferramentas ao continuar | Se uma subtarefa terminar durante uma chamada à API, a resposta do assistente e os resultados das ferramentas ficam juntos, seguidos do resultado da subtarefa. As referências de memória são ajustadas à nova ordem das mensagens.
```

### Entrada de imagens

```ui-checklist
ok | Usar imagens com o MiniMax M4 no OpenDesign | O MiniMax M4 no OpenDesign agora aceita imagens na conversa.
ok | Processar localmente formatos não aceitos pelo GPT | Novos anexos BMP podem ser convertidos antes do envio. Os BMP antigos que não podem ser reenviados mantêm as informações do anexo.
```
