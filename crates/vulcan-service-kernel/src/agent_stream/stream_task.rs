//! Agent runtime stream task entrypoints.
//! Agent 运行时流任务入口。

use super::*;

mod content_delta;
mod context_policy_refresh;
mod finished;
mod launch_failure;
mod prepared;
mod provider_route_switch;
mod question_finished;
mod question_knowledge;
mod question_launch;
mod request_phase;
mod request_trace;
mod restart_state;
mod runtime_event;
mod stream_exit;

use context_policy_refresh::{
    context_compaction_node_change_intervention,
    refreshed_execution_request_after_context_compaction_policy_change,
};
use finished::{FinishedStreamEventOutcome, handle_finished_stream_event};
pub(crate) use launch_failure::StreamTaskLaunchFailureCommit;
pub(crate) use launch_failure::{
    StreamTaskLaunchFailureOutcome, commit_stream_task_registration_failure,
    handle_pre_registration_execution_stream_task_launch_failure,
    handle_pre_registration_stream_task_launch_failure, handle_stream_task_registration_failure,
};
pub(crate) use prepared::PreparedStreamFailureCommit;
pub(crate) use prepared::commit_prepared_stream_failure;
use prepared::{PreparedStreamEventAction, handle_prepared_stream_event};
use provider_route_switch::refreshed_execution_request_after_pending_provider_route_switch;
pub(crate) use question_finished::handle_question_finished_report;
pub(crate) use question_knowledge::resolve_child_question_knowledge;
pub(crate) use question_launch::{
    fail_question_execution_preparation, fail_undispatched_question_execution,
    spawn_question_execution_stream_task,
};
use request_phase::{RequestPhaseStreamEvent, handle_request_phase_stream_event};
use request_trace::StreamRequestTraceState;
use restart_state::{StreamRestartState, commit_configuration_reprepare_limit};
use runtime_event::{handle_runtime_stream_event, runtime_event_hook_policy_for_execution_scope};
pub(crate) use stream_exit::StreamTaskExitOutcome;
pub(crate) use stream_exit::{StreamTaskExitReason, handle_stream_task_exit};
use vulcan_agent_runtime::agent_runtime::events::PreparedPhysicalApi;
use vulcan_agent_runtime::agent_runtime::provider_v1_bridge::ProviderV1LifecycleFacts;
use vulcan_session_core::v1::{
    DomainError, TerminalSettlementRecord, TerminalSettlementScope, TerminalSettlementState, TurnId,
};

/// Maximum persistence attempts for one terminal execution-failure boundary.
/// 单个执行失败终态边界允许的最大持久化尝试次数。
const FAILURE_BOUNDARY_PERSIST_ATTEMPTS: usize = 2;

/// Returns the original checkpoint failure for one rejected Provider durability boundary.
/// 为一个已拒绝的 Provider 可靠边界返回原始 checkpoint 失败。
///
/// # Parameters
/// 参数
/// `retained_error` owns the request-local failure; `event_kind` identifies whether the rejected
/// attempt has reached its terminal boundary.
/// `retained_error` 持有请求局部失败；`event_kind` 标识被拒绝尝试是否已经到达终态边界。
///
/// # Returns
/// 返回值
/// The cloned original error while present; a terminal boundary also releases retained ownership.
/// 存在时返回克隆的原始错误；终态边界还会释放已保留所有权。
fn rejected_provider_boundary_error(
    retained_error: &mut Option<String>,
    event_kind: ProviderRequestTelemetryEventKind,
) -> Option<String> {
    // error is cloned before terminal release so Started and Completed receive the same diagnosis.
    // error 在终态释放前克隆，确保 Started 与 Completed 收到同一个诊断。
    let error = retained_error.as_ref().cloned()?;
    if event_kind == ProviderRequestTelemetryEventKind::Completed {
        *retained_error = None;
    }
    Some(error)
}

/// Returns whether one runtime boundary may settle a tool body that already started.
/// 返回一个运行时边界是否可以结算已经启动的工具主体。
///
/// `event` is inspected only through its typed recovery boundary. A terminal result remains
/// admissible after an earlier sibling durability failure; batch preparation and tool start do not.
/// `event` 仅通过其强类型恢复边界检查。较早兄弟工具发生持久化失败后，终态结果仍可
/// 接纳；批次准备与工具开始则不可接纳。
fn runtime_event_settles_started_tool(event: &RuntimeEvent) -> bool {
    matches!(
        event.tool_execution_boundary.as_ref(),
        Some(
            vulcan_agent_runtime::agent_runtime::events::ToolExecutionRecoveryBoundary::Finished(_,)
        )
    )
}

/// Persists one owned stream failure in the authoritative V1 event ledger.
/// 在权威 V1 事件账本中持久化一次自有流失败。
///
/// # Parameters
/// 参数
/// `task_state` resolves the exact registered session owner and `session_id` selects the failed
/// session. `reason_code` is a stable redacted diagnostic identifier.
/// `task_state` 解析精确的已注册会话所有者，`session_id` 选择失败会话；`reason_code`
/// 是稳定且已脱敏的诊断标识。
/// `redacted_detail` retains the producer-sanitized failure when the runtime supplied one.
/// 运行时提供原始失败时，`redacted_detail` 保留生产端已脱敏的错误。
///
/// # Returns
/// 返回值
/// Returns only after the failed API/turn boundary and its exact durable display error are closed.
/// 仅在失败的 API/回合边界及其精确的可靠显示错误均已闭合后返回。
pub(crate) async fn persist_v1_execution_failure_boundary(
    task_state: &SharedServiceBridgeState,
    session_id: SessionId,
    reason_code: &str,
    redacted_detail: Option<String>,
) -> Result<(), String> {
    persist_v1_execution_failure_boundary_for_turn(
        task_state,
        session_id,
        reason_code,
        redacted_detail,
        None,
    )
    .await
}

/// Persists a failure boundary only for the recorded turn when an exact turn is supplied.
/// 提供精确回合时，仅为所记录回合持久化失败边界。
///
/// `expected_turn_id` is checked inside the durable mutation, so a changed active turn cannot
/// slip between an earlier read and the write. A dirty in-memory terminal fact from a failed
/// flush is allowed to retry the same turn without writing another fact.
/// `expected_turn_id` 在可靠变更内部校验，防止先前读取与写入之间活动回合变化；
/// 失败刷写留下的内存终态事实可对同一回合重试，而不会再写一条事实。
///
/// # Parameters
/// 参数
/// `task_state` selects the registered V1 owner; `session_id` identifies its conversation;
/// `reason_code` and `redacted_detail` describe the failed boundary; `expected_turn_id`, when
/// present, binds the mutation to one exact logical turn.
/// `task_state` 选择已注册的 V1 所有者；`session_id` 标识会话；`reason_code` 与
/// `redacted_detail` 描述失败边界；存在 `expected_turn_id` 时变更绑定到精确逻辑回合。
///
/// # Returns
/// 返回值
/// Success only after durable closure, or an explicit storage or turn-identity failure.
/// 仅在可靠闭合后返回成功；否则返回明确的存储或回合身份错误。
pub(crate) async fn persist_v1_execution_failure_boundary_for_turn(
    task_state: &SharedServiceBridgeState,
    session_id: SessionId,
    reason_code: &str,
    redacted_detail: Option<String>,
    expected_turn_id: Option<TurnId>,
) -> Result<(), String> {
    persist_v1_execution_failure_boundary_for_scope(
        task_state,
        session_id,
        reason_code,
        redacted_detail,
        expected_turn_id,
        TerminalSettlementScope::BusinessTurn,
    )
    .await
}

