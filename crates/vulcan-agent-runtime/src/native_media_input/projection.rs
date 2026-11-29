//! Native media admission and ordered projection for V1 dispatch and compaction.
//! V1 请求和上下文压缩共用的原生媒体准入与有序投影。

use super::*;
use crate::agent_runtime::events::ProviderRequestMediaContext;
use base64::Engine;
use vulcan_ai_contract::{AiMessage, ContentItem, MessageRole, ResourceSourceKind};
use vulcan_provider_adapters::{
    MediaDeliveryDecision, MediaDeliveryOrigin, MediaDeliveryPlanner, MediaDeliveryPurpose,
    MediaDeliveryTarget,
};

/// Projects native tool envelopes in `messages` using exact frozen `context`; no file or network I/O occurs.
/// 使用精确冻结`context`投影`messages`中的原生工具信封；不执行文件或网络IO。
/// Keeps user-owned media intact and spends only its remaining encoded budget on tool-owned content.
/// 保持用户持有的媒体不变，仅将其剩余编码预算用于工具持有内容。
/// Returns ordered messages with media after the complete consecutive tool-result batch, or a validation error.
/// 返回完整连续工具结果批次之后附带媒体的有序消息，或校验错误。
pub fn project_native_media_messages(
    messages: &mut Vec<AiMessage>,
    context: Option<&ProviderRequestMediaContext>,
) -> Result<(), String> {
    project_with_image_snapshots(messages, context, |_, _, _| {
        Err("Native image snapshot has no owning session.".into())
    })
}

/// Rewrites messages for the frozen context; resolve receives the original message index, MIME and size of each admitted snapshot.
/// 根据冻结上下文重建消息，仅对准入的快照向解析函数传入原消息位置、媒体类型和字节数。
/// Returns validation or storage errors before changing the caller's messages.
/// 校验或读取失败时返回错误并保留调用方原消息。
pub fn project_with_image_snapshots(
    messages: &mut Vec<AiMessage>,
    context: Option<&ProviderRequestMediaContext>,
    mut resolve: impl FnMut(usize, &str, u64) -> Result<String, String>,
) -> Result<(), String> {
    // Parse one legacy tool result at a time. Store only the budgeted resources and short replacement receipts.
    // 每次只解析一个旧版工具结果，仅保留预算内的资源与简短替代回执。
    let mut replacements = std::collections::BTreeMap::new();
    // Ordinary text-only requests never need media configuration.
    // 仅含文本的请求无需媒体配置。
    let mut planner = None;
    // Protocol media counts apply to the consecutive tool-result batch.
    // 协议数量限制按连续的工具结果批次计算。
    let mut counts = std::collections::BTreeMap::new();
    // Each source path contributes pixels only from its latest successful read.
    // 每个来源路径仅由最近一次成功读取贡献像素。
    let mut seen_paths = std::collections::BTreeSet::new();
    for (message_index, message) in messages.iter().enumerate().rev() {
        if message.role != MessageRole::Tool {
            counts.clear();
        }
        for (item_index, item) in message.content.iter().enumerate().rev() {
            let ContentItem::ToolResult { result } = item else {
                continue;
            };
            let Some(text) = result.content.as_str() else {
                continue;
            };
            let Some(envelope) = parse_envelope(text)? else {
                continue;
            };
            let context =
                context.ok_or("Native media tool results require the frozen model execution.")?;
            let active_planner = match &mut planner {
                Some(active) => active,
                slot => slot.insert(replay_planner(messages, context)?),
            };
            // The original content position preserves tool/result ordering after reverse admission.
            // 记录原内容位置，以便逆序准入后还原调用和结果顺序。
            let position = (message_index, item_index);
            if result.is_error {
                replacements.insert(
                    position,
                    (
                        String::from("Media tool failed; content was not attached."),
                        None,
                    ),
                );
                continue;
            }
            // A later successful read supersedes this path even when the new pixels exceed the budget.
            // 后一次成功读取会取代同一路径，即使新版像素超过预算也不能把旧版当作当前图片。
            if envelope.resource.kind == ResourceKind::Image
                && envelope.resource.source_kind == ResourceSourceKind::InlineData
                && let Some(path) = &envelope.resource.resource_path
                && !seen_paths.insert(path.clone())
            {
                replacements.insert(
                    position,
                    (
                        format!(
                            "Superseded by a later read of the same image path: {}",
                            envelope.text
                        ),
                        None,
                    ),
                );
                continue;
            }
            let count = counts.entry(envelope.resource.kind).or_insert(0u64);
            let projected = project_envelope(
                &envelope,
                context,
                active_planner,
                *count + 1,
                |mime, len| resolve(message_index, mime, len),
            )?;
            let replacement = match projected {
                ContentItem::Resource { resource } => {
                    *count += 1;
                    (
                        String::from(
                            "Media read completed. Its content follows this tool-result batch for your own understanding.",
                        ),
                        Some((
                            format!("Media from tool call {}: {}", result.call_id, envelope.text),
                            resource,
                        )),
                    )
                }
                ContentItem::Text { text } => (text, None),
                _ => return Err("Invalid native media projection result.".into()),
            };
            replacements.insert(position, replacement);
        }
    }
    if replacements.is_empty() {
        return Ok(());
    }
    // Commit the projection only after all selected snapshots were verified.
    // 所选快照全部校验成功后才替换原消息，出错时保持输入完整。
    let mut projected = Vec::with_capacity(messages.len());
    // A batch of tool results must finish before its user-role media message.
    // 同一批工具结果必须先于对应的用户角色媒体消息结束。
    let mut pending = Vec::new();
    for (message_index, mut message) in std::mem::take(messages).into_iter().enumerate() {
        if message.role != MessageRole::Tool {
            flush_media(&mut projected, &mut pending);
        }
        for (item_index, item) in message.content.iter_mut().enumerate() {
            if let ContentItem::ToolResult { result } = item
                && let Some((receipt, media)) = replacements.remove(&(message_index, item_index))
            {
                result.content = Value::String(receipt);
                if let Some((text, resource)) = media {
                    pending.push(ContentItem::Text { text });
                    pending.push(ContentItem::Resource { resource });
                }
            }
        }
        projected.push(message);
    }
    flush_media(&mut projected, &mut pending);
    *messages = projected;
    Ok(())
}

