Vulcan Code 0.1.35 改善了长会话的输入流畅度，并更新了 OpenCode Go 和 OpenDesign 的模型目录。

### 会话

```ui-checklist
ok | 减少长会话输入卡顿 | 会话空闲时，自动保存输入草稿不再重建整段会话记录。
```

### 模型与用量

```ui-checklist
ok | 更新 OpenCode Go 模型目录 | 新增 GLM-5.4、MiniMax M4、Qwen4 Max、Step 5 等七个对话模型，并移除已从 Go 目录下线的模型。
ok | 正确记录 Step 5 的流式用量 | 即使 OpenCode Go 的 Step 5 在流式响应中途报告零用量，统计仍会记录流末返回的最终 token 数。
ok | 更新 OpenDesign 模型目录 | 新增 MiniMax M4，以及 GPT-6.2、Claude Fable 5.2、Gemini 4 等模型条目。实际可用模型取决于账号套餐。
```