/// Persists failure for the exact recorded business or question scope, retaining the same storage retry policy.
/// 为精确记录的业务或答疑范围持久化失败，保留相同的存储重试策略。
/// Inputs bind session, turn, scope and sanitized diagnostic; success means the complete terminal mutation is durable.
/// 输入绑定会话、回合、范围及脱敏诊断；成功表示完整终态修改已可靠落盘。
pub(crate) async fn persist_v1_execution_failure_boundary_for_scope(
    task_state: &SharedServiceBridgeState,
    session_id: SessionId,
    reason_code: &str,
    redacted_detail: Option<String>,
    expected_turn_id: Option<TurnId>,
    scope: TerminalSettlementScope,
) -> Result<(), String> {
    let handle = crate::session_goal_lifecycle::registered_session_v1_handle_from_state(
        task_state, session_id,
    )?;
    // Failed or cancelled builders can leave only already-completed result workers; settle them before closing this turn.
    // 失败或取消构建者可能仅留下已完成结果工作线程；在闭合本回合前结算它们。
    let _preparation_settlement = handle.acquire_request_preparation_settlement().await;
    let now_ms = current_v1_unix_millis()?;
    // owned_reason_code gives the retry closure its own exact reason identity without borrowing the caller slice.
    // owned_reason_code 让重试闭包持有自己的精确原因身份，而不借用调用方切片。
    let owned_reason_code = reason_code.to_string();
    // attempt retries only a physical store failure; the first in-memory mutation is idempotent,
    // and the retry flushes that same dirty revision without creating another failure fact.
    // attempt 仅重试物理存储失败；首次内存变更具备幂等性，重试只会刷写同一脏修订，
    // 不会创建第二条失败事实。
    for attempt in 1..=FAILURE_BOUNDARY_PERSIST_ATTEMPTS {
        // attempt_detail gives the blocking mutation closure ownership of the exact same error.
        // attempt_detail 让阻塞变更闭包持有完全相同的错误详情。
        let attempt_detail = redacted_detail.clone();
        // attempt_reason_code is the exact reason identity consumed by this single attempt closure.
        // attempt_reason_code 是本次尝试闭包消费的精确原因身份。
        let attempt_reason_code = owned_reason_code.clone();
        // Each retry retains the originally captured execution and API identity.
        // 每次重试保留最初捕获的执行及 API 身份。
        let attempt_scope = scope.clone();
        // persistence_result keeps the structured storage category available for safe retry policy.
        // persistence_result 保留结构化存储类别，以便执行安全的重试策略。
        let persistence_result = handle
            .clone()
            .mutate_durable_if_changed_async(
                crate::session_runtime_registry_v1::SessionMutationAdmission::ExistingTurn,
                crate::session_runtime_registry_v1::SessionFlushReason::DisplayBoundary,
                move |document| {
                    // Business failure still owns the active turn; auxiliary recovery proves its stored execution separately.
                    // 业务失败仍拥有活动回合；辅助恢复则独立证明其已保存执行。
                    // A durable auxiliary completion may already have selected a different queued user turn.
                    // 可靠辅助完成可能已经选定不同的排队用户回合。
                    if matches!(&attempt_scope, TerminalSettlementScope::BusinessTurn)
                        && let Some(expected_turn_id) = expected_turn_id
                    {
                        match document.active_turn().map(|turn| turn.turn_id) {
                            Some(actual_turn_id) if actual_turn_id == expected_turn_id => {}
                            Some(actual_turn_id) => {
                                return Err(DomainError::TurnIdentityMismatch {
                                    expected: expected_turn_id.value(),
                                    actual: actual_turn_id.value(),
                                });
                            }
                            None if document.turn_has_terminal_fact(expected_turn_id) => {}
                            None => return Err(DomainError::NoActiveTurn),
                        }
                    }
                    // The persisted scope chooses the reducer; auxiliary failure never closes its parent.
                    // 持久化范围选择归约器；辅助失败绝不关闭其父回合。
                    let business_turn = matches!(attempt_scope, TerminalSettlementScope::BusinessTurn)
                        .then(|| expected_turn_id.or_else(|| document.active_turn().map(|turn| turn.turn_id))).flatten();
                    let changed = match attempt_scope {
                        TerminalSettlementScope::BusinessTurn => document
                            .fail_execution_boundary_and_close_turn(
                                &attempt_reason_code,
                                attempt_detail.as_deref(),
                                now_ms,
                            )?,
                        TerminalSettlementScope::QuestionExecution { .. } => {
                            let record = document.terminal_settlement_record().cloned().ok_or(
                                DomainError::CollaborationStateViolation {
                                    field: "terminal_settlement.question_intent",
                                },
                            )?;
                            if record.scope != attempt_scope
                                || Some(record.turn_id) != expected_turn_id
                            {
                                return Err(DomainError::CollaborationStateViolation {
                                    field: "terminal_settlement.question_scope",
                                });
                            }
                            document.fail_question_execution_for_terminal_settlement(
                                &record,
                                attempt_detail.as_deref(),
                                now_ms,
                            )?
                        }
                    };
                    // Derive cancellations from the same revision, including a retry of a failed flush.
                    // 从同一修订提取取消目标，覆盖刷写失败后的重试。
                    let stopped = document.collaboration_state().child_tasks.values()
                        .filter(|task| Some(task.parent_turn_id) == business_turn
                            && task.terminal_outcome == Some(vulcan_session_core::v1::collaboration::CollaborationChildTaskTerminalOutcome::Stopped)
                            && task.non_success_result.is_none())
                        .map(|task| (task.child.session_id.clone(), task.execution_id.clone()))
                        .collect::<Vec<_>>();
                    Ok(if changed {
                        crate::session_runtime_registry_v1::SessionMutationChange::Changed(stopped)
                    } else {
                        crate::session_runtime_registry_v1::SessionMutationChange::Unchanged(stopped)
                    })
                },
            )
            .await;
        match persistence_result {
            Ok(receipt) => {
                if !receipt.value.is_empty() {
                    let runtime = task_state
                        .lock()
                        .map_err(|error| error.to_string())?
                        .agent_runtime
                        .clone();
                    if let Some(runtime) = runtime {
                        for (child_id, execution) in receipt.value {
                            let child_id = SessionId::parse_str(&child_id)
                                .map_err(|error| error.to_string())?;
                            runtime
                                .task_runtime
                                .cancel_failed_parent_execution(child_id, execution.as_str())?;
                        }
                    }
                }
                return Ok(());
            }
            Err(crate::session_runtime_registry_v1::SessionRuntimeError::Storage(error))
                if attempt < FAILURE_BOUNDARY_PERSIST_ATTEMPTS =>
            {
                tracing::warn!(
                    "[webui-service] retrying V1 execution failure boundary persistence: session={session_id} attempt={attempt} error={error}"
                );
                tokio::task::yield_now().await;
            }
            Err(error) => {
                return Err(format!(
                    "failed to persist V1 stream failure `{reason_code}`: {error}"
                ));
            }
        }
    }
    unreachable!("terminal failure persistence attempts are non-zero")
}

/// Settles one stream terminal authority and releases its exact admission owner.
/// 结算一个流终态权威，并释放其精确准入 owner。
///
/// # Parameters
/// 参数
/// `task_state` owns the registered V1 session and terminal-persistence owner table.
/// `task_state` 持有已注册 V1 会话与终态持久化 owner 表。
/// `session_id` selects the exact finished session.
/// `session_id` 选择精确的已结束会话。
/// `v1_terminal_authority_persisted` reports whether Provider handling already produced a durable terminal sufficient for this report.
/// `v1_terminal_authority_persisted` 表示 Provider 处理是否已生成足以覆盖当前报告的可靠终态。
/// `fallback_reason_code` is the stable redacted fact used when the existing terminal authority is insufficient.
/// `fallback_reason_code` 是既有终态权威不足时使用的稳定脱敏事实。
/// `redacted_detail` preserves a producer-owned original failure instead of replacing it with that fallback code.
/// `redacted_detail` 保留生产端持有的原始失败，避免用该回退编号替代它。
/// `terminal_persistence_owner` is the exact owner adopted after removing the active stream task.
/// `terminal_persistence_owner` 是移除活动流任务后接管的精确 owner。
///
/// # Returns
/// 返回值
/// `true` only after a durable terminal fact exists and the exact admission owner is released.
/// 仅在可靠终态事实存在且精确准入 owner 已释放后返回 `true`。
pub(crate) async fn settle_stream_terminal_authority(
    task_state: &SharedServiceBridgeState,
    session_id: SessionId,
    v1_terminal_authority_persisted: bool,
    fallback_reason_code: &'static str,
    redacted_detail: Option<String>,
    terminal_persistence_owner: SessionTerminalPersistenceOwnerGuard,
) -> bool {
    settle_stream_terminal_authority_with_scope(
        task_state,
        session_id,
        v1_terminal_authority_persisted,
        fallback_reason_code,
        redacted_detail,
        terminal_persistence_owner,
        TerminalSettlementScope::BusinessTurn,
    )
    .await
}

/// Settles the explicit execution scope and preserves it through durable and pre-intent recovery.
/// 结算明确执行范围，并在可靠恢复及意图前恢复中保留该范围。
/// The exact owner blocks replacements; a sufficient terminal receipt permits release without another mutation.
/// 精确所有者阻止替代执行；充分终态回执允许不再修改而释放。
/// Returns true only after durable scoped settlement and exact-owner release.
/// 仅在范围内结算可靠完成并释放精确所有者后返回 true。
pub(crate) async fn settle_stream_terminal_authority_with_scope(
    task_state: &SharedServiceBridgeState,
    session_id: SessionId,
    v1_terminal_authority_persisted: bool,
    fallback_reason_code: &'static str,
    redacted_detail: Option<String>,
    terminal_persistence_owner: SessionTerminalPersistenceOwnerGuard,
    scope: TerminalSettlementScope,
) -> bool {
    // A sufficient durable Provider terminal leaves no dangerous phase, so the exact owner may reopen admission directly.
    // 充分的可靠 Provider 终态不留下危险阶段，因此精确 owner 可以直接重新开放准入。
    if v1_terminal_authority_persisted {
        return release_settled_terminal_persistence_owner(
            task_state,
            terminal_persistence_owner,
            session_id,
            &scope,
        );
    }
    let owner_generation = terminal_persistence_owner.owner_generation();
    // The exact fallback survives failures before the V1 intent can be constructed.
    // 精确回退信息跨越 V1 意图构建前的失败而保留。
    if let Err(error) = crate::terminal_settlement_service::retain_terminal_pre_intent_repair(
        task_state,
        session_id,
        crate::state::TerminalPreIntentRepair {
            owner_generation: owner_generation.clone(),
            reason_code: fallback_reason_code,
            redacted_detail: redacted_detail.clone(),
            scope: scope.clone(),
        },
    ) {
        tracing::warn!(
            "[webui-service] stream terminal pre-intent repair unavailable: session={session_id} error={error}"
        );
        return false;
    }
    let handle = match crate::session_goal_lifecycle::registered_session_v1_handle_from_state(
        task_state, session_id,
    ) {
        Ok(handle) => handle,
        Err(error) => {
            tracing::warn!(
                "[webui-service] stream terminal settlement owner unavailable: session={session_id} generation={owner_generation} error={error}"
            );
            drop(terminal_persistence_owner);
            return false;
        }
    };
    let now_ms = match current_v1_unix_millis() {
        Ok(now_ms) => now_ms,
        Err(error) => {
            tracing::warn!(
                "[webui-service] stream terminal settlement timestamp unavailable: session={session_id} error={error}"
            );
            drop(terminal_persistence_owner);
            return false;
        }
    };
    // settlement_turn_id is the exact logical turn whose terminal fact the dangerous phase must close.
    // settlement_turn_id 是危险阶段必须闭合终态事实的精确逻辑回合。
    let settlement_turn_id = match handle.read(|document| match &scope {
        TerminalSettlementScope::BusinessTurn => {
            Ok::<_, DomainError>(document.active_turn().map(|turn| turn.turn_id))
        }
        TerminalSettlementScope::QuestionExecution { execution_id, .. } => {
            let execution = document
                .collaboration_state()
                .question_executions
                .get(execution_id)
                .ok_or_else(|| DomainError::CollaborationNotFound {
                    kind: "question_execution",
                    identity: execution_id.as_str().to_owned(),
                })?;
            Ok(execution.execution_turn_id.or(execution.parent_turn_id))
        }
    }) {
        Ok(Ok(Some(turn_id))) => turn_id,
        Ok(Ok(None)) => {
            // No open turn remains, so the fallback write cannot create a second terminal fact.
            // 已无开放回合，回退写入不可能产生第二条终态事实。
            let released = release_settled_terminal_persistence_owner(
                task_state,
                terminal_persistence_owner,
                session_id,
                &scope,
            );
            if released {
                crate::terminal_settlement_service::clear_terminal_pre_intent_repair(
                    task_state,
                    session_id,
                    &owner_generation,
                );
            }
            return released;
        }
        Ok(Err(error)) => {
            tracing::warn!(
                "[webui-service] terminal execution binding unavailable: session={session_id} error={error}"
            );
            drop(terminal_persistence_owner);
            return false;
        }
        Err(error) => {
            tracing::warn!(
                "[webui-service] stream terminal settlement turn read failed: session={session_id} error={error}"
            );
            drop(terminal_persistence_owner);
            return false;
        }
    };
    let settlement_id = terminal_settlement_id(session_id, &owner_generation);
    let intent = TerminalSettlementRecord {
        settlement_id: settlement_id.clone(),
        session_id: session_id.to_string(),
        turn_id: settlement_turn_id,
        scope: scope.clone(),
        owner_generation,
        state: TerminalSettlementState::Pending,
        reason_code: fallback_reason_code.to_string(),
        updated_at_ms: now_ms,
    };
    // The recoverable intent is durable before the dangerous phase; an unwritable intent keeps the
    // exact owner closed instead of leaving an undecidable boundary behind.
    // 可恢复意图先于危险阶段落盘；意图无法写入时保持精确 owner 关闭，而不是留下无法判定的边界。
    if let Err(error) = persist_terminal_settlement_intent(
        &handle,
        TerminalSettlementIntentTransition::Begin {
            record: intent.clone(),
        },
    )
    .await
    {
        tracing::warn!(
            "[webui-service] stream terminal settlement intent could not be written: session={session_id} settlement={settlement_id} error={error}"
        );
        drop(terminal_persistence_owner);
        return false;
    }
    crate::terminal_settlement_service::clear_terminal_pre_intent_repair(
        task_state,
        session_id,
        &intent.owner_generation,
    );
    match persist_v1_execution_failure_boundary_for_scope(
        task_state,
        session_id,
        fallback_reason_code,
        redacted_detail,
        Some(settlement_turn_id),
        scope.clone(),
    )
    .await
    {
        Ok(()) => {}
        Err(error) => {
            // The exact settlement stays durably pending and explicitly requires a controlled retry.
            // 精确结算保持可靠待处理，并显式需要一次受控重试。
            if let Err(mark_error) = persist_terminal_settlement_intent(
                &handle,
                TerminalSettlementIntentTransition::MarkRepairRequired {
                    settlement_id: settlement_id.clone(),
                },
            )
            .await
            {
                tracing::warn!(
                    "[webui-service] stream terminal settlement repair mark failed: session={session_id} settlement={settlement_id} error={mark_error}"
                );
            }
            tracing::warn!(
                "[webui-service] stream fallback terminal persistence failed: session={session_id} reason={fallback_reason_code} error={error}"
            );
            drop(terminal_persistence_owner);
            return false;
        }
    }
    // Only a durably resolved intent authorizes releasing the exact owner.
    // 只有可靠结算的意图才授权释放精确 owner。
    if let Err(error) = persist_terminal_settlement_intent(
        &handle,
        TerminalSettlementIntentTransition::Resolve {
            settlement_id: settlement_id.clone(),
        },
    )
    .await
    {
        tracing::warn!(
            "[webui-service] stream terminal settlement resolution failed: session={session_id} settlement={settlement_id} error={error}"
        );
        drop(terminal_persistence_owner);
        return false;
    }
    release_settled_terminal_persistence_owner(
        task_state,
        terminal_persistence_owner,
        session_id,
        &scope,
    )
}

