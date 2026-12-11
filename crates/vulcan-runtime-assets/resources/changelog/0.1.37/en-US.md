Vulcan Code 0.1.37 refreshes the OpenCode Go model catalog and fixes conversation forks and VMM memory storage.

### OpenCode Go

```ui-checklist
ok | Add two model entries | The catalog now includes Muse Ember 1.1 Free and SubQ Savant 1.4 Free with image and PDF input. Availability depends on OpenCode Go and your account.
ok | Sync the catalog and model limits | Removes Hy3 and Hy4 Preview from Go and updates input or output limits for GPT Luna, Hy4, Kimi, and MiniMax M3.1 Flash.
```

### Conversations

```ui-checklist
ok | Continue forked conversations reliably | New forks keep their replay checkpoints. Eligible older forks can recover missing checkpoints when you send a message or resume.
ok | Finish context maintenance after a clock rollback | A system clock adjustment during compaction can no longer prevent the maintenance turn from closing.
```

### VMM memory

```ui-checklist
ok | Make large vector writes recoverable | Large writes are split into batches. After a restart, VMM can finish an interrupted write from its recovery journal. Edits that leave the stored vector record unchanged skip the write.
ok | Reduce data transfer during recall | The native library scores vectors in batches and returns candidate IDs and scores to Core. Exact scores and result order are preserved.
```
