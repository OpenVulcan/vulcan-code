//! V1 Provider request projection (build-time fixture).
//! V1 Provider 请求投影(构建期 fixture)。
//!
//! `project_provider_items` is the single projection function that turns the
//! seq-ordered main event stream into the Provider-visible message sequence:
//! `ui_only`/`host_only` payloads are filtered after their structural boundary
//! effects are applied, dynamic SystemContext facts become ordered User
//! function envelopes, provider-visible events keep their source seq identity,
//! and each complete API group expands into one assistant message (reasoning +
//! text + tool calls) followed by its tool results, all derived from the same
//! events. The replay fingerprint hashes only the immutable Provider-visible
//! projection and never the late host fields.
//! `project_provider_items` 是把 seq 有序主事件流转换为 Provider 可见消息
//! 序列的唯一投影函数：先应用 `ui_only`/`host_only` 事件的结构边界作用再过滤
//! 其载荷、把动态 SystemContext 事实转换为有序 User 功能信封、保留 Provider
//! 可见事件的源 seq 身份、把每个完整 API 组展开为一条 assistant 消息(推理 +
//! 正文 + 工具调用)以及紧随其后的工具结果，全部来自同一组事件。重放指纹只
//! 哈希不可变 Provider 可见投影，绝不包含宿主后写字段。

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use vulcan_ai_contract::{HostMessageEnvelope, HostMessageKind};

use crate::v1::errors::DomainError;
use crate::v1::event::*;
use crate::v1::ids::{ApiCallId, ResourceId, Seq, ToolCallId, TurnId};

/// Provider-visible text of a user input that carries resources but no prompt text.
/// 只携带资源、没有提示词文字的用户输入在 Provider 侧可见的文字。
///
/// The durable event keeps its empty text; only the projection substitutes this note, so the model
/// learns that nothing was typed and no consumer ever receives a blank resource-bearing prompt.
/// 可靠事件保持空文字；只有投影替换为此说明，使模型知道用户未输入文字，且任何消费者都不会收到
/// 带资源的空白提示词。
pub const RESOURCE_ONLY_INPUT_TEXT: &str =
    "[No prompt text was entered; the user sent only the attached resources.]";

/// Returns the Provider-visible text of one user input.
/// 返回一条用户输入在 Provider 侧可见的文字。
///
/// # Parameters
/// 参数
/// `text` is the durable input text and `resource_ids` its attached resources.
/// `text` 是可靠输入文字，`resource_ids` 是其附带资源。
///
/// # Returns
/// 返回值
/// `RESOURCE_ONLY_INPUT_TEXT` for a blank input with resources; otherwise `text` unchanged.
/// 空白且带资源时返回 `RESOURCE_ONLY_INPUT_TEXT`；否则原样返回 `text`。
pub fn provider_visible_user_input_text(text: &str, resource_ids: &[ResourceId]) -> String {
    if text.trim().is_empty() && !resource_ids.is_empty() {
        String::from(RESOURCE_ONLY_INPUT_TEXT)
    } else {
        text.to_string()
    }
}

/// System-layer role hint used by the projection.
/// 投影使用的系统层角色提示。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectedSystemRole {
    /// Map to the developer layer (preferred).
    /// 映射到 developer 层(首选)。
    Developer,
    /// Map to a system layer.
    /// 映射到 system 层。
    System,
    /// Wrap as a hidden user prompt when the protocol lacks system layers.
    /// 协议缺少系统层时套壳为隐藏用户提示。
    HiddenUserShell,
}

/// One provider-visible projected item.
/// 一条 Provider 可见的投影项。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ProjectedItem {
    /// Reserved system-layer item for non-dynamic projections.
    /// 为非动态投影保留的系统层项目。
    SystemText {
        /// Role hint for the protocol adapter.
        /// 供协议适配器使用的角色提示。
        role: ProjectedSystemRole,
        /// Stable semantic key.
        /// 稳定语义键。
        context_key: String,
        /// Content body.
        /// 内容正文。
        text: String,
    },
    /// User input with ordered resource references (root, supplementary, or queued).
    /// 带有有序资源引用的用户输入（根、补充或排队）。
    UserInput {
        /// Input text.
        /// 输入正文。
        text: String,
        /// Ordered project resource identities attached to the input.
        /// 附着于输入的有序项目资源身份。
        resource_ids: Vec<ResourceId>,
    },
    /// An assistant-authored handoff published when its business turn settled.
    /// 业务回合结算时发布的助手交接摘要。
    AssistantHandoff {
        /// Escaped summary inside its host-generated turn envelope.
        /// 宿主回合信封内经过转义的摘要。
        text: String,
    },
    /// One complete assistant message of an API group.
    /// 一个 API 组的完整 assistant 消息。
    AssistantText {
        /// Assistant body.
        /// assistant 正文。
        text: String,
        /// Optional displayable reasoning body.
        /// 可选可显示推理正文。
        reasoning: Option<String>,
        /// Tool calls declared by the Provider in Provider order.
        /// 按 Provider 顺序声明的工具调用。
        tool_calls: Vec<ProjectedToolCall>,
        /// Exact Provider-native replay source attached to the group's last sourced event.
        /// 附着在该组最后一条 Provider 来源事件上的精确 Provider 原生重放来源。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        provider_source: Option<Box<ProviderSource>>,
    },
    /// One tool result produced by the same API group.
    /// 由同一 API 组产生的工具结果。
    ToolResult {
        /// Session-local tool identity used as the authoritative pair key.
        /// 用作权威配对键的会话本地工具身份。
        tool_call_id: ToolCallId,
        /// Provider-native tool call id when available.
        /// 可用的 Provider 原生工具调用 id。
        provider_tool_call_id: Option<String>,
        /// Tool name.
        /// 工具名。
        tool_name: String,
        /// Exact durable terminal status of the tool call.
        /// 工具调用的精确可靠终态。
        status: ToolCallStatus,
        /// Tool output payload.
        /// 工具输出载荷。
        output: ToolPayload,
    },
    /// Subagent return content handed to the parent model.
    /// 交给父模型的子代理回流内容。
    SubagentReturnText {
        /// Returned content body.
        /// 回流内容正文。
        text: String,
    },
}

/// One Provider projection item together with its exact durable source range.
/// 一条 Provider 投影项及其精确可靠来源范围。
#[derive(Debug, Clone, PartialEq)]
pub struct SourcedProjectedItem {
    /// Host-only parameters from this exact user prompt; never serialized into Provider-visible items.
    /// 来自此精确用户提示词的宿主参数，绝不序列化到Provider可见项。
    pub user_prompt_parameters: Option<crate::v1::UserPromptParameters>,
    /// Inclusive first main-event seq that produced the projected item.
    /// 产出该投影项的主事件包含式起始 seq。
    pub source_from_seq: Seq,
    /// Inclusive last main-event seq that produced the projected item.
    /// 产出该投影项的主事件包含式结束 seq。
    pub source_to_seq: Seq,
    /// Provider-visible semantic projected from the source range.
    /// 从来源范围投影出的 Provider 可见语义。
    pub item: ProjectedItem,
}

/// One provider-visible tool call.
/// 一条 Provider 可见的工具调用。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectedToolCall {
    /// Session-local tool identity used as the authoritative pair key.
    /// 用作权威配对键的会话本地工具身份。
    pub tool_call_id: ToolCallId,
    /// Provider-native tool call id when available.
    /// 可用的 Provider 原生工具调用 id。
    pub provider_tool_call_id: Option<String>,
    /// Tool name.
    /// 工具名。
    pub tool_name: String,
    /// Fully assembled tool arguments.
    /// 完整组装的工具参数。
    pub input: ToolPayload,
}

/// One still-active dynamic system state restored before the compaction
/// boundary.
/// 压缩边界前恢复的一条仍然生效的动态系统状态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveSystemState {
    /// Seq of the Upsert event that created the current state generation.
    /// 创建当前状态代际的 Upsert 事件 seq。
    pub source_seq: Seq,
    /// Key of the system semantic.
    /// 系统语义的键。
    pub context_key: String,
    /// Role hint for the protocol adapter.
    /// 供协议适配器使用的角色提示。
    pub role: ProjectedSystemRole,
    /// Active content body.
    /// 生效的内容正文。
    pub content: String,
    /// Scope frozen by the source event.
    /// 来源事件冻结的作用域。
    pub scope: SystemContextScope,
    /// Remaining logical-turn lifetime; `None` means persistent.
    /// 剩余逻辑回合寿命；`None` 表示永久。
    pub remaining_turns: Option<u64>,
    /// Last logical Turn that consumed this state generation.
    /// 最近一次消费当前状态代际的逻辑 Turn。
    pub last_consumed_turn_id: Option<TurnId>,
}

/// Stable host identities used by every V1 dynamic-context envelope.
/// 所有 V1 动态上下文信封使用的稳定宿主身份。
const HOST_MESSAGE_SOURCE: &str = "host";
/// Stable model target used by every V1 dynamic-context envelope.
/// 所有 V1 动态上下文信封使用的稳定模型目标。
const HOST_MESSAGE_TARGET: &str = "model";

/// Returns the deterministic wire scope for one V1 context scope.
/// 返回一个 V1 上下文作用域的确定性线缆名称。
fn context_scope_name(scope: SystemContextScope) -> &'static str {
    match scope {
        SystemContextScope::Global => "global",
        SystemContextScope::Project => "project",
        SystemContextScope::Session => "session",
        SystemContextScope::Turn => "turn",
    }
}

/// Builds the stable event identity for one dynamic context mutation.
/// 为一条动态上下文变更构造稳定事件身份。
fn context_event_id(seq: Seq, context_key: &str, kind: HostMessageKind) -> String {
    let kind_name = match kind {
        HostMessageKind::ContextUpdate => "update",
        HostMessageKind::ContextExpired => "expired",
        _ => unreachable!("context projection only accepts context message kinds"),
    };
    format!("v1-context-{kind_name}-{}-{context_key}", seq.value())
}

/// Renders one dynamic context mutation through the shared host-message contract.
/// 通过共享宿主消息契约渲染一条动态上下文变更。
fn render_context_message(
    seq: Seq,
    context_key: &str,
    scope: SystemContextScope,
    kind: HostMessageKind,
    body: &str,
) -> Result<String, DomainError> {
    HostMessageEnvelope {
        event_id: context_event_id(seq, context_key, kind),
        kind,
        source: HOST_MESSAGE_SOURCE.to_string(),
        target: HOST_MESSAGE_TARGET.to_string(),
        task_id: None,
        question_id: None,
        scope: context_scope_name(scope).to_string(),
        body: body.to_string(),
    }
    .render()
    .map_err(|_| DomainError::ImmutableFieldMutation {
        entity: "host_message_envelope",
        field: "render",
    })
}

/// Renders one completed subagent return as a task-result envelope.
/// 将一条已完成的子代理回流渲染为 task-result 信封。
fn render_subagent_result_message(
    event_seq: Seq,
    child_session_id: &str,
    parent_session_id: &str,
    task_id: &str,
    body: &str,
) -> Result<String, DomainError> {
    HostMessageEnvelope {
        event_id: event_seq.value().to_string(),
        kind: HostMessageKind::TaskResult,
        source: child_session_id.to_string(),
        target: parent_session_id.to_string(),
        task_id: Some(task_id.to_string()),
        question_id: None,
        scope: String::from("task"),
        body: body.to_string(),
    }
    .render()
    .map_err(|_| DomainError::ImmutableFieldMutation {
        entity: "host_message_envelope",
        field: "render",
    })
}

