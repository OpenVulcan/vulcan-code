Vulcan Code 0.1.31 puts Economy Mode in the composer and improves how streamed replies, request failures, and image-heavy conversations are handled.

### Conversations and images

```ui-checklist
ok | Switch usage mode in the composer | Choose Standard or experimental Economy Mode in the toolbar of a regular conversation or new draft. The history window is configured under Basic settings → Conversation length and compaction.
ok | Save the full streamed reply | The completed reply is saved even when some reasoning arrives after the answer starts. It remains available when you reopen the conversation.
ok | Keep the image version the tool read | Follow-up requests and context compaction can reuse the image as it was read, even if the source file changes later.
ok | More accurate request failure details | The error card uses transport evidence to tell you whether a failed request was sent. When delivery cannot be confirmed, the status is shown as unknown.
```

### Providers and models

```ui-checklist
ok | Read Codex subscription streams without a content type | A successful HTTP 200 response with a missing `Content-Type` can still be read as a Codex event stream. The stream must pass the existing validation.
ok | Count inline media against its upload budget | Validated inline uploads use their media budget. Their contents no longer cause an otherwise valid JSON template to exceed its size limit.
ok | Catch oversized ChatGPT Plan requests | The app checks the final JSON against a local 64 MiB limit before sending. If the request exceeds it, compact the conversation or include fewer images. An HTTP 413 response no longer triggers automatic retries.
ok | Use Qwen4 Max on Token Plan | The standalone Qwen4 Max Preview entry has been removed from the Alibaba Cloud Token Plan list. If you used Preview, select Qwen4 Max (`qwen4-max`) for the conversation.
```
