Vulcan Code 0.1.31 improves how long conversations and image-heavy requests are handled, and updates the Alibaba Cloud Token Plan model list.

### Conversations and images

```ui-checklist
ok | Save the full streamed reply | The completed reply is saved even when some reasoning arrives after the answer starts. It remains available when you reopen the conversation.
ok | Keep the image version the tool read | Follow-up requests and context compaction can reuse the image as it was read, even if the source file changes later.
```

### Providers and models

```ui-checklist
ok | Catch oversized ChatGPT Plan requests | The app checks the final JSON against a local 64 MiB limit before sending. If the request exceeds it, compact the conversation or include fewer images. An HTTP 413 response no longer triggers automatic retries.
ok | Use Qwen4 Max on Token Plan | The standalone Qwen4 Max Preview entry has been removed from the Alibaba Cloud Token Plan list. If you used Preview, select Qwen4 Max (`qwen4-max`) for the conversation.
```