/// Projects one durable SystemContext event into a User functional envelope.
/// 将一条可靠 SystemContext 事件投影为 User 功能信封。
fn project_context_event(
    event: &ConversationEvent,
    context: &SystemContextEvent,
    fingerprint: bool,
) -> Result<Option<SourcedProjectedItem>, DomainError> {
    validate_system_context_event(context)?;
    let kind = match context.operation {
        SystemContextOperation::Upsert => HostMessageKind::ContextUpdate,
        SystemContextOperation::Remove => HostMessageKind::ContextExpired,
    };
    let body = if fingerprint {
        Some(std::borrow::Cow::Borrowed(context.content.as_str()))
    } else {
        super::dynamic_context::provider_context_body(&context.context_key, &context.content)
    };
    let Some(body) = body else {
        return Ok(None);
    };
    let text = render_context_message(event.seq, &context.context_key, context.scope, kind, &body)?;
    Ok(Some(SourcedProjectedItem {
        user_prompt_parameters: None,
        source_from_seq: event.seq,
        source_to_seq: event.seq,
        item: ProjectedItem::UserInput {
            text,
            resource_ids: Vec::new(),
        },
    }))
}

/// Projects one still-active compaction backfill into a deterministic User update.
/// 将一条仍然有效的压缩回填投影为确定性的 User 更新。
fn project_backfill_context(
    state: &ActiveSystemState,
) -> Result<Option<SourcedProjectedItem>, DomainError> {
    let Some(body) =
        super::dynamic_context::provider_context_body(&state.context_key, &state.content)
    else {
        return Ok(None);
    };
    let text = render_context_message(
        state.source_seq,
        &state.context_key,
        state.scope,
        HostMessageKind::ContextUpdate,
        &body,
    )?;
    Ok(Some(SourcedProjectedItem {
        user_prompt_parameters: None,
        source_from_seq: state.source_seq,
        source_to_seq: state.source_seq,
        item: ProjectedItem::UserInput {
            text,
            resource_ids: Vec::new(),
        },
    }))
}

/// Rebuilds the exact active system state at one inclusive seq boundary.
/// 在一个包含式 seq 边界重建精确的活动系统状态。
///
/// # Parameters
/// 参数
/// `events` is the contiguous event prefix available to the projection owner;
/// `through_seq` is the inclusive authority boundary.
/// `events` 是投影 owner 可用的连续事件前缀；`through_seq` 是包含式权威边界。
///
/// # Returns
/// 返回值
/// Returns active states ordered by their latest Upsert seq. TTL is consumed
/// exactly once by each persisted business `TurnBoundary`; auxiliary attempts do not consume TTL.
/// 返回按最新 Upsert seq 排序的活动状态；TTL 仅由每个持久化逻辑
/// 业务 `TurnBoundary` 精确消费一次；辅助尝试不消费 TTL。
pub fn derive_active_system_state(
    events: &[ConversationEvent],
    through_seq: Seq,
) -> Result<Vec<ActiveSystemState>, DomainError> {
    let mut states = BTreeMap::new();
    advance_active_system_state(
        &mut states,
        events
            .iter()
            .filter(|event| event.seq().value() <= through_seq.value()),
    )?;
    let mut result: Vec<ActiveSystemState> = states.into_values().collect();
    result.sort_by_key(|state| state.source_seq.value());
    Ok(result)
}

/// Validates one durable system-context event before mutation or projection.
/// 在修改或投影前校验一条持久系统上下文事件。
pub(crate) fn validate_system_context_event(
    context: &SystemContextEvent,
) -> Result<(), DomainError> {
    if context.context_key.trim().is_empty() || context.context_key.trim() != context.context_key {
        return Err(DomainError::ImmutableFieldMutation {
            entity: "system_context",
            field: "context_key",
        });
    }
    if context.content.trim().is_empty() || context.content.trim() != context.content {
        return Err(DomainError::ImmutableFieldMutation {
            entity: "system_context",
            field: "content",
        });
    }
    match (context.operation, context.scope, context.ttl_turns) {
        (SystemContextOperation::Remove, _, None) => Ok(()),
        (SystemContextOperation::Remove, _, Some(_)) => Err(DomainError::ImmutableFieldMutation {
            entity: "system_context",
            field: "remove_ttl_turns",
        }),
        (SystemContextOperation::Upsert, SystemContextScope::Turn, Some(1)) => Ok(()),
        (SystemContextOperation::Upsert, SystemContextScope::Turn, _) => {
            Err(DomainError::ImmutableFieldMutation {
                entity: "system_context",
                field: "turn_scope_ttl_turns",
            })
        }
        (SystemContextOperation::Upsert, _, Some(0)) => Err(DomainError::ImmutableFieldMutation {
            entity: "system_context",
            field: "ttl_turns",
        }),
        (SystemContextOperation::Upsert, _, _) => Ok(()),
    }
}

/// Advances active system state through one seq-ordered event iterator.
/// 通过一个按 seq 排序的事件迭代器推进活动系统状态。
fn advance_active_system_state<'a>(
    states: &mut BTreeMap<String, ActiveSystemState>,
    events: impl Iterator<Item = &'a ConversationEvent>,
) -> Result<(), DomainError> {
    for event in events {
        match &event.event {
            EventBody::SystemContext(context) => {
                validate_system_context_event(context)?;
                match context.operation {
                    SystemContextOperation::Upsert => {
                        states.insert(
                            context.context_key.clone(),
                            ActiveSystemState {
                                source_seq: event.seq(),
                                context_key: context.context_key.clone(),
                                role: role_hint(context.provider_role_hint),
                                content: context.content.clone(),
                                scope: context.scope,
                                remaining_turns: context.ttl_turns,
                                last_consumed_turn_id: None,
                            },
                        );
                    }
                    SystemContextOperation::Remove => {
                        states.remove(&context.context_key);
                    }
                }
            }
            EventBody::TurnBoundary(boundary) => {
                let turn_id = event.turn_id.ok_or(DomainError::ReferenceViolation {
                    kind: "turn_boundary.turn_id",
                    value: event.seq().value(),
                })?;
                // The closure itself carries purpose, so replay needs no mutable execution lookup.
                // 闭合本身携带用途，因此回放无需查询可变执行状态。
                if boundary.purpose != crate::v1::event::TurnBoundaryPurpose::Business {
                    continue;
                }
                for state in states.values_mut() {
                    let Some(remaining_turns) = state.remaining_turns else {
                        continue;
                    };
                    if state.last_consumed_turn_id == Some(turn_id) {
                        continue;
                    }
                    state.last_consumed_turn_id = Some(turn_id);
                    state.remaining_turns = Some(remaining_turns.saturating_sub(1));
                }
                states.retain(|_, state| state.remaining_turns != Some(0));
            }
            _ => {}
        }
    }
    Ok(())
}

/// Pending accumulation of one in-flight API group.
/// 一个在途 API 组的挂起累积。
#[derive(Debug, Clone, Default)]
struct PendingGroup {
    /// Inclusive first source seq in this API group.
    /// 当前 API 组的包含式首个来源 seq。
    source_from_seq: Option<Seq>,
    /// Inclusive last source seq in this API group.
    /// 当前 API 组的包含式最后来源 seq。
    source_to_seq: Option<Seq>,
    /// Reasoning body accumulated in order.
    /// 按顺序累积的推理正文。
    reasoning: Option<String>,
    /// Assistant text body accumulated in order.
    /// 按顺序累积的 assistant 正文。
    text: String,
    /// Tool calls in Provider order.
    /// 按 Provider 顺序的工具调用。
    tool_calls: Vec<ProjectedToolCall>,
    /// Tool-result items following the assistant message.
    /// 紧随 assistant 消息的工具结果项。
    results: Vec<SourcedProjectedItem>,
    /// Exact Provider-native replay source selected by the owning document.
    /// 由所属文档选定的精确 Provider 原生重放来源。
    provider_source: Option<ProviderSource>,
}

/// Projects the main event stream into the Provider-visible sequence.
/// 把主事件流投影为 Provider 可见序列。
///
/// `retained_from_seq` selects the compaction boundary: events at or after it
/// are included in order; only the still-active backfill system states are
/// restored from before the boundary. Provider-invisible payloads are filtered
/// without discarding structural API-group boundaries such as `ApiStats`.
/// `retained_from_seq` 选择压缩边界：该 seq 及之后的事件按顺序包含；边界前
/// 只恢复仍然生效的回追系统状态。Provider 不可见载荷被过滤，但不会丢弃
/// `ApiStats` 等 API 组结构边界。
pub fn project_provider_items(
    events: &[ConversationEvent],
    retained_from_seq: Option<Seq>,
    backfill_system: &[ActiveSystemState],
) -> Result<Vec<ProjectedItem>, DomainError> {
    Ok(
        project_provider_items_with_sources(events, retained_from_seq, backfill_system)?
            .into_iter()
            .map(|projected| projected.item)
            .collect(),
    )
}

/// Projects the Provider-visible sequence together with exact durable source ranges.
/// 投影 Provider 可见序列及其精确可靠来源范围。
///
/// # Parameters
/// 参数
/// `events`, `retained_from_seq`, and `backfill_system` have the same authority semantics as
/// `project_provider_items`; no caller-provided identity or ordering is inferred.
/// `events`、`retained_from_seq` 与 `backfill_system` 和 `project_provider_items` 具有相同权威语义；
/// 不推断任何调用方提供的身份或顺序。
///
/// # Returns
/// 返回值
/// Returns each projected item with the inclusive source seq range that produced it.
/// 返回每条投影项及产出它的包含式来源 seq 范围。
pub fn project_provider_items_with_sources(
    events: &[ConversationEvent],
    retained_from_seq: Option<Seq>,
    backfill_system: &[ActiveSystemState],
) -> Result<Vec<SourcedProjectedItem>, DomainError> {
    project_items_with_policy(
        events,
        retained_from_seq,
        backfill_system,
        PartialAssistantPolicy::Omit,
        None,
    )
}

/// Projects a context generation using the immutable compaction frontier, or the uncompressed initial history.
/// 使用不可变压缩前沿投影上下文代次，或投影尚未压缩的初始历史。
///
/// `events` is the complete ordered source range; `retained_from_seq` selects its retained tail.
/// `events` 为完整有序来源范围；`retained_from_seq` 选择保留尾段。
/// `context_frozen_at` is the committed compaction frontier, or the current frontier only for summary planning.
/// `context_frozen_at` 为已提交的压缩前沿；仅摘要规划允许使用当前前沿。
/// Returns sourced messages with expired or superseded pre-frontier instructions removed and later history unchanged.
/// 返回带来源消息，移除前沿之前失效或被替代的指令，保持前沿之后的历史不变。
pub fn project_context_generation_items_with_sources(
    events: &[ConversationEvent],
    retained_from_seq: Seq,
    context_frozen_at: Option<Seq>,
) -> Result<Vec<SourcedProjectedItem>, DomainError> {
    let Some(through_seq) = context_frozen_at else {
        if retained_from_seq.value() != 1 {
            return Err(DomainError::reference(
                "context_generation.missing_frontier",
                retained_from_seq.value(),
            ));
        }
        return project_provider_items_with_sources(events, Some(retained_from_seq), &[]);
    };
    if through_seq < retained_from_seq || !events.iter().any(|event| event.seq() == through_seq) {
        return Err(DomainError::reference(
            "context_generation.frontier",
            through_seq.value(),
        ));
    }
    // Freeze state once at this generation's committed boundary, never at the next ordinary request.
    // 仅在本代次已提交的边界冻结状态，绝不在下一普通请求时重新冻结。
    let active = derive_active_system_state(events, through_seq)?;
    let frozen = FrozenContextProjection {
        through_seq,
        active_source_seqs: active.iter().map(|state| state.source_seq).collect(),
    };
    let backfill = active
        .into_iter()
        .filter(|state| state.source_seq < retained_from_seq)
        .collect::<Vec<_>>();
    project_items_with_policy(
        events,
        Some(retained_from_seq),
        &backfill,
        PartialAssistantPolicy::Omit,
        Some(&frozen),
    )
}

