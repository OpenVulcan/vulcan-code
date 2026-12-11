Vulcan Code 0.1.37 更新 OpenCode Go 模型清單，並修正對話分支的接續與 VMM 記憶儲存問題。

### OpenCode Go

```ui-checklist
ok | 新增兩個模型項目 | 清單新增 Muse Ember 1.1 Free 和 SubQ Savant 1.4 Free，支援圖片與 PDF 輸入。實際可用性取決於 OpenCode Go 與帳號權限。
ok | 同步模型清單與容量上限 | 移除 Go 清單中的 Hy3 和 Hy4 Preview，並更新 GPT Luna、Hy4、Kimi 及 MiniMax M3.1 Flash 的輸入或輸出上限。
```

### 對話

```ui-checklist
ok | 修正對話分支的接續 | 新分支會保留重播檢查點。符合復原條件的舊分支，在傳送訊息或選擇繼續時可補回遺漏的檢查點。
ok | 修正時鐘回撥後的壓縮結算 | 壓縮期間系統時間回撥時，維護回合仍可正常結束。
```

### VMM 記憶

```ui-checklist
ok | 大量向量寫入支援重新啟動後復原 | 大量寫入會分批執行。重新啟動後，VMM 可利用復原日誌完成中斷的寫入。向量記錄沒有實際變更時會略過寫入。
ok | 減少記憶檢索時的資料傳輸 | 原生函式庫會分批讀取向量並評分，再將候選 ID 與分數傳回 Core，保留精確分數與結果順序。
```
