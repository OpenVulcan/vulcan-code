//! Exact owned returns keep the parent open until content and terminal state publish together.
//! 精确所属回流使父回合保持开放，直至正文与终态一起发布。

use super::*;
use crate::v1::collaboration::*;

mod overlap;
mod parent_recovery;
mod schedules;

/// Losing the final report cannot auto-dispatch a failed parent's late result.
/// 最终报告丢失不能触发失败父回合的迟到结果自动派发。
#[test]
fn provider_failure_or_process_exit_pauses_parent_before_late_return() -> Result<(), DomainError> {
    for provider_terminal in [false, true] {
        let (mut doc, turn, execution, input) = owned_return_fixture()?;
        let request = ApiRequestSnapshot::new("openai", "gpt-5");
        let api = doc.start_api(ApiPurposeKind::MainGeneration, request.clone(), T0 + 3)?;
        if provider_terminal {
            doc.complete_api_group(
                api,
                ApiCompletion {
                    request,
                    usage: UsageSnapshot::default(),
                    status: ApiCallStatus::Failed,
                    end_reason: Some(ApiEndReason::ProviderError),
                    error: Some(terminal_error(ApiEndReason::ProviderError)),
                    continuation_eligibility: ContinuationEligibility::Allowed,
                    timing: ApiTimings::default(),
                    provider_source: None,
                    completed_at_ms: T0 + 4,
                },
            )?;
        }
        doc.rebuild_derived_state()?;
        assert!(doc.project_persisted_interruptions()? > 0);
        assert!(doc.parent_failure_paused(turn));
        doc.complete_child_task_with_return(execution, input, T0 + 5)?;
        assert_eq!(doc.project_persisted_interruptions()?, 0);
        assert!(doc.open_turn_awaits_continue());
        assert!(doc.pending_collaboration_continuation().is_none());
        assert!(doc.pending_subagent_return_dispatch()?.is_some());
    }
    Ok(())
}

