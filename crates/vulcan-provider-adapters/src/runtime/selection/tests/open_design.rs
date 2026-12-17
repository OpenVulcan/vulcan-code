//! Production request regressions for OpenDesign's verified Chat, Responses and Messages routes.
//! OpenDesign 已验证 Chat、Responses 与 Messages 线路的生产请求回归测试。

use crate::execution::ProviderExecutionClient;
use crate::execution::test_support::minimal_request;
use crate::runtime::PublicAiRuntime;
use crate::runtime::test_support::{connection, install_source_catalog, with_protocol_variants};
use crate::{PersistedAiConfiguration, parse_openai_model_catalog};
use serde_json::{Value, json};
use std::sync::Arc;
use vulcan_ai_contract::{
    ContentItem, MessageRole, ReasoningEffort, ResourceKind, ResourceReference, ResourceSourceKind,
};
use vulcan_llm_core::{
    ANTHROPIC_MESSAGES_PROFILE_ID, OPENAI_CHAT_PROFILE_ID, OPENAI_RESPONSES_PROFILE_ID,
    ProtocolRegistry,
};

/// Returns an offline client using the registered production encoders; takes no parameters.
/// 返回使用已注册生产编码器的离线客户端；无参数。
fn client() -> ProviderExecutionClient {
    ProviderExecutionClient::new(
        reqwest::Client::new(),
        Arc::new(ProtocolRegistry::first_batch().expect("registered profiles")),
    )
}

/// Activates an isolated runtime for the supplied discovered `model_ids`; returns its configuration too.
/// 为传入的已发现 `model_ids` 激活隔离运行时，同时返回对应配置。
fn open_design_runtime(model_ids: &[&str]) -> (PublicAiRuntime, PersistedAiConfiguration) {
    open_design_runtime_with_discovery(
        model_ids,
        json!({"data": model_ids.iter().map(|id| json!({"id": id})).collect::<Vec<_>>()}),
        &[
            OPENAI_CHAT_PROFILE_ID,
            OPENAI_RESPONSES_PROFILE_ID,
            ANTHROPIC_MESSAGES_PROFILE_ID,
        ],
    )
}

/// Apply discovery metadata before freezing a single protocol's capabilities.
/// 单协议测试在冻结能力前应用发现元数据。
fn open_design_runtime_with_discovery(
    model_ids: &[&str],
    discovery: Value,
    protocols: &[&str],
) -> (PublicAiRuntime, PersistedAiConfiguration) {
    // Load the bundled manifest through the same registry as production startup.
    // 通过与生产启动相同的注册表加载内置清单。
    let runtime = PublicAiRuntime::unavailable().expect("isolated provider runtime");
    // This in-memory connection contains references only and never reads a real credential.
    // 内存连接只包含引用，绝不读取真实凭据。
    let mut account = connection("open-design-test");
    account.provider_id = String::from("open-design");
    account.service_entry_id = String::from("design-plan");
    // Enable only the supplied synthetic discovery results for the test account.
    // 仅为测试账号启用传入的合成发现结果。
    let mut configuration = PersistedAiConfiguration::default();
    configuration
        .connection_graph
        .add_connection(&runtime.providers().expect("provider registry"), account)
        .expect("OpenDesign connection");
    for model_id in model_ids {
        configuration.set_model_enabled("open-design", model_id, true);
    }
    let mut discovered = parse_openai_model_catalog("open-design-test", 1, &discovery.to_string())
        .expect("synthetic discovery catalog");
    if let [protocol] = protocols {
        let manifests = runtime.bundled_manifests.read().expect("bundled manifests");
        crate::discovery::enrich_compatible_model_catalog_with_manifest(
            "open-design",
            "design-plan",
            Some("api-key"),
            protocol,
            &mut discovered,
            manifests
                .manifest("open-design")
                .expect("OpenDesign manifest"),
        );
    }
    let catalog = with_protocol_variants(discovered, protocols);
    install_source_catalog(&runtime, catalog.clone());
    runtime
        .replace_catalog(catalog)
        .expect("catalog installation");
    runtime
        .reapply_model_catalog_overlays(&configuration)
        .expect("manifest-backed catalog activation");
    (runtime, configuration)
}

