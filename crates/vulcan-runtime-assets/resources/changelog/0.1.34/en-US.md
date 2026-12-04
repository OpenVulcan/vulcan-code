Vulcan Code 0.1.34 fixes ChatGPT Plan turn continuation and repeated image reads, and adds GPT-6.2 reference prices to usage statistics.

### ChatGPT Plan

```ui-checklist
ok | Keep routing when a turn continues | Tool follow-ups and retries within the same HTTP turn retain its routing state, including when the stream is reopened.
```

### Images

```ui-checklist
ok | Preserve the prompt prefix when rereading an unchanged image | The image stays in the context where it was first read. Later reads add a text receipt, and reading a changed file sends the new image.
```

### Usage statistics

```ui-checklist
ok | Estimate costs for GPT-6.2 Sol and Astra | The statistics panel uses the new reference prices to estimate usage costs.
```