/// A failed execution settles exactly once, without consuming or cancelling the parent's child.
/// 失败执行仅结算一次，不消费或取消父回合的子任务。
#[test]
fn failed_parent_retains_child_receipts_across_restart_and_unbound_resume()
-> Result<(), DomainError> {
    use crate::v1::config::{
        TerminalSettlementRecord, TerminalSettlementScope, TerminalSettlementState,
    };
    for early_return in [false, true] {
        let (mut parent, turn, execution, input) = owned_return_fixture()?;
        parent.start_api(
            ApiPurposeKind::MainGeneration,
            ApiRequestSnapshot::new("openai", "gpt-5"),
            T0 + 3,
        )?;
        parent.interrupt_active_api_for_process(T0 + 4)?;
        if early_return {
            parent.complete_child_task_with_return(execution.clone(), input.clone(), T0 + 4)?;
        }
        let intent = TerminalSettlementRecord {
            session_id: parent.metadata.session_id.clone(),
            turn_id: turn,
            settlement_id: "settle-one".into(),
            owner_generation: "owner-1".into(),
            state: TerminalSettlementState::Pending,
            reason_code: "host_error".into(),
            scope: TerminalSettlementScope::BusinessTurn,
            updated_at_ms: T0 + 5,
        };
        parent.begin_terminal_settlement(intent.clone(), T0 + 5)?;
        assert!(parent.settle_business_execution_failure("host_error", None, T0 + 6)?);
        assert!(!parent.turn_has_terminal_fact(turn));
        assert!(parent.terminal_settlement_has_terminal_fact(&intent)?);
        assert!(
            !parent.terminal_settlement_has_terminal_fact(&TerminalSettlementRecord {
                settlement_id: "settle-two".into(),
                ..intent.clone()
            })?
        );
        assert!(!parent.settle_business_execution_failure("host_error", None, T0 + 6)?);
        parent.resolve_terminal_settlement(&intent.settlement_id, T0 + 7)?;
        assert_eq!(
            parent.collaboration_run_control(),
            CollaborationRunControl::MainOnly
        );
        assert_eq!(
            parent
                .complete_child_task_with_return(execution.clone(), input.clone(), T0 + 8)?
                .changed(),
            !early_return
        );
        assert!(
            !parent
                .complete_child_task_with_return(execution, input, T0 + 9)?
                .changed()
        );
        let restore = |doc: &SessionDocument| {
            SessionDocument::from_parts(
                doc.metadata.clone(),
                doc.runtime_lock.clone(),
                doc.compactions.clone(),
                doc.segment_catalog().to_vec(),
                doc.events().to_vec(),
            )
        };
        let mut cold = restore(&parent)?;
        assert_eq!(cold.project_persisted_interruptions()?, 0);
        assert!(cold.open_turn_awaits_continue());
        assert!(cold.pending_collaboration_continuation().is_none());
        let request = |id| {
            Ok::<_, DomainError>(ContinuationRequest::new(
                ClientActionId::try_new(id)?,
                "",
                vec![],
            ))
        };
        cold.continue_open_turn(request("first")?, T0 + 10)?;
        assert!(!cold.open_turn_awaits_continue());
        let mut cold = restore(&cold)?;
        assert_eq!(cold.project_persisted_interruptions()?, 1);
        assert_eq!(cold.project_persisted_interruptions()?, 0);
        assert!(cold.open_turn_awaits_continue());
        assert_eq!(
            cold.continue_open_turn(request("second")?, T0 + 11)?
                .into_value()
                .turn_id,
            turn
        );
        assert!(cold.pending_subagent_return_dispatch()?.is_some());
        cold.start_api(
            ApiPurposeKind::Continue,
            ApiRequestSnapshot::new("openai", "gpt-5"),
            T0 + 12,
        )?;
        assert!(cold.pending_subagent_return_dispatch()?.is_none());
        assert_eq!(
            cold.events()
                .iter()
                .filter(|event| matches!(event.event, EventBody::SubagentReturn(_)))
                .count(),
            1
        );
    }
    Ok(())
}

/// A stopped parent accepts new input after its late child return, including after cold reconstruction.
/// 停止的父会话在迟到子回流后可接纳新输入，包括冷重建之后。
/// Returns domain errors; pending child ownership must remain intact until the genuine result arrives.
/// 返回领域错误；真实结果到达之前必须完整保留待定子任务归属。
#[test]
fn inactive_admission_preserves_late_child_result_after_manual_stop() -> Result<(), DomainError> {
    let (mut parent, turn, execution, input) = owned_return_fixture()?;
    let api = parent.start_api(
        ApiPurposeKind::MainGeneration,
        ApiRequestSnapshot::new("openai", "gpt-5"),
        T0 + 3,
    )?;
    parent.append_assistant_text(
        api,
        "waiting for child",
        AssistantSemanticStatus::Completed,
        T0 + 4,
    )?;
    complete_with_usage(&mut parent, api, UsageSnapshot::default(), T0 + 5)?;
    parent.set_collaboration_run_control(SetRunControlInput {
        operation_id: CollaborationOperationId::try_new("manual-stop")?,
        state: CollaborationRunControl::MainOnly,
        changed_at_ms: T0 + 6,
    })?;
    let submission = ClientInputSubmission::new(
        ClientActionId::try_new("after-stop")?,
        "new instruction",
        vec![],
    );
    let before = parent.memory_revision();
    assert!(
        parent
            .submit_root_input_after_execution_ended(submission.clone(), T0 + 7)
            .is_err()
    );
    assert_eq!(parent.memory_revision(), before);
    parent.complete_child_task_with_return(execution.clone(), input.clone(), T0 + 8)?;
    parent.rebuild_derived_state()?;
    parent.project_persisted_interruptions()?;
    let next = parent
        .submit_root_input_after_execution_ended(submission, T0 + 9)?
        .into_value();
    assert_ne!(next, turn);
    assert!(
        parent
            .completion_obligations(turn)
            .open_child_task_ids
            .is_empty()
    );
    assert_eq!(
        parent
            .events()
            .iter()
            .filter(|event| matches!(event.event, EventBody::SubagentReturn(_)))
            .count(),
        1
    );
    assert!(
        !parent
            .complete_child_task_with_return(execution, input, T0 + 10)?
            .changed()
    );
    parent.rebuild_derived_state()?;
    assert_eq!(parent.active_turn().unwrap().turn_id, next);
    Ok(())
}