/// Immutable instruction selection for a single compaction generation.
/// 单次压缩代次的不可变指令选择。
struct FrozenContextProjection {
    /// Exact committed frontier beyond which events remain append-only.
    /// 精确已提交前沿，其后事件保持仅追加。
    through_seq: Seq,
    /// Original update identities still active at that frontier.
    /// 该前沿处仍然有效的原始更新身份。
    active_source_seqs: BTreeSet<Seq>,
}

/// Controls only partial assistant inclusion; fingerprint callers select their frozen contract explicitly.
/// 仅控制部分 assistant 的纳入；指纹调用方显式选择冻结契约。
#[derive(Clone, Copy, PartialEq, Eq)]
enum PartialAssistantPolicy {
    /// Preserve immutable facts for the versioned fingerprint format.
    /// 为带版本指纹格式保留不可变事实。
    Preserve,
    /// Omit partial content for outbound requests.
    /// 为出站请求排除部分内容。
    Omit,
}

/// Projects events within the given retention boundary using an explicit partial-content policy.
/// 以显式部分内容策略投影给定保留边界内的事件。
/// Returns ordered sourced items or a violated event invariant; fingerprint policies are wire contracts.
/// 返回有序来源项或事件不变量错误；指纹策略属于持久化契约。
fn project_items_with_policy(
    events: &[ConversationEvent],
    retained_from_seq: Option<Seq>,
    backfill_system: &[ActiveSystemState],
    partial_policy: PartialAssistantPolicy,
    frozen_context: Option<&FrozenContextProjection>,
) -> Result<Vec<SourcedProjectedItem>, DomainError> {
    let boundary = retained_from_seq.map(Seq::value).unwrap_or(0);
    let mut active_system = BTreeMap::new();
    for state in backfill_system {
        if active_system
            .insert(state.context_key.clone(), state.clone())
            .is_some()
        {
            return Err(DomainError::ImmutableFieldMutation {
                entity: "active_system_state",
                field: "duplicate_context_key",
            });
        }
    }
    // The caller freezes backfill at compaction; later expiration must not remove an already emitted prefix.
    // 调用方在压缩时冻结回填；后续失效不得移除已经发出的前缀。
    let mut backfill_states: Vec<ActiveSystemState> = active_system
        .values()
        .filter(|state| state.source_seq.value() < boundary)
        .cloned()
        .collect();
    backfill_states.sort_by_key(|state| state.source_seq.value());
    let items: Vec<SourcedProjectedItem> = backfill_states
        .iter()
        .filter_map(|state| project_backfill_context(state).transpose())
        .collect::<Result<_, _>>()?;
    let mut fold = ProjectionFold {
        boundary,
        partial_policy,
        frozen_context,
        fingerprint: false,
        items,
        pending: Vec::new(),
        deferred_items: Vec::new(),
    };
    for event in events {
        fold.push(event)?;
    }
    fold.finish()
}

/// One in-order projection pass; `items` only ever grows, so callers may drain it between events.
/// 一次按序投影遍历；`items` 只会增长，调用方可以在事件之间取走它。
struct ProjectionFold<'a> {
    /// Compaction boundary; earlier events are filtered entirely.
    /// 压缩边界；更早的事件被整体过滤。
    boundary: u64,
    /// Partial assistant inclusion policy.
    /// 部分 assistant 内容的纳入策略。
    partial_policy: PartialAssistantPolicy,
    /// Frozen instruction selection of the current compaction generation.
    /// 当前压缩代次冻结的指令选择。
    frozen_context: Option<&'a FrozenContextProjection>,
    /// Fingerprint form: no `provider_source`, durable input text and no tool results.
    /// 指纹形态：不含 `provider_source`、使用可靠输入文字且不含工具结果。
    fingerprint: bool,
    /// Items already emitted in final order.
    /// 已按最终顺序发出的项。
    items: Vec<SourcedProjectedItem>,
    /// API groups still waiting for their terminal boundary, in first-seen order.
    /// 仍在等待终态边界的 API 组，按首次出现顺序。
    pending: Vec<(ApiCallId, PendingGroup)>,
    /// Events observed while an API group is open wait for its terminal boundary.
    /// 在 API 组开放期间观察到的事件必须等待该组终态边界。
    deferred_items: Vec<SourcedProjectedItem>,
}

impl ProjectionFold<'_> {
    /// Applies one event in seq order.
    /// 按 seq 顺序应用一个事件。
    fn push(&mut self, event: &ConversationEvent) -> Result<(), DomainError> {
        let seq_value = event.seq().value();
        if seq_value < self.boundary {
            // Events before the compaction boundary are filtered entirely;
            // still-active system states are restored only through the
            // caller-provided `backfill_system` (plan 7.1.3).
            // 压缩边界前的事件被整体过滤；仍然生效的系统状态只通过调用方提供
            // 的 `backfill_system` 恢复(计划 7.1.3)。
            return Ok(());
        }
        // ApiStats is UiOnly payload but an authoritative API-group boundary.
        // Flush it before visibility filtering so a later Provider-visible
        // system/user/subagent fact can never overtake the completed group.
        // ApiStats 的载荷是 UiOnly，但它是权威 API 组边界。必须在 visibility
        // 过滤前 flush，确保后续 Provider 可见的 system/user/subagent 事实绝不
        // 越过已完成组。
        if let EventBody::ApiStats(stats) = &event.event {
            flush_group(
                &mut self.items,
                &mut self.pending,
                stats.api_call_id,
                stats.status,
                self.partial_policy,
            )?;
            if self.pending.is_empty() {
                self.items.append(&mut self.deferred_items);
            }
            return Ok(());
        }
        if !event.is_provider_visible() {
            return Ok(());
        }
        match &event.event {
            EventBody::SystemContext(context) => {
                validate_system_context_event(context)?;
                if self.frozen_context.is_some_and(|frozen| {
                    event.seq() <= frozen.through_seq
                        && !frozen.active_source_seqs.contains(&event.seq())
                }) {
                    return Ok(());
                }
                let Some(projected) = project_context_event(event, context, self.fingerprint)?
                else {
                    return Ok(());
                };
                if self.pending.is_empty() {
                    self.items.push(projected);
                } else {
                    self.deferred_items.push(projected);
                }
            }
            EventBody::UserInput(input) => {
                // Projection may consume a directly loaded event range; validate host parameters before forwarding them.
                // 投影可能消费直接加载的事件范围；转交宿主参数之前先校验。
                if let Some(parameters) = &input.parameters {
                    parameters.validate(&input.resource_ids)?;
                }
                // The frozen fingerprint format hashes the durable input text. The resource-only note is request
                // rendering derived from the same facts, so introducing or changing it never invalidates a checkpoint.
                // 冻结指纹格式哈希可靠输入文字。仅资源说明是由同一事实派生的请求渲染，引入或修改它都不会使检查点失效。
                let text = if self.fingerprint {
                    input.text.clone()
                } else {
                    provider_visible_user_input_text(&input.text, &input.resource_ids)
                };
                let projected = SourcedProjectedItem {
                    user_prompt_parameters: input.parameters.clone(),
                    source_from_seq: event.seq,
                    source_to_seq: event.seq,
                    item: ProjectedItem::UserInput {
                        text,
                        resource_ids: input.resource_ids.clone(),
                    },
                };
                let had_open_api_group = !self.pending.is_empty();
                flush_pending(&mut self.items, &mut self.pending)?;
                if !had_open_api_group {
                    self.items.append(&mut self.deferred_items);
                }
                self.items.push(projected);
            }
            EventBody::AssistantReasoning(reasoning) => {
                let fingerprint = self.fingerprint;
                let group = pending_group(&mut self.pending, reasoning.api_call_id, event.seq);
                // A provider summary is not the model's own reasoning; replaying it to any route
                // would break the model's context, so it stays display-only.
                // 供应商摘要不是模型自身思考；向任何路由重放都会打断模型上下文，因此只供展示。
                if !reasoning.display_only {
                    group.reasoning = Some(match group.reasoning.take() {
                        Some(current) => current + &reasoning.text,
                        None => reasoning.text.clone(),
                    });
                }
                if !fingerprint && let Some(provider_source) = &reasoning.provider_source {
                    group.provider_source = Some(provider_source.clone());
                }
            }
            EventBody::AssistantText(text) => {
                let fingerprint = self.fingerprint;
                let group = pending_group(&mut self.pending, text.api_call_id, event.seq);
                group.text.push_str(&text.text);
                if !fingerprint && let Some(provider_source) = &text.provider_source {
                    group.provider_source = Some(provider_source.clone());
                }
            }
            EventBody::ToolCall(tool) => {
                let fingerprint = self.fingerprint;
                let group = pending_group(&mut self.pending, tool.api_call_id, event.seq);
                group.tool_calls.push(ProjectedToolCall {
                    tool_call_id: tool.tool_call_id,
                    provider_tool_call_id: tool.provider_tool_call_id.clone(),
                    tool_name: tool.tool_name.clone(),
                    input: tool.input.clone(),
                });
                if !fingerprint && let Some(provider_source) = &tool.provider_source {
                    group.provider_source = Some(provider_source.clone());
                }
                if matches!(
                    tool.status,
                    ToolCallStatus::Completed
                        | ToolCallStatus::Failed
                        | ToolCallStatus::Cancelled
                        | ToolCallStatus::Stopped
                        | ToolCallStatus::Interrupted
                ) {
                    let output =
                        tool.output
                            .as_ref()
                            .ok_or(DomainError::MissingTerminalToolOutput {
                                tool_call_id: tool.tool_call_id.value(),
                                status: projected_tool_status_name(tool.status),
                            })?;
                    // Tool results are new Provider inputs after the replay checkpoint and
                    // never enter the checkpoint fingerprint (plan 5.5.10).
                    // 工具结果是重放检查点之后的新 Provider 输入，绝不进入检查点指纹(计划 5.5.10)。
                    if !fingerprint {
                        group.results.push(SourcedProjectedItem {
                            user_prompt_parameters: None,
                            source_from_seq: event.seq,
                            source_to_seq: event.seq,
                            item: ProjectedItem::ToolResult {
                                tool_call_id: tool.tool_call_id,
                                provider_tool_call_id: tool.provider_tool_call_id.clone(),
                                tool_name: tool.tool_name.clone(),
                                status: tool.status,
                                output: output.clone(),
                            },
                        });
                    }
                }
            }
            EventBody::SubagentReturn(return_event) => {
                let text = render_subagent_result_message(
                    event.seq,
                    &return_event.child_session_id,
                    &return_event.parent_session_id,
                    return_event.child_task_id.as_str(),
                    &return_event.content,
                )?;
                let projected = SourcedProjectedItem {
                    source_from_seq: event.seq,
                    source_to_seq: event.seq,
                    item: ProjectedItem::SubagentReturnText { text },
                    user_prompt_parameters: None,
                };
                // The owning ApiStats releases the return after the complete assistant replay group.
                // 所属 ApiStats 在完整助手回放组之后释放子代理回流。
                // ImmutableProjectionV1 keeps the original boundary to validate published checkpoints.
                // ImmutableProjectionV1 保留原有分组边界，以校验已发布的检查点。
                if !self.fingerprint && !self.pending.is_empty() {
                    self.deferred_items.push(projected);
                    return Ok(());
                }
                let had_open_api_group = !self.pending.is_empty();
                flush_pending(&mut self.items, &mut self.pending)?;
                if !had_open_api_group {
                    self.items.append(&mut self.deferred_items);
                }
                self.items.push(projected);
            }
            EventBody::ApiStats(_) => {}
            EventBody::ApiStarted(_)
            | EventBody::QueuedInputResolution(_)
            | EventBody::TurnBoundary(_)
            | EventBody::TurnStats(_)
            | EventBody::DisplayNote(_)
            | EventBody::MemoryRecall(_)
            | EventBody::RequestConfigChanged(_)
            | EventBody::ExecutionControl(_)
            | EventBody::Collaboration(_)
            | EventBody::ContextMaintenance(_) => {
                // Provider-invisible facts are filtered; the sequence stays
                // strictly in original seq order.
                // Provider 不可见事实被过滤；序列严格保持原始 seq 顺序。
            }
        }
        Ok(())
    }

    /// Returns the items the pass would still emit if it ended now, without consuming its state.
    /// 返回遍历若此刻结束仍会发出的项，不消耗其状态。
    fn pending_tail(&self) -> Result<Vec<SourcedProjectedItem>, DomainError> {
        let mut tail = Vec::new();
        for (_, group) in &self.pending {
            emit_group(&mut tail, group.clone())?;
        }
        if self.pending.is_empty() {
            tail.extend(self.deferred_items.iter().cloned());
        }
        Ok(tail)
    }

    /// Ends the pass: open groups flush in first-seen order, deferred items follow only when none was open.
    /// 结束遍历：开放组按首次出现顺序 flush，只有不存在开放组时才追加延后项。
    fn finish(mut self) -> Result<Vec<SourcedProjectedItem>, DomainError> {
        let had_open_api_group = !self.pending.is_empty();
        flush_pending(&mut self.items, &mut self.pending)?;
        if !had_open_api_group {
            self.items.append(&mut self.deferred_items);
        }
        Ok(self.items)
    }
}

