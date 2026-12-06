Vulcan Code 0.1.35 改善了長對話的輸入流暢度，並更新 OpenCode Go 與 OpenDesign 的模型目錄。

### 對話

```ui-checklist
ok | 減少長對話輸入卡頓 | 對話閒置時，自動儲存輸入草稿不再重建整段對話記錄。
```

### 模型與用量

```ui-checklist
ok | 更新 OpenCode Go 模型目錄 | 新增 GLM-5.4、MiniMax M4、Qwen4 Max、Step 5 等七個對話模型，並移除已從 Go 目錄下架的模型。
ok | 正確記錄 Step 5 的串流用量 | 即使 OpenCode Go 的 Step 5 在串流途中回報零用量，統計仍會記錄串流結束時回傳的最終 token 數。
ok | 更新 OpenDesign 模型目錄 | 新增 MiniMax M4，以及 GPT-6.2、Claude Fable 5.2、Gemini 4 等模型項目。實際可用的模型取決於帳號方案。
```
