//! Logical turn continuation, closure, statistics, and deterministic successor selection.
//! 逻辑回合继续、闭合、统计及确定性后继选择。

use super::input::{
    ClientInputSubmission, consume_matching_draft, event_client_action_id, validate_user_input,
};
use super::modes::goal_notice_event;
use super::persistence::DirtyFile;
use super::selection::active_request_from_pending;
use super::{
    ActiveTurnState, IdempotentMutation, SessionDocument, TurnOrigin, client_action_conflict,
    validate_system_context_content, validate_timestamp,
};
use crate::v1::collaboration::{
    CollaborationDeliveryFailureReason, CollaborationOperationId, CollaborationRunControl,
    SetRunControlInput,
};
use crate::v1::config::{GoalState, MetadataDocument};
use crate::v1::errors::DomainError;
use crate::v1::event::{
    ApiCallStatus, ApiEndReason, ApiErrorCategory, ApiPurposeKind, ApiStatsEvent,
    AssistantSemanticStatus, ContinuationEligibility, ConversationEvent, EventBody,
    EventVisibility, ExecutionControlEvent, ExecutionControlKind, SystemContextEvent,
    SystemContextOperation, SystemContextScope, SystemRoleHint, ToolCallEvent, ToolCallStatus,
    TurnBoundaryEvent, TurnBoundaryPurpose, TurnClosureReason, TurnOutcome, TurnStatsEvent,
    UserInputEvent, UserInputSource,
};
use crate::v1::goal::{GoalStopReason, decide_goal_continuation};
use crate::v1::ids::{ClientActionId, IdAllocator, PendingInputId, ResourceId, Seq, TurnId};
use crate::v1::projection::{ActiveSystemState, ProjectedSystemRole, derive_active_system_state};
use crate::v1::stats::{StatBucket, TurnStatBuckets};

/// One explicit request to resume the current unfinished logical Turn.
/// 一次恢复当前未完成逻辑回合的显式请求。
#[derive(Debug, Clone, PartialEq)]
pub struct ContinuationRequest {
    /// Client submission and optional supplementary user payload.
    /// 客户端提交身份与可选补充用户载荷。
    pub submission: ClientInputSubmission,
    /// Optional turn-scoped developer guidance admitted in the same durable mutation.
    /// 在同一可靠修改中准入的可选回合级 developer 引导。
    pub hidden_model_guidance: Option<String>,
}

impl ContinuationRequest {
    /// Builds one strongly typed continuation request.
    /// 构建一条强类型继续请求。
    ///
    /// # Parameters
    /// 参数
    /// `client_action_id` is the exact external idempotency key; empty text
    /// plus no resources means a pure Continue without an added user input.
    /// `client_action_id` 是精确的外部幂等键；空正文且无资源表示不附加用户输入的纯继续。
    ///
    /// # Returns
    /// 返回值
    /// Returns the immutable continuation request.
    /// 返回不可变的继续请求。
    pub fn new(
        client_action_id: ClientActionId,
        text: impl Into<String>,
        resource_ids: Vec<ResourceId>,
    ) -> Self {
        Self {
            submission: ClientInputSubmission::new(client_action_id, text, resource_ids),
            hidden_model_guidance: None,
        }
    }

    /// Attaches one explicit turn-scoped developer guidance payload.
    /// 附加一条显式的回合级 developer 引导载荷。
    ///
    /// # Parameters
    /// 参数
    /// `guidance` is the exact dynamic system semantic to persist with Continue admission.
    /// `guidance` 是与 Continue 准入一同持久化的精确动态系统语义。
    ///
    /// # Returns
    /// 返回值
    /// Returns the updated immutable request value.
    /// 返回更新后的不可变请求值。
    pub fn with_hidden_model_guidance(mut self, guidance: Option<String>) -> Self {
        self.hidden_model_guidance = guidance;
        self
    }
}

/// Durable receipt reconstructed from one continuation action's events.
/// 从一次继续动作的事件中重建的持久化 receipt。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContinueTurnReceipt {
    /// Open logical Turn resumed by this action.
    /// 本动作恢复的开放逻辑回合。
    pub turn_id: TurnId,
    /// Optional local input identity when the action supplied new content.
    /// 本动作提供新内容时的可选本地输入身份。
    pub input_id: Option<PendingInputId>,
    /// Optional Provider-visible user-input seq.
    /// 可选的 Provider 可见用户输入 seq。
    pub input_seq: Option<Seq>,
    /// Optional seq of the turn-scoped developer guidance admitted with this action.
    /// 随本动作准入的可选回合级 developer 引导 seq。
    pub guidance_seq: Option<Seq>,
    /// Host-only seq recording the Continue request.
    /// 记录继续请求的 Host-only seq。
    pub requested_seq: Seq,
    /// Host-only seq recording that generation resumed.
    /// 记录生成已恢复的 Host-only seq。
    pub resumed_seq: Seq,
}

/// The unique successor selected while atomically completing one Turn.
/// 原子完成一个回合时选定的唯一后继。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TurnSuccessor {
    /// No successor Turn was opened.
    /// 未开启后继回合。
    None,
    /// A complete insertion batch or the FIFO queue head opened the next UserRoot Turn.
    /// 完整插队批次或 FIFO 队首开启了下一个 UserRoot 回合。
    QueuedUser {
        /// Newly opened Turn identity.
        /// 新开启的回合身份。
        turn_id: TurnId,
        /// Reused queued input identity.
        /// 复用的排队输入身份。
        input_id: PendingInputId,
        /// Reused external client action identity.
        /// 复用的外部客户端动作身份。
        client_action_id: ClientActionId,
        /// Provider-visible seq of the scheduled input.
        /// 已调度输入的 Provider 可见 seq。
        input_seq: Seq,
    },
    /// An active Goal opened the next automatic continuation Turn.
    /// 活动 Goal 开启了下一个自动续跑回合。
    GoalContinuation {
        /// Newly opened Goal Turn identity.
        /// 新开启的 Goal 回合身份。
        turn_id: TurnId,
        /// Provider-visible goal-context seq.
        /// Provider 可见 Goal 上下文 seq。
        context_seq: Seq,
    },
}

/// Result of atomically completing one turn and selecting its unique successor.
/// 原子完成一个回合并选择唯一后继的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnCompletionTransition {
    /// Final statistics seq of the completed turn.
    /// 已完成回合的最终统计 seq。
    pub completed_turn_final_seq: Seq,
    /// Unique successor selected in insertion-batch, ordinary-queue, then Goal order.
    /// 按插队批次、普通队列、目标的顺序选定的唯一后继。
    pub successor: TurnSuccessor,
}

/// Builds the stable semantic key owned by one Continue guidance action.
/// 构建由一次 Continue 引导动作拥有的稳定语义键。
fn continuation_guidance_key(client_action_id: &ClientActionId) -> String {
    format!("continuation_guidance/{}", client_action_id.as_str())
}

/// Finds TTL generations that expire when one logical turn closes.
/// 找出一个逻辑回合闭合时到期的 TTL 代际。
pub(super) fn expiring_ttl_contexts(
    document: &SessionDocument,
    turn_id: TurnId,
) -> Result<Vec<ActiveSystemState>, DomainError> {
    // Only the exact open business owner can consume a context lifetime.
    // 只有精确匹配的开放业务所有者才能消耗上下文寿命。
    let turn = document.require_open_turn()?;
    if turn.turn_id != turn_id {
        return Err(DomainError::TurnIdentityMismatch {
            expected: turn_id.value(),
            actual: turn.turn_id.value(),
        });
    }
    if matches!(
        turn.origin,
        TurnOrigin::QuestionExecution | TurnOrigin::ContextMaintenance
    ) {
        return Ok(Vec::new());
    }
    let through_seq = document.events().last().map(ConversationEvent::seq).ok_or(
        DomainError::ReferenceViolation {
            kind: "ttl_expiration.event_frontier",
            value: turn_id.value(),
        },
    )?;
    Ok(derive_active_system_state(document.events(), through_seq)?
        .into_iter()
        .filter(|state| {
            state.remaining_turns == Some(1) && state.last_consumed_turn_id != Some(turn_id)
        })
        .collect())
}

