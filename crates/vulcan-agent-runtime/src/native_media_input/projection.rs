//! Native media admission and ordered projection for V1 dispatch and compaction.
//! V1 请求和上下文压缩共用的原生媒体准入与有序投影。

use super::*;
use crate::agent_runtime::events::ProviderRequestMediaContext;
use base64::Engine;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, io::Read};
use vulcan_ai_contract::{AiMessage, ContentItem, ImageInputDetail, MessageRole, ToolResult};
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
    project_with_image_snapshots(
        messages,
        context,
        |_, _, _| Err("Native image snapshot has no owning session.".into()),
        |_, _, _| Err("Native image snapshot has no owning session.".into()),
    )
}

/// Rewrites messages for the frozen context. The callbacks take a snapshot's original message position, MIME and size.
/// 根据冻结上下文重建消息。两个回调都接收快照的原始消息位置、媒体类型及大小。
/// Uses snapshot_digest to compare legacy inline bytes with a catalog receipt and resolve to restore an admitted image.
/// 使用 snapshot_digest 对照旧版内嵌字节与目录回执，并使用 resolve 恢复已准入的图片。
/// Returns validation or storage errors before changing the caller's messages.
/// 校验或读取失败时返回错误并保留调用方原消息。
pub fn project_with_image_snapshots(
    messages: &mut Vec<AiMessage>,
    context: Option<&ProviderRequestMediaContext>,
    snapshot_digest: impl FnMut(usize, &str, u64) -> Result<String, String>,
    mut resolve: impl FnMut(usize, &str, u64) -> Result<String, String>,
) -> Result<(), String> {
    // Admit by the most recent read while emitting unchanged image bytes at their original position.
    // 按最近读取的位置准入，同时将未变的图片字节保留在原位置。
    let image_reads = inline_image_replays(messages, snapshot_digest)?;
    // Parse one legacy tool result at a time. Store only the budgeted resources and short replacement receipts.
    // 每次只解析一个旧版工具结果，仅保留预算内的资源与简短替代回执。
    let mut replacements = BTreeMap::new();
    // Ordinary text-only requests never need media configuration.
    // 仅含文本的请求无需媒体配置。
    let mut planner = None;
    // A reread can move admission priority across batches. Count media in the batch where it is actually emitted.
    // 重读可跨批次提高准入优先级，数量限制仍按图片实际所在的批次计算。
    let mut batch_start = 0;
    let batches: Vec<_> = messages
        .iter()
        .enumerate()
        .map(|(index, message)| {
            if message.role != MessageRole::Tool {
                batch_start = index;
            }
            batch_start
        })
        .collect();
    let mut counts = BTreeMap::new();
    for (message_index, message) in messages.iter().enumerate().rev() {
        for (item_index, item) in message.content.iter().enumerate().rev() {
            // An already planned version contributes only its single image and the prepared read receipts.
            // 已规划的版本只贡献一张图片和已准备好的读取回执。
            let position = (message_index, item_index);
            if replacements.contains_key(&position) {
                continue;
            }
            let ContentItem::ToolResult { result } = item else {
                continue;
            };
            // A same-content run is planned at its newest read and emitted at its first read.
            // 内容相同的一组读取在最新位置规划，但在首次读取的位置投递。
            let (image_position, source_result, repeated) = match image_reads.get(&position) {
                Some(InlineImageReplay::Repeat { first, later }) => {
                    let ContentItem::ToolResult {
                        result: first_result,
                    } = &messages[first.0].content[first.1]
                    else {
                        return Err("Repeated native image has no original tool result.".into());
                    };
                    (*first, first_result, later.as_slice())
                }
                _ => (position, result, &[][..]),
            };
            let Some(text) = source_result.content.as_str() else {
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
            // A different version supersedes earlier reads even if the latest bytes exceed the budget.
            // 内容变更后旧读图失效，即使新图超出预算也不能把旧图作为当前版本发送。
            if matches!(
                image_reads.get(&position),
                Some(InlineImageReplay::Superseded)
            ) {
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
            let count = counts
                .entry((batches[image_position.0], envelope.resource.kind))
                .or_insert(0u64);
            let projected = project_envelope(
                &envelope,
                context,
                active_planner,
                *count + 1,
                |mime, len| resolve(image_position.0, mime, len),
            )?;
            let replacement = match projected {
                ContentItem::Resource { resource } => {
                    *count += 1;
                    (
                        String::from(
                            "Media read completed. Its content follows this tool-result batch for your own understanding.",
                        ),
                        Some((
                            format!(
                                "Media from tool call {}: {}",
                                source_result.call_id, envelope.text
                            ),
                            resource,
                        )),
                    )
                }
                ContentItem::Text { text } => (text, None),
                _ => return Err("Invalid native media projection result.".into()),
            };
            // Claim the earlier attachment only if it was admitted in this request.
            // 只有较早的图片在本次请求获准投递，才告知模型可使用它。
            if !repeated.is_empty() {
                let receipt = if replacement.1.is_some() {
                    String::from(
                        "Image content is unchanged. Use the image attached after the earlier read of this path.",
                    )
                } else {
                    replacement.0.clone()
                };
                for &repeat in repeated {
                    replacements.insert(repeat, (receipt.clone(), None));
                }
            }
            replacements.insert(image_position, replacement);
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

/// Identifies one content item within the original request messages.
/// 标识原始请求消息中的一个内容项。
type MediaPosition = (usize, usize);

/// Describes how a successful image read participates in replay.
/// 描述一次成功读图在重放中的处理方式。
enum InlineImageReplay {
    /// Replaces a read of an earlier version with a text receipt.
    /// 将旧版本的读取替换成文本回执。
    Superseded,
    /// Emits this version at its first read and records text at the later reads.
    /// 在该版本首次读取的位置投递图片，并在后续读取处返回文本。
    Repeat {
        first: MediaPosition,
        later: Vec<MediaPosition>,
    },
}

/// Uses content bytes for old receipts and the immutable catalog ID for current receipts.
/// 旧版回执用内容字节标识版本，当前回执用不可变资源目录标识。
enum InlineImageContent {
    LegacyDigest(String),
    Snapshot { id: String, message_index: usize },
}

/// Tracks the unbroken run of one image representation at one source path.
/// 记录同一来源路径上同种图片表示的一段连续读取。
struct InlineImageRun {
    mime: String,
    byte_len: u64,
    detail: Option<ImageInputDetail>,
    content: InlineImageContent,
    reads: Vec<MediaPosition>,
}

impl InlineImageRun {
    /// Compares the latest runs, using the catalog digest only across the two durable representations.
    /// 比较最新的读取组，只在旧版内嵌与目录回执之间比较时查询目录摘要。
    fn same_version(
        &self,
        next: &Self,
        snapshot_digest: &mut impl FnMut(usize, &str, u64) -> Result<String, String>,
    ) -> Result<bool, String> {
        if self.mime != next.mime || self.byte_len != next.byte_len || self.detail != next.detail {
            return Ok(false);
        }
        match (&self.content, &next.content) {
            (InlineImageContent::LegacyDigest(left), InlineImageContent::LegacyDigest(right))
            | (
                InlineImageContent::Snapshot { id: left, .. },
                InlineImageContent::Snapshot { id: right, .. },
            ) => Ok(left == right),
            (
                InlineImageContent::LegacyDigest(digest),
                InlineImageContent::Snapshot { message_index, .. },
            )
            | (
                InlineImageContent::Snapshot { message_index, .. },
                InlineImageContent::LegacyDigest(digest),
            ) => Ok(snapshot_digest(*message_index, &self.mime, self.byte_len)? == *digest),
        }
    }
}

/// Finds the first and last reads of the current version of every image path using compact identities.
/// 使用紧凑标识找到每条图片路径当前版本的首次和末次读取。
/// Returns prior versions and the latest read of each repeated version for reverse admission.
/// 返回已过时版本，以及每组重复读取的最新位置供逆序准入使用。
fn inline_image_replays(
    messages: &[AiMessage],
    mut snapshot_digest: impl FnMut(usize, &str, u64) -> Result<String, String>,
) -> Result<BTreeMap<MediaPosition, InlineImageReplay>, String> {
    // Track only identities and positions so reading an old inlined history never holds a second copy of all images.
    // 只保留版本标识和位置，扫描旧内嵌历史时不会额外持有全量图片副本。
    let mut latest_by_path: BTreeMap<String, InlineImageRun> = BTreeMap::new();
    let mut replay = BTreeMap::new();
    for (message_index, message) in messages.iter().enumerate() {
        for (item_index, item) in message.content.iter().enumerate() {
            let ContentItem::ToolResult {
                result:
                    ToolResult {
                        content,
                        is_error: false,
                        ..
                    },
            } = item
            else {
                continue;
            };
            // Host-generated envelopes contain the literal marker in both durable formats.
            // 两种持久格式中的宿主媒体信封都包含此字面标识。
            let Some(text) = content.as_str().filter(|text| text.contains(MARKER)) else {
                continue;
            };
            let Some(envelope) = parse_envelope(text)? else {
                continue;
            };
            let resource = envelope.resource;
            if resource.kind != ResourceKind::Image
                || resource.source_kind != ResourceSourceKind::InlineData
            {
                continue;
            }
            let Some(path) = resource.resource_path.as_ref() else {
                continue;
            };
            let mime = resource
                .media_type
                .clone()
                .ok_or("Native media result has no MIME type.")?;
            let identity = if resource.url.is_some() {
                InlineImageContent::LegacyDigest(legacy_image_digest(&resource, envelope.byte_len)?)
            } else {
                InlineImageContent::Snapshot {
                    id: resource.id,
                    message_index,
                }
            };
            let position = (message_index, item_index);
            let current = InlineImageRun {
                mime,
                byte_len: envelope.byte_len,
                detail: resource.image_detail,
                content: identity,
                reads: vec![position],
            };
            if let Some(previous) = latest_by_path.get_mut(path) {
                if previous.same_version(&current, &mut snapshot_digest)? {
                    previous.content = current.content;
                    previous.reads.push(position);
                    continue;
                }
                replay.extend(
                    previous
                        .reads
                        .drain(..)
                        .map(|read| (read, InlineImageReplay::Superseded)),
                );
                *previous = current;
            } else {
                latest_by_path.insert(path.clone(), current);
            }
        }
    }
    for entry in latest_by_path.into_values() {
        if let [first, later @ .., last] = entry.reads.as_slice() {
            replay.insert(
                *last,
                InlineImageReplay::Repeat {
                    first: *first,
                    later: later
                        .iter()
                        .copied()
                        .chain(std::iter::once(*last))
                        .collect(),
                },
            );
        }
    }
    Ok(replay)
}

/// Returns the SHA-256 of the original inline image bytes without a whole-image buffer.
/// 返回原内嵌图片字节的 SHA-256，不为整张图片分配缓冲区。
fn legacy_image_digest(resource: &ResourceReference, byte_len: u64) -> Result<String, String> {
    let encoded = inline_data(resource)?;
    let mut digest = Sha256::new();
    let mut stream = base64::read::DecoderReader::new(
        encoded.as_bytes(),
        &base64::engine::general_purpose::STANDARD,
    );
    let mut remaining = byte_len;
    let mut buffer = [0; 8192];
    loop {
        let read = stream
            .read(&mut buffer)
            .map_err(|_| "Native inline media is not valid Base64.")?;
        if read == 0 {
            break;
        }
        remaining = remaining
            .checked_sub(read as u64)
            .ok_or("Native inline media size differs from its original content.")?;
        digest.update(&buffer[..read]);
    }
    if remaining != 0 {
        return Err("Native inline media size differs from its original content.".into());
    }
    Ok(hex::encode(digest.finalize()))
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
pub(super) fn inline_data(resource: &ResourceReference) -> Result<&str, String> {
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
