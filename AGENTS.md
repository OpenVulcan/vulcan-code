# Vulcan Code Agent Notes

本文件只保存任何会话进入仓库后都必须知道的长期约定。专项实现细节放在按需文档中；任务命中对应
条件时才读取，不能把某次会话纪要、版本快照或调试步骤继续堆回本文件。

## 一、所有会话必须遵守

1. **事实先于实现。** 代码路径、类型、字段、协议、配置来源和调用链必须以当前源码、Schema、测试
   和真实运行证据为准；历史计划、完成记录和旧会话只能作为线索。
2. **保护并行工作与脏工作树。** 只修改本任务拥有的文件和逻辑。发现错误属于其他并行会话或未修改
   模块时，记录边界并停止越界修复。
3. **后端文本一律英文，用户文案走目录。** 面向 AI 的 tool name、description、Schema、参数说明、
   工具结果与错误使用英文；后端（Rust）产生的服务错误、操作回馈与显示标签同样写英文。界面上的标题、
   标签与说明走目录（前端按稳定标识或元数据渲染，或由后端以 `WebuiLocalizedMessage` 目录键返回）；
   错误消息与 JSON 诊断只保留英文，不进入目录。
   `make check` 中的 `scripts/backend-cjk-literals.mjs` 按文件棘轮限制 Rust 生产代码中的 CJK 字面量，
   只减不增。界面文案本身只存在于 `crates/vulcan-i18n/catalogs/`。
4. **工具能力必须走完整暴露链。** “已实现”不等于“AI 可见”；新增或修改工具时必须核对注册、请求
   构建、模式可见性、策略过滤、执行和结果投影。
5. **不得静默改写用户配置。** 系统默认优先使用运行时内存默认值；不能在启动或刷新时偷偷回写用户
   持久化策略、模型用途或工具选择。
6. **声明后直接执行。** 模型级协议、工具目标和运行时代际一旦冻结就按声明使用；错误直接暴露，
   不探测备用协议、不静默降级、不用旧连接字段覆盖新权威。
7. **历史状态与实时状态分层。** 一次性结果可以依赖历史记录；长生命周期任务、命令和异步 Provider
   工作必须保留按稳定 ID 查询实时状态的路径。
8. **源码资源与运行产物分离。** 只修改 `crates/vulcan-runtime-assets/resources/` 下的权威资源，不直接
   编辑 `output/` 或 `output-release/`（Debug 与 Release 各自的发行目录，互不停止、可同时运行）。
   资源、配置、技能或运行时依赖变化后显式执行 `make.ps1 sync`（Release 用 `make.ps1 sync release`）；
   `build`、`br` 和 `release` 不负责同步。
9. **版本以实时依赖为准。** 任何库、协议或运行时版本先读取当前 `Cargo.toml`、`Cargo.lock`、Schema
   和生成配置，不从本文档标题、日期或历史记录推断。
10. **按需文档是条件性强制要求。** 任务命中下列领域时，必须先阅读对应链接，再开始修改。
11. **同一边界值只允许一处定义。** 同一语义的上限、超时、容量等边界值必须有唯一来源，其余位置
    一律派生或引用；发现同一概念存在多个独立字面量时按缺陷处理，无论当前取值是否巧合一致。
12. **应用数据库运行时逐版本升级。** 当前产品版本以 `crates/vulcan-runtime-assets/resources/product.json` 为准（运行时读取，不编译进二进制；
    工作区 crate 版本冻结，不随发布变化）。
    应用 SQLite 数据库版本由 `app_schema_migrations.rs` 的升级链长度派生（基线 v1）；结构变化必须同时修改
    当前 DDL 并追加一步升级（已有步骤冻结不改），启动时先备份、在单一事务中逐版本升级并校验完整性，
    失败回滚；低于基线或未知的未来版本明确拒绝，不降级。不得删除数据库重建，不得猜测字段映射或补默认值。
    独立的 Debug 离线维护命令只处理同版本内的结构漂移，不进入 Release 启动及发布流程。
    会话协议（会话目录下的持久文档，如 `metadata.json` 及其嵌套版本）自 2026-10-29 起为发行做准备，
    任何版本递增必须同时提供从上一版本自动升级的路径：先保留原字节备份，再转换并原子写回，读取时
    自动完成，不要求用户操作；当时已有的版本是升级基线，更早的版本仍明确拒绝。其他持久格式仍按各自
    契约递增版本并明确拒绝旧格式。V0.2 及以后，所有持久格式变化都需要逐版本迁移与原字节备份。