/// Reserves explicit attachments before allocating the remaining conversation budget to tool reads.
/// 先预留显式附件的字节数，再将剩余会话预算分配给工具读图。
fn replay_planner(
    messages: &[AiMessage],
    context: &ProviderRequestMediaContext,
) -> Result<MediaDeliveryPlanner, String> {
    let mut policy = context.execution.media_delivery_policy;
    for item in messages.iter().flat_map(|message| &message.content) {
        if let ContentItem::Resource { resource } = item
            && resource.source_kind == ResourceSourceKind::InlineData
        {
            policy.conversation.max_total_encoded_bytes = policy
                .conversation
                .max_total_encoded_bytes
                .saturating_sub(inline_data(resource)?.len() as u64);
        }
    }
    MediaDeliveryPlanner::new(policy, MediaDeliveryPurpose::Conversation)
}

/// Explains why `resource` was not attached for `reason`, keeping only its source address.
/// 说明`resource`因`reason`未被附加，仅保留其来源地址。
pub(super) fn unattached_media_text(
    reason: vulcan_provider_adapters::MediaDeliveryRejection,
    resource: &ResourceReference,
) -> String {
    format!(
        "Media content was not attached: {}. Source: {}. Use an available understanding tool or read the source again only when the current model supports it.",
        reason.explanation(),
        resource.resource_path.as_deref().unwrap_or("unknown")
    )
}