/// Removes only metadata generations whose source event is the expiring version.
/// 仅移除 source 事件正好是到期版本的 metadata 代际。
pub(super) fn clear_expired_dynamic_context_metadata(
    metadata: &mut MetadataDocument,
    expiring_contexts: &[ActiveSystemState],
) {
    for state in expiring_contexts {
        let should_remove = metadata
            .dynamic_context
            .get(&state.context_key)
            .is_some_and(|current| current.source_seq == state.source_seq);
        if should_remove {
            metadata.dynamic_context.remove(&state.context_key);
        }
    }
}

/// Converts a projected system role back to the durable role hint for an expiration marker.
/// 将投影系统角色转换回失效标记所需的可靠角色提示。
fn expiration_role_hint(role: ProjectedSystemRole) -> Option<SystemRoleHint> {
    Some(match role {
        ProjectedSystemRole::Developer => SystemRoleHint::Developer,
        ProjectedSystemRole::System => SystemRoleHint::System,
        ProjectedSystemRole::HiddenUserShell => SystemRoleHint::HiddenUserShell,
    })
}

/// Builds the stable body that identifies the expired context generation.
/// 构造标识已失效上下文代际的稳定正文。
fn ttl_expiration_content(state: &ActiveSystemState, turn_id: TurnId) -> String {
    format!(
        "The dynamic context `{}` from event seq {} expired after logical turn {}.",
        state.context_key,
        state.source_seq.value(),
        turn_id.value(),
    )
}

// Keep all mutations on the single authoritative document instance.
// 所有修改仍作用于唯一权威文档实例。
impl SessionDocument {
    /// Atomically records one idempotent Continue action on an unfinished Turn.
    /// 在一个未完成回合上原子记录一次幂等继续动作。
    ///
    /// # Parameters
    /// 参数
    /// `request` carries the external idempotency key and optional supplementary
    /// user payload. `now_ms` is the explicit semantic-boundary timestamp.
    /// `request` 携带外部幂等键与可选补充用户载荷；`now_ms` 是显式语义边界时间戳。
    ///
    /// # Returns
    /// 返回值
    /// Returns a receipt reconstructible from durable events. An exact retry
    /// returns the original receipt without advancing the document revision.
    /// 返回可从持久化事件重建的 receipt；精确重试返回原 receipt 且不推进文档修订。
    pub fn continue_open_turn(
        &mut self,
        mut request: ContinuationRequest,
        now_ms: i64,
    ) -> Result<IdempotentMutation<ContinueTurnReceipt>, DomainError> {
        // Continuation is new user input; normalize only its submitted parameters before retry comparison.
        // 继续输入属于新用户输入；重试比较前只规范化其提交参数。
        request.submission.parameters = super::input::new_input_parameters(
            &request.submission.resource_ids,
            request.submission.parameters.take(),
        )?;
        if let Some(receipt) = self.existing_continuation_receipt(&request)? {
            return Ok(IdempotentMutation::Idempotent(receipt));
        }
        validate_timestamp("continue_open_turn.now_ms", now_ms)?;
        let turn_id = self.require_open_turn()?.turn_id;
        self.require_client_action_unused(&request.submission.client_action_id)?;
        if self.active_api.is_some() {
            return Err(DomainError::ContinuationNotEligible {
                reason: "active_api",
            });
        }
        self.validate_continuation_eligibility(turn_id)?;

        let stopped = matches!(
            self.collaboration_run_control(),
            CollaborationRunControl::MainOnly | CollaborationRunControl::MainAndSubagents
        );
        if stopped || !self.metadata.input_state.pending_in_turn_inputs.is_empty() {
            // Keep earlier insertions ahead of the supplement. Only a new, admitted action may release Stop.
            // 较早的插队输入必须先于补充输入。只有新准入的动作可以解除停止。
            return self.apply_atomic_transition(move |draft| {
                draft.promote_pending_in_turn_inputs_after_api(now_ms)?;
                let receipt = draft
                    .commit_continuation(request, turn_id, now_ms)?
                    .into_value();
                if stopped {
                    draft.set_collaboration_run_control(SetRunControlInput {
                        operation_id: CollaborationOperationId::try_new(format!(
                            "continue-running:{}:{}",
                            draft.segment_generation(),
                            receipt.resumed_seq.value()
                        ))?,
                        state: CollaborationRunControl::Running,
                        changed_at_ms: now_ms,
                    })?;
                }
                Ok(IdempotentMutation::Committed(receipt))
            });
        }
        self.commit_continuation(request, turn_id, now_ms)
    }

    fn commit_continuation(
        &mut self,
        request: ContinuationRequest,
        turn_id: TurnId,
        now_ms: i64,
    ) -> Result<IdempotentMutation<ContinueTurnReceipt>, DomainError> {
        let ContinuationRequest {
            submission,
            hidden_model_guidance,
        } = request;
        let ClientInputSubmission {
            parameters,
            client_action_id,
            text,
            resource_ids,
            bound_request_config,
        } = submission;
        let has_input = !text.is_empty() || !resource_ids.is_empty();
        if has_input {
            validate_user_input(text.clone(), &resource_ids)?;
        }
        let hidden_model_guidance = hidden_model_guidance
            .map(validate_system_context_content)
            .transpose()?;
        let request_config = bound_request_config.or_else(|| {
            self.metadata
                .config
                .pending_request
                .as_ref()
                .map(active_request_from_pending)
        });
        let event_count = 2
            + u64::from(has_input)
            + u64::from(hidden_model_guidance.is_some())
            + u64::from(request_config.is_some());
        let local_id_count = u64::from(has_input);
        self.ensure_transition_capacity(event_count, local_id_count)?;

        let mut staged_allocator = self.id_allocator;
        let mut staged_events = Vec::with_capacity(event_count as usize);
        let mut staged_metadata = self.metadata.clone();
        if let Some(request_config) = request_config {
            self.stage_bound_request_activation(
                &mut staged_metadata,
                &mut staged_allocator,
                &mut staged_events,
                request_config,
                Some(turn_id),
                now_ms,
            )?;
        }
        let draft_consumed =
            has_input && consume_matching_draft(&mut staged_metadata, &text, &resource_ids);
        let (input_id, input_seq) = if has_input {
            let input_id = PendingInputId::try_new(staged_allocator.next_local_id()?)?;
            // Continue's optional human supplement is admitted directly into the stream, so record it in this same transaction.
            // Continue 的可选人类补充直接准入事件流，因此在同一事务中记录观察。
            staged_metadata
                .business_hook
                .observed_inputs
                .retain(|entry| entry.turn_id == turn_id);
            staged_metadata.business_hook.observed_inputs.push(
                crate::v1::business_hook::BusinessHookObservedInput {
                    turn_id,
                    client_action_id: client_action_id.clone(),
                    input_id,
                    observed_revision: self.next_mutation_revision()?,
                    kind: crate::v1::business_hook::BusinessHookInputKind::Interrupt,
                    content: text.clone(),
                },
            );
            let input_seq = self.stage_event(
                &mut staged_allocator,
                &mut staged_events,
                Some(turn_id),
                EventVisibility::Provider,
                EventBody::UserInput(UserInputEvent {
                    parameters,
                    client_action_id: client_action_id.clone(),
                    input_id,
                    input_source: UserInputSource::PendingInTurn,
                    text,
                    resource_ids,
                }),
                now_ms,
            )?;
            (Some(input_id), Some(input_seq))
        } else {
            (None, None)
        };
        let guidance_seq = if let Some(content) = hidden_model_guidance {
            Some(self.stage_event(
                &mut staged_allocator,
                &mut staged_events,
                Some(turn_id),
                EventVisibility::Provider,
                EventBody::SystemContext(SystemContextEvent {
                    context_key: continuation_guidance_key(&client_action_id),
                    operation: SystemContextOperation::Upsert,
                    scope: SystemContextScope::Turn,
                    ttl_turns: Some(1),
                    provider_role_hint: Some(SystemRoleHint::Developer),
                    content,
                }),
                now_ms,
            )?)
        } else {
            None
        };
        let requested_seq = self.stage_event(
            &mut staged_allocator,
            &mut staged_events,
            Some(turn_id),
            EventVisibility::HostOnly,
            EventBody::ExecutionControl(ExecutionControlEvent {
                control_kind: ExecutionControlKind::TurnContinueRequested,
                api_call_id: None,
                client_action_id: Some(client_action_id.clone()),
            }),
            now_ms,
        )?;
        let resumed_seq = self.stage_event(
            &mut staged_allocator,
            &mut staged_events,
            Some(turn_id),
            EventVisibility::HostOnly,
            EventBody::ExecutionControl(ExecutionControlEvent {
                control_kind: ExecutionControlKind::TurnResumed,
                api_call_id: None,
                client_action_id: Some(client_action_id),
            }),
            now_ms,
        )?;
        let changed_event_seqs: Vec<Seq> =
            staged_events.iter().map(ConversationEvent::seq).collect();
        self.id_allocator = staged_allocator;
        self.metadata = staged_metadata;
        self.events.extend(staged_events);
        let dirty_files: &[DirtyFile] = if draft_consumed {
            &[DirtyFile::Metadata, DirtyFile::ActiveTail]
        } else {
            &[DirtyFile::ActiveTail]
        };
        self.bump_revision(dirty_files, now_ms, &changed_event_seqs);
        Ok(IdempotentMutation::Committed(ContinueTurnReceipt {
            turn_id,
            input_id,
            input_seq,
            guidance_seq,
            requested_seq,
            resumed_seq,
        }))
    }

