Vulcan Code 0.1.31 改善了長對話及多張圖片請求的處理，並更新阿里雲 Token Plan 的模型清單。

### 對話與圖片

```ui-checklist
ok | 完整儲存串流回覆 | 即使部分推理內容在正文開始後才到達，完整回覆亦會正常儲存。重新開啟對話後仍可查看。
ok | 保留工具讀取時的圖片版本 | 即使來源檔案其後有變，後續請求及上下文壓縮仍可使用工具當時讀取的圖片版本。
```

### 供應商與模型

```ui-checklist
ok | 傳送前檢查 ChatGPT 計劃請求大小 | 傳送前按最終 JSON 檢查 64 MiB 的本機上限。超出上限時可壓縮對話或減少圖片。收到 HTTP 413 時不再自動重試。
ok | Token Plan 使用 Qwen4 Max | 阿里雲 Token Plan 清單已移除獨立的 Qwen4 Max Preview 項目。曾使用 Preview 的對話可切換至 Qwen4 Max（`qwen4-max`）。
```
