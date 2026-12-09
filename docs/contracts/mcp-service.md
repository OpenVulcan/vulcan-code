# MCP 服务（供外部 AI 调用）

本文是 Vulcan Code 对外 MCP 端点的契约：其他 AI 工具（Claude Code、Codex、Cursor 等 MCP 客户端）通过它
使用 Vulcan 的会话与已授权的图片、视频模型。它与“Vulcan 作为 MCP 客户端连接外部服务器”（插件管理下的
MCP 服务器）是两件事，互不共享配置。实现以下列源码为准，修改其中任一处时同步本文与对应测试：

- 持久配置、边界与规范化：`crates/vulcan-provider-config/src/config/mcp_service.rs`（全局配置字段 `mcpService`）
- 设置页线协议类型：`crates/vulcan-service-api/src/mcp_service.rs`
- 协议、认证、工具目录、等待与媒体任务：`crates/vulcan-mcp-service/`
- 内核后端、设置 RPC 与安装：`crates/vulcan-service-kernel/src/mcp_service.rs`、`mcp_service/backend.rs`、
  `mcp_service/transcript.rs`；事件尾读 `conversation_events_v1.rs`（`read_session_events_after`）
- 后台激活：`crates/vulcan-service-kernel/src/webui_prompt_context.rs`（`SubmissionActivation`）
- HTTP 路由与监听生命周期：`crates/vulcan-service-host/src/lib.rs`、`crates/vulcan-service-kernel/src/mcp_service/lan.rs`
- 媒体结果落盘：`crates/vulcan-agent-runtime/src/provider_tool_bridge/standalone.rs`
- 界面：`apps/vulcan-code-web/src/components/features/mcp-service/`；TUI 镜像
  `apps/vulcan-code-tui/src/app/pages/mcp_service.rs`

## 传输与认证

1. **端点。** 本机通过 Core 回环 HTTP 端口访问 `/mcp`。已启用 MCP 且显式设置 `lanIp` 时，同一端口号另在
   对应网卡上监听，专门提供 `/mcp`。局域网监听校验请求 Host 和 URI authority 指向其实际绑定的 IP 与端口。
   工作台页面、RPC、事件和资源从回环端点访问。两种 MCP 地址实现 Streamable HTTP 的无状态子集，POST 一条
   JSON-RPC 消息。即时应答采用 `application/json`，通知返回 202。已认证的 `tools/call` 在客户端明确接受
   `text/event-stream` 且超过短请求等待时间时，通过原 POST 返回 SSE。流先发送注释，随后自动发送心跳注释，
   调用完成后发送同一请求 ID 的 JSON-RPC 结果并结束。断线会取消这条调用。心跳维持 HTTP 传输，客户端可以
   另有单次工具调用上限。GET 与 DELETE 返回 405 并带 `Allow: POST`，不支持批量请求。
   协议版本按 `MCP_SUPPORTED_PROTOCOL_VERSIONS` 协商，未知版本回答最新版本。
2. **浏览器一律拒绝。** 带 `Origin` 请求头的请求在宿主层返回 403（防 DNS 重绑定与网页跨站调用）。
   宿主通过来源和 Bearer 检查后才读取请求体。`WEBUI_SERVICE_MCP_BODY_LIMIT_BYTES` 定义请求体大小上限，
   超限返回 413。`MCP_REQUEST_BODY_TIMEOUT` 定义已准入请求的正文读取时限，超时返回 408。
3. **每个客户端一枚令牌。** 令牌为 `vmcp_` 前缀加 32 字节随机数，配置只保存 SHA-256 摘要与末 4 位提示；
   原文只在新建或轮换时返回一次，之后任何接口都不能取回。认证用 `Authorization: Bearer <token>`，常量时间
   比较摘要。服务关闭返回 503；令牌缺失或无效返回 401 并带 `WWW-Authenticate`；停用的客户端视为无效令牌。
   分发前重新校验令牌和授权，以便正文接收期间撤销令牌或调整授权立即生效。
   Core 的服务诊断日志用 `MissingToken` 区分缺失或格式错误的认证头，用 `InvalidToken` 标识未通过校验的令牌，并记录成功的手动轮换。诊断只含状态或客户端 ID。
4. **TUI 不签发令牌。** TUI 的机密清理会清空所有令牌字段，因此新建客户端与轮换令牌只在 WebUI 提供；
   TUI 镜像端点开关、局域网配置、授权修改与删除。

## 授权

1. **会话授权**是五个开关：读取、发送、新建、停止、回答提问。发送、新建、停止、回答都要求读取；配置规范化
   拒绝违反该依赖的文档，界面开启写权限时同时开启读取，关闭读取时清除全部写权限。
2. **项目范围**为 `all` 或 `selected{projectIds}`。在编辑器中新增会话工具或修改会话范围时，若开启读取且范围为 `selected`，须选择至少一个项目。已保存的空指定范围覆盖零个项目。仅修改媒体模型时保留原会话范围，工具项目范围由服务沿用。范围外的会话
   对客户端不可见，按 ID 访问与不存在同样报错。保存时只校验新加入的项目 ID，既有授权中已删除的项目保留，
   由用户自行移除。