/// Checks model-scoped reasoning projection and streaming fields; returns unit on success.
/// 检查模型作用域的思考投影与流式字段；验证成功返回单元值。
#[test]
fn open_design_projects_reasoning_without_affecting_other_models() {
    // One account must resolve an independent frozen projection for each model.
    // 同一账号必须为每个模型解析独立冻结的投影。
    let (runtime, configuration) = open_design_runtime(&[
        "deepseek-v4.1-flash",
        "deepseek-v4.1-flash-1214",
        "mimo-v2.6-pro",
    ]);
    // Reuse the production encoder without dispatching any paid requests.
    // 复用生产编码器，不发送任何付费请求。
    let client = client();
    // Each case checks a wire behavior, not a snapshot of the model directory.
    // 每个用例检查线路行为，不锁定模型目录内容快照。
    let cases = [
        ("deepseek-v4.1-flash", ReasoningEffort::High, Some("high")),
        (
            "deepseek-v4.1-flash-1214",
            ReasoningEffort::Max,
            Some("max"),
        ),
        ("mimo-v2.6-pro", ReasoningEffort::None, Some("none")),
    ];
    for (model_id, effort, wire_effort) in cases {
        // Production selection applies model-owned profile references to the route.
        // 生产选择链把模型持有的 Profile 引用应用到线路。
        let selection = runtime
            .resolve_connection_model_selection(
                &configuration,
                "open-design-test",
                "open-design",
                model_id,
            )
            .expect("model selection must resolve from the manifest");
        assert_eq!(
            selection.route.protocol_route.protocol_profile_id,
            OPENAI_CHAT_PROFILE_ID
        );
        // Model identity and user effort enter through the public execution request.
        // 模型身份与用户思考档位通过公共执行请求进入。
        let mut request = minimal_request();
        request.model_id = model_id.to_string();
        request.reasoning_effort = Some(effort);
        // Exercise the same profile selection and projection used before HTTP dispatch.
        // 执行 HTTP 分派前使用的同一 Profile 选择和投影流程。
        let encoded = client
            .encode_request(&selection.route, &request)
            .unwrap_or_else(|error| panic!("{model_id}: {error:?}"));
        assert_eq!(
            encoded.body.get("reasoning_effort"),
            wire_effort.map(Value::from).as_ref(),
            "reasoning projection for {model_id}"
        );
        assert_eq!(encoded.body["model"], model_id);
        assert_eq!(encoded.body["stream"], true);
        assert_eq!(encoded.body["stream_options"]["include_usage"], true);
        // The production internal-Responses conversion maps the output limit to Chat max_tokens.
        // 生产内部 Responses 转换把输出上限映射为 Chat 的 max_tokens。
        assert_eq!(
            encoded.body["max_tokens"],
            json!(request.output_token_limit)
        );
        assert!(encoded.body.get("max_completion_tokens").is_none());
        assert_eq!(request.reasoning_effort, Some(effort));
    }
}

/// A final budget of 32000 can be a real context remainder, even on a route with a legacy default.
/// 即使线路有旧默认值映射，最终预算 32000 也可能是真实剩余空间。
#[test]
fn open_design_flash_1214_preserves_final_output_budget() {
    let flash = "deepseek-v4.1-flash";
    let target = "deepseek-v4.1-flash-1214";
    let (runtime, configuration) = open_design_runtime_with_discovery(
        &[flash, target],
        json!({"data": [{"id": flash}, {"id": target, "max_completion_tokens": 32000, "metadata": {"output_budget": 32000}}]}),
        &[OPENAI_CHAT_PROFILE_ID],
    );
    let client = client();
    for model_id in [target, flash] {
        let selection = runtime
            .resolve_connection_model_selection(
                &configuration,
                "open-design-test",
                "open-design",
                model_id,
            )
            .expect("OpenDesign model selection");
        let maximum = selection
            .model
            .capabilities
            .output_limit
            .expect("model output limit");
        for limit in [maximum, 32_000, 512] {
            let mut request = minimal_request();
            request.model_id = model_id.to_owned();
            request.reasoning_effort = Some(ReasoningEffort::High);
            request.output_token_limit = Some(limit);
            let encoded = client
                .encode_request(&selection.route, &request)
                .expect("Chat request");
            assert_eq!(encoded.body["max_tokens"], limit, "{model_id} at {limit}");
            assert_eq!(encoded.body["reasoning_effort"], "high");
            assert!(encoded.body.get("max_completion_tokens").is_none());
        }
    }
}