/// Releases one exact owner after its durable terminal fact and settlement intent are settled.
/// 在可靠终态事实与结算意图均已落场后释放一个精确 owner。
fn release_settled_terminal_persistence_owner(
    state: &SharedServiceBridgeState,
    terminal_persistence_owner: SessionTerminalPersistenceOwnerGuard,
    session_id: SessionId,
    scope: &TerminalSettlementScope,
) -> bool {
    // Keep child admission closed when the durable auxiliary terminal cannot be proven.
    // 无法证明可靠辅助终态时保持子准入关闭。
    if let Err(error) = crate::agent_collaboration::child_execution_ownership::release_child_question_execution_owner(
        state, session_id, scope,
    ) {
        tracing::warn!("[webui-service] child question admission release failed: session={session_id} error={error}");
        return false;
    }
    match terminal_persistence_owner.release() {
        Ok(()) => true,
        Err(error) => {
            tracing::warn!(
                "[webui-service] stream terminal-persistence owner release failed: session={session_id} error={error}"
            );
            false
        }
    }
}

/// Completes V1 durability after an owned terminal stream failure.
/// 在自有终态流失败后完成 V1 持久化。
///
/// # Parameters
/// 参数
/// `task_state` owns the exact failed session state.
/// `task_state` 持有精确失败会话状态。
/// `session_id` selects the failed launch and `reason_code` identifies its stable display fact.
/// `session_id` 选择失败的启动，`reason_code` 标识其稳定显示事实。
/// `redacted_detail` carries the safe original failure when available.
/// 存在安全处理后的原始失败时由 `redacted_detail` 携带。
/// `terminal_persistence_owner` binds cleanup to the exact marker installed before active ownership was released.
/// `terminal_persistence_owner` 将清理绑定到释放活动所有权前安装的精确标记。
/// `terminal_scope` is captured by the original stream and selects its business or auxiliary failure reducer.
/// `terminal_scope` 由原始流捕获，选择其业务或辅助失败归约器。
/// # Returns
/// 返回值
/// This asynchronous cleanup reports failures through service diagnostics and always leaves the in-process token fail-closed when its exact owner remains current.
/// 此异步清理通过服务诊断报告失败，并在精确所有者仍为当前所有者时始终使进程内令牌保持失败关闭。
async fn finalize_failed_execution_stream_retry_lifecycle(
    task_state: SharedServiceBridgeState,
    session_id: SessionId,
    terminal_persistence_owner: SessionTerminalPersistenceOwner,
    reason_code: &'static str,
    redacted_detail: Option<String>,
    terminal_scope: TerminalSettlementScope,
) {
    // terminal_persistence_guard keeps Continue, prompts, Stop, and kernel turns closed through every early return.
    // terminal_persistence_guard 在所有提前返回路径中持续阻塞 Continue、提示词、Stop 与 kernel 回合。
    let terminal_persistence_guard = match SessionTerminalPersistenceOwnerGuard::adopt_registered(
        task_state.clone(),
        session_id,
        terminal_persistence_owner.clone(),
    ) {
        Ok(guard) => guard,
        Err(error) => {
            tracing::warn!(
                "[webui-service] terminal stream failure persistence ownership unavailable: session={session_id} owner={terminal_persistence_owner:?} error={error}"
            );
            return;
        }
    };
    settle_stream_terminal_authority_with_scope(
        &task_state,
        session_id,
        false,
        reason_code,
        redacted_detail,
        terminal_persistence_guard,
        terminal_scope,
    )
    .await;
}

/// Spawns one background task that forwards agent runtime stream events into the WebUI state.
/// 启动一个后台任务，将 Agent 运行时流事件转发到 WebUI 状态。
pub(crate) fn spawn_agent_stream_task(
    app: ServiceEventEmitter,
    state: SharedServiceBridgeState,
    controller_runtime: HostRuntimeHandle,
    agent_runtime: AgentRuntimeBridge,
    request: ExecutionPreparationRequest,
    expected_kernel_generation: u64,
    expected_kernel_turn_id: String,
) {
    spawn_agent_stream_task_with_restart_state(
        app,
        state,
        controller_runtime,
        agent_runtime,
        request,
        expected_kernel_generation,
        expected_kernel_turn_id,
        StreamRestartState::default(),
    );
}

/// Compares the prepared directory with the live binding at the next physical request.
/// 在下一次物理请求时比较已准备目录和实时绑定。
fn validate_execution_project(
    state: &SharedServiceBridgeState,
    prepared: Result<&Option<vulcan_workbench_model::TaskProjectSummary>, &String>,
) -> Result<bool, String> {
    // An unavailable disk is handled by individual tools; only a changed binding rebuilds the request.
    // 磁盘不可用由各个工具处理；只有绑定更换才重新准备请求。
    let Some(prepared) = prepared.map_err(Clone::clone)? else {
        return Ok(true);
    };
    let current = crate::project_directories::active_project_directory_owner(state, &prepared.id)?;
    Ok(crate::project_directories::same_project_directory_binding(
        prepared, &current,
    ))
}

