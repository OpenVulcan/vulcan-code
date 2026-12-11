O Vulcan Code 0.1.37 atualiza o catálogo do OpenCode Go e corrige problemas ao continuar ramificações de conversas e ao gravar a memória VMM.

### OpenCode Go

```ui-checklist
ok | Adicionar dois modelos ao catálogo | Muse Ember 1.1 Free e SubQ Savant 1.4 Free foram adicionados com suporte a imagens e PDFs de entrada. A disponibilidade depende do OpenCode Go e das permissões da conta.
ok | Sincronizar o catálogo e os limites | Hy3 e Hy4 Preview saíram do catálogo Go. Os limites de entrada ou saída de GPT Luna, Hy4, Kimi e MiniMax M3.1 Flash foram atualizados.
```

### Conversas

```ui-checklist
ok | Retomar conversas ramificadas | As novas ramificações mantêm seus pontos de controle de reprodução. Ramificações anteriores que atendam às condições podem restaurar os pontos ausentes ao enviar uma mensagem ou retomar.
ok | Concluir a compactação quando o relógio retrocede | Se o relógio do sistema retroceder durante a compactação, o turno de manutenção ainda pode ser encerrado normalmente.
```

### Memória VMM

```ui-checklist
ok | Recuperar gravações grandes de vetores | Gravações grandes são divididas em lotes. Após reiniciar, o VMM pode concluir uma gravação interrompida com o registro de recuperação. Quando o registro do vetor continua igual, a gravação é dispensada.
ok | Reduzir a transferência de dados na recuperação | A biblioteca nativa lê e pontua vetores em lotes e retorna ao Core os IDs e as pontuações dos candidatos. As pontuações exatas e a ordem dos resultados são preservadas.
```