/// Accepts non-turn context injections without releasing foreign-turn or malformed ownership.
/// 接纳非回合上下文注入，同时拒绝其他回合或错误归属。
/// Returns domain errors; verifies the real child return, parent completion gate and durable replay.
/// 返回领域错误；验证真实子回流、父完成门禁及持久重放。
#[test]
fn owned_return_with_dynamic_context_releases_parent_completion_gate() -> Result<(), DomainError> {
    for scope in [
        SystemContextScope::Global,
        SystemContextScope::Project,
        SystemContextScope::Session,
    ] {
        // Inject after the root input, matching the first real child Provider preparation.
        // 在根输入后注入，匹配真实子代理首次 Provider 准备。
        let mut child = SessionDocument::new("child-session", "project-1", "child", T0);
        let turn = child.submit_root_input_fixture("child work", vec![], T0)?;
        child.append_system_context(
            None,
            "dynamic.developer",
            SystemContextOperation::Upsert,
            scope,
            None,
            Some(SystemRoleHint::HiddenUserShell),
            "child identity",
            T0 + 1,
        )?;
        let api = child.start_api(
            ApiPurposeKind::Subagent,
            ApiRequestSnapshot::new("openai", "gpt-5"),
            T0 + 2,
        )?;
        let text = child
            .append_assistant_text(api, "yes", AssistantSemanticStatus::Completed, T0 + 3)?
            .into_value();
        complete_with_usage(&mut child, api, UsageSnapshot::default(), T0 + 4)?;
        child.close_turn(TurnOutcome::Completed, 5, T0 + 5)?;
        advance_fixture_durable(&mut child)?;
        let request = SubagentReturnBuildRequest {
            final_turn_id: turn,
            child_task_id: SubagentTaskId::try_new("owned-return-task")?,
            source_assistant_text_seq: text,
        };
        let input = child.build_subagent_return_input(request.clone())?;
        let (mut parent, parent_turn, execution, _) = owned_return_fixture()?;
        // Use the reservation's exact source identity, as the production admission path does.
        // 使用预留的精确来源身份，与生产准入路径一致。
        assert_eq!(input.child_root_action_id.as_str(), execution.as_str());
        parent.complete_child_task_with_return(execution, input, T0 + 6)?;
        assert!(
            parent
                .completion_obligations(parent_turn)
                .open_child_task_ids
                .is_empty()
        );
        assert!(parent.pending_subagent_return_dispatch()?.is_some());
        let restored = SessionDocument::from_parts(
            child.metadata.clone(),
            child.runtime_lock.clone(),
            child.compactions.clone(),
            child.segment_catalog.clone(),
            child.events.to_vec(),
        )?;
        assert!(
            restored
                .build_subagent_return_input(request.clone())
                .is_ok()
        );
        for invalid_case in 0..3 {
            // Mutate only source ownership; valid context content must not weaken turn isolation.
            // 仅篡改来源归属；合法上下文正文不得削弱回合隔离。
            let mut forged = child.clone();
            let context = forged
                .events
                .iter_mut()
                .find(|event| matches!(event.event, EventBody::SystemContext(_)))
                .unwrap();
            match invalid_case {
                0 => context.turn_id = Some(TurnId::try_new(turn.value() + 100)?),
                1 => context.visibility = EventVisibility::HostOnly,
                _ => {
                    if let EventBody::SystemContext(context) = &mut context.event {
                        context.scope = SystemContextScope::Turn;
                        context.ttl_turns = Some(1);
                    }
                }
            }
            assert!(matches!(
                forged.build_subagent_return_input(request.clone()),
                Err(DomainError::InvalidStatistics {
                    field: "child_source_range_turn"
                })
            ));
        }
    }
    Ok(())
}

