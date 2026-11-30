Vulcan Code 0.1.32 fixes screenshot drafts when switching or reopening conversations and improves short-history compaction, model switching, and browser repair.

### Conversations and context

```ui-checklist
ok | Keep screenshots in the right draft | Pasting or removing screenshots while switching or reopening conversations affects only the intended draft. Other attachments and text stay in place, and removed screenshots stay removed.
ok | Compact even short conversations | Manual compaction and first-time Economy Mode work with as little as one completed turn. The pending message and its attachments are preserved.
ok | Switch models during catalog refreshes | When the app is refreshing the model catalog or checking account quota, it waits for the refresh before saving your selection against the latest information. Your draft is preserved.
```

### Built-in browser

```ui-checklist
ok | Repair an installed browser component | If files in the installed browser component are missing or damaged, choose Repair component on the browser page. The app verifies the signed manifest for the installed version and downloads only the files that need replacing.
```