13. **提交前先自动格式化，再过静态检查。** CI 的 `Static checks` 拒绝任何未格式化的 Rust 代码。改动 Rust 后，
    提交前执行 `cargo fmt --all` 自动调整，再执行 `node scripts/check.mjs rustfmt repository` 确认通过；改动前端
    时加上 `web` 或 `desktop` 组。共享工作树中 `cargo fmt --all` 也会格式化其他会话未提交的文件：只提交自己的
    文件，不回退他人文件的格式化结果。不得提交未格式化的代码，也不得以“之后再修”为由跳过。

## 二、按需文档入口

下表每一行的“红线”是本会话在不打开文档的情况下也必须遵守的约束；右侧链接只提供细节。

| 任务条件 | 红线（不可协商） | 细节 |
| --- | --- | --- |
| 修改宿主消息固定指引或锁定基线校验 | 指引版本目录只能追加；已锁定正文不得重写，新版说明通过持久动态上下文追加 | [`host-message-guidance-versions.md`](docs/contracts/host-message-guidance-versions.md) |
| 修改会话元数据持久字段、模式版本或读取入口 | 递增 `METADATA_SCHEMA_VERSION` 并同时提供从上一版本自动升级的步骤（见第一节第 12 条）：升级前保留原字节备份，转换后原子写回；基线之前的版本明确拒绝；未知或未来版本不得降级，用户观察权限不得猜测 | [`session-metadata-migrations.md`](docs/contracts/session-metadata-migrations.md) |
| 修改应用 SQLite 数据库结构 | 同时修改当前 DDL 并在升级链末尾追加一步，版本由链长度派生；已有步骤不改；升级前备份、单事务执行并校验，升级结果须与新建库结构一致；未知字段映射必须停止 | [`debug-database-maintenance.md`](docs/contracts/debug-database-maintenance.md) |
| 修改 `shell_command`、`terminal_session` 或命令会话状态 | `timeout_ms` 省略表示无限等待；`shell_command` 输出写入会话滚动日志、只返回末尾预算内的完整行，不因输出量终止命令，较早的行经 `shell_job` 读取；只有插队把前台命令转入后台，排队不影响；`shell_job` 不经判定与复核；内联输出超过 `200000` 字节转到 `.vulcan/temp/` 分页文件；`terminal_session.read` 是轮询不是事件推送；`cwd` 只在 `start` 生效 | [`tooling-and-terminal-runtime.md`](docs/contracts/tooling-and-terminal-runtime.md) |
| 修改权限模式、工具权限闸门、判定模型、复核 LLM、用户审批或其设置界面 | 管线固定为模式闸门 → 确定性规则 → 判定模型 → 复核 LLM → 用户，任何错误都不放行，放行只对本次调用有效；判定与复核只用于自动审批模式，无人值守只属于自动审批且切换模式即关闭；无人值守会话永不询问用户，复核未放行即拒绝；高风险或判定拦截项不能由单层放行；模型与后端是系统级，项目配置只保存类别档位；只有显式选择写入判定设置 | [`permission-modes-and-judge.md`](docs/contracts/permission-modes-and-judge.md) |
| 修改 `ask`、提问状态机、Ask WebUI 或 Markdown 预览/渲染 | 模型可见提问工具只有 `ask`，不保留 `question` 别名；必须复用共享 `QuestionRuntime`，刷新或流式启动不得丢弃等待中的问题；Ask 是会话内非模态面板，不得劫持其他窗口键盘；会话 Markdown 复用当前 `conversation-markdown` 链路，不建立第二套解析器 | [`ask-and-markdown-interaction.md`](docs/contracts/ask-and-markdown-interaction.md) |
| 编写或修改插件界面挂载、设置版面或插件 UI 模块 | 设置页只用 `kind: settings` 声明式版面，不在模块中手写设置表单；模块页面由 `sdk.components` 页面套件组成，不注入样式、不操作 DOM、不写颜色字面量，`className` 只用 `plugin-host-components.css` 词汇 | [`plugin-ui-authoring.md`](docs/contracts/plugin-ui-authoring.md) |
| 修改回答模式、`ui-*` 回答组件语法或其 WebUI/TUI 渲染 | 组件语法唯一权威是 `agent-prompts/answer-mode-interactive.md`；WebUI 与 TUI 渲染器必须同步且只渲染已闭合围栏；回答模式是新会话物化时复制的快照，修改全局默认不影响已有会话 | [`answer-mode-and-components.md`](docs/contracts/answer-mode-and-components.md) |
| 修改专职会话（专职助手）的元数据、记忆锁定、请求组成、冻结设置或其界面 | 只能在新建时选择，与普通会话互不转换；基础提示词创建后永不修改；锁定期间已结束的回合不进入 Provider 请求但照常显示；锁定/解锁只在回合之间；冻结设置在首个 `ApiStarted` 之后一律拒绝修改；不使用子代理、上下文压缩与 VMM 记忆 | [`dedicated-sessions.md`](docs/contracts/dedicated-sessions.md) |
| 修改会话标题生成、其开关、模型与思考设置或结果提示 | 开关缺省开启且只在内存中补默认值；只在标题仍为创建时的截断标题时写入，手动重命名优先；失败不重试、不换模型，按模型提示；未指定模型时用会话所选模型；用量记入 `vulcan-code-session-title` | [`session-title-generation.md`](docs/contracts/session-title-generation.md) |
| 修改知识库内容、历史、索引、套件、四工具、授权或其界面 | 人工只管理生命周期，AI 工具管理文档及目录内容；写入为 `Ungoverned` 且计划模式禁用；历史永久保留，还原只由人工确认并追加新变更；模式归库，付费查询不随刷新自动重放；旧库、套件及旧选择字段明确拒绝 | [`knowledge-base.md`](docs/contracts/knowledge-base.md) |
| 修改 Markdown 记忆模式、记忆模式切换、三工具、注入快照或其界面 | 记忆只存用户目录，绝不写项目目录；读取绝不改写文件，修改已有节点必须带 `expectedRevision` 且整批原子写入；快照走锁定基线，只在新会话与压缩后刷新；非 `vmm` 模式只在内存中视 VMM 为关闭，不改写 VMM 配置或任一后端数据；`memory_write` 在子代理与计划模式不可用；查询不依赖 codekit | [`markdown-memory.md`](docs/contracts/markdown-memory.md) |
| 修改代码导航、代码检索或其工具暴露链 | 代码导航使用 CodeKit 与实时工作树；不得新增主机预建整库代码索引或内置代码向量检索；语义代码检索通过外部 MCP 接入，概念说明由知识库笔记承担 | [`code-navigation.md`](docs/contracts/code-navigation.md) |
| 修改子代理模型白名单、派生模型校验或 `agent_orchestration_info` 模型列表 | 包含调用模型默认勾选、可取消；只有系统与会话两级，完整会话策略缺失即跟随系统；有效可用模型为空时不注册子代理专用工具；所有新派生按最终模型校验，已建立子代理不受后续变化影响；超出范围直接拒绝，不静默替换；AI 只看到生效范围及用户说明；旧会话策略按已知语义备份升级，损坏及未来版本明确报错 | [`subagent-model-allowlist.md`](docs/contracts/subagent-model-allowlist.md) |
| 修改对外 MCP 服务（`/mcp` 端点、客户端令牌与授权、MCP 工具、媒体任务或其设置界面） | 默认回环；显式配置本机私有 IP 后，在独立监听器上仅提供 `/mcp`，校验实际绑定地址；拒绝带 `Origin` 的 MCP 调用；令牌只存摘要、只在签发时显示一次，TUI 不签发；写权限依赖读取，范围外会话按不存在处理，工具按授权暴露；权限审批永远不能经 MCP 放行；MCP 提交为后台激活，不改变 WebUI 选中与输入区控件；媒体只开放授权清单内的图片与视频目标，多账号歧义直接拒绝 | [`mcp-service.md`](docs/contracts/mcp-service.md) |
| 修改反馈、公告、个人消息、消息中心、`feedback` 工具、本机修复（`vulcan-self-fix` 与按需技能）或其界面 | 只有用户能发送：先在本机过滤并预览精确请求体，发送只接受该预览的 `draftId` 与摘要，内容变化必须重新预览；AI 工具只起草、永不发送；过滤结果只报类别次数，不保存原文；边界值只在 `vulcan-feedback` 的 `limits.rs` 定义；公告定向与时间窗口在客户端判断，接收开关缺省开启且只在内存中补默认值；用户中心来源覆盖只在 Debug 构建且只接受回环地址；本机修复目录每次由用户选择、不覆盖非空的非检出目录，准备时不克隆；按需技能只能由新会话的会话层开关开启 | [`feedback.md`](docs/contracts/feedback.md) |
| 修改 AI 配置工具（`mcp_config`、`provider_config`）、其预览或审批卡 | 只走设置页的同一提交函数与请求类型；密钥绝不经过参数，API Key 只从 `api_key_env` 指名的 Vulcan 变量复制，已有 MCP 密钥保留不显示；完全权限以外一律直接问用户，绝不交给判定模型或复核 LLM，无人值守拒绝；预览出错即拒绝；派生代理与计划模式只能 `list` | [`ai-configuration-tools.md`](docs/contracts/ai-configuration-tools.md) |
| 修改环境变量的存储、`env` 工具、注入（命令/终端/MCP）、取值请求或其界面 | 密钥值永不返回给 AI 或界面，工具结果按登记值脱敏；用户输入的值只经 `service_submit_environment_values` 存储，绝不经过提问回复；会话变量只写会话侧车 `environment.json`，全局与项目变量只在应用数据库；存储只做简单遮蔽而非加密；保留名禁止存储；MCP 只见全局层；终端在 `start` 时固定环境；不得修改系统环境 | [`environment-variables.md`](docs/contracts/environment-variables.md) |
| 修改 `tool_chain` 工具、其可链接范围、系统/会话开关或工具链卡 | 链本身不审批，每一步单独走计划模式闸门与权限管线，任一步被拒或用户停止即停止，`continue_on_error` 不能放行；`shell_command` 的 `command` 只接受数字与布尔表达式值，文本走 `stdin`；步骤取值进入表达式前按直接调用同样脱敏，原始流只在内存中；只有 `CHAINABLE_TOOL_IDS` 列出的原生工具可链接且须逐个列在工具描述中，MCP、LuaSkills 与其他工具永不可链接；用法只写在工具描述中，中途切换须用户确认打破上下文，之后只追加 `dynamic.tool_chain` 变更消息；步数范围只在 `vulcan-tool-chain` 定义 | [`tool-chain.md`](docs/contracts/tool-chain.md) |
| 修改会话临时 MCP（`mcp_connect`、`mcp_tools`、`mcp_call`、会话连接注册表）或其权限分类 | 只有三个固定工具，被连接服务器的工具不进入工具清单；连接属于根会话，子代理可用不可开关；绝不写配置、绝不自动重连，Core 重启后明确报错；归档即关闭；stdio 连接按执行命令审批，http/sse 为 Opaque，调用按工具名只读启发式；密钥只经环境变量名取值，不接受字面令牌或请求头；调用前按输入 Schema 校验；启动边界复用已配置服务器的常量 | [`session-mcp.md`](docs/contracts/session-mcp.md) |
| 修改应用内更新（`vulcan-app-update`、更新 RPC 与事件、启动器试运行与回退、安装包静默参数）或其界面 | 更新逻辑只在 Core，客户端只显示快照与确认；一次只运行一个操作；只接受签名校验通过且高于当前的版本；不可更新时只给原因、不提供操作；设置默认值只在内存中补全；尝试上限只在 `MAX_STARTUP_ATTEMPTS` 定义并随试运行标记写出；启动器、安装器模板或安装布局变化必须递增 `installEpoch` | [`app-updates.md`](docs/contracts/app-updates.md) |
| 修改 CI 或发布工作流的运行器、自托管池、`runners.yml`、`self-hosted-workspace` 或运行器注册脚本 | 池只在 `ci-runners.mjs` 的 `POOLS` 定义、标签只由 `poolLabel` 生成；只有 `ci.yml` 与 `release.yml` 使用池；Linux 机器必须是 glibc 2.35 的 Ubuntu 22.04，`linux-arm64` 只能由原生 arm64 机器服务，除 Windows 签名作业外池作业不得使用密钥；`auto` 无可用运行器或无法查询时回退到托管镜像；每个可能进入池的作业都以 `clean: false` 检出并执行 `prepare`，只保留 `target/`、`third_party/` 与 `.cargo/protoc/`，`third_party/` 下的安装器必须按锁定版本或摘要识别已有内容；注册令牌只经标准输入传递，绝不打印 | [`self-hosted-runners.md`](docs/contracts/self-hosted-runners.md) |
| 修改界面文案、语言清单或语言匹配规则 | 唯一权威是 `crates/vulcan-i18n/catalogs/`；任何界面不得另建语言列表、匹配规则或文案表副本；默认语言补全一切，非默认语言不得有额外键，占位符必须一致 | [`shared-language-catalogs.md`](docs/contracts/shared-language-catalogs.md) |
| 提升产品版本号或编写更新记录（`crates/vulcan-runtime-assets/resources/changelog/`） | 新版本加在 `releases.json` 顶部且等于 `product.json` 的版本，每种注册语言各写一份说明，缺一种即 `make check` 失败、不回退；说明可用 `ui-*` 组件但禁用 `ui-code`；未发布时日期为 `null`，发布当天填写 | [`shared-language-catalogs.md`](docs/contracts/shared-language-catalogs.md) |
| 修改终端客户端 TUI（`apps/vulcan-code-tui`） | 先读该目录的 `AGENTS.md`；服务调用一对一镜像 WebUI 函数、方法与参数；服务发现令牌不得出现在日志、错误、`Debug` 或命令输出中；验证只用模拟后端或本地合成服务，不对真实服务执行有副作用或付费的操作 | [`tui-design.md`](docs/contracts/tui-design.md)、[`tui-service-adaptation.md`](docs/contracts/tui-service-adaptation.md) |
| 修改 LuaSkills 版本、技能配置、Schema、宿主注入或管理链路 | 版本以根 `Cargo.toml` 与 `Cargo.lock` 为准；实现以 `luaskills_runtime/` 与 `tooling/bridge/` 当前源码为准 | [`luaskills-skill-config-guide.md`](docs/contracts/luaskills-skill-config-guide.md) |
| 修改 luaskills-debug 安装器、`luaskills_debug` 工具、调试 Lua 技能页面或 `luaskills-dev` 技能 | 只有一个安装器，页面、TUI 与工具共享同一 Core 任务；系列派生自内嵌 `luaskills` 版本，不匹配直接报错；校验和不符即失败；`install` 为 `Opaque`、计划模式只允许 `status`、派生代理不得安装 | [`luaskills-debug-tool.md`](docs/contracts/luaskills-debug-tool.md) |
| 新增、迁移或维护系统供应商、模型协议、Provider Tool、媒体扩展 | **字段形状的权威是 Schema 与 Rust 编译器的共同校验结果，不是文档**；供应商事实只通过受签名 JSON 发布 | 参考手册（非契约）：[`adding-system-providers.md`](docs/contracts/adding-system-providers.md)、[`provider-manifest-authoring.md`](docs/contracts/provider-manifest-authoring.md) |
| 修改核心模型清单（`core-models.json`）、`core_model_ref`、其编译与 Index 固定或公共模型目录生成 | 核心只放模型级字段，结构化输出、提示缓存、原生工具、参数与 Profile 留在供应商清单；规则只用显式 `core_model_ref` 引入，不按 matcher 推断；与继承值相同的覆盖直接拒绝，改写核心字段必须带证据；随包与远端 Index 都固定唯一核心清单，不符即整个代际失败；公共模型目录只由核心生成；核心上限让位于实时发现上报的上限 | [`provider-manifest-authoring.md`](docs/contracts/provider-manifest-authoring.md) 第 4.1 节 |
| 维护 APIKEY.FAN（`apikeyfan`）的图片、视频声明、媒体入口门控或证据引用 | 图片/视频模型**只列入媒体入口**的定死目录，不混入对话入口；该目录成员即媒体可用性的权威依据，媒体目标门控指向目录内模型自身 ID，启用由用户在该列表中按模型选择。「按 Key 有效模型集合（如含 `gpt-5.6`）推断生图能力」的旧规则已废弃，不得恢复。带参考图的生成与带 `mask` 的编辑均未验证，禁止据接口形态反推 | [`apikeyfan-verified-media-facts.md`](docs/contracts/providers/apikeyfan-verified-media-facts.md) |