/// One routing case: model, requested effort, expected route profile and a check of the encoded body.
/// 一个线路用例：模型、请求的思考档位、期望线路配置以及对已编码请求体的检查。
type RouteCase = (&'static str, ReasoningEffort, &'static str, fn(&Value));

/// Checks that GPT uses Responses and Claude uses Messages with their own effort shapes; returns unit on success.
/// 检查 GPT 走 Responses、Claude 走 Messages 且各自使用自身思考形状；验证成功返回单元值。
#[test]
fn open_design_routes_gpt_to_responses_and_claude_to_messages() {
    let client = client();
    let check_responses = |body: &Value| {
        assert_eq!(body.pointer("/reasoning/effort"), Some(&json!("high")));
        assert!(body.get("reasoning_effort").is_none());
    };
    let check_messages = |body: &Value| {
        assert_eq!(body.pointer("/thinking/type"), Some(&json!("adaptive")));
        assert_eq!(body.pointer("/output_config/effort"), Some(&json!("high")));
    };
    let cases: &[RouteCase] = &[
        (
            "gpt-6-luna",
            ReasoningEffort::High,
            OPENAI_RESPONSES_PROFILE_ID,
            check_responses,
        ),
        (
            "gpt-6.3-astra",
            ReasoningEffort::High,
            OPENAI_RESPONSES_PROFILE_ID,
            check_responses,
        ),
        (
            "claude-haiku-5.5",
            ReasoningEffort::High,
            ANTHROPIC_MESSAGES_PROFILE_ID,
            check_messages,
        ),
        (
            "claude-opus-4.8",
            ReasoningEffort::High,
            ANTHROPIC_MESSAGES_PROFILE_ID,
            check_messages,
        ),
        (
            "claude-haiku-5.5",
            ReasoningEffort::None,
            ANTHROPIC_MESSAGES_PROFILE_ID,
            |body| {
                assert_eq!(body.pointer("/thinking/type"), Some(&json!("disabled")));
                assert!(body.pointer("/output_config/effort").is_none());
            },
        ),
    ];
    let mut models: Vec<_> = cases.iter().map(|case| case.0).collect();
    models.sort_unstable();
    models.dedup();
    let (runtime, configuration) = open_design_runtime(&models);
    for &(model_id, effort, protocol, check) in cases {
        let selection = runtime
            .resolve_connection_model_selection(
                &configuration,
                "open-design-test",
                "open-design",
                model_id,
            )
            .expect("model selection must resolve from the manifest");
        assert_eq!(
            selection.route.protocol_route.protocol_profile_id, protocol,
            "{model_id}"
        );
        if protocol == OPENAI_RESPONSES_PROFILE_ID {
            assert!(
                !selection
                    .model
                    .capabilities
                    .input_resources
                    .contains(&ResourceKind::Audio)
            );
        }
        let mut request = minimal_request();
        request.model_id = model_id.to_string();
        request.reasoning_effort = Some(effort);
        let encoded = client
            .encode_request(&selection.route, &request)
            .unwrap_or_else(|error| panic!("{model_id}: {error:?}"));
        assert_eq!(encoded.body["model"], model_id);
        let output_field = if protocol == OPENAI_RESPONSES_PROFILE_ID {
            "max_output_tokens"
        } else {
            "max_tokens"
        };
        assert_eq!(
            encoded.body[output_field].as_u64(),
            request.output_token_limit,
            "{model_id}"
        );
        check(&encoded.body);
    }
}

