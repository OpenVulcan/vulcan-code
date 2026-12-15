Vulcan Code 0.1.39 fixes how the main conversation receives subagent results and resumes work after an interruption.

### Subagent collaboration

```ui-checklist
ok | Keep late results with the original turn | If a model request fails in the main conversation, results that arrive later still belong to that turn. Saved results survive a restart without triggering an automatic retry of the failed request.
ok | Less waiting in long conversations | As subagents report back, the main conversation reuses records of earlier results so it needs to load the full history less often.
ok | Stop nested tasks | Choosing “Stop agents too” also stops tasks that subagents delegated. Those tasks stay stopped when you resume the main conversation.
```

### Resuming conversations and sending queued messages

```ui-checklist
ok | Restore the Continue button | If you select Continue and then stop before the request goes out, the button reappears for turns that can safely resume.
ok | Keep messages in order | When you resume, earlier priority messages come before any new instructions you add. If the original turn cannot resume, a queued message starts a new turn and is sent only once.
```