/// Allows declared host-only control events while retaining strict source-turn boundaries.
/// 允许已声明的仅宿主控制事件，同时保留严格来源回合边界。
/// Returns domain errors; forged ownership or provider visibility must still be rejected.
/// 返回领域错误；伪造归属或供应商可见性仍必须被拒绝。
#[test]
fn owned_return_source_accepts_only_unscoped_host_collaboration() -> Result<(), DomainError> {
    // Insert a real control transition inside the child's eventual terminal source range.
    // 在子任务最终终态来源范围内插入真实控制转换。
    let mut child = new_document();
    let turn = child.submit_root_input_fixture("child work", vec![], T0)?;
    child.set_collaboration_run_control(SetRunControlInput {
        operation_id: CollaborationOperationId::try_new("child-running")?,
        state: CollaborationRunControl::Running,
        changed_at_ms: T0 + 1,
    })?;
    let api = child.start_api(
        ApiPurposeKind::MainGeneration,
        ApiRequestSnapshot::new("openai", "gpt-5"),
        T0 + 2,
    )?;
    let text = child
        .append_assistant_text(api, "final", AssistantSemanticStatus::Completed, T0 + 3)?
        .into_value();
    complete_with_usage(&mut child, api, UsageSnapshot::default(), T0 + 4)?;
    child.close_turn(TurnOutcome::Completed, 5, T0 + 5)?;
    advance_fixture_durable(&mut child)?;
    let request = SubagentReturnBuildRequest {
        final_turn_id: turn,
        child_task_id: SubagentTaskId::try_new("control-source-child")?,
        source_assistant_text_seq: text,
    };
    assert!(child.build_subagent_return_input(request.clone()).is_ok());
    for foreign_turn in [false, true] {
        // Only the declared no-turn, HostOnly combination is allowed through this boundary.
        // 只有已声明的无回合且 HostOnly 组合可通过此边界。
        let mut forged = child.clone();
        let control = forged
            .events
            .iter_mut()
            .find(|event| matches!(&event.event, EventBody::Collaboration(_)))
            .unwrap();
        if foreign_turn {
            control.turn_id = Some(TurnId::try_new(turn.value() + 100)?);
        } else {
            control.visibility = EventVisibility::Provider;
        }
        assert!(matches!(
            forged.build_subagent_return_input(request.clone()),
            Err(DomainError::InvalidStatistics {
                field: "child_source_range_turn"
            })
        ));
    }
    Ok(())
}

/// Builds an active owned child plus a return constructed from a real durable child document.
/// 构造活动所属子任务，以及由真实持久子文档构造的回流。
/// Returns the parent, original parent turn, execution identity and opaque validated result.
/// 返回父文档、原父回合、执行身份及不透明已校验结果。
fn owned_return_fixture() -> Result<
    (
        SessionDocument,
        TurnId,
        CollaborationExecutionId,
        SubagentReturnInput,
    ),
    DomainError,