/// Flushes `pending` media into `messages` after its complete tool batch; empty batches add no message.
/// 在完整工具批次之后将`pending`媒体写入`messages`；空批次不添加消息。
fn flush_media(messages: &mut Vec<AiMessage>, pending: &mut Vec<ContentItem>) {
    if !pending.is_empty() {
        messages.push(AiMessage {
            role: MessageRole::User,
            content: std::mem::take(pending),
            provider_context_items: Vec::new(),
        });
    }
}

/// Extracts Base64 from exact inline `resource`, rejecting mismatched MIME and malformed framing.
/// 从精确内联`resource`提取Base64，拒绝MIME不匹配或封装损坏。
fn inline_data(resource: &ResourceReference) -> Result<&str, String> {
    // Inline resources have an explicit MIME and data-URL channel.
    // 内联资源具有明确MIME及数据URL通道。
    let mime = resource
        .media_type
        .as_deref()
        .ok_or("Native inline media has no MIME type.")?;
    resource
        .url
        .as_deref()
        .and_then(|url| url.strip_prefix(&format!("data:{mime};base64,")))
        .ok_or("Native inline media has invalid data framing.".into())
}

/// Admits one `envelope` under frozen `context`, shared `planner` and synthetic-message `count`.
/// 在冻结`context`、共享`planner`及合成消息`count`下准入一份`envelope`。
/// Returns its native resource or explicit unsent-content text; never reopens or reuploads historical sources.
/// 返回原生资源或明确未发送内容文字；绝不重新打开或上传历史来源。
fn project_envelope(
    envelope: &NativeMediaEnvelope,
    context: &ProviderRequestMediaContext,
    planner: &mut MediaDeliveryPlanner,
    count: u64,
    resolve: impl FnOnce(&str, u64) -> Result<String, String>,
) -> Result<ContentItem, String> {
    // The execution is the same authority used by the final wire encoder.
    // 执行对象与最终线上编码器使用相同权威。
    let execution = &context.execution;
    // Require canonical MIME metadata for every persisted representation.
    // 每种持久表示均要求规范MIME元数据。
    let resource = &envelope.resource;
    // MIME cannot be guessed from private upload URLs or opaque provider ids.
    // 不能从私有上传URL或不透明供应商ID猜测MIME。
    let mime = resource
        .media_type
        .as_deref()
        .ok_or("Native media result has no MIME type.")?;
    // Enforce the same closed host registry at replay as at tool execution.
    // 重放时执行与工具执行时相同的封闭宿主注册表。
    let descriptor = crate::attachment_assets::attachment_descriptor_from_mime_type(mime)
        .ok_or("Native media result has an unregistered MIME type.")?;
    if resource_kind(descriptor.kind) != Some(resource.kind) {
        return Err("Native media kind and MIME disagree.".into());
    }
    // Resolve the currently frozen upload contract even for historical inline hard-limit validation.
    // 即使是历史内联硬限制校验，也解析当前冻结上传契约。
    let upload = execution.client.conversation_media_upload_contract(
        &execution.route,
        resource.kind,
        mime,
    )?;
    // Original representation determines replay; current soft upload preferences never rewrite it.
    // 原表示决定重放；当前软上传偏好绝不改写它。
    // A restored inline image on a file-less route must still fit today's single-image limit.
    // 无文件上传通道的线路恢复内嵌图片时，仍须遵守当前单图限制。
    if resource.kind == ResourceKind::Image
        && resource.source_kind == ResourceSourceKind::InlineData
        && upload.is_none()
        && envelope.byte_len
            > execution
                .media_delivery_policy
                .conversation
                .image
                .without_upload_max_bytes
    {
        return Ok(ContentItem::Text {
            text: unattached_media_text(
                vulcan_provider_adapters::MediaDeliveryRejection::InlineThreshold,
                resource,
            ),
        });
    }
    let origin = match (resource.source_kind, &envelope.upload) {
        (ResourceSourceKind::InlineData, None) => MediaDeliveryOrigin::HistoricalInline,
        (ResourceSourceKind::ProviderFileId | ResourceSourceKind::RemoteUrl, Some(original)) => {
            // Provider-upload references belong to one account, route, model and calling session.
            // 供应商上传引用归属于一个账号、路线、模型及调用会话。
            let matches = original.route.provider_id == execution.route.provider.id
                && original.route.connection_id == execution.route.connection.id
                && original.route.model_id == execution.model.id
                && original.route.protocol_profile_id
                    == execution.route.protocol_route.protocol_profile_id
                && original.route.route_revision == execution.frozen_route_revision()
                && original.session_id == context.session_scope_id;
            // Reference fields are selected by their declared encoding, never guessed by shape.
            // 引用字段由声明编码选择，绝不按形状猜测。
            let reference = if resource.source_kind == ResourceSourceKind::ProviderFileId {
                resource.id.as_str()
            } else {
                resource
                    .url
                    .as_deref()
                    .ok_or("Native uploaded media has no URL.")?
            };
            // Replay may validate an original reference but cannot refresh or upload it.
            // 重放可校验原引用，但不能刷新或上传。
            let usable = original.expires_at_unix_millis > now_millis()?
                && upload.as_ref().is_some_and(|contract| {
                    contract.contract_fingerprint == original.contract_fingerprint
                        && vulcan_provider_adapters::media_upload_source_kind(
                            contract.reference_encoding,
                        ) == resource.source_kind
                })
                && execution
                    .client
                    .validate_conversation_media_reference(
                        &execution.route,
                        resource.kind,
                        mime,
                        reference,
                    )
                    .is_ok();
            MediaDeliveryOrigin::HistoricalUpload {
                original_target_matches: matches,
                reference_usable: usable,
            }
        }
        _ => {
            return Err("Native media representation does not match its original delivery.".into());
        }
    };
    // Reapply model, protocol, MIME, hard-size, count and total encoded-budget constraints.
    // 重新执行模型、协议、MIME、硬大小、数量及总编码预算限制。
    let decision = planner.plan(
        MediaDeliveryTarget {
            profile_id: &execution.route.protocol_route.protocol_profile_id,
            model_inputs: &execution.model.capabilities.input_resources,
            constraint: execution
                .route
                .protocol_route
                .input_resource_constraints
                .iter()
                .find(|constraint| constraint.resource_kind == resource.kind),
            upload: upload.as_ref(),
        }
        .facts(resource.kind, mime, envelope.byte_len, origin, count),
    )?;
    match decision {
        MediaDeliveryDecision::Inline { .. } | MediaDeliveryDecision::RestoreOriginalUpload => {
            let mut resource = resource.clone();
            if resource.source_kind == ResourceSourceKind::InlineData {
                if resource.url.is_none() {
                    resource.url = Some(resolve(mime, envelope.byte_len)?);
                }
                // Bound decoded allocations by the same shared hard ceiling as fresh media admission.
                // 使用与新媒体准入相同的共享硬上限限制解码分配。
                let data = inline_data(&resource)?;
                if data.len() as u64
                    > vulcan_provider_adapters::MEDIA_INLINE_ENCODED_HARD_LIMIT_BYTES
                    || Some(data.len() as u64)
                        != vulcan_provider_adapters::media_base64_encoded_len(envelope.byte_len)
                {
                    return Err("Native inline media size is invalid.".into());
                }
                if base64::engine::general_purpose::STANDARD
                    .decode(data)
                    .map_err(|_| "Native inline media is not valid Base64.")?
                    .len() as u64
                    != envelope.byte_len
                {
                    return Err(
                        "Native inline media size differs from its original content.".into(),
                    );
                }
            }
            Ok(ContentItem::Resource { resource })
        }
        MediaDeliveryDecision::Attachment { reason } | MediaDeliveryDecision::Reject { reason } => {
            Ok(ContentItem::Text {
                text: unattached_media_text(reason, resource),
            })
        }
        MediaDeliveryDecision::Upload => {
            Err("Historical tool media cannot acquire a new upload.".into())
        }
    }
}