impl ProjectionFold<'static> {
    /// Starts a pass in the frozen fingerprint form over the whole given range.
    /// 以冻结指纹形态开始一次覆盖整个给定范围的遍历。
    fn fingerprint() -> Self {
        Self {
            boundary: 0,
            partial_policy: PartialAssistantPolicy::Preserve,
            frozen_context: None,
            fingerprint: true,
            items: Vec::new(),
            pending: Vec::new(),
            deferred_items: Vec::new(),
        }
    }
}

/// Returns the stable diagnostic name of one projected tool status.
/// 返回一个被投影工具状态的稳定诊断名。
const fn projected_tool_status_name(status: ToolCallStatus) -> &'static str {
    match status {
        ToolCallStatus::Prepared => "prepared",
        ToolCallStatus::Running => "running",
        ToolCallStatus::WaitingUser => "waiting_user",
        ToolCallStatus::Completed => "completed",
        ToolCallStatus::Failed => "failed",
        ToolCallStatus::Cancelled => "cancelled",
        ToolCallStatus::Stopped => "stopped",
        ToolCallStatus::Interrupted => "interrupted",
    }
}

/// Returns a mutable handle to one group's pending accumulation.
/// 返回一个组挂起累积的可变句柄。
fn pending_group(
    pending: &mut Vec<(ApiCallId, PendingGroup)>,
    api_call_id: ApiCallId,
    source_seq: Seq,
) -> &mut PendingGroup {
    let existing = pending.iter().position(|(id, _)| *id == api_call_id);
    let group = match existing {
        Some(index) => &mut pending[index].1,
        None => {
            pending.push((api_call_id, PendingGroup::default()));
            let index = pending.len() - 1;
            &mut pending[index].1
        }
    };
    group.source_from_seq.get_or_insert(source_seq);
    group.source_to_seq = Some(source_seq);
    group
}

/// Finalizes the current group according to its authoritative API terminal status.
/// 根据权威 API 终态完成当前组的投影。
///
/// Completed groups become Provider history. Failed, cancelled or interrupted groups keep partial
/// reasoning and text only in the durable ledger, while terminal tool facts remain projected with
/// their declaring calls so later requests retain a valid tool-call/result pair.
/// 成功组进入 Provider 历史。失败、取消或中断组的部分推理与正文只保留在可靠账本中；终态工具事实
/// 仍与声明它们的调用一同投影，使后续请求保持合法的工具调用/结果配对。
fn flush_group(
    items: &mut Vec<SourcedProjectedItem>,
    pending: &mut Vec<(ApiCallId, PendingGroup)>,
    api_call_id: ApiCallId,
    status: ApiCallStatus,
    partial_policy: PartialAssistantPolicy,
) -> Result<(), DomainError> {
    if let Some(index) = pending.iter().position(|(id, _)| *id == api_call_id) {
        let (_, mut group) = pending.remove(index);
        if partial_policy == PartialAssistantPolicy::Omit && status != ApiCallStatus::Completed {
            group.text.clear();
            group.reasoning = None;
            group.provider_source = None;
            if group.tool_calls.is_empty() && group.results.is_empty() {
                return Ok(());
            }
        }
        emit_group(items, group)?;
    }
    Ok(())
}

/// Flushes every pending group in first-seen order.
/// 按首次出现顺序 flush 全部挂起组。
fn flush_pending(
    items: &mut Vec<SourcedProjectedItem>,
    pending: &mut Vec<(ApiCallId, PendingGroup)>,
) -> Result<(), DomainError> {
    let groups: Vec<PendingGroup> = pending.drain(..).map(|(_, group)| group).collect();
    for group in groups {
        emit_group(items, group)?;
    }
    Ok(())
}

/// Emits one completed group: assistant message then its tool results.
/// 发射一个完成的组：assistant 消息与随后的工具结果。
fn emit_group(
    items: &mut Vec<SourcedProjectedItem>,
    group: PendingGroup,
) -> Result<(), DomainError> {
    let source_from_seq = group
        .source_from_seq
        .ok_or(DomainError::ImmutableFieldMutation {
            entity: "provider_projection_group",
            field: "source_from_seq",
        })?;
    let source_to_seq = group
        .source_to_seq
        .ok_or(DomainError::ImmutableFieldMutation {
            entity: "provider_projection_group",
            field: "source_to_seq",
        })?;
    let tool_calls = group.tool_calls;
    items.push(SourcedProjectedItem {
        source_from_seq,
        source_to_seq,
        user_prompt_parameters: None,
        item: ProjectedItem::AssistantText {
            text: group.text,
            reasoning: group.reasoning,
            tool_calls,
            provider_source: group.provider_source.map(Box::new),
        },
    });
    items.extend(group.results);
    Ok(())
}

/// Renders the provider role hint with its stable default.
/// 渲染 Provider 角色提示及其稳定默认值。
fn role_hint(hint: Option<SystemRoleHint>) -> ProjectedSystemRole {
    match hint {
        Some(SystemRoleHint::Developer) => ProjectedSystemRole::Developer,
        Some(SystemRoleHint::System) => ProjectedSystemRole::System,
        Some(SystemRoleHint::HiddenUserShell) => ProjectedSystemRole::HiddenUserShell,
        None => ProjectedSystemRole::Developer,
    }
}

/// Computes the replay fingerprint over the immutable Provider-visible
/// projection of one covered range.
/// 对一段覆盖范围内的不可变 Provider 可见投影计算重放指纹。
///
/// The hash covers the projected items only; `provider_source` objects and
/// host-later tool fields (output, changeset, terminal status, timing) never
/// enter it. Partial assistant facts remain hashed even when request policy excludes them.
/// 哈希只覆盖投影项；`provider_source` 对象与宿主后写的工具字段(output、
/// changeset、终态、时间)绝不进入指纹。即使请求策略排除部分 assistant 事实，它们仍参与哈希。
pub fn provider_visible_fingerprint(
    events: &[ConversationEvent],
    coverage_until_seq: Seq,
) -> Result<String, DomainError> {
    provider_visible_fingerprint_of(events, coverage_until_seq)
}

/// Computes one replay fingerprint over borrowed events taken in the given order.
/// 按给定顺序对借用事件计算一个重放指纹。
/// Only events at or before `coverage_until_seq` participate; nothing is cloned beyond the projected items.
/// 只有不晚于 `coverage_until_seq` 的事件参与；除投影项外不复制任何内容。
pub(crate) fn provider_visible_fingerprint_of<'a>(
    events: impl IntoIterator<Item = &'a ConversationEvent>,
    coverage_until_seq: Seq,
) -> Result<String, DomainError> {
    let coverage = coverage_until_seq.value();
    let mut fold = ProjectionFold::fingerprint();
    let mut digest = FingerprintDigest::new();
    for event in events
        .into_iter()
        .filter(|event| event.seq().value() <= coverage)
    {
        fold.push(event)?;
        digest.absorb(&mut fold.items, coverage)?;
    }
    digest.snapshot(&fold, coverage)
}

/// Computes the fingerprints of several coverage boundaries in one pass over seq-ordered events.
/// 对按 seq 排序的事件单次遍历，计算多个覆盖边界的指纹。
/// `coverages` must be ascending; every result equals `provider_visible_fingerprint` of the same slice.
/// `coverages` 必须升序；每个结果都等于对同一切片调用 `provider_visible_fingerprint`。
pub(crate) fn provider_visible_fingerprints(
    events: &[ConversationEvent],
    coverages: &[Seq],
) -> Result<Vec<String>, DomainError> {
    let ordered = events.windows(2).all(|pair| pair[0].seq() < pair[1].seq())
        && coverages.windows(2).all(|pair| pair[0] <= pair[1]);
    if !ordered {
        // Unordered input keeps the exact filtered semantics, one boundary at a time.
        // 无序输入逐个边界保持精确的过滤语义。
        return coverages
            .iter()
            .map(|coverage| provider_visible_fingerprint_of(events, *coverage))
            .collect();
    }
    let mut fold = ProjectionFold::fingerprint();
    let mut digest = FingerprintDigest::new();
    let mut digests = Vec::with_capacity(coverages.len());
    let mut next = 0;
    for coverage in coverages {
        while let Some(event) = events.get(next)
            && event.seq() <= *coverage
        {
            fold.push(event)?;
            digest.absorb(&mut fold.items, coverage.value())?;
            next += 1;
        }
        digests.push(digest.snapshot(&fold, coverage.value())?);
    }
    Ok(digests)
}