    /// Reconstructs an existing continuation receipt before current eligibility checks.
    /// 在当前资格检查之前重建一份既有继续 receipt。
    fn existing_continuation_receipt(
        &self,
        request: &ContinuationRequest,
    ) -> Result<Option<ContinueTurnReceipt>, DomainError> {
        let action_id = &request.submission.client_action_id;
        let guidance_key = continuation_guidance_key(action_id);
        let expected_guidance = request
            .hidden_model_guidance
            .clone()
            .map(validate_system_context_content)
            .transpose()?;
        let mut input: Option<(&ConversationEvent, &UserInputEvent)> = None;
        let mut guidance: Option<(&ConversationEvent, &SystemContextEvent)> = None;
        let mut requested: Option<&ConversationEvent> = None;
        let mut resumed: Option<&ConversationEvent> = None;
        for event in &self.events {
            if let EventBody::SystemContext(context) = &event.event
                && context.context_key == guidance_key
            {
                if guidance.replace((event, context)).is_some() {
                    return Err(DomainError::InvalidContinuationHistory {
                        field: "duplicate_continue_guidance",
                    });
                }
                continue;
            }
            if event_client_action_id(event) != Some(action_id) {
                continue;
            }
            match &event.event {
                EventBody::UserInput(value) => {
                    if input.replace((event, value)).is_some() {
                        return Err(DomainError::InvalidContinuationHistory {
                            field: "duplicate_user_input",
                        });
                    }
                }
                EventBody::ExecutionControl(control)
                    if control.control_kind == ExecutionControlKind::TurnContinueRequested =>
                {
                    if requested.replace(event).is_some() {
                        return Err(DomainError::InvalidContinuationHistory {
                            field: "duplicate_continue_requested",
                        });
                    }
                }
                EventBody::ExecutionControl(control)
                    if control.control_kind == ExecutionControlKind::TurnResumed =>
                {
                    if resumed.replace(event).is_some() {
                        return Err(DomainError::InvalidContinuationHistory {
                            field: "duplicate_turn_resumed",
                        });
                    }
                }
                _ => return Err(client_action_conflict(action_id)),
            }
        }
        if requested.is_none() && resumed.is_none() {
            return if input.is_some() {
                Err(client_action_conflict(action_id))
            } else {
                Ok(None)
            };
        }
        let requested = requested.ok_or(DomainError::InvalidContinuationHistory {
            field: "missing_continue_requested",
        })?;
        let resumed = resumed.ok_or(DomainError::InvalidContinuationHistory {
            field: "missing_turn_resumed",
        })?;
        let turn_id = requested
            .turn_id
            .ok_or(DomainError::InvalidContinuationHistory {
                field: "continue_requested.turn_id",
            })?;
        if resumed.turn_id != Some(turn_id) || requested.seq.value() >= resumed.seq.value() {
            return Err(DomainError::InvalidContinuationHistory {
                field: "continue_pair_order",
            });
        }
        let requested_has_input =
            !request.submission.text.is_empty() || !request.submission.resource_ids.is_empty();
        let (input_id, input_seq) = match input {
            Some((event, value)) => {
                if !requested_has_input
                    || event.turn_id != Some(turn_id)
                    || event.seq.value() >= requested.seq.value()
                    || value.input_source != UserInputSource::PendingInTurn
                    || value.text != request.submission.text
                    || value.resource_ids != request.submission.resource_ids
                    || !crate::v1::user_prompt::initial_preparation_matches(
                        value.parameters.as_ref(),
                        request.submission.parameters.as_ref(),
                    )
                {
                    return Err(client_action_conflict(action_id));
                }
                (Some(value.input_id), Some(event.seq))
            }
            None if requested_has_input => return Err(client_action_conflict(action_id)),
            None => (None, None),
        };
        let guidance_seq = match (guidance, expected_guidance) {
            (Some((event, context)), Some(expected_content))
                if event.turn_id == Some(turn_id)
                    && event.seq.value() < requested.seq.value()
                    && context.operation == SystemContextOperation::Upsert
                    && context.scope == SystemContextScope::Turn
                    && context.ttl_turns == Some(1)
                    && context.provider_role_hint == Some(SystemRoleHint::Developer)
                    && context.content == expected_content =>
            {
                Some(event.seq)
            }
            (None, None) => None,
            _ => return Err(client_action_conflict(action_id)),
        };
        Ok(Some(ContinueTurnReceipt {
            turn_id,
            input_id,
            input_seq,
            guidance_seq,
            requested_seq: requested.seq,
            resumed_seq: resumed.seq,
        }))
    }

    /// Returns whether the open Turn has no API in flight and is parked on a business terminal
    /// that permits an explicit Continue (for example a failed request whose child tasks still run).
    /// 判断开放回合没有在途 API，且停在允许显式继续的业务终态上（例如子任务仍在运行时的失败请求）。
    pub fn open_turn_awaits_continue(&self) -> bool {
        self.active_api.is_none()
            && self
                .active_turn
                .as_ref()
                .is_some_and(|turn| self.validate_continuation_eligibility(turn.turn_id).is_ok())
    }

