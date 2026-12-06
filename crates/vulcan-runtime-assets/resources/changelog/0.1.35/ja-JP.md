Vulcan Code 0.1.35 では、長い会話での入力をスムーズにし、OpenCode Go と OpenDesign のモデルカタログを更新しました。

### 会話

```ui-checklist
ok | 長い会話での入力遅延を軽減 | 会話が待機中の場合、下書きを自動保存しても会話履歴全体を再構築しなくなりました。
```

### モデルと使用量

```ui-checklist
ok | OpenCode Go のモデルカタログを更新 | GLM-5.4、MiniMax M4、Qwen4 Max、Step 5 など、7 つのチャットモデルを追加し、Go のカタログで提供が終了したモデルを削除しました。
ok | Step 5 のストリーム終了時の使用量を記録 | OpenCode Go の Step 5 がストリーミングの途中で使用量をゼロと報告しても、最後に返されるトークン数を記録します。
ok | OpenDesign のモデルカタログを更新 | MiniMax M4 と、GPT-6.2、Claude Fable 5.2、Gemini 4 などのモデル項目を追加しました。利用できるモデルはアカウントのプランによって異なります。
```