/// Spawns one background task with bounded configuration-restart and independent auto-compaction state.
/// 启动一个携带有界配置重启及独立自动压缩状态的后台任务。
///
/// # Parameters
/// # 参数
/// `app` emits workbench snapshots and runtime stream projections.
/// `app` 发出工作台快照与运行时流投影。
/// `state` owns retained service state and active stream handles.
/// `state` 持有保留的服务状态与活跃流句柄。
/// `controller_runtime` persists provider checkpoints and terminal session state.
/// `controller_runtime` 持久化 Provider 检查点与终态会话状态。
/// `agent_runtime` provides provider, tool, hook, and compaction runtimes.
/// `agent_runtime` 提供 Provider、工具、hook 与压缩运行时。
/// `request` is the prepared execution request for the current user turn.
/// `request` 是当前用户回合的待执行请求。
/// `expected_kernel_generation` and `expected_kernel_turn_id` preserve exact ownership across compaction restarts.
/// `expected_kernel_generation` 与 `expected_kernel_turn_id` 跨压缩重启保留精确所有权。
/// `restart_state` preserves both guards across every same-owner restart, resetting configuration churn only after a durable API permit.
/// `restart_state`跨每次同所有者重启保留两个守卫，仅在可靠API许可后重置配置抖动。
/// Returns after scheduling the task under the existing registration and failure-ownership gates.
/// 在既有登记及失败所有权闸门下调度任务后返回。
// Stream ownership, generation guards and independently borrowed telemetry remain explicit at this event boundary.
// 事件边界显式保留流所有权、代际守卫和独立借用的遥测状态。
#[expect(
    clippy::too_many_arguments,
    reason = "Stream ownership, generation guards and independently borrowed telemetry remain explicit at this event boundary."
)]
fn spawn_agent_stream_task_with_restart_state(
    app: ServiceEventEmitter,
    state: SharedServiceBridgeState,
    controller_runtime: HostRuntimeHandle,
    agent_runtime: AgentRuntimeBridge,
    request: ExecutionPreparationRequest,
    expected_kernel_generation: u64,
    expected_kernel_turn_id: String,
    mut restart_state: StreamRestartState,
) {
    let session_id = request.session_id;
    // expectedKernelGenerationOption retains the existing terminalization interface while registration uses the required generation directly.
    // expectedKernelGenerationOption 保留现有终态化接口，同时登记直接使用必需代际。
    let expected_kernel_generation_option = Some(expected_kernel_generation);
    // runtime_event_hook_policy captures the request-authoritative Hook scope before the request moves into the task.
    // runtime_event_hook_policy 在请求移入任务前捕获由请求权威确定的 Hook 范围。
    let runtime_event_hook_policy = runtime_event_hook_policy_for_execution_scope(
        &request.execution_scope,
        request.runtime_policy.hooks_enabled,
        request.conversation_hook_turn_id.as_deref(),
        request.prompt_purpose,
    );
    let runtime_event_hook_policy = match runtime_event_hook_policy {
        Ok(policy) => policy,
        Err(error) => {
            tracing::warn!("[webui-service] runtime event Hook correlation rejected: {error}");
            // cleanup_outcome records how the pre-registration contract failure terminalized the session.
            // cleanup_outcome 记录预注册契约失败如何终态化该会话。
            let cleanup_outcome = handle_pre_registration_execution_stream_task_launch_failure(
                &app,
                &state,
                session_id,
                expected_kernel_generation_option,
            );
            match cleanup_outcome {
                Ok(outcome) => {
                    webui_trace(
                        "stream_hook_correlation_rejected",
                        format!("session={session_id} cleanup={outcome:?} error={error}"),
                    );
                    if outcome == StreamTaskLaunchFailureOutcome::FailedOwnerFinalized {
                        if let Some(kernel_generation) = expected_kernel_generation_option {
                            spawn_service_task(finalize_failed_execution_stream_retry_lifecycle(
                                state,
                                session_id,
                                SessionTerminalPersistenceOwner::KernelGeneration(
                                    kernel_generation,
                                ),
                                "runtime_event_hook_correlation_rejected",
                                Some(error),
                                restart_state.terminal_scope(),
                            ));
                        } else {
                            tracing::warn!(
                                "[webui-service] finalized Hook correlation failure lacks its kernel generation: session={session_id}"
                            );
                        }
                    }
                }
                Err(cleanup_error) => tracing::warn!(
                    "[webui-service] runtime event Hook correlation cleanup failed: {cleanup_error}; original error: {error}"
                ),
            }
            return;
        }
    };
    let session_goal_id = request
        .session_goal_context
        .as_ref()
        .map(|context| context.goal_id.clone());
    let active_stream_task_id = Uuid::new_v4();
    webui_after_precheck_trace(
        "after_precheck_19_stream_task_scheduled",
        format!("session={session_id}"),
    );
    webui_trace("stream_task_spawn", format!("session={session_id}"));
    let task_state = state.clone();
    let registration_failure_app = app.clone();
    let registration_failure_state = state.clone();
    // Registration may drop the entire future; retain its original scope outside that future.
    // 登记可能丢弃整个 Future；在该 Future 外保留原始范围。
    let registration_failure_scope = restart_state.terminal_scope();
    // registrationExpectedKernelTurnId remains outside the moved task so registration validates the same immutable owner.
    // registrationExpectedKernelTurnId 保留在被移动任务之外，使登记校验同一不可变所有者。
    let registration_expected_kernel_turn_id = expected_kernel_turn_id.clone();
    let task_future = async move {
        // request is enriched exactly once with the authorized session selection before tool resolution.
        // request 在工具解析前仅使用已授权会话选择增强一次。
        let mut request = request;
        // Capture one directory for both tool resolution and model preparation before the physical request.
        // 在物理请求前为工具解析和模型准备捕获同一个目录绑定。
        let execution_project = request
            .project_id
            .as_deref()
            .map(|project_id| {
                crate::project_directories::active_project_directory_owner(&task_state, project_id)
            })
            .transpose();
        if let Ok(Some(project)) = &execution_project {
            request.workspace_path = project.path.clone();
            request.project_shell_guard = Some(crate::project_directories::project_shell_guard(
                &task_state,
                project.clone(),
            ));
        }
        if request.knowledge_access.is_none() {
            request.knowledge_access = match resolve_turn_knowledge_access(&task_state, session_id)
                .await
            {
                Ok(access) => access,
                Err(error) => {
                    tracing::warn!("[webui-service] knowledge access resolution failed: {error}");
                    None
                }
            };
        }
        let stream_task_started_at = current_unix_millis_value();
        webui_after_precheck_trace(
            "after_precheck_20_stream_task_entered",
            format!("session={session_id}"),
        );
        webui_trace("stream_task_entered", format!("session={session_id}"));
        // providerTelemetryGuard closes an active physical request even when this task future is aborted.
        // providerTelemetryGuard 即使当前任务 Future 被中止，也会关闭活动真实请求。
        let mut provider_telemetry_guard = ProviderTelemetryHookGuard::new_with_persistence(
            task_state.clone(),
            Some(controller_runtime.clone()),
        );
        // executionProviderGoalId preserves goal ownership across tool-result requests after a goal reaches a stopped state.
        // executionProviderGoalId 在目标进入停止状态后，跨工具结果请求保留目标归属。
        let mut execution_provider_goal_id = request
            .session_goal_context
            .as_ref()
            .map(|goal_context| goal_context.goal_id.clone());
        // activeProviderGoalId binds exactly one physical request to its resolved goal owner.
        // activeProviderGoalId 将恰好一次物理请求绑定到其解析后的目标所有者。
        let mut active_provider_goal_id: Option<String> = None;
        // active_preparation preserves the exact provider/model budget facts for a mid-turn compaction restart.
        // active_preparation 保留中途回合压缩重启所需的精确 Provider/模型预算事实。
        let mut active_preparation: Option<ExecutionPreparation> = None;
        // preparedRetryCheckpointError blocks the next network-dispatch durability boundary fail closed.
        // preparedRetryCheckpointError 以失败关闭方式阻止下一次网络分派持久化屏障。
        let mut prepared_retry_checkpoint_error: Option<String> = None;
        // providerV1Sink retains the same registered SessionHandle for this complete stream task.
        // providerV1Sink 在当前完整流任务期间保留同一个已注册 SessionHandle。
        let mut provider_v1_sink =
            match provider_v1_stream_sink_for_session(&task_state, session_id) {
                Ok(sink) => sink,
                Err(error) => {
                    // Acquisition failure blocks the existing Started gate instead of falling back to legacy persistence.
                    // 获取失败会阻止既有 Started 闸门，而不是降级到旧持久化。
                    prepared_retry_checkpoint_error = Some(error);
                    None
                }
            };
        let provider_stream_create_started_at = current_unix_millis_value();
        webui_trace(
            "stream_provider_create_start",
            format!("session={session_id}"),
        );
        let mut stream = Box::pin(stream_runtime_run_with_intervention_plugins_and_public_ai(
            agent_runtime.provider_configuration.clone(),
            agent_runtime.agent_profile_catalog.clone(),
            agent_runtime.luaskills_runtime.clone(),
            Some(agent_runtime.vulcan_plugin_runtime.clone()),
            Some(Arc::clone(&agent_runtime.extension_generation)),
            Arc::clone(&agent_runtime.task_runtime),
            Arc::clone(&agent_runtime.question_runtime),
            Arc::clone(&agent_runtime.command_session_runtime),
            Some(Arc::clone(&agent_runtime.public_ai_runtime)),
            request.clone(),
            Some(context_compaction_node_change_intervention(
                task_state.clone(),
                request.context_window_selection,
            )),
        ));

        webui_trace(
            "stream_provider_create_ready",
            format!(
                "session={session_id} elapsed_ms={}",
                current_unix_millis_value().saturating_sub(provider_stream_create_started_at)
            ),
        );
        webui_after_precheck_trace(
            "after_precheck_22_stream_created",
            format!(
                "session={session_id} elapsed_ms={}",
                current_unix_millis_value().saturating_sub(provider_stream_create_started_at)
            ),
        );
        webui_trace(
            "stream_task_poll_start",
            format!(
                "session={session_id} elapsed_ms={}",
                current_unix_millis_value().saturating_sub(stream_task_started_at)
            ),
        );
        webui_after_precheck_trace(
            "after_precheck_23_poll_start",
            format!(
                "session={session_id} elapsed_ms_since_task={}",
                current_unix_millis_value().saturating_sub(stream_task_started_at)
            ),
        );
        // This request-local state machine keeps latency markers consistent across every stream event kind.
        // 该请求局部状态机用于确保所有流事件类型的延迟标记保持一致。
        let mut request_trace_state = StreamRequestTraceState::new(stream_task_started_at);
        // transientReasoningStatusActive avoids redundant clear events while preserving every exit path.
        // transientReasoningStatusActive 避免冗余清除事件，同时覆盖所有退出路径。
        let mut transient_reasoning_status_active = false;
        // providerRetryStatusActive tracks the live retry wait so the next request or any exit clears it once.
        // providerRetryStatusActive 跟踪实时重试等待，使下一次请求或任意退出只清除一次。
        let mut provider_retry_status_active = false;
        // stream_exit_reason makes every polling-loop terminal path explicit without a shadow completion boolean.
        // stream_exit_reason 显式表达每条轮询循环终止路径，不再使用影子完成布尔值。
        let stream_exit_reason = loop {
            let Some(event) = stream.next().await else {
                break StreamTaskExitReason::StreamExhausted;
            };
            if !webui_stream_event_matches_kernel_generation(
                &task_state,
                &event,
                expected_kernel_generation_option,
            ) {
                webui_trace(
                    "stream_event_skipped_stale_generation",
                    format!(
                        "session={} expected_generation={}",
                        execution_stream_event_session_id(&event),
                        expected_kernel_generation_option
                            .map(|generation| generation.to_string())
                            .unwrap_or_else(|| String::from("<none>"))
                    ),
                );
                break StreamTaskExitReason::StaleKernelGeneration;
            }
            match event {
                ExecutionStreamEvent::Prepared(preparation) => {
                    active_preparation = Some(preparation.clone());
                    match handle_prepared_stream_event(
                        &app,
                        &task_state,
                        &controller_runtime,
                        &agent_runtime,
                        &request,
                        preparation,
                        session_id,
                        stream_task_started_at,
                        restart_state.clone(),
                        active_stream_task_id,
                        expected_kernel_generation,
                        &expected_kernel_turn_id,
                    )
                    .await
                    {
                        PreparedStreamEventAction::Continue => {}
                        PreparedStreamEventAction::Restarted
                        | PreparedStreamEventAction::Failed => {
                            return;
                        }
                    }
                }
                ExecutionStreamEvent::ProviderRequestPreparationBoundary {
                    event,
                    candidate,
                    completion,
                } => {
                    let event_kind = event.kind;
                    let lifecycle = event.v1_lifecycle.clone();
                    // Once any prior V1 durability checkpoint fails, reject later preparation locally.
                    // 任一既有 V1 可靠性检查点失败后，在本地拒绝后续准备，绝不再次进入唯一 owner。
                    let mut permit_result = if let Some(error) =
                        prepared_retry_checkpoint_error.as_ref()
                    {
                        Err(error.clone())
                    } else {
                        match (provider_v1_sink.as_mut(), lifecycle) {
                            (
                                Some(sink),
                                Some(ProviderV1LifecycleFacts::RequestPrepared(facts)),
                            ) => {
                                // Reuse replay-safe request preparation when tools were built for an older binding.
                                // 工具按旧绑定构建时，复用现有可安全重放的请求准备流程。
                                match validate_execution_project(
                                    &task_state,
                                    execution_project.as_ref(),
                                ) {
                                    Ok(true) => {
                                        // Finished background jobs reach the model before this request.
                                        // 已结束的后台任务在本次请求之前告知模型。
                                        if let Err(error) = sink.consume_shell_job_notices() {
                                            tracing::warn!(
                                                "[shell-job] completion notices stay pending: {error}"
                                            );
                                        }
                                        sink.prepare_project_request(
                                            &task_state,
                                            facts,
                                            candidate,
                                            execution_project
                                                .as_ref()
                                                .ok()
                                                .and_then(Option::as_ref),
                                        )
                                        .await
                                        .map_err(|error| error.to_string())
                                    }
                                    Ok(false) => {
                                        Ok(PreparedPhysicalApi::RequestConfigurationChanged)
                                    }
                                    Err(error) => Err(error),
                                }
                            }
                            (Some(_), Some(ProviderV1LifecycleFacts::ExcludedNonSession))
                            | (None, Some(ProviderV1LifecycleFacts::ExcludedNonSession)) => {
                                candidate.into_excluded_non_session()
                            }
                            (Some(_), _) => {
                                Err(ProviderV1SinkError::MissingTypedRequestFacts.to_string())
                            }
                            (None, Some(ProviderV1LifecycleFacts::RequestPrepared(_))) => {
                                Err(String::from(
                                    "A V1 Provider preparation boundary has no registered session owner.",
                                ))
                            }
                            (None, _) => Err(String::from(
                                "Provider preparation is missing its typed lifecycle facts.",
                            )),
                        }
                    };
                    // A real permit is the only progress boundary that replenishes configuration-restart allowance.
                    // 真实许可是唯一补充配置重启额度的进展边界。
                    // Cancellation ownership starts at commit, before later owner validation or producer wakeup.
                    // 取消归属从提交时开始，早于后续所有者校验或生产者唤醒。
                    provider_telemetry_guard.observe_preparation_result(&event, &permit_result);
                    restart_state.observe_preparation(&permit_result);
                    // Retain the committed API identity even if its owner check prevents network dispatch.
                    // 即使所有者核对阻止网络分派，仍保留已提交 API 身份。
                    if let Err(error) = restart_state.validate_prepared_owner(
                        &task_state,
                        session_id,
                        &permit_result,
                    ) {
                        permit_result = Err(error);
                    }
                    if let Err(error) = permit_result.as_ref() {
                        prepared_retry_checkpoint_error = Some(error.clone());
                        tracing::warn!(
                            "[webui-service] Provider V1 preparation boundary failed: {error}"
                        );
                    }
                    let _ = completion.complete(permit_result);
                    if event_kind != ProviderRequestTelemetryEventKind::Started {
                        tracing::warn!(
                            "[webui-service] Provider preparation boundary carried a non-Started telemetry event"
                        );
                    }
                }
                ExecutionStreamEvent::ProviderRequestTelemetry(event) => {
                    if prepared_retry_checkpoint_error.is_some() {
                        // A rejected Started boundary owns no ledger row, so later non-durable
                        // telemetry from that physical attempt must remain outside the ledger.
                        // 被拒绝的 Started 边界不拥有账本行，因此该物理尝试后续的非可靠遥测
                        // 必须保持在账本之外。
                        continue;
                    }
                    if provider_v1_sink.is_some() {
                        if let Err(error) = handle_v1_provider_request_telemetry(
                            &task_state,
                            &controller_runtime,
                            &mut provider_telemetry_guard,
                            event,
                            &mut active_provider_goal_id,
                            &mut execution_provider_goal_id,
                            active_stream_task_id,
                            None,
                        )
                        .await
                        {
                            tracing::warn!(
                                "[webui-service] Provider V1 realtime telemetry update failed: {error}"
                            );
                        }
                        continue;
                    }
                    prepared_retry_checkpoint_error = Some(String::from(
                        "Provider V1 session ownership is unavailable for realtime telemetry.",
                    ));
                    tracing::warn!(
                        "[webui-service] ignored unowned legacy Provider telemetry: session={session_id}"
                    );
                }
                ExecutionStreamEvent::ProviderRequestDurabilityBoundary { event, completion } => {
                    // eventKind is retained across the accounting call so Started can update the exact dispatch gate state.
                    // eventKind 跨记账调用保留，使 Started 能更新精确的分派闸门状态。
                    let event_kind = event.kind;
                    // v1Lifecycle is cloned before the legacy telemetry handler consumes the event.
                    // v1Lifecycle 在旧遥测处理器消费事件前完成克隆。
                    let v1_lifecycle = event.v1_lifecycle.clone();
                    // A received physical terminal must not become a second synthetic cancellation on sink failure.
                    // 已收到的物理终态不能在 sink 失败时变成第二次合成取消。
                    if event_kind == ProviderRequestTelemetryEventKind::Completed {
                        provider_telemetry_guard.observe_durable_boundary(&event);
                    }
                    if let Some(error) = rejected_provider_boundary_error(
                        &mut prepared_retry_checkpoint_error,
                        event_kind,
                    ) {
                        let _ = completion.complete(Err(error));
                        continue;
                    }
                    if let Some(sink) = provider_v1_sink.as_mut() {
                        // v1BoundaryResult runs on the same existing Provider barrier; it does not create another gate.
                        // v1BoundaryResult 在同一个既有 Provider 闸门上运行，不创建第二套闸门。
                        let v1_boundary_result = match (event_kind, v1_lifecycle) {
                            (
                                ProviderRequestTelemetryEventKind::Started,
                                Some(ProviderV1LifecycleFacts::RequestPrepared(_)),
                            ) => Err(ProviderV1SinkError::UnexpectedRequestStartDurabilityBoundary),
                            (
                                ProviderRequestTelemetryEventKind::Completed,
                                Some(ProviderV1LifecycleFacts::ApiTerminal(_)),
                            ) => sink
                                .accept_telemetry_terminal(&event, &app, &task_state)
                                .await
                                .map(|_| ()),
                            (
                                ProviderRequestTelemetryEventKind::Dispatched,
                                Some(ProviderV1LifecycleFacts::TransportObserved(facts)),
                            ) => sink.mark_transport_observed(facts).await,
                            (
                                ProviderRequestTelemetryEventKind::Started
                                | ProviderRequestTelemetryEventKind::Completed,
                                Some(ProviderV1LifecycleFacts::ExcludedNonSession),
                            ) => Ok(()),
                            (ProviderRequestTelemetryEventKind::Started, _) => {
                                Err(ProviderV1SinkError::MissingTypedRequestFacts)
                            }
                            (ProviderRequestTelemetryEventKind::Completed, _) => {
                                Err(ProviderV1SinkError::MissingTypedTerminalFacts)
                            }
                            _ => Ok(()),
                        };
                        if let Err(error) = v1_boundary_result {
                            let error = error.to_string();
                            if event_kind == ProviderRequestTelemetryEventKind::Started {
                                prepared_retry_checkpoint_error = Some(error.clone());
                            }
                            let _ = completion.complete(Err(error.clone()));
                            tracing::warn!(
                                "[webui-service] Provider V1 durability boundary failed: {error}"
                            );
                            continue;
                        }
                        let boundary_result = handle_v1_provider_request_telemetry(
                            &task_state,
                            &controller_runtime,
                            &mut provider_telemetry_guard,
                            event,
                            &mut active_provider_goal_id,
                            &mut execution_provider_goal_id,
                            active_stream_task_id,
                            Some(completion),
                        )
                        .await;
                        match boundary_result {
                            Ok(()) => {}
                            Err(error) => {
                                if event_kind == ProviderRequestTelemetryEventKind::Started {
                                    prepared_retry_checkpoint_error = Some(error.clone());
                                }
                                tracing::warn!(
                                    "[webui-service] Provider V1 durability completion failed: {error}"
                                );
                            }
                        }
                        continue;
                    }
                    // Missing V1 ownership rejects the existing Provider barrier and never falls back to the legacy ledger.
                    // V1 所有权缺失时拒绝既有 Provider 闸门，绝不降级到旧账本。
                    let error = String::from(
                        "Provider V1 session ownership is unavailable for a durability boundary.",
                    );
                    prepared_retry_checkpoint_error = Some(error.clone());
                    let _ = completion.complete(Err(error.clone()));
                    tracing::warn!("[webui-service] {error}");
                }
                ExecutionStreamEvent::ProviderLoweringRepair { .. } => {
                    // Typed V1 request facts supersede legacy segmented lowering-repair rows.
                    // 强类型 V1 请求事实取代旧分段 lowering-repair 行。
                }
                ExecutionStreamEvent::RequestReady { session_id } => {
                    handle_request_phase_stream_event(
                        &app,
                        &task_state,
                        &mut request_trace_state,
                        session_id,
                        active_stream_task_id,
                        stream_task_started_at,
                        RequestPhaseStreamEvent::RequestReady,
                    );
                }
                ExecutionStreamEvent::RequestStarted { session_id } => {
                    // The retried physical request has started, so its wait countdown is over.
                    // 被重试的真实请求已经开始，其等待倒计时随之结束。
                    if std::mem::take(&mut provider_retry_status_active)
                        && let Err(error) =
                            emit_provider_retry_status(&app, &task_state, session_id, None)
                    {
                        tracing::warn!(
                            "[webui-service] provider retry status clear failed: {error}"
                        );
                    }
                    handle_request_phase_stream_event(
                        &app,
                        &task_state,
                        &mut request_trace_state,
                        session_id,
                        active_stream_task_id,
                        stream_task_started_at,
                        RequestPhaseStreamEvent::RequestStarted,
                    );
                }
                ExecutionStreamEvent::ThinkingDelta {
                    session_id,
                    delta,
                    display_only,
                } => {
                    if prepared_retry_checkpoint_error.is_some() {
                        continue;
                    }
                    if let Some(sink) = provider_v1_sink.as_mut() {
                        let v1_update = current_v1_unix_millis().and_then(|now_ms| {
                            sink.append_reasoning_delta(&delta, display_only, now_ms)
                                .map_err(|error| error.to_string())
                        });
                        if let Err(error) = v1_update {
                            prepared_retry_checkpoint_error = Some(error.clone());
                            tracing::warn!(
                                "[webui-service] Provider V1 reasoning update failed: {error}"
                            );
                            continue;
                        }
                        trace_content_delta_stream_event(
                            &mut request_trace_state,
                            session_id,
                            StreamContentKind::Thinking,
                            &delta,
                        );
                        continue;
                    }
                    prepared_retry_checkpoint_error = Some(String::from(
                        "Provider V1 session ownership is unavailable for a reasoning delta.",
                    ));
                }
                ExecutionStreamEvent::TransientReasoningStatusChanged { session_id, status } => {
                    transient_reasoning_status_active = status.is_some();
                    if let Err(error) =
                        emit_transient_reasoning_status(&app, &task_state, session_id, status)
                    {
                        tracing::warn!(
                            "[webui-service] transient reasoning status emit failed: {error}"
                        );
                    }
                }
                ExecutionStreamEvent::ThinkingCompleted { session_id: _ } => {
                    if prepared_retry_checkpoint_error.is_some() {
                        continue;
                    }
                    if let Some(sink) = provider_v1_sink.as_mut() {
                        let v1_update = current_v1_unix_millis().and_then(|now_ms| {
                            sink.complete_reasoning(now_ms)
                                .map_err(|error| error.to_string())
                        });
                        if let Err(error) = v1_update {
                            prepared_retry_checkpoint_error = Some(error.clone());
                            tracing::warn!(
                                "[webui-service] Provider V1 reasoning completion failed: {error}"
                            );
                            continue;
                        }
                        // V1 already owns the authoritative reasoning event; the legacy sealing path must not run.
                        // V1 已经拥有权威思考事件；不得再运行旧封口路径。
                        continue;
                    }
                    prepared_retry_checkpoint_error = Some(String::from(
                        "Provider V1 session ownership is unavailable for reasoning completion.",
                    ));
                }
                ExecutionStreamEvent::OutputDelta { session_id, delta } => {
                    if prepared_retry_checkpoint_error.is_some() {
                        continue;
                    }
                    if let Some(sink) = provider_v1_sink.as_mut() {
                        let v1_update = current_v1_unix_millis().and_then(|now_ms| {
                            sink.append_assistant_delta(&delta, now_ms)
                                .map_err(|error| error.to_string())
                        });
                        if let Err(error) = v1_update {
                            prepared_retry_checkpoint_error = Some(error.clone());
                            tracing::warn!(
                                "[webui-service] Provider V1 assistant update failed: {error}"
                            );
                            continue;
                        }
                        trace_content_delta_stream_event(
                            &mut request_trace_state,
                            session_id,
                            StreamContentKind::Output,
                            &delta,
                        );
                        continue;
                    }
                    prepared_retry_checkpoint_error = Some(String::from(
                        "Provider V1 session ownership is unavailable for an assistant delta.",
                    ));
                }
                ExecutionStreamEvent::RuntimeEvent {
                    session_id,
                    mut event,
                } => {
                    // Bind formation to its real V1 API before any projection or durable handoff.
                    // 在任何投影或持久交接前，将构造阶段绑定到真实 V1 API。
                    if let Some(sink) = provider_v1_sink.as_ref()
                        && let Err(error) = sink.bind_tool_request_preview(&mut event)
                    {
                        tracing::warn!(
                            "[webui-service] tool request preview ownership failed: {error}"
                        );
                    }
                    if let Some(boundary_error) = prepared_retry_checkpoint_error.as_deref()
                        && !runtime_event_settles_started_tool(&event)
                    {
                        if event.tool_execution_boundary.is_some()
                            && let Err(rejection_error) = vulcan_agent_runtime::agent_runtime::tool_runtime_bridge::reject_runtime_event_projection_barrier_from_event_with_reason(&event, boundary_error)
                        {
                            tracing::warn!(
                                "[webui-service] reject failed Provider V1 tool boundary failed: {rejection_error}"
                            );
                        }
                        continue;
                    }
                    if event.kind
                        == vulcan_agent_runtime::agent_runtime::events::RuntimeEventKind::ToolRequestStarted
                    {
                        // The first tool-request event is the service boundary where tool-only Provider output becomes replay-relevant even without a visible token.
                        // 首条工具请求事件是纯工具 Provider 输出即使没有可见 Token 也开始影响重放的服务边界。
                        provider_telemetry_guard.observe_semantic_output();
                    }
                    if event.tool_execution_boundary.is_some() {
                        if let Some(sink) = provider_v1_sink.as_mut() {
                            // The existing runtime barrier is released only after the same V1 owner durably applies this exact boundary.
                            // 仅在同一个 V1 所有者可靠应用当前精确边界后，才释放既有运行时闸门。
                            let v1_tool_result = match current_v1_unix_millis() {
                                Ok(now_ms) => {
                                    sink.apply_tool_event(&app, &task_state, &event, now_ms)
                                        .await
                                }
                                Err(error) => Err(ProviderV1SinkError::Timestamp(error)),
                            };
                            let boundary_outcome = match v1_tool_result {
                                Ok(outcome) => outcome,
                                Err(error) => {
                                    // error preserves the exact sink rejection before the typed value is consumed.
                                    // error 在强类型值被消费前保留精确 sink 拒绝详情。
                                    let error = error.to_string();
                                    // The exact existing tool barrier is rejected; no legacy transcript fallback runs.
                                    // 拒绝精确的既有工具闸门；不运行旧转录降级路径。
                                    if let Err(rejection_error) = vulcan_agent_runtime::agent_runtime::tool_runtime_bridge::reject_runtime_event_projection_barrier_from_event_with_reason(&event, &error) {
                                        tracing::warn!(
                                            "[webui-service] reject Provider V1 tool boundary failed: {rejection_error}"
                                        );
                                    }
                                    if prepared_retry_checkpoint_error.is_none() {
                                        prepared_retry_checkpoint_error = Some(error.clone());
                                    }
                                    tracing::warn!(
                                        "[webui-service] Provider V1 tool boundary failed: {error}"
                                    );
                                    continue;
                                }
                            };
                            let acknowledgement = match boundary_outcome {
                                ProviderV1ToolBoundaryOutcome::Applied => vulcan_agent_runtime::agent_runtime::tool_runtime_bridge::acknowledge_runtime_event_projection_barrier_from_event(&event),
                                ProviderV1ToolBoundaryOutcome::BatchPrepared(identities) => vulcan_agent_runtime::agent_runtime::tool_runtime_bridge::acknowledge_tool_batch_projection_barrier_from_event(&event, identities),
                            };
                            if let Err(error) = acknowledgement {
                                if prepared_retry_checkpoint_error.is_none() {
                                    prepared_retry_checkpoint_error = Some(error.clone());
                                }
                                tracing::warn!(
                                    "[webui-service] acknowledge Provider V1 tool boundary failed: {error}"
                                );
                            }
                            // V1 persistence and live lifecycle projection have both completed; do not replay legacy transcript work.
                            // V1 持久化与实时生命周期投影均已完成；不得重放旧转录工作。
                            continue;
                        }
                        // Missing V1 ownership is a hard durability failure; no retry sidecar may become a second authority.
                        // 缺失 V1 所有权属于可靠性硬失败；不得让重试 sidecar 成为第二权威。
                        let error = String::from(
                            "Provider V1 session ownership is unavailable for a tool boundary.",
                        );
                        if prepared_retry_checkpoint_error.is_none() {
                            prepared_retry_checkpoint_error = Some(error.clone());
                        }
                        if let Err(rejection_error) = vulcan_agent_runtime::agent_runtime::tool_runtime_bridge::reject_runtime_event_projection_barrier_from_event_with_reason(&event, &error) {
                            tracing::warn!(
                                "[webui-service] reject unowned Provider V1 tool boundary failed: {rejection_error}"
                            );
                        }
                        tracing::warn!("[webui-service] {error} session={session_id}");
                        continue;
                    }
                    if event.kind
                        == vulcan_agent_runtime::agent_runtime::events::RuntimeEventKind::ToolBatchPrepared
                    {
                        if let Err(error) = vulcan_agent_runtime::agent_runtime::tool_runtime_bridge::acknowledge_runtime_event_projection_barrier_from_event(&event) {
                            tracing::warn!(
                                "[webui-service] acknowledge durable tool batch boundary failed: {error}"
                            );
                        }
                        continue;
                    }
                    if event.kind
                        == vulcan_agent_runtime::agent_runtime::events::RuntimeEventKind::Retrying
                    {
                        match provider_retry_status_from_event(&event) {
                            Ok(status) => {
                                provider_retry_status_active = true;
                                if let Err(error) = emit_provider_retry_status(
                                    &app,
                                    &task_state,
                                    session_id,
                                    Some(status),
                                ) {
                                    tracing::warn!(
                                        "[webui-service] provider retry status emit failed: {error}"
                                    );
                                }
                            }
                            Err(error) => {
                                tracing::warn!(
                                    "[webui-service] provider retry status unreadable: {error}"
                                );
                            }
                        }
                    }
                    handle_runtime_stream_event(
                        &app,
                        &task_state,
                        &controller_runtime,
                        &agent_runtime,
                        &mut request_trace_state,
                        &runtime_event_hook_policy,
                        session_id,
                        active_stream_task_id,
                        event,
                    )
                    .await;
                }
                ExecutionStreamEvent::ConversationCheckpoint { session_id, .. } => {
                    if provider_v1_sink.is_some() {
                        // ProviderSource now comes from the typed final response; legacy conversation snapshots are not a V1 source.
                        // ProviderSource 现在来自强类型最终响应；旧会话快照不是 V1 来源。
                        continue;
                    }
                    // A legacy checkpoint cannot become a persistence fallback when V1 ownership is absent.
                    // V1 所有权缺失时，旧 checkpoint 不得成为持久化降级路径。
                    prepared_retry_checkpoint_error = Some(String::from(
                        "Provider V1 session ownership is unavailable for a conversation checkpoint.",
                    ));
                    tracing::warn!(
                        "[webui-service] ignored unowned legacy conversation checkpoint: session={session_id}"
                    );
                }
                ExecutionStreamEvent::ContextCompactionPolicyRefreshRequired {
                    session_id,
                    conversation_state,
                    reason,
                    provider_request_continuation,
                } => {
                    if !restart_state.try_configuration_restart() {
                        commit_configuration_reprepare_limit(
                            &app,
                            &task_state,
                            session_id,
                            active_stream_task_id,
                            restart_state.terminal_scope(),
                        )
                        .await;
                        return;
                    }
                    match refreshed_execution_request_after_context_compaction_policy_change(
                        &task_state,
                        active_stream_task_id,
                        &request,
                        conversation_state,
                        provider_request_continuation,
                    ) {
                        Ok(updated_request) => {
                            webui_trace(
                                "stream_context_compaction_policy_restarting",
                                format!("session={session_id} reason={reason}"),
                            );
                            let owns_active_stream_entry = task_state
                                .lock()
                                .ok()
                                .and_then(|mut guard| {
                                    remove_active_stream_task_if_id(
                                        &mut guard,
                                        session_id,
                                        active_stream_task_id,
                                    )
                                })
                                .is_some();
                            if !owns_active_stream_entry {
                                return;
                            }
                            spawn_agent_stream_task_with_restart_state(
                                app.clone(),
                                task_state.clone(),
                                controller_runtime.clone(),
                                agent_runtime.clone(),
                                updated_request,
                                expected_kernel_generation,
                                expected_kernel_turn_id.clone(),
                                restart_state.with_auto_compaction_attempted(false),
                            );
                            return;
                        }
                        Err(error) => {
                            tracing::warn!(
                                "[webui-service] context compaction policy refresh failed: session={session_id} reason={reason} error={error}"
                            );
                            let failure_commit = commit_prepared_stream_failure(
                                &app,
                                &task_state,
                                session_id,
                                active_stream_task_id,
                                "context compaction policy refresh failed",
                            );
                            if failure_commit == PreparedStreamFailureCommit::Committed {
                                finalize_failed_execution_stream_retry_lifecycle(
                                    task_state.clone(),
                                    session_id,
                                    SessionTerminalPersistenceOwner::StreamTask(
                                        active_stream_task_id,
                                    ),
                                    "context_compaction_policy_refresh_failed",
                                    Some(error),
                                    restart_state.terminal_scope(),
                                )
                                .await;
                            }
                            return;
                        }
                    }
                }
                ExecutionStreamEvent::ProviderRouteSwitchRequired {
                    session_id,
                    conversation_state,
                    reason,
                    provider_request_continuation,
                } => {
                    if !restart_state.try_configuration_restart() {
                        commit_configuration_reprepare_limit(
                            &app,
                            &task_state,
                            session_id,
                            active_stream_task_id,
                            restart_state.terminal_scope(),
                        )
                        .await;
                        return;
                    }
                    match refreshed_execution_request_after_pending_provider_route_switch(
                        &task_state,
                        &agent_runtime,
                        active_stream_task_id,
                        &request,
                        conversation_state,
                        provider_request_continuation,
                    )
                    .await
                    {
                        Ok(updated_request) => {
                            webui_trace(
                                "stream_pending_provider_route_restarting",
                                format!("session={session_id} reason={reason}"),
                            );
                            let owns_active_stream_entry = task_state
                                .lock()
                                .ok()
                                .and_then(|mut guard| {
                                    remove_active_stream_task_if_id(
                                        &mut guard,
                                        session_id,
                                        active_stream_task_id,
                                    )
                                })
                                .is_some();
                            if !owns_active_stream_entry {
                                return;
                            }
                            spawn_agent_stream_task_with_restart_state(
                                app.clone(),
                                task_state.clone(),
                                controller_runtime.clone(),
                                agent_runtime.clone(),
                                updated_request,
                                expected_kernel_generation,
                                expected_kernel_turn_id.clone(),
                                restart_state.with_auto_compaction_attempted(false),
                            );
                            return;
                        }
                        Err(error) => {
                            tracing::warn!(
                                "[webui-service] pending Provider route activation failed: session={session_id} reason={reason} error={error}"
                            );
                            let failure_commit = commit_prepared_stream_failure(
                                &app,
                                &task_state,
                                session_id,
                                active_stream_task_id,
                                "pending Provider route activation failed",
                            );
                            if failure_commit == PreparedStreamFailureCommit::Committed {
                                finalize_failed_execution_stream_retry_lifecycle(
                                    task_state.clone(),
                                    session_id,
                                    SessionTerminalPersistenceOwner::StreamTask(
                                        active_stream_task_id,
                                    ),
                                    "pending_provider_route_activation_failed",
                                    Some(error),
                                    restart_state.terminal_scope(),
                                )
                                .await;
                            }
                            return;
                        }
                    }
                }
                ExecutionStreamEvent::ContextCompactionRequired {
                    session_id,
                    conversation_state,
                    reason,
                    provider_request_continuation,
                } => {
                    if restart_state.auto_compaction_already_attempted {
                        tracing::warn!(
                            "[webui-service] repeated mid-turn context compaction rejected: session={session_id} reason={reason}"
                        );
                        let failure_commit = commit_prepared_stream_failure(
                            &app,
                            &task_state,
                            session_id,
                            active_stream_task_id,
                            "mid-turn context compaction retry limit reached",
                        );
                        if failure_commit == PreparedStreamFailureCommit::Committed {
                            finalize_failed_execution_stream_retry_lifecycle(
                                task_state.clone(),
                                session_id,
                                SessionTerminalPersistenceOwner::StreamTask(active_stream_task_id),
                                "context_compaction_retry_limit_reached",
                                Some(format!(
                                    "Repeated context compaction was rejected: {reason}"
                                )),
                                restart_state.terminal_scope(),
                            )
                            .await;
                        }
                        return;
                    }
                    let Some(preparation) = active_preparation.as_ref() else {
                        let failure_commit = commit_prepared_stream_failure(
                            &app,
                            &task_state,
                            session_id,
                            active_stream_task_id,
                            "mid-turn context compaction preparation missing",
                        );
                        if failure_commit == PreparedStreamFailureCommit::Committed {
                            finalize_failed_execution_stream_retry_lifecycle(
                                task_state.clone(),
                                session_id,
                                SessionTerminalPersistenceOwner::StreamTask(active_stream_task_id),
                                "context_compaction_preparation_missing",
                                Some(String::from(
                                    "Context compaction requires an active execution preparation.",
                                )),
                                restart_state.terminal_scope(),
                            )
                            .await;
                        }
                        return;
                    };
                    let mut compaction_request = request.clone();
                    // Preserve the telemetry-owned action consumption state before rebuilding the compacted request.
                    // 重建压缩后请求前，保留遥测状态机拥有的动作消费状态。
                    compaction_request.replace_retry_replay_with_provider_request_continuation(
                        provider_request_continuation,
                    );
                    compaction_request.conversation_state = conversation_state;
                    let compaction_result =
                        force_auto_compact_webui_session_after_provider_boundary(
                            &app,
                            &task_state,
                            &controller_runtime,
                            &agent_runtime,
                            active_stream_task_id,
                            (&compaction_request, preparation),
                            &reason,
                        )
                        .await;
                    match compaction_result {
                        Ok(Some(updated_request)) => {
                            webui_trace(
                                "stream_mid_turn_compaction_restarting",
                                format!("session={session_id} reason={reason}"),
                            );
                            let owns_active_stream_entry = task_state
                                .lock()
                                .ok()
                                .and_then(|mut guard| {
                                    remove_active_stream_task_if_id(
                                        &mut guard,
                                        session_id,
                                        active_stream_task_id,
                                    )
                                })
                                .is_some();
                            if !owns_active_stream_entry {
                                return;
                            }
                            spawn_agent_stream_task_with_restart_state(
                                app.clone(),
                                task_state.clone(),
                                controller_runtime.clone(),
                                agent_runtime.clone(),
                                updated_request,
                                expected_kernel_generation,
                                expected_kernel_turn_id.clone(),
                                restart_state.with_auto_compaction_attempted(true),
                            );
                            return;
                        }
                        Ok(None) => {
                            let error = String::from(
                                "mid-turn context compaction was required but produced no refreshed request",
                            );
                            tracing::warn!(
                                "[webui-service] {error}: session={session_id} reason={reason}"
                            );
                            let failure_commit = commit_prepared_stream_failure(
                                &app,
                                &task_state,
                                session_id,
                                active_stream_task_id,
                                "mid-turn context compaction produced no request",
                            );
                            if failure_commit == PreparedStreamFailureCommit::Committed {
                                finalize_failed_execution_stream_retry_lifecycle(
                                    task_state.clone(),
                                    session_id,
                                    SessionTerminalPersistenceOwner::StreamTask(
                                        active_stream_task_id,
                                    ),
                                    "context_compaction_request_missing",
                                    Some(error),
                                    restart_state.terminal_scope(),
                                )
                                .await;
                            }
                            return;
                        }
                        Err(error) => {
                            tracing::warn!(
                                "[webui-service] mid-turn context compaction failed: session={session_id} reason={reason} error={error}"
                            );
                            let failure_commit = commit_prepared_stream_failure(
                                &app,
                                &task_state,
                                session_id,
                                active_stream_task_id,
                                "mid-turn context compaction failure",
                            );
                            if failure_commit == PreparedStreamFailureCommit::Committed {
                                finalize_failed_execution_stream_retry_lifecycle(
                                    task_state.clone(),
                                    session_id,
                                    SessionTerminalPersistenceOwner::StreamTask(
                                        active_stream_task_id,
                                    ),
                                    "context_compaction_failed",
                                    Some(error),
                                    restart_state.terminal_scope(),
                                )
                                .await;
                            }
                            return;
                        }
                    }
                }
                ExecutionStreamEvent::Finished(report) => {
                    // The sink is the sole producer of durable physical-API and logical-Turn receipts.
                    // sink 是可靠物理 API 与逻辑回合回执的唯一生产者。
                    let v1_finished_durability = provider_v1_sink
                        .as_mut()
                        .map(ProviderV1StreamSink::take_finished_durability)
                        .unwrap_or_default();
                    match handle_finished_stream_event(
                        &app,
                        &task_state,
                        &controller_runtime,
                        &agent_runtime,
                        active_stream_task_id,
                        stream_task_started_at,
                        execution_provider_goal_id.as_deref(),
                        restart_state.terminal_scope(),
                        v1_finished_durability,
                        report,
                    )
                    .await
                    {
                        FinishedStreamEventOutcome::Handled
                        | FinishedStreamEventOutcome::StaleOwner
                        | FinishedStreamEventOutcome::OwnershipUnavailable => {
                            break StreamTaskExitReason::FinishedEventHandled;
                        }
                    }
                }
            }
        };
        if let Some(event) = provider_telemetry_guard.take_cancelled_event() {
            provider_telemetry_guard.forward(event);
            if let Err(error) = crate::session_plan_runtime::emit_session_addons_changed_delta(
                &app,
                &task_state,
                session_id,
            ) {
                tracing::warn!("[session-usage] cancellation projection: {error}");
            }
        }
        if transient_reasoning_status_active
            && let Err(error) = emit_transient_reasoning_status(&app, &task_state, session_id, None)
        {
            tracing::warn!("[webui-service] transient reasoning status clear failed: {error}");
        }
        if provider_retry_status_active
            && let Err(error) = emit_provider_retry_status(&app, &task_state, session_id, None)
        {
            tracing::warn!("[webui-service] provider retry status clear failed: {error}");
        }
        // stream_exit_outcome records the exact ownership decision made after polling stops.
        // stream_exit_outcome 记录轮询停止后作出的精确所有权决策。
        let stream_exit_outcome = handle_stream_task_exit(
            &app,
            &task_state,
            session_id,
            active_stream_task_id,
            stream_exit_reason,
        );
        if stream_exit_outcome == StreamTaskExitOutcome::EarlyTerminationCleaned {
            // terminal_persistence_guard binds this asynchronous settlement to the exact removed stream task.
            // terminal_persistence_guard 将当前异步结算绑定到已移除的精确流任务。
            let terminal_persistence_guard =
                match SessionTerminalPersistenceOwnerGuard::adopt_registered(
                    task_state.clone(),
                    session_id,
                    SessionTerminalPersistenceOwner::StreamTask(active_stream_task_id),
                ) {
                    Ok(guard) => guard,
                    Err(error) => {
                        tracing::warn!(
                            "[webui-service] early stream terminal-persistence ownership unavailable: session={session_id} task={active_stream_task_id} error={error}"
                        );
                        return;
                    }
                };
            // The V1 API terminal or permanent display fact is the only durable retry authority.
            // V1 API 终态或永久显示事实是唯一可靠重试权威。
            let reason_code = match stream_exit_reason {
                StreamTaskExitReason::StreamExhausted => "stream_exhausted",
                StreamTaskExitReason::StaleKernelGeneration => "stale_kernel_generation",
                StreamTaskExitReason::FinishedEventHandled => "finished_event_already_handled",
            };
            settle_stream_terminal_authority_with_scope(
                &task_state,
                session_id,
                false,
                reason_code,
                None,
                terminal_persistence_guard,
                restart_state.terminal_scope(),
            )
            .await;
        }
        webui_trace(
            "stream_task_exit_handled",
            format!(
                "session={session_id} reason={stream_exit_reason:?} outcome={stream_exit_outcome:?}"
            ),
        );
    };
    if let Err(error) = spawn_registered_kernel_stream_task_with_mode(
        &state,
        session_id,
        active_stream_task_id,
        session_goal_id,
        ActiveStreamTaskRegistrationMode::RejectIfOccupied,
        expected_kernel_generation,
        &registration_expected_kernel_turn_id,
        task_future,
    ) {
        tracing::warn!("[webui-service] register stream task failed: {error}");
        let cleanup_outcome = handle_stream_task_registration_failure(
            &registration_failure_app,
            &registration_failure_state,
            session_id,
            expected_kernel_generation_option,
            &error,
        );
        match cleanup_outcome {
            Ok(outcome) => {
                webui_trace(
                    "stream_task_registration_failure_handled",
                    format!("session={session_id} outcome={outcome:?}"),
                );
                if outcome == StreamTaskLaunchFailureOutcome::FailedOwnerFinalized {
                    if let Some(kernel_generation) = expected_kernel_generation_option {
                        spawn_service_task(finalize_failed_execution_stream_retry_lifecycle(
                            registration_failure_state,
                            session_id,
                            SessionTerminalPersistenceOwner::KernelGeneration(kernel_generation),
                            "stream_task_registration_failed",
                            Some(error.to_string()),
                            registration_failure_scope,
                        ));
                    } else {
                        tracing::warn!(
                            "[webui-service] finalized registration failure lacks its kernel generation: session={session_id}"
                        );
                    }
                }
            }
            Err(cleanup_error) => tracing::warn!(
                "[webui-service] register stream task failure projection failed: {cleanup_error}"
            ),
        }
    }
}