3. **媒体授权**是精确的 `{connectionId, targetId}` 清单，只接受能力为 `image_generate`、`image_edit`、
   `video_generate`、`video_edit`、`video_extend` 的模型扩展目标（`MCP_MEDIA_CAPABILITIES`），排除自定义层
   目标与没有扩展配置的目标。每次调用都按实时账号与模型重新解析；已不可用的授权在界面上标为“已不可用”，
   不会自动删除。
4. **工具按授权暴露。** `tools/list` 只列出该客户端获授权的工具；未授权工具的调用返回 `isError` 结果。
   授权修改从客户端的下一次请求起生效。
5. **审批永远属于用户。** 权限审批不能经 MCP 放行或拒绝：等待审批的会话状态为 `waiting_for_approval`，
   `answer_question` 拒绝回答审批类问题。

## 独立工具授权

WebUI 的客户端编辑器分为会话、独立工具、多模态三个标签页。会话工具与会话项目范围同页；独立工具按文件、
CodeKit、Shell、知识库分组，在本页配置可选的项目限制与逐库权限；多模态工具与已授权的媒体模型同页。批量勾选或清空只改变
本组工具，切页保留草稿，保存时统一提交。每个工具的名称和短说明来自共享语言目录，协议继续使用原工具 ID。

客户端逐项勾选工具。没有显式选择的旧客户端沿用原有会话和媒体授权。文件、CodeKit、Shell 默认不限定项目；
开启指定项目限制后，工作目录必须在其中一个已登记项目内。已有非空限制继续生效，显式保存空清单才解除限制。
知识库按库授予读取或读写，调用仍校验项目与库的实时绑定。

拥有独立工具授权的客户端先调用 `vc_mcp_project`，再调用 `vc_mcp_session`。MCP 项目和会话按客户端隔离，独立于会话标签页中授权的 Vulcan Code 项目和对话。

| 工具 | 操作 | 参数与返回 |
| --- | --- | --- |
| `vc_mcp_project` | `new`、`list`、`update`、`remove` | `new` 接受 `name`、现有绝对目录 `path` 和可选 `note`；`update` 用 `project_id` 和 `note`；`remove` 用 `project_id`。项目使用 `p_N`。 |
| `vc_mcp_session` | `new`、`list`、`update`、`remove` | `new` 接受 `project_id` 和可选 `note`；`list` 可按 `project_id` 查询；`update` 用 `sid` 和 `note`；`remove` 用 `sid`。会话使用 `s_N`。 |

独立工具一律使用 `sid`，工作目录与内部会话 UUID 由 Core 解析，调用者不能覆盖。删除项目会一并注销其会话并停止实时进程，已分配的 ID 永不复用，磁盘上的工作区文件保留。

- 文件工具和补丁以绑定目录为边界。`file` 只负责 `list`、`stat`，移动与删除分别由 `file_move`、`file_delete` 授权。
- CodeKit 使用带随包提示词指南的根技能中的七个固定入口。Core 校验目录和目标，经 `PWD` 传递绑定目录，并将该会话固定的内部 UUID 传入 LuaSkills。旧版包没有运行时调度契约时，端点不公布这些入口。
- `shell_command` 默认同步返回有界输出；另授予 `shell_job` 后，可用 `background: true` 取得任务 ID，并用同一 `sid` 列出、查询、等待或停止任务。`terminal_session` 独立授权。终端与后台任务属于 Core 的实时运行资源，重启后重新创建；项目、会话和日志保存在本地。
  `timeout_ms` 约束命令运行时间，省略时命令无执行时限。客户端的单次请求超时可能导致前台请求断开，Core 随后终止该命令的进程树。
  预计命令会超过客户端的等待时间时，启动时传入 `background: true` 并保留所需的 `timeout_ms`，再用 `shell_job` 查询结果。
- 知识库按库授权，并按绑定目录对应的已登记项目校验库绑定。`knowledge_write` 的 `ingest` 同时需要 `file_read`，源项目须符合可选工具项目限制，展开与读取均检查目录范围。

### 本地调用日志

客户端编辑器的「记录工具调用」缺省关闭。打开后记录该客户端的工具调用、时间、结果状态、输入参数和返回内容。参数和返回值经过已登记密钥遮蔽，认证请求头不入库。「对外 AI 工具」中的调用日志支持按客户端、项目和会话筛选、正倒序查询及查看单次详情，点击记录中的项目或会话 ID 可直接筛选。记录在 `code/external-mcp/calls.sqlite3`，项目与会话在同目录的 `contexts.sqlite3`。注销项目和会话、移除客户端、关闭记录开关均保留已有历史。

## 工具

| 工具 | 授权 | 说明 |
| --- | --- | --- |
| `list_projects`、`list_sessions`、`get_session`、`read_messages`、`wait_for_reply`、`list_chat_models` | 读取 | 读取不改变任何状态 |
| `send_message` | 发送 | 发送后等待回复，最长 `wait_seconds` |
| `create_session` | 新建 | 在授权项目中新建会话并发送首条消息 |
| `stop_session` | 停止 | 停止当前运行 |
| `answer_question` | 回答提问 | 回答或拒绝会话提出的问题，不含审批 |
| `list_media_models`、`generate_media`、`get_media_job`、`cancel_media_job` | 媒体授权非空 | 付费模型；先读取模型参数 Schema |