/// Checks declared media wire shapes and private-path isolation; returns unit on success.
/// 检查已声明媒体线路的编码形状与私有路径隔离；验证成功返回单元值。
#[test]
fn open_design_encodes_declared_media_without_private_paths() {
    // These synthetic bytes check serialization, while live acceptance is recorded separately.
    // 合成字节只检查序列化，真实网关验收另行记录。
    let cases = [
        (
            "deepseek-v4.1-flash-1214",
            ResourceKind::Image,
            "image/png",
            "image_url",
            "/image_url/url",
            json!("data:image/png;base64,aGVsbG8="),
        ),
        (
            "deepseek-v4.1-flash",
            ResourceKind::Image,
            "image/png",
            "image_url",
            "/image_url/url",
            json!("data:image/png;base64,aGVsbG8="),
        ),
        (
            "minimax-m4",
            ResourceKind::Image,
            "image/png",
            "image_url",
            "/image_url/url",
            json!("data:image/png;base64,aGVsbG8="),
        ),
        (
            "gemini-3.8-flash",
            ResourceKind::File,
            "application/pdf",
            "file",
            "/file/file_data",
            json!("data:application/pdf;base64,aGVsbG8="),
        ),
        (
            "gemini-4-carbon",
            ResourceKind::File,
            "application/pdf",
            "file",
            "/file/file_data",
            json!("data:application/pdf;base64,aGVsbG8="),
        ),
        (
            "claude-haiku-5.5",
            ResourceKind::File,
            "application/pdf",
            "document",
            "/source/data",
            json!("aGVsbG8="),
        ),
        (
            "mimo-v2.6-pro",
            ResourceKind::Audio,
            "audio/wav",
            "input_audio",
            "/input_audio",
            json!({"data": "aGVsbG8=", "format": "wav"}),
        ),
    ];
    // Discover exactly the model identities exercised by the media cases.
    // 只发现媒体用例实际覆盖的模型身份。
    let model_ids: Vec<_> = cases.iter().map(|(model_id, ..)| *model_id).collect();
    // Production selection freezes the model-specific resource constraints as well as the route.
    // 生产选择链同时冻结模型专属资源约束与线路。
    let (runtime, configuration) = open_design_runtime(&model_ids);
    // Keep one encoder for all supported media families.
    // 对所有支持的媒体族复用同一编码器。
    let client = client();
    for (model_id, kind, mime, block_type, pointer, expected) in cases {
        // Resolve the exact model rather than applying a generic protocol-only route.
        // 解析精确模型，而不是应用仅含通用协议的线路。
        let selection = runtime
            .resolve_connection_model_selection(
                &configuration,
                "open-design-test",
                "open-design",
                model_id,
            )
            .expect("media model selection");
        // Host-only paths deliberately accompany the valid inline resource source.
        // 有效内联资源来源有意携带仅供宿主使用的路径。
        let resource = ResourceReference {
            id: String::from("open-design-media"),
            kind,
            media_type: Some(mime.to_string()),
            source_kind: ResourceSourceKind::InlineData,
            file_name: Some(String::from("document.pdf")),
            image_detail: None,
            resource_path: Some(String::from(".vulcan/attachments/private-owner")),
            local_path: Some(String::from("D:/private-owner/media")),
            url: Some(format!("data:{mime};base64,aGVsbG8=")),
        };
        // Select the user message by role so fixture growth cannot move the assertion target.
        // 按角色选择用户消息，避免夹具增长改变断言目标。
        let mut request = minimal_request();
        request.model_id = model_id.to_string();
        request
            .messages
            .iter_mut()
            .find(|message| message.role == MessageRole::User)
            .expect("request fixture must contain a user message")
            .content
            .push(ContentItem::Resource { resource });
        // Preserve a before-image to detect accidental mutation during projection.
        // 保留投影前镜像，检查投影期间是否意外修改请求。
        let before = serde_json::to_value(&request).expect("request serialization");
        // Encode using the manifest route rather than a test-only media converter.
        // 使用清单线路编码，不使用测试专属媒体转换器。
        let encoded = client
            .encode_request(&selection.route, &request)
            .unwrap_or_else(|error| panic!("{model_id}: {error:?}"));
        // Locate the semantic media block without depending on an array position.
        // 按语义定位媒体内容块，不依赖数组位置。
        let block = encoded.body["messages"]
            .as_array()
            .expect("encoded messages")
            .iter()
            .find(|message| message["role"] == "user")
            .expect("encoded user message")["content"]
            .as_array()
            .expect("multimodal content")
            .iter()
            .find(|part| part["type"] == block_type)
            .expect("declared media block must survive projection");
        assert_eq!(block.pointer(pointer), Some(&expected), "{model_id}");
        assert!(!encoded.body.to_string().contains("private-owner"));
        assert!(!encoded.body.to_string().contains("resource_path"));
        assert_eq!(
            serde_json::to_value(&request).expect("request serialization"),
            before
        );
    }
}