/// Applies non-persistent Provider telemetry after the V1 session owner accepted its boundary.
/// 在 V1 会话所有者接纳边界后应用非持久化 Provider 遥测。
///
/// # Parameters
/// 参数
/// The arguments retain exact stream ownership, Goal accounting, Hook order, and the existing
/// single-use Provider completion without consulting telemetry JSON for V1 identity.
/// 参数保留精确流所有权、目标记账、Hook 顺序与既有一次性 Provider 完成句柄，并且不从遥测 JSON 读取 V1 身份。
///
/// # Returns
/// 返回值
/// Success after owner binding and non-persistent consumers are aligned; the optional existing
/// completion receives the same result exactly once.
/// 所有权绑定与非持久化消费者对齐后返回成功；可选既有完成句柄恰好一次收到相同结果。
#[allow(clippy::too_many_arguments)]
async fn handle_v1_provider_request_telemetry(
    state: &SharedServiceBridgeState,
    controller_runtime: &HostRuntimeHandle,
    provider_telemetry_guard: &mut ProviderTelemetryHookGuard,
    event: ProviderRequestTelemetryEvent,
    active_provider_goal_id: &mut Option<String>,
    execution_provider_goal_id: &mut Option<String>,
    active_stream_task_id: Uuid,
    completion: Option<ProviderRequestDurabilityCompletion>,
) -> Result<(), String> {
    let event_kind = event.kind;
    let event_session_id = event.session_id;
    let completed_usage = event.completed_usage.clone();
    // providerIdentityResult validates the typed V1 request boundary without copying identity into legacy stream state.
    // providerIdentityResult 校验强类型 V1 请求边界，不再把身份复制到旧流状态。
    let provider_identity_result = match event_kind {
        ProviderRequestTelemetryEventKind::Started => match event.v1_lifecycle.as_ref() {
            Some(ProviderV1LifecycleFacts::RequestPrepared(_))
            | Some(ProviderV1LifecycleFacts::ExcludedNonSession) => Ok(()),
            _ => Err(String::from(
                "Provider V1 Started telemetry is missing typed request identity.",
            )),
        },
        _ => Ok(()),
    };
    if provider_identity_result.is_ok() {
        match event_kind {
            ProviderRequestTelemetryEventKind::Started => {
                *active_provider_goal_id = match session_goal_id_for_provider_request(
                    state,
                    event_session_id,
                    execution_provider_goal_id.as_deref(),
                ) {
                    Ok(goal_id) => {
                        if let Some(goal_id) = goal_id.as_ref() {
                            *execution_provider_goal_id = Some(goal_id.clone());
                            match state.lock() {
                                Ok(mut guard) => {
                                    let _ = bind_active_stream_task_goal_if_id(
                                        &mut guard,
                                        event_session_id,
                                        active_stream_task_id,
                                        goal_id.clone(),
                                    );
                                }
                                Err(error) => {
                                    tracing::warn!(
                                        "[webui-service] Provider V1 goal task binding failed: {error}"
                                    );
                                }
                            }
                        }
                        goal_id
                    }
                    Err(error) => {
                        tracing::warn!("[webui-service] Provider V1 goal binding failed: {error}");
                        None
                    }
                };
            }
            ProviderRequestTelemetryEventKind::Completed => {
                let completed_goal_id = active_provider_goal_id.take();
                if let (Some(goal_id), Some(usage)) =
                    (completed_goal_id.as_deref(), completed_usage.as_ref())
                    && let Err(error) = account_session_goal_provider_usage(
                        state,
                        controller_runtime,
                        event_session_id,
                        goal_id,
                        usage,
                    )
                    .await
                {
                    tracing::warn!(
                        "[webui-service] Provider V1 goal usage accounting failed: {error}"
                    );
                }
            }
            ProviderRequestTelemetryEventKind::Dispatched
            | ProviderRequestTelemetryEventKind::FirstToken
            | ProviderRequestTelemetryEventKind::Retrying => {}
        }
    }
    if provider_identity_result.is_ok() {
        provider_telemetry_guard.observe_durable_boundary(&event);
    }
    provider_telemetry_guard.forward(event);
    if let Some(completion) = completion {
        let _ = completion.complete(provider_identity_result.clone());
    }
    provider_identity_result
}