    /// Only the latest failed business turn may supply a recovery root.
    /// 仅最近一个失败的业务回合可以提供恢复起点。
    pub fn closed_tool_clock_failure(&self) -> Option<ClientActionId> {
        if self.active_api.is_some() || self.active_turn.as_ref().is_some_and(|turn| !turn.closed) {
            return None;
        }
        let turn_id = self.events.iter().rev().find_map(|event| event.turn_id)?;
        let mut events = self
            .events
            .iter()
            .rev()
            .filter(|event| event.turn_id == Some(turn_id));
        if !matches!(events.find_map(|event| match &event.event {
            EventBody::TurnBoundary(boundary) => Some(boundary),
            _ => None,
        }), Some(boundary) if boundary.purpose == TurnBoundaryPurpose::Business && boundary.reason == TurnClosureReason::Failed)
        {
            return None;
        }
        let (event, stats) = events.find_map(|event| match &event.event {
            EventBody::ApiStats(stats) => Some((event, stats)),
            _ => None,
        })?;
        self.saved_clock_tools(event, stats)?;
        Self::clock_action(event, stats)
    }

    fn clock_action(event: &ConversationEvent, stats: &ApiStatsEvent) -> Option<ClientActionId> {
        ClientActionId::try_new(format!(
            "tool-clock:{}:{}:{}:{}",
            event.turn_id?.value(),
            stats.api_call_id.value(),
            event.seq.value(),
            event.created_at_ms
        ))
        .ok()
    }

    /// Follow only the recovery root or an explicit in-turn resume. A new user request
    /// ends duplicate suppression, while agent messages cannot lift it.
    /// 只跟随恢复根或回合内显式继续。新的用户输入解除防重，代理消息不能解除。
    pub(super) fn recovery_tools(&self, turn: TurnId) -> Vec<&ToolCallEvent> {
        let mut events = self.events.iter().rev();
        let mut resumed = false;
        while let Some(event) = events.next() {
            if event.turn_id.is_some_and(|id| id != turn) {
                break;
            }
            match &event.event {
                EventBody::UserInput(input)
                    if input.input_source != UserInputSource::AgentMessage =>
                {
                    if input.input_source == UserInputSource::Root
                        && input.client_action_id.is_tool_clock_recovery()
                    {
                        for previous in events {
                            if let EventBody::ApiStats(stats) = &previous.event {
                                if Self::clock_action(previous, stats).as_ref()
                                    == Some(&input.client_action_id)
                                {
                                    return self
                                        .saved_clock_tools(previous, stats)
                                        .unwrap_or_default();
                                }
                                break;
                            }
                        }
                    }
                    break;
                }
                EventBody::ExecutionControl(control)
                    if control.control_kind == ExecutionControlKind::TurnResumed =>
                {
                    resumed = true
                }
                EventBody::ApiStats(stats) if resumed && stats.status == ApiCallStatus::Failed => {
                    if let Some(tools) = self.saved_clock_tools(event, stats) {
                        return tools;
                    }
                }
                _ => {}
            }
        }
        Vec::new()
    }

    /// Historical hosts persisted a generic failure code. Require both the specific diagnostic
    /// and every durable tool output from that exact API before allowing manual recovery.
    /// 旧版只保存通用错误码。手动恢复必须同时匹配特定诊断及该次 API 的全部可靠工具输出。
    fn saved_clock_tools(
        &self,
        terminal: &ConversationEvent,
        stats: &ApiStatsEvent,
    ) -> Option<Vec<&ToolCallEvent>> {
        let turn_id = terminal.turn_id?;
        if stats.status != ApiCallStatus::Failed
            || stats.end_reason != Some(ApiEndReason::Unknown)
            || stats.continuation_eligibility != ContinuationEligibility::Forbidden
            || !matches!(stats.purpose, ApiPurposeKind::MainGeneration | ApiPurposeKind::Continue | ApiPurposeKind::RetryGeneration | ApiPurposeKind::Subagent)
            || !stats.error.as_ref().is_some_and(|error| {
                error.category == ApiErrorCategory::Unknown && matches!(error.error_code.as_deref(), Some("stream_finished_without_v1_api_terminal" | "stream_failed_after_v1_api_terminal" | "tool_result_persistence_failed"))
                    && error.message.contains("Tool recovery durability barrier was rejected before execution could advance: V1 session domain failure: invalid physical API terminal fact field timing.")
            })
        {
            return None;
        }
        let mut tools = Vec::new();
        for event in self
            .events
            .iter()
            .rev()
            .filter(|event| event.seq < terminal.seq && event.turn_id == Some(turn_id))
        {
            match &event.event {
                EventBody::ToolCall(tool) if tool.api_call_id == stats.api_call_id => {
                    if !matches!(
                        tool.status,
                        ToolCallStatus::Completed
                            | ToolCallStatus::Failed
                            | ToolCallStatus::Cancelled
                            | ToolCallStatus::Stopped
                    ) || tool.output.is_none()
                        || tool.finished_at_ms.is_none()
                    {
                        return None;
                    }
                    tools.push(tool);
                }
                EventBody::ApiStarted(start) if start.api_call_id == stats.api_call_id => {
                    return (!tools.is_empty()).then_some(tools);
                }
                EventBody::ApiStarted(start)
                    if !matches!(
                        start.purpose,
                        ApiPurposeKind::QuestionExecution | ApiPurposeKind::Compaction
                    ) =>
                {
                    return None;
                }
                _ => {}
            }
        }
        None
    }

    // A preparation failure can pause a parent after a successful API. Only the newer unclaimed
    // work may be dispatched. The completed API and its durable tools remain history.
    // 成功请求之后的准备失败可能暂停父回合。只派发尚未领取的后续工作，已完成的请求和工具保留在历史中。
    fn has_undispatched_followup(
        &self,
        turn_id: TurnId,
        started_seq: Seq,
        terminal: &ConversationEvent,
        stats: &ApiStatsEvent,
        pause_seq: Seq,
    ) -> bool {
        if stats.status != ApiCallStatus::Completed
            || stats.end_reason != Some(ApiEndReason::CompletedSuccessfully)
            || stats.error.is_some()
            || !self.parent_failure_paused(turn_id)
        {
            return false;
        }
        let mut pending = false;
        let mut failed_before_api = false;
        let Some(turn) = self
            .active_turn
            .as_ref()
            .filter(|turn| !turn.closed && turn.turn_id == turn_id)
        else {
            return false;
        };
        for event in self
            .events
            .iter()
            .rev()
            .take_while(|event| event.seq >= turn.start_seq)
        {
            if event.turn_id != Some(turn_id) {
                continue;
            }
            if let EventBody::ToolCall(tool) = &event.event
                && (!matches!(
                    tool.status,
                    ToolCallStatus::Completed
                        | ToolCallStatus::Failed
                        | ToolCallStatus::Cancelled
                        | ToolCallStatus::Stopped
                ) || tool.output.is_none()
                    || tool.finished_at_ms.is_none())
            {
                return false;
            }
            // The dispatched input is frozen at ApiStarted. A child may finish during that API.
            // ApiStarted 已冻结本次输入。子代理可能在该请求运行期间完成。
            if event.seq <= started_seq || event.seq >= pause_seq {
                continue;
            }
            match &event.event {
                EventBody::DisplayNote(note)
                    if event.seq > terminal.seq
                        && note.reason_code == "stream_finished_without_v1_api_terminal"
                        && note.api_call_id.is_none()
                        && note.notice_kind == crate::v1::event::DisplayNoticeKind::SystemError =>
                {
                    failed_before_api = true;
                }
                EventBody::UserInput(input)
                    if matches!(
                        input.input_source,
                        UserInputSource::PendingInTurn | UserInputSource::AgentMessage
                    ) =>
                {
                    pending |= failed_before_api
                }
                EventBody::SubagentReturn(_) => pending |= failed_before_api,
                EventBody::ApiStats(aux)
                    if aux.purpose == ApiPurposeKind::Compaction
                        && aux.status == ApiCallStatus::Completed =>
                {
                    pending |= failed_before_api
                }
                _ => {}
            }
        }
        pending
    }