## 三、文档维护规则

- 专项契约变化时，同步更新对应按需文档和源码测试；不要把完整实现细节复制回 `AGENTS.md`。
- 链接目标已经删除、移动或与当前源码不一致时，必须在同一任务中修正或移除链接。
- 已完成计划可以保存决策证据，但不能作为当前运行时契约的唯一来源。
- 复述上游契约的章节必须标注契约归属与同步触发点；上游版本升级时必须回读源码同步该章节，不得让
  转录内容成为无法在仓库内验证的第二权威。

## 四、测试与构建资源约束

1. **默认并发上限。** 仓库 `.cargo/config.toml` 将 Cargo 编译并发限制为 `build.jobs = 16`（同时是 rustc 并行代码生成线程上限），常规 Rust 测试 harness 限制为 `RUST_TEST_THREADS = 4`；不得在验证命令中无故移除或绕过这两个默认值。
2. **nextest 约束。** `.config/nextest.toml` 将默认 `test-threads` 限制为 4；使用 nextest 时保留该配置，若临时提高并发必须明确说明原因与资源风险。
3. **共享资源测试必须串行。** 涉及共享 Provider Manifest、服务内核注册表、端口或其他进程级资源的测试，使用 `--test-threads=1`；nextest 使用 `cargo nextest run --test-threads=1`，避免并行测试互相争用导致假失败。
4. **优先小范围验证。** 修改后先执行目标 crate 的 `cargo check` 或定向测试，再决定是否运行工作区级测试；工作区全量测试可能同时启动大量测试进程，不得默认无约束执行。`cargo check -p <crate>` 不检查测试目标，涉及结构体字段、公开签名或测试代码变更时必须加 `--all-targets` 或直接运行定向测试，否则测试目标可能长期无法编译而不被发现。
5. **doctest 单独执行。** `cargo nextest` 不覆盖 doctest；需要验证文档测试时必须额外执行 `cargo test --doc`。
6. **新环境入口。** 新开发环境优先执行 `make init-system`，不要要求会话手工拼接宿主、Lua、VMM 和 Rust 测试工具安装命令；初始化入口的变更必须同步更新 `docs/contracts/development-environment.md`。
7. **测试断言不得绑定会演进的结构位置。** 断言不得硬编码会随数据增删而移动的下标、序号或行号；需要定位时按特征查找，失败信息必须点明期望值可能已过期，避免把数据演进误判为资源缺失。
8. **测试只约束行为与格式，不约束内容。** 仅为开发期调试而写的测试完成后删除；保留的测试必须约束行为或格式（如 JSON 是否符合 Schema），不得锁定内容快照（如目录数据黄金文件、摘要值）、`include_str!` 源码文本守卫或 AI/用户文案的精确措辞。约束格式契约的线协议、持久化与指纹黄金值可以保留；代码结构规则使用真实机制表达（如各 crate 的 `clippy.toml` `disallowed-methods`、模块可见性）。遗留的中文文案断言由 `make check` 中的 `scripts/wording-assertions.mjs` 按文件棘轮限制，只减不增；新断言改为断言错误码、目录键或测试标识。