/// Resolves the non-widening knowledge access snapshot for one provider turn.
/// 为一个 Provider 回合解析不可扩大的知识库访问快照。
///
/// # Parameters
/// 参数
/// `state` owns the current workspace, runtime state, and retained knowledge runtime.
/// `state` 持有当前工作区、运行态与保留的知识库运行时。
/// `session_id` identifies the conversation whose selection must be applied.
/// `session_id` 标识必须应用其选择的会话。
///
/// # Returns
/// 返回值
/// A project-bound access snapshot, possibly with an empty library list, or `None` without a project.
/// 绑定项目且知识库列表可能为空的访问快照；无所属项目时返回 `None`。
pub(crate) async fn resolve_turn_knowledge_access(
    state: &SharedServiceBridgeState,
    session_id: SessionId,
) -> Result<Option<ExecutionKnowledgeAccessContext>, String> {
    let (runtime, project_id, selection) = {
        let guard = state
            .lock()
            .map_err(|error| format!("failed to lock service state: {error}"))?;
        let Some(runtime) = guard.knowledge_runtime.clone() else {
            return Ok(None);
        };
        let Some(workspace) = guard.workspace_snapshot.as_ref() else {
            return Ok(None);
        };
        let Some(project_id) = owning_project_id_for_session(workspace, session_id) else {
            return Ok(None);
        };
        let selection = workspace
            .session_runtime_state
            .get(&session_id)
            .map(|runtime_state| runtime_state.knowledge_library_selection.clone())
            .unwrap_or_default();
        (runtime, project_id, selection)
    };
    let mut library_ids = match selection.mode {
        vulcan_workbench_model::SessionKnowledgeLibrarySelectionMode::Inherit => {
            runtime.authorized_library_ids(&project_id, true).await?
        }
        vulcan_workbench_model::SessionKnowledgeLibrarySelectionMode::Explicit => {
            let authorized: BTreeSet<String> = runtime
                .authorized_library_ids(&project_id, false)
                .await?
                .into_iter()
                .collect();
            selection
                .library_ids
                .into_iter()
                .filter(|library_id| authorized.contains(library_id))
                .collect()
        }
    };
    library_ids.sort();
    library_ids.dedup();
    // Search availability follows each selected library's current mode, never a session strategy.
    // 检索可用性遵循各选定库当前模式，绝非会话策略。
    let search_enabled =
        crate::knowledge_base_services::knowledge_search_enabled(&runtime, &library_ids).await?;
    Ok(Some(ExecutionKnowledgeAccessContext {
        project_id,
        library_ids,
        search_enabled,
    }))
}
use content_delta::trace_content_delta_stream_event;

