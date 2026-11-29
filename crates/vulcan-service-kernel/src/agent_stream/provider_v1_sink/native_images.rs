//! Session-owned catalog references for immutable read_media image versions.
//! 保存 read_media 不可变图片版本的会话资源目录引用。

use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::path::Path;
use vulcan_agent_runtime::native_media_input::{READ_MEDIA_TOOL_ID, compaction_inline_image};
use vulcan_session_core::v1::{ResourceId, event::ToolPayload};
use vulcan_workspace_store::workspace_store::{
    ProjectResourceCatalogRegistry, ProjectResourceRegistration, ProjectResourceSource,
    resolve_project_resource_source,
};

/// Identifies the resource registered by the host for a completed read, outside model-controlled output.
/// 标识宿主为成功读图注册的资源，位于模型可控输出之外。
const SNAPSHOT_ID: &str = "native_image_resource_id";

/// Replaces a successful inline image with its immutable catalog identity before it reaches the event log.
/// 在成功的内联图片进入事件日志前，将其替换为不可变资源目录标识。
pub(super) fn persist(
    registry: &ProjectResourceCatalogRegistry,
    project: &Path,
    output: ToolPayload,
) -> Result<ToolPayload, String> {
    // Keep host receipts separate from the model-visible envelope.
    // 宿主回执标识独立于模型可见的媒体信封。
    let mut wrapper = output.into_value();
    if let Some(envelope) = wrapper.get("model_output")
        && let Some((resource, byte_len)) = compaction_inline_image(envelope)?
    {
        // Use the declared output MIME after read_media compression.
        // 使用读图工具压缩后声明的输出 MIME。
        let mime = resource
            .media_type
            .as_deref()
            .ok_or("Read image has no MIME type.")?;
        // Validate the MIME prefix and encoded length before decoding.
        // 解码前校验 MIME 前缀和编码长度。
        let data = resource
            .url
            .as_deref()
            .and_then(|url| url.strip_prefix(&format!("data:{mime};base64,")))
            .ok_or("Read image has invalid inline framing.")?;
        if Some(data.len() as u64) != vulcan_provider_adapters::media_base64_encoded_len(byte_len)
            || data.len() as u64 > vulcan_provider_adapters::MEDIA_INLINE_ENCODED_HARD_LIMIT_BYTES
        {
            return Err("Read image exceeds its declared encoded size.".into());
        }
        // The registered bytes are the observed version, independent of later edits at the source path.
        // 登记本次实际读取的字节，后续修改源路径不会改变此版本。
        let bytes = STANDARD.decode(data).map_err(|error| error.to_string())?;
        if bytes.len() as u64 != byte_len {
            return Err("Read image size changed.".into());
        }
        let registration = ProjectResourceRegistration {
            original_name: resource.file_name.ok_or("Read image has no filename.")?,
            mime: Some(mime.to_owned()),
            content: bytes,
            provider_bindings: Vec::new(),
        };
        // The project catalog serializes concurrent registrations and reuses identical content.
        // 项目目录串行处理并发登记并复用相同内容。
        let ids = registry
            .resolve_or_register_project_resources(project, &[registration])
            .map_err(|error| error.to_string())?;
        let [id] = ids.as_slice() else {
            return Err("Expected one read image resource.".into());
        };
        // Keep the source path and dimensions for display; only the immutable locator supplies future pixels.
        // 保留来源路径与尺寸用于展示，后续像素由不可变定位符提供。
        let mut receipt: serde_json::Value =
            serde_json::from_str(envelope.as_str().ok_or("Invalid read image envelope.")?)
                .map_err(|error| error.to_string())?;
        receipt["resource"]
            .as_object_mut()
            .ok_or("Invalid read image resource.")?
            .remove("url");
        receipt["resource"]["id"] = serde_json::json!(
            vulcan_workspace_store::workspace_store::project_resource_locator(*id)
        );
        wrapper["model_output"] = serde_json::Value::String(receipt.to_string());
        wrapper[SNAPSHOT_ID] = serde_json::json!(id);
    }
    ToolPayload::try_new(wrapper).map_err(|error| error.to_string())
}

/// Returns the catalog ID only for an authoritative read_media tool event.
/// 只为权威 read_media 工具事件返回快照资源目录标识。
pub(crate) fn snapshot_id(
    tool_name: &str,
    output: &serde_json::Value,
) -> Result<Option<ResourceId>, String> {
    if tool_name != READ_MEDIA_TOOL_ID {
        return Ok(None);
    }
    let Some(id) = output.get(SNAPSHOT_ID) else {
        return Ok(None);
    };
    let id = serde_json::from_value(id.clone()).map_err(|error| error.to_string())?;
    let receipt = output
        .get("model_output")
        .ok_or("Missing native image receipt.")?;
    let (resource, _) =
        compaction_inline_image(receipt)?.ok_or("Invalid native image snapshot receipt.")?;
    if resource.url.is_some()
        || resource.id != vulcan_workspace_store::workspace_store::project_resource_locator(id)
    {
        return Err("Native image snapshot identifier differs from its receipt.".into());
    }
    Ok(Some(id))
}

/// Resolves an immutable resource and verifies its recorded media type and size before reading bytes.
/// 解析不可变资源，读取前校验记录的媒体类型和长度。
pub(crate) fn source(
    project: &Path,
    catalog: &vulcan_workspace_store::workspace_store::ProjectResourceCatalog,
    id: ResourceId,
    mime: &str,
    size: u64,
) -> Result<ProjectResourceSource, String> {
    let source = resolve_project_resource_source(project, catalog, id)
        .map_err(|e| e.to_string())?
        .ok_or("Read image snapshot is missing.")?;
    if source.entry.mime.as_deref() != Some(mime) || source.entry.size != size {
        return Err("Read image snapshot metadata differs from its receipt.".into());
    }
    Ok(source)
}

/// Returns an admitted snapshot as an inline URL for the current physical request.
/// 返回已准入快照的内联地址，仅供本次物理请求使用。
pub(super) fn inline_url(
    project: &Path,
    catalog: &vulcan_workspace_store::workspace_store::ProjectResourceCatalog,
    id: ResourceId,
    mime: &str,
    size: u64,
) -> Result<String, String> {
    let bytes = source(project, catalog, id, mime, size)?
        .read_bounded(size)
        .map_err(|e| e.to_string())?;
    Ok(format!("data:{mime};base64,{}", STANDARD.encode(bytes)))
}