    /// Validates that the latest business API terminal permits an explicit Continue.
    /// 校验最近一次业务 API 终态允许显式继续。
    fn validate_continuation_eligibility(&self, turn_id: TurnId) -> Result<(), DomainError> {
        let latest_started = self
            .events
            .iter()
            .rev()
            .find(|event| {
                event.turn_id == Some(turn_id)
                    && matches!(&event.event, EventBody::ApiStarted(started)
                        if !matches!(started.purpose,
                            ApiPurposeKind::Compaction | ApiPurposeKind::QuestionExecution))
            })
            .ok_or(DomainError::ContinuationNotEligible {
                reason: "missing_api_started",
            })?;
        let EventBody::ApiStarted(started) = &latest_started.event else {
            unreachable!("latest ApiStarted selected above")
        };
        let mut terminal: Option<(&ConversationEvent, &ApiStatsEvent)> = None;
        for event in self
            .events
            .iter()
            .filter(|event| event.turn_id == Some(turn_id))
        {
            if let EventBody::ApiStats(stats) = &event.event
                && stats.api_call_id == started.api_call_id
                && terminal.replace((event, stats)).is_some()
            {
                return Err(DomainError::ContinuationNotEligible {
                    reason: "duplicate_api_terminal",
                });
            }
        }
        let (terminal_event, terminal) = terminal.ok_or(DomainError::ContinuationNotEligible {
            reason: "missing_api_terminal",
        })?;
        if terminal_event.seq.value() <= latest_started.seq.value() {
            return Err(DomainError::ContinuationNotEligible {
                reason: "api_terminal_order",
            });
        }
        // Stop is session-scoped (no turn id). Its event order, never the wall clock, cancels an unbound resume.
        // 停止是会话级事件（无回合编号）。用事件顺序判定未绑定的继续已取消，不依赖时钟。
        let state = self.collaboration_state();
        let stop_seq = state
            .run_control_history
            .last()
            .filter(|transition| {
                matches!(
                    transition.state,
                    CollaborationRunControl::MainOnly | CollaborationRunControl::MainAndSubagents
                )
            })
            .and_then(|transition| state.operations.get(&transition.operation_id))
            .map(|operation| operation.event_seq);
        if self.events.iter().any(|event| {
            event.turn_id == Some(turn_id)
                && event.seq.value() > terminal_event.seq.value()
                && (matches!(&event.event, EventBody::ApiStarted(started)
                        if !matches!(started.purpose,
                            ApiPurposeKind::Compaction | ApiPurposeKind::QuestionExecution))
                    || matches!(
                        event.event,
                        EventBody::TurnBoundary(_) | EventBody::TurnStats(_)
                    )
                    || (matches!(
                        event.event,
                        EventBody::ExecutionControl(ExecutionControlEvent {
                            control_kind: ExecutionControlKind::TurnResumed,
                            ..
                        })
                    ) && stop_seq.is_none_or(|seq| seq <= event.seq)))
        }) {
            return Err(DomainError::ContinuationNotEligible {
                reason: "terminal_boundary_superseded",
            });
        }
        // A parent pause owns result delivery only. It cannot override transport replay safety.
        // 父回合暂停仅保留结果交付权，不能覆盖传输层的重放安全判定。
        if terminal.continuation_eligibility == ContinuationEligibility::Allowed
            || self.saved_clock_tools(terminal_event, terminal).is_some()
            || stop_seq.is_some_and(|pause| {
                self.has_undispatched_followup(
                    turn_id,
                    latest_started.seq,
                    terminal_event,
                    terminal,
                    pause,
                )
            })
        {
            Ok(())
        } else {
            Err(DomainError::ContinuationNotEligible {
                reason: "terminal_policy_forbidden",
            })
        }
    }

    /// Closes the open turn with one boundary followed by the unique terminal
    /// statistic, both committed by the same flush.
    /// 用一个边界与唯一终态统计闭合开放回合，两者由同一次 flush 提交。
    pub fn close_turn(
        &mut self,
        outcome: TurnOutcome,
        duration_ms: i64,
        now_ms: i64,
    ) -> Result<Seq, DomainError> {
        if self.require_open_turn()?.origin == TurnOrigin::ContextMaintenance {
            let execution_id = self
                .metadata
                .context_maintenance
                .as_ref()
                .ok_or(DomainError::CollaborationStateViolation {
                    field: "context_maintenance.owner",
                })?
                .execution_id
                .clone();
            return self
                .finish_context_maintenance(&execution_id, outcome.into(), now_ms)
                .map(IdempotentMutation::into_value);
        }
        let turn_id = self.require_open_turn()?.turn_id;
        let mut staged = self.begin_atomic_mutation()?;
        staged.finish_in_turn_question_executions(turn_id, now_ms)?;
        // Closing the bound turn removes the only legal boundary for unapplied guidance.
        // 原绑定回合闭合后，未应用方向不再有合法请求边界。
        let steering_failure = if outcome == TurnOutcome::Stopped {
            CollaborationDeliveryFailureReason::TargetStopped
        } else {
            CollaborationDeliveryFailureReason::InvalidBinding
        };
        staged.fail_unapplied_task_steering_for_turn(turn_id, steering_failure, now_ms)?;
        // Inputs inserted after the last API stay in history, as on an interrupt, instead of
        // lingering under a closed turn where the next API terminal would reject them.
        // 最后一次 API 之后插入的输入与中断时一样保留在历史中，而不是滞留在已关闭回合下，
        // 否则下一次 API 终态会拒绝它们。
        staged.promote_pending_in_turn_inputs_after_api(now_ms)?;
        let receipt = staged.close_turn_after_question_attempts(outcome, duration_ms, now_ms)?;
        staged.record_task_results_for_turn(turn_id, now_ms)?;
        staged.commit();
        Ok(receipt)
    }

    /// Commits the actual turn boundary after its question attempts have ended in the staged document.
    /// 暂存文档中的答疑尝试结束后，提交实际回合边界。
    fn close_turn_after_question_attempts(
        &mut self,
        outcome: TurnOutcome,
        duration_ms: i64,
        now_ms: i64,
    ) -> Result<Seq, DomainError> {
        let turn = self.require_open_turn()?;
        if let Some(api) = self.active_api.as_ref() {
            return Err(DomainError::TurnCompletionWhileApiActive {
                turn_id: turn.turn_id.value(),
                api_call_id: api.api_call_id.value(),
            });
        }
        let turn_id = turn.turn_id;
        let start_seq = turn.start_seq;
        let expiring_contexts = expiring_ttl_contexts(self, turn_id)?;
        let ttl_expiration_count = u64::try_from(expiring_contexts.len()).map_err(|_| {
            DomainError::ImmutableFieldMutation {
                entity: "ttl_expiration",
                field: "event_count",
            }
        })?;
        self.ensure_transition_capacity(2 + ttl_expiration_count, 0)?;
        let buckets = self.aggregate_turn_buckets(turn_id, start_seq)?;
        let mut staged_allocator = self.id_allocator;
        let mut staged_events = Vec::with_capacity((2 + ttl_expiration_count) as usize);
        let final_seq = self.stage_turn_closure(
            &mut staged_allocator,
            &mut staged_events,
            turn_id,
            start_seq,
            outcome.into(),
            duration_ms,
            now_ms,
            buckets,
        )?;
        let mut staged_active_turn = turn.clone();
        staged_active_turn.closed = true;
        let mut staged_metadata = self.metadata.clone();
        clear_expired_dynamic_context_metadata(&mut staged_metadata, &expiring_contexts);
        staged_metadata.open_turn_start_seq = None;
        let changed_event_seqs: Vec<Seq> =
            staged_events.iter().map(ConversationEvent::seq).collect();
        self.metadata = staged_metadata;
        self.id_allocator = staged_allocator;
        self.active_turn = Some(staged_active_turn);
        self.events.extend(staged_events);
        self.bump_revision(
            &[DirtyFile::Metadata, DirtyFile::ActiveTail],
            now_ms,
            &changed_event_seqs,
        );
        Ok(final_seq)
    }

