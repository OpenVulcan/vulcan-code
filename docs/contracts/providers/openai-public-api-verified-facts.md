# OpenAI 官方 API 固定目录与图片参数

首次核对日期：2026-10-29。GPT-6.2 与 Image 2.6 核对日期：2026-11-19。

本文记录本次接入证据和用户确认的配置范围。字段形状以 Manifest Schema、Rust 类型和编译器共同
校验结果为准。官方模型或图片接口更新、公共能力资源格式调整时，应重新核对本文、清单、公共表和
执行 fixture。

## 模型范围与来源

官方 `public-api` 仅准入以下无日期模型 ID；目录使用凭据发现结果与精确规则的交集。所有日期快照、
旧模型和其余发现模型均排除。Codex 订阅入口保留独立的发现策略、协议和模型行为声明。

| 系列 | 对话模型 |
| --- | --- |
| 5.6 | `gpt-5.6-sol`、`gpt-5.6-terra`、`gpt-5.6-luna` |
| 6 | `gpt-6-astra`、`gpt-6-sol`、`gpt-6-luna` |
| 6.1 | `gpt-6.1-sol`、`gpt-6.1-terra` |
| 6.2 | `gpt-6.2-sol`、`gpt-6.2-astra` |
| 6.3 | `gpt-6.3-astra` |

上述模型按用户明确要求统一为标准 Responses、文件和图片输入、文本输出、1,050,000 上下文、128,000
最大输出，以及 `low / medium / high / xhigh / max` 思考档位。Sol 的官方资料确认窗口、输出和档位；
其余模型的统一配置来自用户明确指定，不据此声称已逐项验证所有模型的线上行为。