#[cfg(test)]
mod rejected_provider_boundary_tests {
    use super::*;

    /// Verifies a rejected Started boundary retains its original error through terminal cleanup.
    /// 验证被拒绝的 Started 边界会把原始错误保留到终态清理。
    #[test]
    fn checkpoint_error_survives_started_and_closes_on_completed() {
        // retainedError models one retry-checkpoint persistence failure before Provider dispatch.
        // retainedError 模拟 Provider 分派前的一次重试 checkpoint 持久化失败。
        let mut retained_error = Some(String::from("exact checkpoint failure"));

        assert_eq!(
            rejected_provider_boundary_error(
                &mut retained_error,
                ProviderRequestTelemetryEventKind::Started,
            )
            .as_deref(),
            Some("exact checkpoint failure")
        );
        assert_eq!(retained_error.as_deref(), Some("exact checkpoint failure"));
        assert_eq!(
            rejected_provider_boundary_error(
                &mut retained_error,
                ProviderRequestTelemetryEventKind::Completed,
            )
            .as_deref(),
            Some("exact checkpoint failure")
        );
        assert!(retained_error.is_none());
    }

    /// Verifies a prior sibling failure still admits terminal facts but rejects new execution.
    /// 验证较早兄弟失败后仍接纳终态事实，同时拒绝新的执行。
    #[test]
    fn checkpoint_error_allows_only_started_tool_settlement() {
        // finished_event represents a real tool body whose external execution already completed.
        // finished_event 表示外部执行已经完成的真实工具主体。
        let finished_event = RuntimeEvent::new(
            vulcan_agent_runtime::agent_runtime::events::RuntimeEventKind::ToolFinished,
            "finished",
            "finished",
        )
        .with_tool_execution_boundary(
            vulcan_agent_runtime::agent_runtime::events::ToolExecutionRecoveryBoundary::Finished(
                vulcan_core::types::ToolInvocationResult {
                    tool_call_id: String::from("sibling-call"),
                    tool_name: String::from("sibling"),
                    model_output: String::from("settled"),
                    host_result: None,
                    is_error: false,
                },
            ),
        );
        // prepared_event represents new execution admission that must remain closed after failure.
        // prepared_event 表示失败后必须保持关闭的新执行准入。
        let prepared_event = RuntimeEvent::new(
            vulcan_agent_runtime::agent_runtime::events::RuntimeEventKind::ToolBatchPrepared,
            "prepared",
            "prepared",
        )
        .with_tool_execution_boundary(
            vulcan_agent_runtime::agent_runtime::events::ToolExecutionRecoveryBoundary::BatchPrepared(
                Vec::new(),
            ),
        );

        assert!(runtime_event_settles_started_tool(&finished_event));
        assert!(!runtime_event_settles_started_tool(&prepared_event));
    }
}