    /// Stages one complete boundary, TTL expirations, and statistics without publishing owner state.
    /// 暂存一组完整的边界、TTL 失效标记与统计事件，不发布 owner 状态。
    #[allow(clippy::too_many_arguments)]
    pub(super) fn stage_turn_closure(
        &self,
        staged_allocator: &mut IdAllocator,
        staged_events: &mut Vec<ConversationEvent>,
        turn_id: TurnId,
        start_seq: Seq,
        reason: crate::v1::event::TurnClosureReason,
        duration_ms: i64,
        now_ms: i64,
        buckets: TurnStatBuckets,
    ) -> Result<Seq, DomainError> {
        // Preserve explicit failure classification while retaining the existing aggregate outcome contract.
        // 保留明确失败分类，同时保持既有聚合结果契约。
        let outcome = reason.outcome();
        let mut expiring_contexts = expiring_ttl_contexts(self, turn_id)?;
        // A staged explicit Remove already expires the key in this atomic transition.
        // 同一原子转换中已暂存的显式 Remove 已经使该 key 失效。
        for event in staged_events.iter() {
            if let EventBody::SystemContext(context) = &event.event
                && context.operation == SystemContextOperation::Remove
            {
                expiring_contexts.retain(|state| state.context_key != context.context_key);
            }
        }
        self.stage_event(
            staged_allocator,
            staged_events,
            Some(turn_id),
            EventVisibility::UiOnly,
            EventBody::TurnBoundary(TurnBoundaryEvent {
                reason,
                outcome,
                purpose: match self.require_open_turn()?.origin {
                    TurnOrigin::QuestionExecution => TurnBoundaryPurpose::QuestionExecution,
                    TurnOrigin::ContextMaintenance => TurnBoundaryPurpose::ContextMaintenance,
                    _ => TurnBoundaryPurpose::Business,
                },
            }),
            now_ms,
        )?;
        // Persist one ordered expiration marker for each TTL generation ending here.
        // 为在此处结束的每个 TTL 代际追加一条有序失效标记。
        for state in expiring_contexts {
            self.stage_event(
                staged_allocator,
                staged_events,
                Some(turn_id),
                EventVisibility::Provider,
                EventBody::SystemContext(SystemContextEvent {
                    context_key: state.context_key.clone(),
                    operation: SystemContextOperation::Remove,
                    scope: state.scope,
                    ttl_turns: None,
                    provider_role_hint: expiration_role_hint(state.role),
                    content: ttl_expiration_content(&state, turn_id),
                }),
                now_ms,
            )?;
        }
        // The statistics event takes the next seq after boundary and expiration markers, so its
        // own seq remains the inclusive covered end boundary.
        // 统计事件在边界和失效标记之后取得下一个 seq，因此自身 seq 仍是包含式覆盖结束边界。
        let end_seq = Seq::try_new(staged_allocator.frontier().1)?;
        self.stage_event(
            staged_allocator,
            staged_events,
            Some(turn_id),
            EventVisibility::UiOnly,
            EventBody::TurnStats(TurnStatsEvent {
                start_seq,
                end_seq,
                outcome,
                duration_ms: Some(duration_ms),
                buckets,
            }),
            now_ms,
        )?;
        Ok(end_seq)
    }

    /// Completes the expected open turn and atomically selects its sole queued, Goal, or absent successor.
    /// 完成指定开放回合，并原子选择唯一的排队输入、Goal 或无后继结果。
    ///
    /// `expected_turn_id` is the receipt-free exactly-once key: after a
    /// successful transition the current open turn is either absent or has a
    /// different id, so replaying the same transition cannot close or create a
    /// second turn. All seq/id capacity and ownership checks run before the
    /// first event is appended.
    /// `expected_turn_id` 是无 receipt 的 exactly-once 键：转换成功后，当前开放
    /// 回合要么不存在，要么具有不同 id，因此重放同一转换不能再次闭合或创建
    /// 回合。所有 seq/id 容量与归属校验都在追加首个事件前完成。
    pub fn complete_turn_and_select_successor(
        &mut self,
        expected_turn_id: TurnId,
        now_ms: i64,
    ) -> Result<TurnCompletionTransition, DomainError> {
        self.complete_turn_with_lifetime_usage(expected_turn_id, now_ms, None)
    }

    /// Closes a Turn using the current owner-scoped aggregate as the Goal accounting input.
    /// 使用当前所有者范围累计作为 Goal 统计输入来闭合回合。
    /// A missing snapshot keeps budget usage unknown; unbudgeted Goals can still continue.
    /// 缺失快照使预算用量保持未知；没有预算的 Goal 仍可继续。
    pub fn complete_turn_with_lifetime_usage(
        &mut self,
        expected_turn_id: TurnId,
        now_ms: i64,
        usage: Option<&crate::v1::lifetime_usage::GoalUsageSnapshot>,
    ) -> Result<TurnCompletionTransition, DomainError> {
        let mut staged = self.begin_atomic_mutation()?;
        staged.finish_in_turn_question_executions(expected_turn_id, now_ms)?;
        let receipt =
            staged.complete_turn_after_question_attempts(expected_turn_id, now_ms, usage)?;
        staged.record_task_results_for_turn(expected_turn_id, now_ms)?;
        staged.commit();
        Ok(receipt)
    }