/// Checks the effective MiniMax M4 input capabilities after OpenDesign discovery; takes no parameters and returns unit.
/// 检查 OpenDesign 发现后的 MiniMax M4 生效输入能力；无参数，返回单元值。
#[test]
fn open_design_minimax_m4_discovery_exposes_image_input() {
    // Reproduce the gateway's enabled model record with its text-only architecture metadata.
    // 复现网关已启用模型条目及其纯文本架构元数据。
    let mut catalog = parse_openai_model_catalog(
        "open-design-test",
        1,
        r#"{"data":[{"id":"minimax-m4","enabled":true,"architecture":{"input_modalities":["text"],"output_modalities":["text"]}}]}"#,
    )
    .expect("MiniMax M4 discovery response");
    // Keep the manifest loading and catalog enrichment on the production paths.
    // 使用生产链路加载清单并补全目录。
    let runtime = PublicAiRuntime::unavailable().expect("isolated provider runtime");
    // The bundled catalog holds both the OpenDesign rule and its compiled core inheritance.
    // 随包目录持有 OpenDesign 规则及已编译的核心模型继承结果。
    let manifests = runtime.bundled_manifests.read().expect("bundled manifests");
    crate::discovery::enrich_compatible_model_catalog_with_manifest(
        "open-design",
        "design-plan",
        Some("api-key"),
        OPENAI_CHAT_PROFILE_ID,
        &mut catalog,
        manifests
            .manifest("open-design")
            .expect("OpenDesign manifest"),
    );
    // Use the exact model identifier so the test survives catalog growth.
    // 按精确模型标识定位，避免测试受目录扩展影响。
    let model = catalog
        .models
        .iter()
        .find(|model| model.id == "minimax-m4")
        .expect("discovered MiniMax M4");
    assert!(
        model
            .capabilities
            .input_resources
            .contains(&ResourceKind::Image)
    );
}

/// Returns the sorted OpenDesign image target ids available to one runtime and configuration.
/// 返回某运行时与配置可用的 OpenDesign 生图目标 ID（已排序）。
fn open_design_image_targets(
    runtime: &PublicAiRuntime,
    configuration: &PersistedAiConfiguration,
) -> Vec<String> {
    let mut ids = runtime
        .available_provider_tool_targets(configuration)
        .expect("tool target listing")
        .into_iter()
        .filter(|available| available.target.provider_id == "open-design")
        .map(|available| available.target.target_id)
        .collect::<Vec<_>>();
    ids.sort();
    ids
}

/// Checks that image targets follow the plan-filtered catalog; returns unit on success.
/// 检查生图目标遵循按套餐过滤的目录；验证成功返回单元值。
#[test]
fn open_design_image_targets_follow_the_plan_filtered_catalog() {
    // A Go catalog lists chat models only, so no image target may be offered.
    // Go 目录只列出对话模型，因此不得提供任何生图目标。
    let (runtime, configuration) = open_design_runtime(&["deepseek-v4.1-flash", "gpt-6-luna"]);
    assert!(open_design_image_targets(&runtime, &configuration).is_empty());

    // An entitled catalog offers its image models, still off until the account opts in.
    // 有权限的目录提供其生图模型，账号勾选前仍保持关闭。
    let (runtime, mut configuration) =
        open_design_runtime(&["deepseek-v4.1-flash", "gpt-image-2", "seedream-5.0"]);
    assert!(open_design_image_targets(&runtime, &configuration).is_empty());
    for model_id in ["gpt-image-2", "seedream-5.0", "nano-banana-2"] {
        configuration.set_connection_model_enabled("open-design-test", model_id, true);
    }
    runtime
        .reapply_model_catalog_overlays(&configuration)
        .expect("explicit opt-in rebuilds effective catalogs");
    // Opting into an image model the plan does not list exposes nothing for it.
    // 勾选套餐目录未列出的生图模型不会为其暴露目标。
    assert_eq!(
        open_design_image_targets(&runtime, &configuration),
        ["gpt-image-2.generate", "seedream-5.0.generate"]
    );
}
