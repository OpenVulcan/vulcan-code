Vulcan Code 0.1.36 adds optional LAN access for the external MCP service, improves conversation replay and long-draft editing, and updates image input support.

### MCP service

```ui-checklist
ok | Connect from a trusted LAN | Set a private IP assigned to this machine to enable a separate MCP endpoint. The LAN endpoint uses the configured client tokens and permissions.
```

### Conversations

```ui-checklist
ok | Keep long drafts scrollable | The empty conversation view keeps the composer controls accessible when a long draft fills the page, and scrolling works over the empty part of the dock.
ok | Keep tool results paired when continuing a conversation | If a subagent finishes during an API call, continuation preserves the assistant output and its tool results together, then includes the subagent result. Memory anchors are reconciled for the updated message layout.
```

### Image input

```ui-checklist
ok | Use images with MiniMax M4 on OpenDesign | The OpenDesign MiniMax M4 route now accepts images in chat.
ok | Handle unsupported GPT image formats locally | New BMP attachments can be converted to a supported format before sending. Historical BMP attachments that cannot be replayed are represented by attachment details.
```