> {
    // The child builder validates the actual completed assistant and terminal turn.
    // 子构造器校验实际已完成 assistant 和终态回合。
    let (child, final_turn_id, source_assistant_text_seq) = durable_child_return_fixture()?;
    let input = child.build_subagent_return_input(SubagentReturnBuildRequest {
        final_turn_id,
        child_task_id: SubagentTaskId::try_new("owned-return-task")?,
        source_assistant_text_seq,
    })?;
    // These identities are reserved once and reused by all retries.
    // 这些身份只预留一次，并由所有重试复用。
    let mut parent = new_document();
    let turn = parent.submit_root_input_fixture("delegate", vec![], T0)?;
    let execution = CollaborationExecutionId::try_new(input.child_root_action_id.as_str())?;
    let task_id = SubagentTaskId::try_new("owned-return-task")?;
    parent.reserve_child_task(ReserveChildTaskInput {
        operation_id: CollaborationOperationId::try_new("owned-return-reserve")?,
        source_tool_name: String::from("spawn_agent"),
        execution_id: execution.clone(),
        task_id: task_id.clone(),
        parent_turn_id: turn,
        child: CollaborationParticipant::new(
            "child-session",
            "sess-1",
            "project-1",
            1,
            None,
            Some(task_id.clone()),
        )?,
        reserved_at_ms: T0 + 1,
    })?;
    parent.activate_child_task(ActivateChildTaskInput {
        operation_id: CollaborationOperationId::try_new("owned-return-activate")?,
        execution_id: execution.clone(),
        task_id,
        active_at_ms: T0 + 2,
    })?;
    Ok((parent, turn, execution, input))
}

/// A completed child body and its ownership release share one revision and survive cold replay.
/// 已完成子正文及其归属释放共享一个修订，并经受冷重放。
/// Returns domain errors; assertions check the gate, pending dispatch and retry publication.
/// 返回领域错误；断言检查完成门、待分发及重试发布。
#[test]
fn owned_return_publishes_completion_atomically_and_replays_after_reload() -> Result<(), DomainError>
{
    let (mut parent, turn, execution, input) = owned_return_fixture()?;
    assert_eq!(
        parent
            .completion_obligations(turn)
            .open_child_task_ids
            .len(),
        1
    );
    assert!(parent.pending_subagent_return_dispatch()?.is_none());
    let before = parent.memory_revision();
    let returned =
        parent.complete_child_task_with_return(execution.clone(), input.clone(), T0 + 30)?;
    assert!(returned.changed());
    let receipt = returned.into_value();
    assert_eq!(parent.memory_revision(), before + 1);
    assert_eq!(
        parent
            .memory_revision_receipt(before + 1)?
            .changed_event_seqs
            .len(),
        2
    );
    assert!(
        parent
            .completion_obligations(turn)
            .open_child_task_ids
            .is_empty()
    );
    assert_eq!(
        parent.pending_subagent_return_dispatch()?,
        Some(receipt.clone())
    );
    advance_fixture_durable(&mut parent)?;
    let mut restored = SessionDocument::from_parts(
        parent.metadata.clone(),
        parent.runtime_lock.clone(),
        parent.compactions.clone(),
        parent.segment_catalog.clone(),
        parent.events.to_vec(),
    )?;
    let snapshot = restored.clone();
    let retry = restored.complete_child_task_with_return(execution, input, T0 + 31)?;
    assert!(!retry.changed());
    assert_eq!(retry.into_value(), receipt);
    assert_eq!(restored, snapshot);
    Ok(())
}

/// A conflict after content staging rolls back every event and retains the original obligation.
/// 正文暂存之后的冲突回滚全部事件，并保留原完成约束。
/// Returns domain errors; assertions compare the entire owner before and after rejection.
/// 返回领域错误；断言比较拒绝前后的完整所有者。
#[test]
fn owned_return_terminal_conflict_is_failure_atomic() -> Result<(), DomainError> {
    let (mut parent, turn, execution, input) = owned_return_fixture()?;
    parent.set_collaboration_run_control(SetRunControlInput {
        operation_id: CollaborationOperationId::try_new("owned-return-reserve:terminal:completed")?,
        state: CollaborationRunControl::Running,
        changed_at_ms: T0 + 3,
    })?;
    let before = parent.clone();
    assert!(
        parent
            .complete_child_task_with_return(execution, input, T0 + 30)
            .is_err()
    );
    assert_eq!(parent, before);
    assert_eq!(
        parent
            .completion_obligations(turn)
            .open_child_task_ids
            .len(),
        1
    );
    assert!(parent.pending_subagent_return_dispatch()?.is_none());
    Ok(())
}

