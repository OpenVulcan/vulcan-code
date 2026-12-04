O Vulcan Code 0.1.34 corrige a continuação de turnos no plano do ChatGPT e a releitura de imagens, além de adicionar os preços de referência do GPT-6.2 às estatísticas de uso.

### Plano do ChatGPT

```ui-checklist
ok | Manter o roteamento ao continuar um turno | As solicitações após o uso de ferramentas e as novas tentativas no mesmo turno HTTP preservam o estado de roteamento, mesmo quando o fluxo é reaberto.
```

### Imagens

```ui-checklist
ok | Preservar o prefixo do prompt ao reler uma imagem sem alterações | A imagem permanece na posição da primeira leitura. As leituras seguintes acrescentam uma confirmação em texto. Se o arquivo mudar, a nova imagem é enviada.
```

### Estatísticas de uso

```ui-checklist
ok | Estimar o custo do GPT-6.2 Sol e do Astra | O painel de estatísticas usa os novos preços de referência para estimar o custo de uso dos dois modelos.
```