/// Verifies checkpoints against their declared fingerprint formats without rewriting them.
/// 按检查点声明的指纹格式校验而不重写它们。
///
/// A digest covers the events from the start of the window that was resident when it was written, which is
/// always the loaded slice start or a later segment start. Each checkpoint is first checked against the whole
/// slice, then against every later candidate start it covers; matching any of them verifies it.
/// 摘要覆盖写入时常驻窗口起点之后的事件，该起点总是已加载切片的起点或更晚的分段起点。每个检查点先按整个
/// 切片校验，再按其覆盖的每个更晚候选起点校验；任一匹配即通过。
///
/// # Returns
/// 返回值
/// For each source in order, `None` when it verifies or the whole-slice digest when it does not.
/// 按顺序为每个来源返回：通过时为 `None`，否则为整个切片的摘要。
pub(crate) fn provider_fingerprint_mismatches(
    events: &[ConversationEvent],
    later_window_starts: &[Seq],
    sources: &[&ProviderSource],
) -> Result<Vec<Option<String>>, DomainError> {
    // Exhaustive dispatch forces any future format to define its verification behavior.
    // 穷尽分派强制未来格式定义自身的校验行为。
    // This stable contract must not change when request eligibility changes.
    // 请求资格变化时，不得改变此稳定契约。
    for source in sources {
        match source.fingerprint_version {
            ProviderFingerprintVersion::ImmutableProjectionV1 => {}
        }
    }
    let mut order: Vec<usize> = (0..sources.len()).collect();
    order.sort_by_key(|index| sources[*index].covered_until_seq);
    let coverages: Vec<Seq> = order
        .iter()
        .map(|index| sources[*index].covered_until_seq)
        .collect();
    let mut mismatches: Vec<Option<String>> = vec![None; sources.len()];
    for (index, digest) in order
        .iter()
        .zip(provider_visible_fingerprints(events, &coverages)?)
    {
        if sources[*index].fingerprint_sha256 != digest {
            mismatches[*index] = Some(digest);
        }
    }
    let ordered = events.windows(2).all(|pair| pair[0].seq() < pair[1].seq());
    let mut starts = later_window_starts.to_vec();
    starts.sort();
    starts.dedup();
    for start in starts {
        if !ordered {
            break;
        }
        let remaining: Vec<usize> = order
            .iter()
            .copied()
            .filter(|index| {
                mismatches[*index].is_some() && sources[*index].covered_until_seq >= start
            })
            .collect();
        if remaining.is_empty() {
            continue;
        }
        let from = events.partition_point(|event| event.seq() < start);
        let coverages: Vec<Seq> = remaining
            .iter()
            .map(|index| sources[*index].covered_until_seq)
            .collect();
        for (index, digest) in remaining
            .iter()
            .zip(provider_visible_fingerprints(&events[from..], &coverages)?)
        {
            if sources[*index].fingerprint_sha256 == digest {
                mismatches[*index] = None;
            }
        }
    }
    Ok(mismatches)
}

/// Verifies one checkpoint against its declared fingerprint format without rewriting it.
/// 按检查点声明的指纹格式校验一个检查点而不重写它。
/// `events` is the resident ledger, `later_window_starts` the later segment starts it may have been written from.
/// `events` 为常驻账本，`later_window_starts` 为它可能据以写入的更晚分段起点。
pub(crate) fn validate_provider_fingerprint(
    events: &[ConversationEvent],
    later_window_starts: &[Seq],
    source: &ProviderSource,
) -> Result<(), DomainError> {
    match provider_fingerprint_mismatches(events, later_window_starts, &[source])?
        .into_iter()
        .next()
        .flatten()
    {
        None => Ok(()),
        Some(expected) => Err(DomainError::ProviderSourceFingerprintMismatch {
            seq: source.covered_until_seq.value(),
            stored: source.fingerprint_sha256.clone(),
            expected,
        }),
    }
}

/// Streams the frozen fingerprint bytes: the compact JSON array of projected items.
/// 流式写入冻结指纹字节：投影项的紧凑 JSON 数组。
#[derive(Clone)]
struct FingerprintDigest {
    /// Hash state after `[` and every item emitted so far.
    /// 写入 `[` 及迄今全部已发出项后的哈希状态。
    hasher: Sha256,
    /// Whether at least one item was written, so the next one needs a separator.
    /// 是否已写入至少一项，下一项因此需要分隔符。
    has_items: bool,
}

impl FingerprintDigest {
    /// Opens the array.
    /// 打开数组。
    fn new() -> Self {
        let mut hasher = Sha256::new();
        hasher.update(b"[");
        Self {
            hasher,
            has_items: false,
        }
    }

    /// Hashes one item exactly as `serde_json` writes it inside a compact array.
    /// 按 `serde_json` 在紧凑数组中的写法哈希一项。
    fn write(&mut self, item: &ProjectedItem, coverage: u64) -> Result<(), DomainError> {
        let bytes = serde_json::to_vec(item)
            .map_err(|_| DomainError::reference("fingerprint", coverage))?;
        if self.has_items {
            self.hasher.update(b",");
        }
        self.hasher.update(bytes);
        self.has_items = true;
        Ok(())
    }

    /// Moves every already emitted item into the hash.
    /// 将全部已发出项移入哈希。
    fn absorb(
        &mut self,
        items: &mut Vec<SourcedProjectedItem>,
        coverage: u64,
    ) -> Result<(), DomainError> {
        for sourced in items.drain(..) {
            self.write(&sourced.item, coverage)?;
        }
        Ok(())
    }

    /// Finishes a copy as if the pass ended at this boundary; the running state continues unchanged.
    /// 以遍历在此边界结束的方式完成一份副本；运行中的状态保持不变。
    fn snapshot(&self, fold: &ProjectionFold<'_>, coverage: u64) -> Result<String, DomainError> {
        let mut copy = self.clone();
        for sourced in fold.pending_tail()? {
            copy.write(&sourced.item, coverage)?;
        }
        copy.hasher.update(b"]");
        Ok(hex_encode(&copy.hasher.finalize()))
    }
}

/// Encodes one digest as lowercase hex.
/// 把一个摘要编码为小写十六进制。
fn hex_encode(bytes: &[u8]) -> String {
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        output.push_str(&format!("{byte:02x}"));
    }
    output
}

/// Convenience projection entry for documents.
/// 文档投影便捷入口。
pub fn project_document(
    document: &crate::v1::document::SessionDocument,
    retained_from_seq: Option<Seq>,
    backfill_system: &[ActiveSystemState],
) -> Result<Vec<ProjectedItem>, DomainError> {
    project_provider_items(document.events(), retained_from_seq, backfill_system)
}

#[cfg(test)]
#[path = "projection/fingerprint_tests.rs"]
mod fingerprint_tests;

#[cfg(test)]
mod tests_projection {
    use super::*;
    use crate::v1::document::{SessionDocument, ToolCompletion};
    use crate::v1::stats::UsageSnapshot;

    /// Only a blank input with resources receives the resource-only note.
    /// 只有带资源的空白输入才会得到仅资源说明。
    #[test]
    fn resource_only_input_projects_the_fixed_note() {
        let resources = [ResourceId::try_new(3).unwrap()];
        assert_eq!(
            provider_visible_user_input_text(" \n", &resources),
            RESOURCE_ONLY_INPUT_TEXT
        );
        assert_eq!(provider_visible_user_input_text("look", &resources), "look");
        assert_eq!(provider_visible_user_input_text("", &[]), "");
    }

    fn build_document() -> SessionDocument {
        let mut document = SessionDocument::new("sess", "project", "title", 1_700_000_000_000);
        document
            .submit_root_input_fixture("hello", Vec::new(), 1_700_000_000_000)
            .unwrap();
        let api = document
            .start_api(
                ApiPurposeKind::MainGeneration,
                crate::v1::event::ApiRequestSnapshot::new("openai", "gpt-5"),
                0,
            )
            .unwrap();
        document
            .append_reasoning(
                api,
                "think",
                AssistantSemanticStatus::Completed,
                1_700_000_000_000,
            )
            .unwrap();
        document
            .append_assistant_text(
                api,
                "hi",
                AssistantSemanticStatus::Completed,
                1_700_000_000_000,
            )
            .unwrap();
        let tool = document
            .start_tool(
                api,
                "shell",
                ToolPayload::try_new(serde_json::json!({"cmd": "ls"})).unwrap(),
                Some("pt-1".to_string()),
                1_700_000_000_000,
            )
            .unwrap();
        document
            .finish_tool(
                api,
                tool,
                crate::v1::document::ToolCompletion {
                    output: Some(ToolPayload::try_new(serde_json::json!({"ok": true})).unwrap()),
                    changeset: None,
                    status: ToolCallStatus::Completed,
                    finished_at_ms: 1_700_000_000_000,
                    external_refs: Vec::new(),
                    generated_resources: Vec::new(),
                },
            )
            .unwrap();
        document
            .complete_api_group(
                api,
                crate::v1::document::ApiCompletion {
                    request: ApiRequestSnapshot::new("openai", "gpt-5"),
                    usage: UsageSnapshot::default(),
                    status: ApiCallStatus::Completed,
                    end_reason: Some(ApiEndReason::CompletedSuccessfully),
                    error: None,
                    continuation_eligibility: ContinuationEligibility::Forbidden,
                    timing: ApiTimings::default(),
                    provider_source: None,
                    completed_at_ms: 1_700_000_000_000,
                },
            )
            .unwrap();
        document
            .close_turn(TurnOutcome::Completed, 1, 1_700_000_000_000)
            .unwrap();
        document
    }