工具描述、参数 Schema 与结果全部为英文；`initialize` 返回的使用说明同为英文。

## 会话与等待

1. **后台激活。** MCP 提交使用 `SubmissionActivation::Background`：不改变 WebUI 当前选中的会话、不移动
   输入区的模型与模式控件；会话摘要增量不携带 `selectedConversationId`，前端保持原选中。
2. **执行模式。** `plan_mode: true` 以计划模式提交；省略或 `false` 保持会话当前模式，不强制改为执行。
3. **等待。** `wait_seconds` 默认 `MCP_DEFAULT_WAIT_SECONDS`，上限 `MCP_MAX_WAIT_SECONDS`；等待按
   `MCP_STATUS_POLL_INTERVAL` 读取实时运行阶段、待回答问题与排队提示词。已保存、等待派发的用户回合也计入待处理输入。结果状态为 `running`、
   `waiting_for_answer`、`waiting_for_approval`、`idle`、`failed`、`stopped` 之一，并附 `cursor`；
   仍在运行时用 `wait_for_reply` 以 `after_seq` 带上 `cursor` 继续等待，不会重复读到已返回的内容。
4. **读取。** `read_messages` 合并已持久化与常驻内存的事件，按 `after_seq` 分页并返回 `cursor` 与 `has_more`，单次上限
   `MCP_MAX_READ_LIMIT`；工具输出只保留 `MCP_TOOL_OUTPUT_PREVIEW_CHARS` 字符预览，宿主专用事件不投影。
   常驻事件在读取闭包内过滤，状态轮询不复制整段会话。

## 媒体任务

1. 媒体任务由服务在后台执行，所有者 ID 为 `mcp-media:<job>`，与会话内的供应商任务分开；单客户端同时运行
   不超过 `MCP_MAX_RUNNING_MEDIA_JOBS_PER_CLIENT`，保留不超过 `MCP_MAX_RETAINED_MEDIA_JOBS_PER_CLIENT`，
   已结束的按最早优先淘汰。任务注册表只在内存中，服务重启后丢失。
2. `wait_seconds` 内完成直接返回结果，否则返回 `job_id`，再用 `get_media_job` 等待或 `cancel_media_job`
   取消。取消会请求供应商任务取消，不保证已计费的调用退款。
3. 输出写入用户 Vulcan 根目录下 `mcp-media/<client>/<job>/`，结果返回本地路径；不超过
   `MCP_INLINE_IMAGE_MAX_BYTES` 的图片同时内联返回。删除客户端会取消其未完成的任务。
4. 同一模型经多个账号授权时拒绝执行并提示用户只保留一个，不自行挑选付费账号。

## 设置与持久化

设置中的入口称为「对外 AI 服务」；添加 Vulcan 自己调用的 MCP 服务器仍在插件管理。

1. 全局配置 `mcpService` 保存开关、可选的 `lanIp` 和客户端清单（ID、名称、令牌摘要与提示、创建时间、开关、授权）。
   `lanIp` 接受本机网卡的 RFC 1918 IPv4 或 IPv6 唯一本地地址，留空时只使用回环端点。局域网端点使用 HTTP，
   复用已有 Bearer 令牌和逐客户端授权，适用于可信的局域网。
   边界常量 `MAX_MCP_SERVICE_CLIENTS`、`MAX_MCP_CLIENT_NAME_CHARS`、`MAX_MCP_CLIENT_PROJECTS`、
   `MAX_MCP_CLIENT_MEDIA_TARGETS` 只在该文件定义，界面经快照 `limits` 读取。
2. 设置 RPC 包含 `service_mcp_service_snapshot`、`service_set_mcp_service_enabled`、`service_set_mcp_service_lan_ip`、`service_create_mcp_client`、
   `service_update_mcp_client`、`service_rotate_mcp_client_token`、`service_delete_mcp_client`。新建请求不得携带
   `clientId`；更新不改变令牌。保存后服务丢弃已删除客户端的用量与媒体任务。
3. 最近使用时间与调用次数只在内存中统计，不写回配置；服务启动后显示“未使用”。
4. 保存局域网 IP 使用 `service_set_mcp_service_lan_ip` 的 `lanIp` 参数，`null` 清除地址。服务启用时先绑定候选套接字，
   再持久化设置和切换监听器，失败时保留原有配置。关闭 MCP、清除地址或切换地址会停用旧监听器，并在确认旧监听
   套接字释放后完成保存。已分发的请求可以继续应答。调用方断开时，设置事务仍会等套接字释放后才允许后续操作重绑。
   Core 就绪时恢复已保存的地址，绑定失败在快照的 `lanBindError` 中展示。`endpointUrl` 给出回环地址，
   `lanEndpointUrl` 给出已绑定的局域网地址。
   WebUI 复制连接配置时可选用其中一个活动地址。