    /// Selects the business successor after closing in-turn question attempts atomically.
    /// 原子闭合回合内答疑尝试后选择业务后继。
    fn complete_turn_after_question_attempts(
        &mut self,
        expected_turn_id: TurnId,
        now_ms: i64,
        usage: Option<&crate::v1::lifetime_usage::GoalUsageSnapshot>,
    ) -> Result<TurnCompletionTransition, DomainError> {
        let turn = self.require_open_turn()?.clone();
        if turn.origin == TurnOrigin::ContextMaintenance {
            return Err(DomainError::CollaborationStateViolation {
                field: "context_maintenance.business_completion_forbidden",
            });
        }
        if turn.turn_id != expected_turn_id {
            return Err(DomainError::TurnIdentityMismatch {
                expected: expected_turn_id.value(),
                actual: turn.turn_id.value(),
            });
        }
        if let Some(api) = self.active_api.as_ref() {
            return Err(DomainError::TurnCompletionWhileApiActive {
                turn_id: expected_turn_id.value(),
                api_call_id: api.api_call_id.value(),
            });
        }
        self.require_final_assistant(expected_turn_id)?;
        // Freeze every unconsumed insertion under the same transaction as old-Turn closure.
        // 在旧回合关闭的同一事务内冻结全部未消费插队。
        let pending_inputs = self.metadata.input_state.pending_in_turn_inputs.clone();
        for pending in &pending_inputs {
            validate_user_input(pending.text.clone(), &pending.resource_ids)?;
            if let Some(parameters) = &pending.parameters {
                parameters.validate_pending(&pending.resource_ids)?;
            }
            if pending.turn_id != expected_turn_id
                || self.input_id_already_streamed(pending.input_id)
            {
                return Err(DomainError::InvalidQueuedInputOrder {
                    field: "pending_input_handoff_owner",
                });
            }
        }
        let turn_start_event = self
            .events
            .iter()
            .find(|event| event.seq == turn.start_seq)
            .ok_or(DomainError::ReferenceViolation {
                kind: "turn_start_event",
                value: turn.start_seq.value(),
            })?;
        if turn_start_event.turn_id != Some(expected_turn_id) {
            return Err(DomainError::TurnIdentityMismatch {
                expected: expected_turn_id.value(),
                actual: turn_start_event.turn_id.map_or(0, TurnId::value),
            });
        }
        // Logical Turn duration is derived from the current revision of the authoritative first
        // event. Historical edits retain `created_at_ms` for chronology but advance
        // `updated_at_ms` to start a new generation, while ordinary turns keep both timestamps equal.
        // 逻辑回合耗时从权威首事件的当前修订时间推导。历史编辑保留 `created_at_ms`
        // 用于时序展示，同时推进 `updated_at_ms` 以开启新 generation；普通回合的两个时间相等。
        let duration_ms = now_ms.saturating_sub(turn_start_event.updated_at_ms).max(0);

        // The complete insertion batch takes one Turn before the ordinary FIFO queue.
        // 全部插队批次占用一个回合，并优先于普通先进先出队列。
        let queued_successor = if pending_inputs.is_empty() {
            self.metadata.input_state.queued_inputs.first().cloned()
        } else {
            None
        };
        if let Some(queued) = queued_successor.as_ref() {
            validate_user_input(queued.text.clone(), &queued.resource_ids)?;
        }

        // Lifetime differences include live descendants without copying their statistics into Turns.
        // 生命周期差值包含正在运行的后代，无需将后代统计复制到回合。
        let spent = usage.and_then(|current| {
            current
                .since(self.metadata.mode.goal.usage_baseline.as_ref()?)?
                .known_budget()
        });
        let decision = decide_goal_continuation(&self.metadata.mode.goal, spent);
        let next_goal_state = match decision.reason {
            GoalStopReason::BudgetExhausted { .. } => Some(GoalState::BudgetExhausted),
            GoalStopReason::UnknownUsage => Some(GoalState::Blocked),
            _ => None,
        };
        let goal_objective =
            (pending_inputs.is_empty() && queued_successor.is_none() && decision.should_continue)
                .then(|| self.metadata.mode.goal.objective.clone());
        let has_successor =
            !pending_inputs.is_empty() || queued_successor.is_some() || goal_objective.is_some();
        let expiring_contexts = expiring_ttl_contexts(self, expected_turn_id)?;
        let ttl_expiration_count = u64::try_from(expiring_contexts.len()).map_err(|_| {
            DomainError::ImmutableFieldMutation {
                entity: "ttl_expiration",
                field: "event_count",
            }
        })?;
        // The latest accepted insertion owns the batch route, matching same-Turn admission.
        // 最新接纳的插队持有批次路由，与同回合准入一致。
        let batch_request_config = pending_inputs
            .iter()
            .rev()
            .find_map(|pending| pending.bound_request_config.clone());
        // Count all batch messages before allocating or changing any durable owner.
        // 在分配或修改任何可靠所有者之前计入全部批次消息。
        let successor_event_count = if pending_inputs.is_empty() {
            u64::from(has_successor)
        } else {
            u64::try_from(pending_inputs.len()).map_err(|_| {
                DomainError::InvalidQueuedInputOrder {
                    field: "pending_input_handoff_count",
                }
            })?
        };
        let request_config_count = u64::from(
            batch_request_config.is_some()
                || queued_successor
                    .as_ref()
                    .is_some_and(|queued| queued.bound_request_config.is_some()),
        );
        let appended_event_count = 2
            + successor_event_count
            + u64::from(next_goal_state.is_some())
            + request_config_count
            + ttl_expiration_count;
        self.ensure_transition_capacity(appended_event_count, u64::from(has_successor))?;
        let buckets = self.aggregate_turn_buckets(expected_turn_id, turn.start_seq)?;
        // Stage the boundary, the unique turn statistics, and the optional successor before
        // publishing any owner state. This keeps final-assistant completion exactly-once and
        // failure-atomic even at allocator exhaustion.
        // 在发布任何 owner 状态前暂存边界、唯一回合统计及可选后继，使最终 assistant
        // 完成即使遇到分配器耗尽也保持 exactly-once 与失败原子性。
        let mut staged_allocator = self.id_allocator;
        let mut staged_events = Vec::with_capacity(appended_event_count as usize);
        let completed_turn_final_seq = self.stage_turn_closure(
            &mut staged_allocator,
            &mut staged_events,
            expected_turn_id,
            turn.start_seq,
            crate::v1::event::TurnClosureReason::Completed,
            duration_ms,
            now_ms,
            buckets,
        )?;
        let mut staged_metadata = self.metadata.clone();
        clear_expired_dynamic_context_metadata(&mut staged_metadata, &expiring_contexts);
        let mut completed_turn = turn;
        completed_turn.closed = true;
        let mut staged_active_turn = Some(completed_turn);
        if staged_metadata.mode.goal.enabled {
            staged_metadata.mode.goal.budget_cache = None;
            if let Some(state) = next_goal_state {
                staged_metadata.mode.goal.state = state;
                // Persist the stop boundary with the decision so working time can be replayed after restart.
                // 将停止边界与决策一起持久化，使重启后可重放工作时长。
                self.stage_event(
                    &mut staged_allocator,
                    &mut staged_events,
                    None,
                    EventVisibility::UiOnly,
                    goal_notice_event(if state == GoalState::BudgetExhausted {
                        "goal_budget_exhausted"
                    } else {
                        "goal_usage_unknown"
                    }),
                    now_ms,
                )?;
            }
        }
        let successor = if let Some(first_input) = pending_inputs.first().cloned() {
            // A scheduled first input opens one fresh Turn; the remaining inputs join its initial request.
            // 调度首条输入开启一个新回合，其余输入加入该回合的首次请求。
            let turn_id = TurnId::try_new(staged_allocator.next_local_id()?)?;
            if let Some(request_config) = batch_request_config {
                self.stage_bound_request_activation(
                    &mut staged_metadata,
                    &mut staged_allocator,
                    &mut staged_events,
                    request_config,
                    Some(turn_id),
                    now_ms,
                )?;
            }
            // The batch has already proved nonempty and preserves every original input identity.
            // 批次已证明非空，并保留每条原始输入身份。
            let mut first_input_seq = None;
            for (position, pending) in pending_inputs.into_iter().enumerate() {
                // Only the first message starts the fresh Turn in history and UI.
                // 只有首条消息在历史与界面中开启新回合。
                let input_seq = self.stage_event(
                    &mut staged_allocator,
                    &mut staged_events,
                    Some(turn_id),
                    EventVisibility::Provider,
                    EventBody::UserInput(UserInputEvent {
                        parameters: pending.parameters,
                        client_action_id: pending.client_action_id,
                        input_id: pending.input_id,
                        input_source: if position == 0 {
                            UserInputSource::QueuedScheduled
                        } else {
                            UserInputSource::PendingInTurn
                        },
                        text: pending.text,
                        resource_ids: pending.resource_ids,
                    }),
                    now_ms,
                )?;
                first_input_seq.get_or_insert(input_seq);
            }
            // This mutation transfers the whole frozen batch; ordinary queued inputs remain untouched.
            // 本次修改转交整个冻结批次，普通排队输入保持不变。
            let input_seq = first_input_seq.expect("the insertion batch was proven nonempty");
            staged_metadata.input_state.pending_in_turn_inputs.clear();
            staged_active_turn = Some(ActiveTurnState {
                turn_id,
                origin: TurnOrigin::UserRoot,
                start_seq: input_seq,
                closed: false,
            });
            staged_metadata.open_turn_start_seq = Some(input_seq);
            TurnSuccessor::QueuedUser {
                turn_id,
                input_id: first_input.input_id,
                client_action_id: first_input.client_action_id,
                input_seq,
            }
        } else if let Some(queued) = queued_successor {
            let turn_id = TurnId::try_new(staged_allocator.next_local_id()?)?;
            if let Some(request_config) = queued.bound_request_config.clone() {
                self.stage_bound_request_activation(
                    &mut staged_metadata,
                    &mut staged_allocator,
                    &mut staged_events,
                    request_config,
                    Some(turn_id),
                    now_ms,
                )?;
            }
            let input_seq = self.stage_event(
                &mut staged_allocator,
                &mut staged_events,
                Some(turn_id),
                EventVisibility::Provider,
                EventBody::UserInput(UserInputEvent {
                    parameters: queued.parameters,
                    client_action_id: queued.client_action_id.clone(),
                    input_id: queued.input_id,
                    input_source: UserInputSource::QueuedScheduled,
                    text: queued.text,
                    resource_ids: queued.resource_ids,
                }),
                now_ms,
            )?;
            staged_metadata.input_state.queued_inputs.remove(0);
            staged_active_turn = Some(ActiveTurnState {
                turn_id,
                origin: TurnOrigin::UserRoot,
                start_seq: input_seq,
                closed: false,
            });
            staged_metadata.open_turn_start_seq = Some(input_seq);
            TurnSuccessor::QueuedUser {
                turn_id,
                input_id: queued.input_id,
                client_action_id: queued.client_action_id,
                input_seq,
            }
        } else if let Some(objective) = goal_objective {
            let turn_id = TurnId::try_new(staged_allocator.next_local_id()?)?;
            let start_seq = self.stage_event(
                &mut staged_allocator,
                &mut staged_events,
                Some(turn_id),
                EventVisibility::Provider,
                EventBody::SystemContext(SystemContextEvent {
                    context_key: "goal_state".to_string(),
                    operation: SystemContextOperation::Upsert,
                    scope: SystemContextScope::Session,
                    ttl_turns: None,
                    provider_role_hint: None,
                    content: objective,
                }),
                now_ms,
            )?;
            staged_active_turn = Some(ActiveTurnState {
                turn_id,
                origin: TurnOrigin::GoalContinuation,
                start_seq,
                closed: false,
            });
            staged_metadata.open_turn_start_seq = Some(start_seq);
            TurnSuccessor::GoalContinuation {
                turn_id,
                context_seq: start_seq,
            }
        } else {
            staged_metadata.open_turn_start_seq = None;
            TurnSuccessor::None
        };
        let changed_event_seqs: Vec<Seq> =
            staged_events.iter().map(ConversationEvent::seq).collect();
        self.metadata = staged_metadata;
        self.id_allocator = staged_allocator;
        self.active_turn = staged_active_turn;
        self.events.extend(staged_events);
        self.bump_revision(
            &[DirtyFile::Metadata, DirtyFile::ActiveTail],
            now_ms,
            &changed_event_seqs,
        );
        Ok(TurnCompletionTransition {
            completed_turn_final_seq,
            successor,
        })
    }