/// Unknown execution and a replaced parent turn cannot redirect an owned completion.
/// 未知执行和被替代父回合不能重定向所属完成。
/// Returns domain errors; rejected attempts must preserve the whole document.
/// 返回领域错误；被拒尝试必须保留整个文档。
#[test]
fn owned_return_rejects_wrong_execution_and_parent_turn() -> Result<(), DomainError> {
    let (mut parent, _, execution, input) = owned_return_fixture()?;
    let before = parent.clone();
    assert!(
        parent
            .complete_child_task_with_return(
                CollaborationExecutionId::try_new("another-execution")?,
                input.clone(),
                T0 + 30
            )
            .is_err()
    );
    assert_eq!(parent, before);
    parent.close_turn(TurnOutcome::Stopped, 1, T0 + 4)?;
    parent.submit_root_input_fixture("another task", vec![], T0 + 5)?;
    let before = parent.clone();
    assert!(
        parent
            .complete_child_task_with_return(execution, input, T0 + 30)
            .is_err()
    );
    assert_eq!(parent, before);
    Ok(())
}

/// A valid old result cannot settle another execution or generation of the same physical child.
/// 合法旧结果不能结算同一物理子会话的其他执行或代次。
/// Returns domain errors; both rejection cases preserve the full parent and its completion duty.
/// 返回领域错误；两种拒绝情形都保留完整父文档及其完成义务。
#[test]
fn owned_return_rejects_reused_child_execution_and_generation() -> Result<(), DomainError> {
    // The input is produced by the real durable source builder, not assembled by this test.
    // 输入由真实可靠来源构造器产生，不由本测试拼装。
    let (original, _, execution, input) = owned_return_fixture()?;
    // Capture the original physical participant while creating distinct new reservation owners.
    // 捕获原物理参与者，同时创建不同的新预留所有者。
    let original_task = original.collaboration_state().child_tasks[&execution].clone();
    for replaced_generation in [false, true] {
        // Both new parents contain a real active reservation for the same child session and task.
        // 两个新父文档都包含针对同一子会话和任务的真实活动预留。
        let mut parent = new_document();
        let turn = parent.submit_root_input_fixture("delegate again", vec![], T0)?;
        let mut participant = original_task.child.clone();
        let claimed_execution = if replaced_generation {
            participant.segment_generation += 1;
            execution.clone()
        } else {
            CollaborationExecutionId::try_new("a-new-physical-execution")?
        };
        parent.reserve_child_task(ReserveChildTaskInput {
            operation_id: CollaborationOperationId::try_new("reuse-reserve")?,
            source_tool_name: String::from("spawn_agent"),
            execution_id: claimed_execution.clone(),
            task_id: original_task.task_id.clone(),
            parent_turn_id: turn,
            child: participant,
            reserved_at_ms: T0 + 1,
        })?;
        parent.activate_child_task(ActivateChildTaskInput {
            operation_id: CollaborationOperationId::try_new("reuse-active")?,
            execution_id: claimed_execution.clone(),
            task_id: original_task.task_id.clone(),
            active_at_ms: T0 + 2,
        })?;
        // An existing matching physical child is insufficient authority for this old proof.
        // 存在匹配物理子会话不足以授权使用此旧凭据。
        let before = parent.clone();
        assert!(matches!(
            parent.complete_child_task_with_return(claimed_execution, input.clone(), T0 + 30),
            Err(DomainError::CollaborationStateViolation {
                field: "collaboration.child_task.return_binding"
            })
        ));
        assert_eq!(parent, before);
        assert_eq!(
            parent
                .completion_obligations(turn)
                .open_child_task_ids
                .len(),
            1
        );
    }
    Ok(())
}

