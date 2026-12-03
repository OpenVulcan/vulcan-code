O Vulcan Code 0.1.33 permite instalar ou reinstalar o navegador integrado no aplicativo, adiciona o Step 5, melhora o registro de uso e corrige os limites de entrada de alguns modelos Qwen.

### Navegador integrado

```ui-checklist
ok | Instale ou reinstale o navegador no aplicativo | Na página do navegador, adicione o componente à versão em execução ou reinstale-o. Os arquivos são aplicados após a verificação pelo manifesto assinado.
ok | Mantenha o navegador nas atualizações | Depois de adicionado, o navegador continua selecionado nas próximas atualizações. Uma atualização já preparada é verificada novamente conforme a nova seleção de componentes.
```

### Modelos e uso

```ui-checklist
ok | Use a versão estável do Step 5 | O Step 5 está disponível na API padrão e no Step Plan da StepFun, na China e nas rotas internacionais. O uso em streaming do Step Plan inclui o último relatório, mesmo quando ele chega separado após a resposta.
ok | Corrija os limites de entrada do Qwen | O orçamento de entrada dos modelos Qwen afetados passa a 983.616 tokens, o limite com o raciocínio ativado.
```