    fn kinds(items: &[ProjectedItem]) -> Vec<&'static str> {
        items
            .iter()
            .map(|item| match item {
                ProjectedItem::UserInput { .. } => "user",
                ProjectedItem::AssistantText { .. } => "assistant",
                ProjectedItem::ToolResult { .. } => "tool_result",
                ProjectedItem::SystemText { .. } => "system",
                ProjectedItem::SubagentReturnText { .. } => "subagent",
                ProjectedItem::AssistantHandoff { .. } => "assistant_handoff",
            })
            .collect()
    }

    /// Completes one tool-free physical API inside the currently open logical Turn.
    /// 在当前开放逻辑 Turn 内完成一次无工具物理 API。
    fn complete_text_api(document: &mut SessionDocument, text: &str, now_ms: i64) -> ApiCallId {
        let api_call_id = document
            .start_api(
                ApiPurposeKind::MainGeneration,
                ApiRequestSnapshot::new("openai", "gpt-5"),
                now_ms,
            )
            .expect("physical API must start");
        document
            .append_assistant_text(
                api_call_id,
                text,
                AssistantSemanticStatus::Completed,
                now_ms,
            )
            .expect("assistant text must persist");
        document
            .complete_api_group(
                api_call_id,
                crate::v1::document::ApiCompletion {
                    request: ApiRequestSnapshot::new("openai", "gpt-5"),
                    usage: UsageSnapshot::default(),
                    status: ApiCallStatus::Completed,
                    end_reason: Some(ApiEndReason::CompletedSuccessfully),
                    error: None,
                    continuation_eligibility: ContinuationEligibility::Forbidden,
                    timing: ApiTimings::default(),
                    provider_source: None,
                    completed_at_ms: now_ms,
                },
            )
            .expect("physical API must complete");
        api_call_id
    }

    /// Provider-invisible events are filtered; the visible sequence keeps the
    /// assistant message followed by its tool results.
    /// Provider 不可见事件被过滤；可见序列保持 assistant 消息后随工具结果。
    #[test]
    fn projection_filters_invisible_and_keeps_order() {
        let document = build_document();
        let items = project_document(&document, None, &[]).unwrap();
        assert_eq!(kinds(&items), vec!["user", "assistant", "tool_result"]);
        match &items[1] {
            ProjectedItem::AssistantText {
                text,
                reasoning,
                tool_calls,
                provider_source,
            } => {
                assert_eq!(text, "hi");
                assert_eq!(reasoning.as_deref(), Some("think"));
                assert_eq!(tool_calls.len(), 1);
                assert!(provider_source.is_none());
            }
            _ => unreachable!(),
        }
    }

    /// Display-only summary reasoning stays in the ledger but never reaches the Provider projection.
    /// 仅展示的摘要思考保留在账本中，但绝不进入 Provider 投影。
    #[test]
    fn projection_omits_display_only_reasoning() -> Result<(), DomainError> {
        let mut document = SessionDocument::new("summary", "project", "title", 1);
        document.submit_root_input_fixture("hello", Vec::new(), 1)?;
        let api_call_id = document.start_api(
            ApiPurposeKind::MainGeneration,
            ApiRequestSnapshot::new("openai", "gpt-5"),
            1,
        )?;
        document.append_reasoning_with_display_only(
            api_call_id,
            "summary",
            AssistantSemanticStatus::Streaming,
            true,
            1,
        )?;
        document.append_reasoning_with_display_only(
            api_call_id,
            "summary",
            AssistantSemanticStatus::Completed,
            true,
            1,
        )?;
        document.append_assistant_text(api_call_id, "hi", AssistantSemanticStatus::Completed, 1)?;

        let items = project_document(&document, None, &[])?;
        assert!(matches!(
            items.as_slice(),
            [
                ProjectedItem::UserInput { .. },
                ProjectedItem::AssistantText { reasoning: None, text, .. }
            ] if text == "hi"
        ));
        assert!(document.events().iter().any(|event| matches!(
            &event.event,
            EventBody::AssistantReasoning(reasoning)
                if reasoning.display_only && reasoning.text == "summary"
        )));
        Ok(())
    }

    /// The display-only marker may be raised while streaming but never cleared or raised afterwards.
    /// 仅展示标记可在流式期间置位，但之后既不能清除也不能再置位。
    #[test]
    fn display_only_marker_is_monotonic_while_streaming() -> Result<(), DomainError> {
        let mut document = SessionDocument::new("marker", "project", "title", 1);
        document.submit_root_input_fixture("hello", Vec::new(), 1)?;
        let api_call_id = document.start_api(
            ApiPurposeKind::MainGeneration,
            ApiRequestSnapshot::new("openai", "gpt-5"),
            1,
        )?;
        document.append_reasoning(api_call_id, "a", AssistantSemanticStatus::Streaming, 1)?;
        document.append_reasoning_with_display_only(
            api_call_id,
            "ab",
            AssistantSemanticStatus::Streaming,
            true,
            1,
        )?;
        assert!(matches!(
            document.append_reasoning(api_call_id, "abc", AssistantSemanticStatus::Streaming, 1),
            Err(DomainError::ImmutableFieldMutation {
                field: "display_only",
                ..
            })
        ));

        let mut sealed = SessionDocument::new("sealed", "project", "title", 1);
        sealed.submit_root_input_fixture("hello", Vec::new(), 1)?;
        let sealed_api = sealed.start_api(
            ApiPurposeKind::MainGeneration,
            ApiRequestSnapshot::new("openai", "gpt-5"),
            1,
        )?;
        sealed.append_reasoning(sealed_api, "a", AssistantSemanticStatus::Completed, 1)?;
        assert!(matches!(
            sealed.append_reasoning_with_display_only(
                sealed_api,
                "a",
                AssistantSemanticStatus::Completed,
                true,
                1,
            ),
            Err(DomainError::ImmutableFieldMutation {
                field: "display_only",
                ..
            })
        ));
        Ok(())
    }

    /// An interrupted partial assistant stays visible in the ledger but is absent from the next
    /// Provider request when same-turn guidance follows immediately.
    /// 被中断的部分 assistant 仍在账本中可见，但同回合指令紧随其后时不会进入下一次 Provider 请求。
    #[test]
    fn projection_excludes_interrupted_partial_assistant_before_same_turn_guidance()
    -> Result<(), DomainError> {
        let mut document = SessionDocument::new("interrupted", "project", "title", 1);
        let turn_id = document.submit_root_input_fixture("inspect tools", Vec::new(), 1)?;
        let api_call_id = document.start_api(
            ApiPurposeKind::MainGeneration,
            ApiRequestSnapshot::new("deepseek", "deepseek-flash"),
            2,
        )?;

        // Cover the stricter boundary where reasoning was sealed before the physical API was stopped.
        // 覆盖推理先封口、随后物理 API 才被停止的更严格边界。
        document.append_reasoning(
            api_call_id,
            "partial reasoning",
            AssistantSemanticStatus::Completed,
            3,
        )?;
        document.append_assistant_text(
            api_call_id,
            "partial answer",
            AssistantSemanticStatus::Streaming,
            4,
        )?;
        document.interrupt_active_api(5)?;
        document.append_in_turn_guidance_before_api(
            crate::v1::ids::ClientActionId::try_new("inspect-only-guidance")?,
            String::from("Do not modify files. Inspect only."),
            6,
        )?;

        let items = project_document(&document, None, &[])?;
        assert_eq!(
            document.active_turn().map(|turn| turn.turn_id),
            Some(turn_id)
        );
        assert_eq!(kinds(&items), vec!["user", "user"]);
        assert!(matches!(
            &items[0],
            ProjectedItem::UserInput { text, .. } if text == "inspect tools"
        ));
        assert!(matches!(
            &items[1],
            ProjectedItem::UserInput { text, .. } if text == "Do not modify files. Inspect only."
        ));
        assert!(document.events().iter().any(|event| matches!(
            &event.event,
            EventBody::AssistantReasoning(reasoning)
                if reasoning.api_call_id == api_call_id && reasoning.text == "partial reasoning"
        )));
        Ok(())
    }

    /// Provider projection preserves the exact replay source selected by the document.
    /// Provider 投影保留由文档选定的精确重放来源。
    #[test]
    fn projection_preserves_provider_source_on_assistant_group() {
        let mut document = SessionDocument::new("source", "project", "title", 1);
        document
            .submit_root_input_fixture("hello", Vec::new(), 1)
            .expect("root input must persist");
        let api_call_id = document
            .start_api(
                ApiPurposeKind::MainGeneration,
                ApiRequestSnapshot::new("openai", "gpt-5"),
                2,
            )
            .expect("API must start");
        document
            .append_assistant_text(api_call_id, "answer", AssistantSemanticStatus::Completed, 3)
            .expect("assistant text must persist");
        document
            .complete_api_group(
                api_call_id,
                crate::v1::document::ApiCompletion {
                    request: ApiRequestSnapshot::new("openai", "gpt-5"),
                    usage: UsageSnapshot::default(),
                    status: ApiCallStatus::Completed,
                    end_reason: Some(ApiEndReason::CompletedSuccessfully),
                    error: None,
                    continuation_eligibility: ContinuationEligibility::Forbidden,
                    timing: ApiTimings::default(),
                    provider_source: Some(ProviderSourceInput {
                        provider: String::from("openai"),
                        profile: None,
                        model: String::from("gpt-5"),
                        connection_id: None,
                        message_id: Some(String::from("response-1")),
                        response_id: None,
                        replay: None,
                    }),
                    completed_at_ms: 4,
                },
            )
            .expect("API must complete");

        let items = project_document(&document, None, &[]).expect("projection must succeed");
        let provider_source = items.iter().find_map(|item| match item {
            ProjectedItem::AssistantText {
                provider_source, ..
            } => provider_source.as_ref(),
            _ => None,
        });
        let provider_source = provider_source.expect("assistant group must retain provider source");
        assert_eq!(provider_source.provider, "openai");
        assert_eq!(provider_source.model, "gpt-5");
        assert_eq!(provider_source.message_id.as_deref(), Some("response-1"));
        assert_eq!(provider_source.covered_until_seq.value(), 3);
        assert_eq!(provider_source.fingerprint_sha256.len(), 64);
    }

    /// UiOnly ApiStats flushes its API group before a later User context envelope.
    /// UiOnly ApiStats 在后续 User 上下文信封前 flush 其 API 组。
    #[test]
    fn api_stats_boundary_precedes_following_system_context_golden()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut document = build_document();
        document.append_system_context(
            None,
            "goal_continuation",
            SystemContextOperation::Upsert,
            SystemContextScope::Session,
            None,
            None,
            "next",
            1_700_000_000_001,
        )?;

        let items = project_document(&document, None, &[])?;
        let actual = serde_json::to_string(&items)?;
        let actual: serde_json::Value = serde_json::from_str(&actual)?;
        assert_eq!(
            actual[0]["kind"],
            serde_json::Value::String(String::from("user_input"))
        );
        assert_eq!(
            actual[1]["kind"],
            serde_json::Value::String(String::from("assistant_text"))
        );
        assert_eq!(
            actual[2]["kind"],
            serde_json::Value::String(String::from("tool_result"))
        );
        assert_eq!(
            actual[3]["kind"],
            serde_json::Value::String(String::from("user_input"))
        );
        let context_text = actual[3]["text"]
            .as_str()
            .expect("dynamic context must project as user text");
        let context_event = document
            .events()
            .iter()
            .find(|event| matches!(event.event, EventBody::SystemContext(_)))
            .expect("context event must persist");
        assert_eq!(
            context_text,
            format!(
                "<vulcan_context_update version=\"1\" event_id=\"v1-context-update-{}-goal_continuation\" kind=\"context_update\" source=\"host\" target=\"model\" scope=\"session\">next</vulcan_context_update>",
                context_event.seq.value()
            )
        );
        Ok(())
    }

    /// A tool event expands into a tool call and its result from one event.
    /// 一个工具事件展开为来自同一事件的工具调用与其结果。
    #[test]
    fn tool_event_expands_into_call_and_result() {
        let document = build_document();
        let expected_tool_call_id = document
            .events()
            .iter()
            .find_map(|event| match &event.event {
                EventBody::ToolCall(tool) => Some(tool.tool_call_id),
                _ => None,
            })
            .expect("fixture must contain one tool");
        let items = project_document(&document, None, &[]).unwrap();
        match &items[1] {
            ProjectedItem::AssistantText { tool_calls, .. } => {
                assert_eq!(tool_calls.len(), 1);
                assert_eq!(tool_calls[0].tool_call_id, expected_tool_call_id);
            }
            _ => unreachable!(),
        }
        match &items[2] {
            ProjectedItem::ToolResult {
                tool_call_id,
                provider_tool_call_id,
                tool_name,
                status,
                ..
            } => {
                assert_eq!(*tool_call_id, expected_tool_call_id);
                assert_eq!(provider_tool_call_id.as_deref(), Some("pt-1"));
                assert_eq!(tool_name, "shell");
                assert_eq!(*status, ToolCallStatus::Completed);
            }
            _ => unreachable!(),
        }
    }

    /// Local tool identity pairs call and result even when the Provider supplied no native id.
    /// 即使 Provider 未提供原生 id，本地工具身份仍会配对调用与结果。
    #[test]
    fn local_tool_identity_pairs_projection_without_provider_id() {
        let mut document = SessionDocument::new("s", "p", "t", 1);
        document
            .submit_root_input_fixture("run", Vec::new(), 1)
            .unwrap();
        let api = document
            .start_api(
                ApiPurposeKind::MainGeneration,
                ApiRequestSnapshot::new("openai", "gpt-5"),
                2,
            )
            .unwrap();
        let tool_call_id = document
            .start_tool(
                api,
                "shell",
                ToolPayload::try_new(serde_json::json!({"cmd": "pwd"})).unwrap(),
                None,
                3,
            )
            .unwrap();
        document
            .finish_tool(
                api,
                tool_call_id,
                ToolCompletion {
                    output: Some(
                        ToolPayload::try_new(serde_json::json!({"exit_code": 0})).unwrap(),
                    ),
                    changeset: None,
                    status: ToolCallStatus::Completed,
                    finished_at_ms: 4,
                    external_refs: Vec::new(),
                    generated_resources: Vec::new(),
                },
            )
            .unwrap();
        document
            .complete_api_group(
                api,
                crate::v1::document::ApiCompletion {
                    request: ApiRequestSnapshot::new("openai", "gpt-5"),
                    usage: UsageSnapshot::default(),
                    status: ApiCallStatus::Completed,
                    end_reason: Some(ApiEndReason::CompletedSuccessfully),
                    error: None,
                    continuation_eligibility: ContinuationEligibility::Forbidden,
                    timing: ApiTimings::default(),
                    provider_source: None,
                    completed_at_ms: 5,
                },
            )
            .unwrap();

        let items = project_document(&document, None, &[]).unwrap();
        let projected_call = items.iter().find_map(|item| match item {
            ProjectedItem::AssistantText { tool_calls, .. } => tool_calls.first(),
            _ => None,
        });
        let projected_result = items.iter().find(|item| {
            matches!(
                item,
                ProjectedItem::ToolResult {
                    tool_call_id: value,
                    provider_tool_call_id: None,
                    ..
                } if *value == tool_call_id
            )
        });
        assert_eq!(
            projected_call.map(|call| (call.tool_call_id, call.provider_tool_call_id.as_ref())),
            Some((tool_call_id, None))
        );
        let projected_result = projected_result.expect("local result pair must be projected");

        let json = serde_json::to_string(projected_result).unwrap();
        let decoded: ProjectedItem = serde_json::from_str(&json).unwrap();
        assert_eq!(&decoded, projected_result);
        let mut missing_local_id = serde_json::to_value(projected_result).unwrap();
        missing_local_id
            .as_object_mut()
            .expect("projected item must serialize as an object")
            .remove("tool_call_id");
        assert!(serde_json::from_value::<ProjectedItem>(missing_local_id).is_err());
    }

    /// The fingerprint is a stable sha-256 digest over the immutable
    /// Provider-visible projection: host-later tool fields never move it,
    /// provider-produced tool arguments do.
    /// 指纹是对不可变 Provider 可见投影的稳定 sha-256 摘要：宿主后写的工具
    /// 字段绝不改变它，Provider 产生的工具参数会改变它。
    #[test]
    fn fingerprint_is_stable_and_excludes_host_fields() {
        let document = build_document();
        let coverage = document.events().last().unwrap().seq();
        let first = provider_visible_fingerprint(document.events(), coverage).unwrap();
        let again = provider_visible_fingerprint(document.events(), coverage).unwrap();
        assert_eq!(first, again);
        assert_eq!(first.len(), 64, "sha-256 hex digest length");

        // Host-later tool output/changeset/status/timing must not move the
        // fingerprint.
        // 宿主后写的工具 output/changeset/状态/时间绝不改变指纹。
        let mut host_later = document.events().to_vec();
        for event in &mut host_later {
            if let EventBody::ToolCall(tool) = &mut event.event {
                tool.output =
                    Some(ToolPayload::try_new(serde_json::json!({"host": true})).unwrap());
                tool.changeset = Some(vulcan_change_set::PersistentChangeSet {
                    mode: vulcan_change_set::ChangeSetMode::Applied,
                    summary: None,
                    files: Vec::new(),
                    diagnostics: Vec::new(),
                });
                tool.status = ToolCallStatus::Interrupted;
                tool.finished_at_ms = Some(99);
            }
        }
        let after_host_later = provider_visible_fingerprint(&host_later, coverage).unwrap();
        assert_eq!(after_host_later, first);

        // Provider-produced tool arguments DO move the fingerprint.
        // Provider 产生的工具参数确实会改变指纹。
        let mut changed_args = document.events().to_vec();
        for event in &mut changed_args {
            if let EventBody::ToolCall(tool) = &mut event.event {
                tool.input = ToolPayload::try_new(serde_json::json!({"cmd": "pwd"})).unwrap();
            }
        }
        let after_args = provider_visible_fingerprint(&changed_args, coverage).unwrap();
        assert_ne!(after_args, first);
    }

    /// Root attachment-only input preserves resource order and participates in the fingerprint.
    /// 仅附件根输入会保留资源顺序并参与指纹计算。
    #[test]
    fn root_attachment_only_input_projects_ordered_resources_and_fingerprint() {
        let mut document = SessionDocument::new("sess", "project", "title", 1);
        let first_resource = ResourceId::try_new(20).unwrap();
        let second_resource = ResourceId::try_new(10).unwrap();
        document
            .submit_root_input_fixture("", vec![first_resource, second_resource], 1)
            .unwrap();

        let items = project_document(&document, None, &[]).unwrap();
        assert!(matches!(
            &items[0],
            ProjectedItem::UserInput { text, resource_ids }
                if text == RESOURCE_ONLY_INPUT_TEXT && resource_ids == &vec![first_resource, second_resource]
        ));
        let coverage = document.events().last().unwrap().seq();
        let original = provider_visible_fingerprint(document.events(), coverage).unwrap();
        let mut reordered = document.events().to_vec();
        let EventBody::UserInput(input) = &mut reordered[0].event else {
            unreachable!("root event must be user input")
        };
        input.resource_ids.swap(0, 1);
        let changed = provider_visible_fingerprint(&reordered, coverage).unwrap();
        assert_ne!(original, changed);
    }

    /// Supplementary and queued inputs use the same resource-preserving projection contract.
    /// 过程内补充输入与排队输入使用同一资源保真投影契约。
    #[test]
    fn supplementary_and_queued_inputs_project_ordered_resources() {
        let supplementary_resource = ResourceId::try_new(30).unwrap();
        let mut in_turn = SessionDocument::new("in-turn", "project", "title", 1);
        in_turn
            .submit_root_input_fixture("root", Vec::new(), 1)
            .unwrap();
        in_turn
            .add_pending_in_turn_input_fixture("", vec![supplementary_resource], 2)
            .unwrap();
        in_turn
            .start_api(
                ApiPurposeKind::MainGeneration,
                ApiRequestSnapshot::new("openai", "gpt-5"),
                3,
            )
            .unwrap();
        in_turn.interrupt_active_api(4).unwrap();
        let promoted = in_turn
            .events()
            .iter()
            .find_map(|event| match &event.event {
                EventBody::UserInput(input)
                    if input.input_source == UserInputSource::PendingInTurn =>
                {
                    Some(event.seq)
                }
                _ => None,
            })
            .expect("supplementary input must be promoted by interruption");
        let supplementary_items = project_document(&in_turn, None, &[]).unwrap();
        assert!(matches!(
            &supplementary_items[1],
            ProjectedItem::UserInput { text, resource_ids }
                if text == RESOURCE_ONLY_INPUT_TEXT && resource_ids == &vec![supplementary_resource]
        ));
        let retained_items = project_document(&in_turn, Some(promoted), &[]).unwrap();
        assert_eq!(retained_items.len(), 1);
        assert!(matches!(
            &retained_items[0],
            ProjectedItem::UserInput { resource_ids, .. }
                if resource_ids == &vec![supplementary_resource]
        ));

        let queued_resource = ResourceId::try_new(40).unwrap();
        let mut queued = SessionDocument::new("queued", "project", "title", 1_700_000_000_000);
        let queued_turn = queued
            .submit_root_input_fixture("root", Vec::new(), 1_700_000_000_000)
            .unwrap();
        queued
            .enqueue_input_fixture("", vec![queued_resource], 1_700_000_000_001)
            .unwrap();
        complete_text_api(&mut queued, "done", 1_700_000_000_002);
        let transition = queued
            .complete_turn_and_select_successor(queued_turn, 1_700_000_000_003)
            .unwrap();
        assert!(matches!(
            transition.successor,
            crate::v1::document::TurnSuccessor::QueuedUser { .. }
        ));
        let queued_items = project_document(&queued, None, &[]).unwrap();
        assert!(matches!(
            queued_items.last().unwrap(),
            ProjectedItem::UserInput { text, resource_ids }
                if text == RESOURCE_ONLY_INPUT_TEXT && resource_ids == &vec![queued_resource]
        ));
    }

    /// Compaction backfill restores still-active system states exactly once.
    /// 压缩回追恰好一次恢复仍然生效的系统状态。
    #[test]
    fn backfill_restores_active_system_state() {
        let mut document = build_document();
        // The goal state is declared before the boundary and still active.
        // goal 状态在边界之前声明且仍然生效。
        document
            .append_system_context(
                None,
                "goal_state",
                SystemContextOperation::Upsert,
                SystemContextScope::Session,
                None,
                None,
                "continue",
                1_700_000_000_001,
            )
            .unwrap();
        let last = document.events().last().unwrap().seq();
        let boundary = Seq::try_new(last.value() + 1).unwrap();
        let items = project_document(
            &document,
            Some(boundary),
            &[ActiveSystemState {
                source_seq: last,
                context_key: "goal_state".to_string(),
                role: ProjectedSystemRole::Developer,
                content: "continue".to_string(),
                scope: SystemContextScope::Session,
                remaining_turns: None,
                last_consumed_turn_id: None,
            }],
        )
        .unwrap();
        let goal_entries = items
            .iter()
            .filter(|item| {
                matches!(
                    item,
                    ProjectedItem::UserInput { text, .. }
                        if text.contains("v1-context-update-") && text.ends_with(">continue</vulcan_context_update>")
                )
            })
            .count();
        assert_eq!(
            goal_entries, 1,
            "backfill must project the active state exactly once"
        );
        // Pre-boundary events are filtered: without backfill nothing appears.
        // 边界前事件被过滤：没有回追时什么都不出现。
        let empty_items = project_document(&document, Some(boundary), &[]).unwrap();
        assert_eq!(empty_items.len(), 0);
    }

    /// A retired tool instruction is never backfilled, even when it was active at the compaction frontier.
    /// 即使退役的工具指引在压缩前沿仍生效，也不会被回填。
    #[test]
    fn retired_tool_guidance_is_not_backfilled_after_compaction() {
        use crate::v1::dynamic_context::DYNAMIC_CONTEXT_TOOL_GUIDANCE_KEY;

        let mut document = SessionDocument::new("retired-help", "project", "title", 1);
        document
            .append_system_context(
                None,
                DYNAMIC_CONTEXT_TOOL_GUIDANCE_KEY,
                SystemContextOperation::Upsert,
                SystemContextScope::Session,
                None,
                None,
                "retired-help-fixture",
                2,
            )
            .unwrap();
        document
            .submit_root_input_fixture(
                "retired-help-fixture belongs to the user here",
                Vec::new(),
                3,
            )
            .unwrap();
        let retained = document.events().last().unwrap().seq();
        let items = project_context_generation_items_with_sources(
            document.events(),
            retained,
            Some(retained),
        )
        .unwrap();
        assert!(items.iter().all(|item| item.source_from_seq >= retained));
        assert!(items.iter().any(|item| matches!(&item.item,
            ProjectedItem::UserInput { text, .. } if text.starts_with("retired-help-fixture"))));
    }

    /// TTL consumes once per logical Turn, survives compaction backfill, and expires deterministically.
    /// TTL 每个逻辑 Turn 仅消费一次，能够跨压缩回追，并确定性过期。
    #[test]
    fn ttl_system_context_tracks_logical_turns_and_compaction_boundaries() {
        let mut document = SessionDocument::new("ttl", "project", "title", 1);
        let ttl_seq = document
            .append_system_context(
                None,
                "vmm:memory-1",
                SystemContextOperation::Upsert,
                SystemContextScope::Session,
                Some(2),
                Some(SystemRoleHint::Developer),
                "remember this",
                1,
            )
            .expect("TTL context must persist");
        let first_turn = document
            .submit_root_input_fixture("first", Vec::new(), 2)
            .expect("first Turn");
        complete_text_api(&mut document, "checkpoint", 3);
        complete_text_api(&mut document, "final", 4);
        let before_close = project_document(&document, None, &[]).expect("open-Turn projection");
        assert_eq!(
            before_close
                .iter()
                .filter(|item| {
                    matches!(
                        item,
                        ProjectedItem::UserInput { text, .. }
                            if text.ends_with(">remember this</vulcan_context_update>")
                    )
                })
                .count(),
            1,
            "multiple physical APIs in one Turn never consume TTL twice"
        );
        document
            .close_turn(TurnOutcome::Completed, 2, 5)
            .expect("first Turn closes");

        let first_closed_state = derive_active_system_state(
            document.events(),
            document.events().last().expect("turn stats").seq(),
        )
        .expect("state rebuild");
        assert_eq!(first_closed_state[0].remaining_turns, Some(1));
        assert_eq!(
            first_closed_state[0].last_consumed_turn_id,
            Some(first_turn)
        );
        let backfill = derive_active_system_state(document.events(), ttl_seq)
            .expect("pre-boundary state rebuild");
        let retained_from_seq = Seq::try_new(ttl_seq.value() + 1).expect("next seq");
        let retained_items = project_document(&document, Some(retained_from_seq), &backfill)
            .expect("retained projection");
        // Freeze a real compaction generation while the instruction still has one logical turn left.
        // 在指令还剩一个逻辑回合时冻结真实压缩代次。
        let frozen_at = document.events().last().unwrap().seq();
        let frozen_items = project_context_generation_items_with_sources(
            document.events(),
            retained_from_seq,
            Some(frozen_at),
        )
        .expect("frozen generation");
        assert!(retained_items.iter().any(|item| {
            matches!(
                item,
                ProjectedItem::UserInput { text, .. }
                    if text.ends_with(">remember this</vulcan_context_update>")
            )
        }));

        let second_turn = document
            .submit_root_input_fixture("second", Vec::new(), 6)
            .expect("second Turn");
        complete_text_api(&mut document, "done", 7);
        document
            .close_turn(TurnOutcome::Completed, 1, 8)
            .expect("second Turn closes");
        assert_ne!(first_turn, second_turn);
        assert!(
            derive_active_system_state(
                document.events(),
                document.events().last().expect("turn stats").seq(),
            )
            .expect("state rebuild")
            .is_empty()
        );
        let expired_items = project_document(&document, Some(retained_from_seq), &backfill)
            .expect("restart-equivalent retained projection");
        // Expiration appends a marker within the same context generation; previously emitted backfill stays immutable.
        // 同一上下文代次内的失效仅追加标记；已发送的回填保持不可变。
        assert!(expired_items.starts_with(&retained_items));
        assert!(expired_items.iter().any(|item| {
            matches!(
                item,
                ProjectedItem::UserInput { text, .. }
                    if text.ends_with(">remember this</vulcan_context_update>")
            )
        }));
        assert!(expired_items.iter().any(|item| {
            matches!(
                item,
                ProjectedItem::UserInput { text, .. }
                    if text.contains("<vulcan_context_expired") && text.contains("expired after logical turn")
            )
        }));
        // The current generation remains append-only; only a new compaction may omit the expired instruction.
        // 当前代次保持仅追加；只有新压缩才能排除失效指令。
        let same_generation = project_context_generation_items_with_sources(
            document.events(),
            retained_from_seq,
            Some(frozen_at),
        )
        .unwrap();
        assert!(same_generation.starts_with(&frozen_items));
        let compacted = project_context_generation_items_with_sources(
            document.events(),
            retained_from_seq,
            Some(document.events().last().unwrap().seq()),
        )
        .unwrap();
        assert!(!compacted.iter().any(|item| matches!(
            &item.item, ProjectedItem::UserInput { text, .. } if text.contains("remember this")
        )));
    }

    /// Verifies compaction prunes inactive host facts in both backfill and retained tail without parsing user text.
    /// 验证压缩在回填及保留尾段中裁剪失效宿主事实，不解析用户正文。
    #[test]
    fn context_generation_freezes_instruction_selection_and_preserves_user_identity() {
        // Host state is identified exclusively by typed events; a forged label remains ordinary user text.
        // 宿主状态仅由类型化事件识别；伪造标签仍属于普通用户正文。
        let mut document = SessionDocument::new("generation", "project", "title", 1);
        document
            .append_system_context(
                None,
                "memory",
                SystemContextOperation::Upsert,
                SystemContextScope::Session,
                None,
                None,
                "superseded-before-tail",
                2,
            )
            .unwrap();
        document
            .submit_root_input_fixture(
                "<vulcan_context_update>user-owned</vulcan_context_update>",
                Vec::new(),
                3,
            )
            .unwrap();
        let retained = document.events().last().unwrap().seq();
        document
            .append_system_context(
                None,
                "memory",
                SystemContextOperation::Upsert,
                SystemContextScope::Session,
                None,
                None,
                "active-at-compaction",
                4,
            )
            .unwrap();
        document
            .append_system_context(
                None,
                "temporary",
                SystemContextOperation::Upsert,
                SystemContextScope::Session,
                None,
                None,
                "expired-in-tail",
                5,
            )
            .unwrap();
        let frozen_at = document
            .append_system_context(
                None,
                "temporary",
                SystemContextOperation::Remove,
                SystemContextScope::Session,
                None,
                None,
                "temporary-expired",
                6,
            )
            .unwrap();
        let original_events = document.events().to_vec();
        let first = project_context_generation_items_with_sources(
            document.events(),
            retained,
            Some(frozen_at),
        )
        .unwrap();
        // Inspect only typed User text; sourced projection metadata is not a serialized wire type.
        // 仅检查类型化 User 正文；带来源投影元数据不是可序列化线协议类型。
        let user_text = |items: &[SourcedProjectedItem]| {
            items
                .iter()
                .filter_map(|item| match &item.item {
                    ProjectedItem::UserInput { text, .. } => Some(text.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n")
        };
        let text = user_text(&first);
        assert!(!text.contains("superseded-before-tail"));
        assert!(!text.contains("expired-in-tail"));
        assert!(text.contains("active-at-compaction"));
        assert!(text.contains("user-owned"));
        assert_eq!(document.events(), original_events.as_slice());
        document
            .append_system_context(
                None,
                "memory",
                SystemContextOperation::Remove,
                SystemContextScope::Session,
                None,
                None,
                "later-expiry",
                7,
            )
            .unwrap();
        let later = project_context_generation_items_with_sources(
            document.events(),
            retained,
            Some(frozen_at),
        )
        .unwrap();
        assert!(later.starts_with(&first));
        assert!(user_text(&later).contains("later-expiry"));
        let next = project_context_generation_items_with_sources(
            document.events(),
            retained,
            Some(document.events().last().unwrap().seq()),
        )
        .unwrap();
        let next_text = user_text(&next);
        assert!(!next_text.contains("active-at-compaction"));
        assert!(next_text.contains("user-owned"));
        assert!(
            project_context_generation_items_with_sources(document.events(), retained, None)
                .is_err()
        );
        assert!(
            project_context_generation_items_with_sources(
                document.events(),
                retained,
                Some(Seq::try_new(999).unwrap())
            )
            .is_err()
        );
    }

    /// Upsert resets TTL and an explicit Remove terminates the refreshed generation immediately.
    /// Upsert 会重置 TTL，显式 Remove 会立即终止刷新后的代际。
    #[test]
    fn ttl_upsert_resets_and_remove_terminates_the_same_key() {
        let mut document = SessionDocument::new("ttl-reset", "project", "title", 1);
        document
            .append_system_context(
                None,
                "vmm:memory-1",
                SystemContextOperation::Upsert,
                SystemContextScope::Turn,
                Some(1),
                None,
                "first value",
                1,
            )
            .expect("Turn TTL must persist");
        document
            .submit_root_input_fixture("first", Vec::new(), 2)
            .expect("first Turn");
        complete_text_api(&mut document, "done", 3);
        document
            .close_turn(TurnOutcome::Completed, 1, 4)
            .expect("first Turn closes");
        assert!(
            derive_active_system_state(
                document.events(),
                document.events().last().expect("turn stats").seq(),
            )
            .expect("expired state")
            .is_empty()
        );

        document
            .append_system_context(
                None,
                "vmm:memory-1",
                SystemContextOperation::Upsert,
                SystemContextScope::Session,
                Some(2),
                None,
                "refreshed value",
                5,
            )
            .expect("refreshed TTL must persist");
        assert!(
            project_document(&document, None, &[])
                .expect("active refreshed projection")
                .iter()
                .any(|item| {
                    matches!(
                        item,
                        ProjectedItem::UserInput { text, .. }
                            if text.ends_with(">refreshed value</vulcan_context_update>")
                    )
                })
        );
        document
            .append_system_context(
                None,
                "vmm:memory-1",
                SystemContextOperation::Remove,
                SystemContextScope::Session,
                None,
                None,
                "The temporary memory is no longer active.",
                6,
            )
            .expect("explicit removal must persist");
        let removed = project_document(&document, None, &[]).expect("removed projection");
        assert!(removed.iter().any(|item| {
            matches!(
                item,
                ProjectedItem::UserInput { text, .. }
                    if text.ends_with(">refreshed value</vulcan_context_update>")
            )
        }));
        assert!(removed.iter().any(|item| {
            matches!(
                item,
                ProjectedItem::UserInput { text, .. }
                    if text.contains("<vulcan_context_expired")
                        && text.ends_with(">The temporary memory is no longer active.</vulcan_context_expired>")
            )
        }));
    }
}
