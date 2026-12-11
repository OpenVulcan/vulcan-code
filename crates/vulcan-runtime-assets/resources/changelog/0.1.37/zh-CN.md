Vulcan Code 0.1.37 更新 OpenCode Go 模型清单，并修复会话分叉续接与 VMM 记忆存储问题。

### OpenCode Go

```ui-checklist
ok | 新增两个模型条目 | 清单新增 Muse Ember 1.1 Free 和 SubQ Savant 1.4 Free，支持图片和 PDF 输入。实际可用性以 OpenCode Go 和账号权限为准。
ok | 同步模型清单和容量上限 | 移除 Go 清单中的 Hy3 和 Hy4 Preview，并更新 GPT Luna、Hy4、Kimi 及 MiniMax M3.1 Flash 的输入或输出上限。
```

### 会话

```ui-checklist
ok | 修复会话分叉后的续接 | 新分支会保留回放检查点。符合恢复条件的旧分支在发送消息或点击继续时，可补回缺失的检查点。
ok | 修复时钟回拨后的压缩结算 | 压缩期间系统时间回拨时，维护回合仍可正常结束。
```

### VMM 记忆

```ui-checklist
ok | 大批量向量写入支持重启恢复 | 大批量写入会拆分执行。重启后，VMM 可根据恢复日志继续完成中断的写入。向量记录没有实际变化时跳过写入。
ok | 减少记忆召回时的数据传输 | 原生库分批读取向量并评分，向 Core 返回候选 ID 和分数，保持精确评分和结果顺序。
```
