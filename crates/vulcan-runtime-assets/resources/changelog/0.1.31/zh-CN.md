Vulcan Code 0.1.31 改进了长会话和多图请求的处理，并更新了阿里云 Token Plan 的模型列表。

### 会话与图片

```ui-checklist
ok | 完整保存流式答复 | 部分推理内容在正文开始后才到达时，完整答复也会正常保存。重新打开会话后仍可查看。
ok | 保留工具读取时的图片版本 | 即使源文件之后发生变化，后续请求和上下文压缩仍可使用工具当时读取的图片版本。
```

### 供应商与模型

```ui-checklist
ok | 发送前检查 ChatGPT 套餐请求大小 | 发送前按最终 JSON 检查 64 MiB 的本地上限。超限时可压缩会话或减少图片。收到 HTTP 413 时不再自动重试。
ok | Token Plan 使用 Qwen4 Max | 阿里云 Token Plan 列表已移除单独的 Qwen4 Max Preview 条目。此前使用 Preview 的会话可切换到 Qwen4 Max（`qwen4-max`）。
```