- [Sol 官方模型资料](https://developers.openai.com/api/docs/models/gpt-6.1-sol)
- [Terra 官方模型资料](https://developers.openai.com/api/docs/models/gpt-6.1-terra)
- [模型目录接口](https://developers.openai.com/api/reference/resources/models/methods/list)

本次认证目录查询返回 130 个条目，所有记录只有标识、对象类型、创建时间、归属和停用日期。官方目录
不提供窗口、输出上限或模态，不能直接把全部条目当成对话模型。单模型详情查询也未提供更多能力字段。

### GPT-6.3 Astra 的三条线路

2026-12-12 通过 API Key 查询官方模型目录，确认返回 `gpt-6.3-astra`。
[官方模型卡](https://developers.openai.com/api/docs/models/gpt-6.3-astra) 给出的总窗口为
1,050,000，最大输入为 922,000，最大输出为 128,000。固定档位为
`low / medium / high / xhigh / max`。公开 API 支持结构化输出。
API Key 与 [ChatGPT 套餐](https://developers.openai.com/siwc/token-sharing-open-source/models-and-inference)
使用标准 Responses，固定指令置于首条 developer 消息。套餐可见性取自当前账号的在线目录。

[Codex 源码目录](https://github.com/openai/codex/blob/cc02805fc5bdf6690c3aae14678d5785c55909f8/codex-rs/models-manager/models.json)
将 Astra 的最低客户端版本设为 0.177.0。本机 0.177.1 的账号目录列出了 Astra 和
`gpt-6.1-terra`，两者使用 Responses Lite，默认窗口分别为 272,000 和 500,000，
扩展上限均为 872,000。运行时使用发现窗口。Codex 另支持 `ultra` 档。
更新发现版本或 Codex 行为声明时需重新核对这两个目录。

核心目录记录 Astra 的音频输入能力。当前宿主 Responses 编码器仅能发送图片和文件，
Codex 原生线路仅开放图片。Persistent 需要独立控制流程，未列入固定思考档位。

### GPT-6.2 的 API 与 Codex 订阅

两个公开 API 模型的总上下文均为 1,050,000，输入上限为 922,000，最大输出为 128,000。
提供 `low / medium / high / xhigh / max` 与结构化输出。本应用用 Responses 承载带工具的请求。
Codex 订阅使用 0.170.0 请求独立目录。认证查询返回两款模型，Sol 和 Astra 分别上报默认 500,000、
272,000 上下文，各自的可扩展上限是 872,000，且另列 `ultra` 档。订阅使用 Responses Lite。
应用使用订阅目录实际上报的上下文窗口。

- [GPT-6.2 Sol](https://developers.openai.com/api/docs/models/gpt-6.2-sol)
- [GPT-6.2 Astra](https://developers.openai.com/api/docs/models/gpt-6.2-astra)
- [GPT-6.2 迁移指南](https://developers.openai.com/api/docs/guides/latest-model)
- [Codex 0.170.0 模型目录](https://github.com/openai/codex/blob/rust-v0.170.0/codex-rs/models-manager/models.json)

### ChatGPT 与 Codex 套餐的 HTTP 流式响应

ChatGPT 套餐按官方流程向 `POST https://api.openai.com/v1/responses` 发送 `store: false`
和 `stream: true`。2026-11-24 用已配置账号实测，默认 `Accept` 和显式
`Accept: text/event-stream` 都出现了缺少 `Content-Type` 的 HTTP 200，且正文均是以
`response.completed` 结束的 SSE。

- [ChatGPT 套餐模型目录与流式推理](https://developers.openai.com/siwc/token-sharing-open-source/models-and-inference)

2026-11-29 用已登录的 Codex 订阅账号向 `POST https://chatgpt.com/backend-api/codex/responses`
实测一次 `gpt-6.2-sol`。Vulcan Code 按 Codex 原生 Lite 格式发送请求，收到缺少
`Content-Type` 的 HTTP 200。解码器读到回复 `OK` 和成功完成事件。

这两个订阅入口收到缺少媒体类型的 HTTP 200 时，由各自的 SSE 解码器校验正文和终态。
显式返回错误媒体类型、其他成功状态缺少媒体类型，以及公开 API 缺少媒体类型，仍按原规则报错。

### GPT 读图格式

2026-12-08 核对 [OpenAI 读图文档](https://developers.openai.com/api/docs/guides/images-vision#image-input-requirements)。公开 Responses API 支持 JPEG、PNG、WebP 和非动图 GIF。ChatGPT 套餐调用同一端点，Codex 订阅沿用其图片上传通道已声明的 MIME。用户提交的 `gpt-6.2-sol` 错误记录显示，原始 BMP 作为 `input_image.image_url` 输入时会被上游拒绝。

三个 Responses 入口的图片约束在发起请求前生效。新草稿图片或 `read_media` 读取的 BMP 可经本地转换后投递支持的格式。历史重放重新校验图片类型，原始 BMP 只投影附件信息及不可见原因。

## 同步图片生成

媒体入口注册 `gpt-image-2`、`gpt-image-2.5-flare`、`gpt-image-2.5-sunburst`、`gpt-image-2.6-flare`
和 `gpt-image-2.6-sunburst`。这些模型只进入媒体选择。生成目标使用 `POST /images/generations`、Bearer API Key
和同步 JSON 执行；`stream` 固定为 `false`。

| 参数 | 注册范围 |
| --- | --- |
| `model` | 固定为当前目标自身模型 ID |
| `prompt` | 1～32,000 字符 |
| `n` | 1～10，默认 1，全部返回项都回收 |
| `quality` | Image 2：`auto / low / medium / high`；2.5 与 2.6 模型额外支持 `xhigh / max` |
| `size` | `auto` 或 `WIDTHxHEIGHT`，约束见下文 |
| `background` | `auto / opaque / transparent` |
| `output_format` | `png / jpeg / webp`，默认 `png`。2.6 另提供 `svg / gif` |
| `output_compression` | 0～100，仅 JPEG/WebP 可用；PNG 必须省略 |
| `moderation` | `auto / low` |
| `safety_identifier` | 可选，最多 128 字符 |

透明背景要求 PNG 或 WebP；Image 2 的透明背景支持仍为预览功能。同步目标不开放流式局部图片参数，
也不开放已废弃的 `style`、`response_format`、`user`。

**自定义宽和高都必须是 16 的整数倍。** 同时满足：

1. 每条边不超过 3840 像素。
2. 宽高比位于 1:3～3:1，长边与短边之比不超过 3。
3. 总像素在 655,360～8,294,400 之间。
4. Image 2 和 Image 2.5 超过 3,686,400 像素（2560×1440）属于实验范围。

这些限制已写入参数说明和媒体扩展档。JSON Schema 校验尺寸字符串格式；上游仍负责具体自定义尺寸的
几何约束，不会静默调整为另一尺寸。透明背景与编码、压缩与编码的互斥关系由输入 Schema 校验。

- [官方生成参数](https://developers.openai.com/api/reference/resources/images/methods/generate)
- [官方图片参数与尺寸约束](https://developers.openai.com/api/docs/guides/image-prompting)
- [官方图片生成指南](https://developers.openai.com/api/docs/guides/image-generation)

## 同步图片编辑

核对日期：2026-11-24。OpenAI API 入口的 Image 2、Image 2.5 Flare、Image 2.5 Sunburst
和两款 Image 2.6 都注册独立的 `POST /images/edits` 目标。用 `vulcan_image_edit` 的
`source_paths` 传入按顺序排列的 1～16 张参考图。宿主把本地文件转为 JSON 图片引用。
Image 2 支持遮罩，Image 2.5 还支持标注层。遮罩或标注层作用于第一张图，两者互斥。
用 `mask_path` 提供与第一张原图同尺寸的带 Alpha 通道的 PNG。透明区域引导编辑。
宿主保留遮罩字节并发送为 `mask.image_url`。原图与遮罩的格式、尺寸及 Alpha 通道由上游校验。
Image 2 的输入保真度固定为高，请求省略 `input_fidelity`。

- [官方参考图和编辑说明](https://developers.openai.com/api/docs/guides/image-generation#edit-images)
- [官方图片编辑请求格式](https://developers.openai.com/api/reference/resources/images/methods/edit)

### Codex 套餐图片编辑

Codex 登录入口用 GPT Image 2 调用同一后端的 `images/edits`。按官方 Codex 工具在
2026-11-24 的实现接受 1～5 张有序参考图，返回一张 PNG。该目标按 Codex 请求类型提供
参考图和提示词，不声明遮罩或标注层。ChatGPT 套餐登录入口的 Responses 预览限制不开放原生生图工具。

- [Codex 图片工具与参考图上限](https://github.com/openai/codex/blob/75df5098a6d92b40dc61e7a9964233ce9c359677/codex-rs/ext/image-generation/src/tool.rs)
- [Codex 图片编辑客户端](https://github.com/openai/codex/blob/75df5098a6d92b40dc61e7a9964233ce9c359677/codex-rs/codex-api/src/endpoint/images.rs)
- [ChatGPT 套餐调用限制](https://developers.openai.com/siwc/token-sharing-open-source/preview-limitations)

Image 2 和 2.5 的本地回环 fixture 检查原图顺序、单独传送 PNG 遮罩或标注层、使用目标声明的
凭据和参数，以及回收输出图片。第三方入口的独立媒体能力以各自经过验证的清单声明为准。

### Image 2.6 生成与编辑选项

两款 2.6 模型支持独立于 `quality` 的 `complexity`，可选 `low / medium / high`，官方默认 `high`。
SVG 每次一张。GIF 需要对应的账户预览权限，可选 `frame_count`（2～16）和 `frame_duration_ms`
（至少 20）。编辑用独立的 `POST /images/edits` JSON 目标，按顺序传入 1～16 张 PNG、JPEG 或 WebP，
可另选 PNG 遮罩或标注层。两种辅助图作用于第一张原图并且互斥，GIF 编辑不支持遮罩。
本地输入由宿主转成 Data URL，单文件容量由官方 JSON 图片引用的 20,971,520 字符上限和 Base64 开销决定。

- [Image 2.6 Sunburst](https://developers.openai.com/api/docs/models/gpt-image-2.6-sunburst)
- [Image 2.6 Flare](https://developers.openai.com/api/docs/models/gpt-image-2.6-flare)
- [官方编辑请求格式](https://developers.openai.com/api/reference/resources/images/methods/edit)

## 音频文件转写

核对日期：2026-11-03。媒体入口只注册 `gpt-transcribe` 一个转写模型，声明为 `speech_transcribe`
操作，默认不启用，由用户在模型列表中开启；工具目标按凭据目录中存在该模型门控。它是 AI 调用的
文件转写工具，与面向用户的实时语音输入无关；实时转写模型 `gpt-live-transcribe` 只支持 Realtime
会话、不支持 `/audio/transcriptions`，不在本目标中注册。

| 项目 | 注册范围 |
| --- | --- |
| 接口 | `POST /audio/transcriptions`，Multipart 表单，Bearer API Key |
| 文件 | mp3、mp4、mpeg、mpga、m4a、wav、webm，单文件不超过 25 MB；超限直接报错，不自动切分 |
| 参数 | `model` 固定为目标模型；`stream` 固定为 `true`；可选 `prompt` 作为拼写与上下文提示 |
| 响应 | SSE：`transcript.text.delta` 为中间事件，`transcript.text.done` 为终止事件，取其 `text` |

上游按文件名推断音频格式，因此 Multipart 文件部分按 MIME 使用对应扩展名（如 `file.mp3`），
不再使用 `.bin`。`languages` 与 `keywords` 是数组字段，当前 Multipart 执行器只发送标量字段，
所以暂不开放，由模型自动识别语言。

`whisper-1`、`gpt-4o-transcribe`、`gpt-4o-mini-transcribe`、`gpt-4o-transcribe-diarize` 已被官方
弃用并将于 2027-02-26 停服；`gpt-realtime-whisper` 是官方迁移指南中的旧实时路径。这些模型均不注册。

- [官方语音转文字指南](https://developers.openai.com/api/docs/guides/speech-to-text)
- [GPT-Transcribe 模型资料](https://developers.openai.com/api/docs/models/gpt-transcribe)
- [从 Whisper 迁移](https://developers.openai.com/cookbook/examples/migrating_from_whisper_to_gpt_transcribe)

本次只用本地回环 fixture 校验请求表单（文件名、MIME、模型、流式与提示字段）和流式解码，未执行
线上付费转写。

## 公共能力配置与执行边界

受支持的模型同步进入公共模型能力表。对话模型同步窗口、输出上限、输入输出模态、思考支持、
控制方式与档位；图片模型保留图片输出与禁用思考状态，不虚构文本会话的 Token 窗口。公共资源版本
提升为 2，运行时补齐可用字段，旧版本明确拒绝。无关模型记录与之前 TypeSafe 更新保持原有语义。

公共生成脚本同步读取输出与思考字段，并优先采用官方供应商声明，避免同名中转记录先覆盖官方模型
事实。API 的精确目录规则与图片工具参数仍由供应商清单持有；公共表只提供能力事实，不扩大准入名单。

图片响应按 `/data` 数组中的 `/b64_json` 解码全部记录，根据请求编码映射媒体类型。任一项
缺失载体或解码失败时整次请求显式报错；数量、字节和输出类型边界继续生效。

本次验证使用本地 HTTP fixture 与离线目录投影。没有执行线上付费推理或图片生成，也没有重启、提交
或推送；资源同步与进程加载是不同步骤。

## 首次接入验证记录

| 审核范围 | 结果 |
| --- | --- |
| 清单与索引 | 23 个供应商通过 Schema、生产编译器及索引校验；仅 OpenAI 固定条目发生本次变化 |
| 目录与能力 | 对已抓取的 130 个模型执行生产解析和补全，得到 8 个对话模型与 3 个图片模型；公共表逐项一致 |
| 运行时权限 | 入口覆盖矩阵、默认绑定隔离和远端更新信任上限通过；配置 crate 的 93 项测试通过 |
| 图片契约 | 66 组生产参数 Schema 组合通过；三个新增本地请求 fixture 及全部 49 个 fixture 通过 |
| 工程与同步 | 适配器 856 项库测试通过；两个目标 crate 全目标检查、Clippy、变更文件格式及差异检查通过；源资源与同步产物字节一致 |

图片参数专项测试只用于本次验证，已删除临时测试源码，不将模型目录内容固化为长期测试快照。
新增的长期测试仅约束入口策略、字段格式、默认值优先级和完整资源数组解码。

本次增加了宿主解析字段；应用需重新构建并重启后加载这些逻辑。本记录不代表运行中的客户端已经
更新，也不代表线上推理、真实图片质量或透明通道已经验收。