    /// Requires the latest business API of one turn to carry final assistant text.
    /// 要求一个回合的最新业务 API 携带最终 assistant 正文。
    fn require_final_assistant(&self, turn_id: TurnId) -> Result<(), DomainError> {
        // A response cannot settle business guidance that has not entered a business request.
        // 回复不能结算尚未进入业务请求的业务方向。
        if self
            .pending_collaboration_continuation()
            .is_some_and(|pending| pending.turn_id == turn_id)
        {
            return Err(DomainError::TurnMissingFinalAssistant {
                turn_id: turn_id.value(),
            });
        }
        let latest_stats = self
            .events
            .iter()
            .filter_map(|event| match &event.event {
                EventBody::ApiStats(stats)
                    if event.turn_id == Some(turn_id)
                        && !matches!(
                            stats.purpose,
                            ApiPurposeKind::Compaction | ApiPurposeKind::QuestionExecution
                        ) =>
                {
                    Some((event.seq, stats))
                }
                _ => None,
            })
            .max_by_key(|(seq, _)| seq.value())
            .map(|(_, stats)| stats)
            .ok_or(DomainError::TurnMissingFinalAssistant {
                turn_id: turn_id.value(),
            })?;
        let api_call_id = latest_stats.api_call_id;
        let has_final_text = latest_stats.status == ApiCallStatus::Completed
            && self.events.iter().any(|event| {
                matches!(
                    &event.event,
                    EventBody::AssistantText(text)
                        if text.api_call_id == api_call_id
                            && text.status == AssistantSemanticStatus::Completed
                )
            });
        let has_tool_calls = self.events.iter().any(|event| {
            matches!(
                &event.event,
                EventBody::ToolCall(tool) if tool.api_call_id == api_call_id
            )
        });
        if !has_final_text || has_tool_calls {
            return Err(DomainError::TurnMissingFinalAssistant {
                turn_id: turn_id.value(),
            });
        }
        Ok(())
    }

    /// Aggregates the direct/subagent buckets of one active turn from its resident suffix.
    /// 从活动回合的常驻后缀聚合 direct/subagent 桶。
    ///
    /// `start_seq` is the authoritative first event of `turn_id`. Restricting
    /// aggregation to that suffix prevents every completed turn from rescanning
    /// the immutable history while preserving exact filtering for session-scoped
    /// events that may be interleaved with the active turn.
    /// `start_seq` 是 `turn_id` 的权威首事件。把聚合限制到该后缀，可避免每个已完成
    /// 回合重复扫描不可变历史，同时仍精确过滤可能夹在活动回合中的会话级事件。
    pub(super) fn aggregate_turn_buckets(
        &self,
        turn_id: TurnId,
        start_seq: Seq,
    ) -> Result<TurnStatBuckets, DomainError> {
        let start_index = start_seq
            .value()
            .checked_sub(self.resident_start_seq)
            .and_then(|value| usize::try_from(value).ok())
            .ok_or(DomainError::ReferenceViolation {
                kind: "turn_start_event",
                value: start_seq.value(),
            })?;
        let turn_events =
            self.events
                .get(start_index..)
                .ok_or(DomainError::ReferenceViolation {
                    kind: "turn_start_event",
                    value: start_seq.value(),
                })?;
        let first_event = turn_events.first().ok_or(DomainError::ReferenceViolation {
            kind: "turn_start_event",
            value: start_seq.value(),
        })?;
        if first_event.seq != start_seq || first_event.turn_id != Some(turn_id) {
            return Err(DomainError::TurnIdentityMismatch {
                expected: turn_id.value(),
                actual: first_event.turn_id.map_or(0, TurnId::value),
            });
        }
        let mut direct_usages = Vec::new();
        let mut direct_api_count = 0u64;
        let mut direct_tool_count = 0u64;
        for event in turn_events
            .iter()
            .filter(|event| event.turn_id == Some(turn_id))
        {
            match &event.event {
                // Purpose describes why this document called the Provider, not ownership by another document.
                // purpose 描述当前文档调用 Provider 的原因，不代表该调用归属于其他文档。
                EventBody::ApiStats(api) => {
                    direct_api_count += 1;
                    direct_usages.push(&api.usage);
                }
                EventBody::ToolCall(_) => {
                    direct_tool_count += 1;
                }
                _ => {}
            }
        }
        let mut direct =
            StatBucket::from_api_usages(direct_usages, direct_api_count, direct_tool_count, 0);
        // Measure only physical calls owned by this document.
        // 仅计量属于当前文档的物理请求。
        let timings: Vec<_> = turn_events
            .iter()
            .filter(|event| event.turn_id == Some(turn_id))
            .filter_map(|event| match &event.event {
                EventBody::ApiStats(api) => crate::v1::stats::ProviderOutputTiming::from_api(api),
                _ => None,
            })
            .collect();
        direct.output_timing = crate::v1::stats::ProviderOutputTiming::aggregate(&timings);
        Ok(TurnStatBuckets::combine(direct, StatBucket::default()))
    }
}