/// Recovery follows the original root action even after a newer child task starts.
/// 即使更新的子任务已经开始，恢复仍跟随原根动作。
/// Returns domain errors; assertions distinguish original completion, unfinished work and missing identity.
/// 返回领域错误；断言区分原完成、未结束工作及缺失身份。
#[test]
fn owned_return_recovery_never_selects_the_latest_child_turn() -> Result<(), DomainError> {
    // Build a completed source through the actual durable business fixture.
    // 通过实际可靠业务夹具构造已完成来源。
    let (mut child, turn, text) = durable_child_return_fixture()?;
    let task = SubagentTaskId::try_new("owned-return-task")?;
    let input = child.build_subagent_return_input(SubagentReturnBuildRequest {
        final_turn_id: turn,
        child_task_id: task.clone(),
        source_assistant_text_seq: text,
    })?;
    let execution = CollaborationExecutionId::try_new(input.child_root_action_id.as_str())?;
    // A real later root input must not replace the historical result's execution owner.
    // 真实后续根输入不能替换历史结果的执行所有者。
    child.submit_root_input(
        crate::v1::document::ClientInputSubmission::new(
            crate::v1::ids::ClientActionId::try_new("later-child-run")?,
            "new task",
            vec![],
        ),
        T0 + 100,
    )?;
    advance_fixture_durable(&mut child)?;
    let recovered = child
        .recover_completed_child_return_request(&execution, task.clone())?
        .unwrap();
    assert_eq!(recovered.final_turn_id, turn);
    assert_eq!(recovered.source_assistant_text_seq, text);
    assert!(
        child
            .recover_completed_child_return_request(
                &CollaborationExecutionId::try_new("later-child-run")?,
                task.clone()
            )?
            .is_none()
    );
    assert!(
        child
            .recover_completed_child_return_request(
                &CollaborationExecutionId::try_new("absent-run")?,
                task
            )
            .is_err()
    );
    Ok(())
}

/// Reused source sequence numbers in another generation remain distinct through durable replay.
/// 另一代次复用的来源序号在可靠重放中仍保持不同。
/// Returns domain errors; checks cover overlap rejection scope, coverage frontiers and hydration.
/// 返回领域错误；检查覆盖重叠拒绝范围、覆盖前沿及水合。
#[test]
fn owned_return_generation_partitions_sequences_and_frontiers() -> Result<(), DomainError> {
    // Internal opaque inputs isolate the parent identity contract from storage-generation construction.
    // 内部不透明输入将父身份契约与存储代次构造隔离。
    let (mut parent, _, _, first) = owned_return_fixture()?;
    let mut second = first.clone();
    second.child_segment_generation += 1;
    let first_receipt = parent
        .append_subagent_return(first.clone(), T0 + 30)?
        .into_value();
    let second_receipt = parent
        .append_subagent_return(second.clone(), T0 + 31)?
        .into_value();
    assert_ne!(first_receipt.return_seq, second_receipt.return_seq);
    assert!(!parent.append_subagent_return(second, T0 + 32)?.changed());
    assert_eq!(
        parent.subagent_return_frontier_before(
            &first.child_session_id,
            first.child_segment_generation,
            Seq::try_new(first_receipt.child_turn_stats_seq.value() + 1)?
        ),
        Some(first_receipt.child_turn_stats_seq)
    );
    assert!(
        parent
            .subagent_return_frontier_before(
                &first.child_session_id,
                3,
                Seq::try_new(first_receipt.child_turn_stats_seq.value() + 1)?
            )
            .is_none()
    );
    advance_fixture_durable(&mut parent)?;
    SessionDocument::from_parts(
        parent.metadata,
        parent.runtime_lock,
        parent.compactions,
        parent.segment_catalog,
        parent.events.into_vec(),
    )?;
    Ok(())
}
