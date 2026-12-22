//! Exercise a collaboration return across a committed summary and a cold session load.
//! 使用已提交的压缩摘要和冷加载验证协作回流。

use super::*;
use vulcan_session_core::v1::{
    collaboration::*,
    document::ToolCompletion,
    event::{ToolCallStatus, ToolPayload},
    ids::RequestStreamId,
};

/// Accept and project one delivery, retaining either the open business turn or a new idle turn.
/// 接收并投影一次投递，绑定已有业务回合或新建的空闲回合。
fn start_return(
    fixture: &Fixture,
    in_parent: bool,
) -> (
    CollaborationQuestionExecutionRecord,
    CollaborationQuestionRecord,
) {
    let handle = &fixture.handle;
    let id = handle.session_id().to_string();
    let project = handle.storage_locator().unwrap().project_id().to_owned();
    let now = crate::current_v1_unix_millis().unwrap();
    handle
        .mutate_durable(
            SessionMutationAdmission::ExistingTurn,
            SessionFlushReason::MetadataChanged,
            |doc| {
                doc.close_turn(TurnOutcome::Completed, 0, now)?;
                Ok(())
            },
        )
        .unwrap();
    if in_parent {
        handle
            .submit_root_input(
                ClientInputSubmission::new(
                    ClientActionId::try_new("parent").unwrap(),
                    "current task",
                    vec![],
                ),
                now,
            )
            .unwrap();
    }
    handle
        .mutate_durable(
            SessionMutationAdmission::ControlPlane,
            SessionFlushReason::MetadataChanged,
            |doc| {
                doc.apply_atomic_transition(|doc| {
                    let (purpose, state, turn) = if in_parent {
                        (
                            CollaborationExecutionPurpose::InTurnQuestion,
                            CollaborationRunControl::Running,
                            Some(doc.active_turn().unwrap().turn_id),
                        )
                    } else {
                        (
                            CollaborationExecutionPurpose::NaturallyIdleQuestion,
                            CollaborationRunControl::NaturallyIdle,
                            None,
                        )
                    };
                    if doc.collaboration_run_control() != state {
                        doc.set_collaboration_run_control(SetRunControlInput {
                            operation_id: CollaborationOperationId::try_new("control")?,
                            state,
                            changed_at_ms: now,
                        })?;
                    }
                    let q = CollaborationQuestionRecord {
                        operation_id: CollaborationOperationId::try_new("question")?,
                        question_id: CollaborationQuestionId::try_new("question")?,
                        delivery_id: CollaborationDeliveryId::try_new("return")?,
                        source: CollaborationParticipant::new(
                            "source", "source", &project, 1, None, None,
                        )?,
                        target: CollaborationParticipant::new(
                            &id,
                            &id,
                            &project,
                            doc.segment_generation(),
                            turn,
                            None,
                        )?,
                        body: "review the returned work".into(),
                        execution_purpose: purpose,
                        state: CollaborationQuestionState::Pending,
                        answer: None,
                        cancellation: None,
                        created_at_ms: now,
                    };
                    doc.accept_delivery(AcceptDeliveryInput {
                        operation_id: CollaborationOperationId::try_new("accept")?,
                        question_id: q.question_id.clone(),
                        delivery_id: q.delivery_id.clone(),
                        source: q.source.clone(),
                        target: q.target.clone(),
                        bound_turn_id: turn,
                        execution_purpose: purpose,
                        accepted_at_ms: now,
                    })?;
                    Ok((
                        doc.prepare_question_execution_before_api(q.clone(), now)?
                            .into_value()
                            .execution,
                        q,
                    ))
                })
            },
        )
        .unwrap()
        .value
}

/// A finished tool remains a result after a summary, not a new call to execute.
/// 压缩后的已完成工具保留为结果，不生成新的待执行调用。
#[test]
fn question_return_compacts_after_tool_and_resumes_original_execution_once() {
    for in_parent in [false, true] {
        let mut fixture = Fixture::new();
        fixture.complete(
            fixture.start(ApiPurposeKind::MainGeneration),
            ApiCallStatus::Completed,
            UsageSnapshot {
                input_tokens: Some(100),
                ..Default::default()
            },
        );
        let (owner, delivery) = start_return(&fixture, in_parent);
        let api = fixture.start(ApiPurposeKind::QuestionExecution);
        let now = crate::current_v1_unix_millis().unwrap();
        let tool = fixture
            .handle
            .mutate_durable(
                SessionMutationAdmission::ExistingTurn,
                SessionFlushReason::ToolBoundary,
                |doc| {
                    doc.apply_atomic_transition(|doc| {
                        let tool = doc.prepare_tool(
                            api,
                            RequestStreamId::try_new("once")?,
                            "file_edit",
                            ToolPayload::empty(),
                            None,
                            now,
                        )?;
                        doc.start_prepared_tool(api, tool, now)?;
                        Ok(tool)
                    })
                },
            )
            .unwrap()
            .value;
        fixture
            .handle
            .finish_tool(
                api,
                tool,
                ToolCompletion {
                    output: Some(
                        ToolPayload::try_new(serde_json::json!({"model_output":"done"})).unwrap(),
                    ),
                    changeset: None,
                    status: ToolCallStatus::Completed,
                    finished_at_ms: now,
                    external_refs: vec![],
                    generated_resources: vec![],
                },
            )
            .unwrap();
        fixture.complete(api, ApiCallStatus::Completed, over_line_usage());
        assert!(fixture.observed().unwrap().should_compact());
        let plan = crate::context_compaction::capture_webui_context_compaction_plan(
            &fixture.state,
            fixture.handle.session_id(),
            ContextCompactionPolicy::default(),
            "no history",
            false,
            None,
        )
        .unwrap();
        let summary = fixture.start(ApiPurposeKind::Compaction);
        let seq = fixture
            .handle
            .mutate_durable(
                SessionMutationAdmission::ExistingTurn,
                SessionFlushReason::DisplayBoundary,
                |doc| {
                    doc.append_assistant_text(
                        summary,
                        "summary",
                        AssistantSemanticStatus::Completed,
                        crate::current_v1_unix_millis().unwrap(),
                    )
                },
            )
            .unwrap()
            .value
            .into_value();
        fixture.complete(summary, ApiCallStatus::Completed, over_line_usage());
        fixture
            .handle
            .record_compaction(
                CompactionCommitInput::new(
                    summary,
                    seq,
                    plan.retained_from_seq,
                    "summary",
                    LockedBaselineProjection::empty(),
                ),
                crate::current_v1_unix_millis().unwrap(),
            )
            .unwrap();
        fixture.reload();
        assert!(fixture.observed().is_none());
        let snapshot = fixture
            .handle
            .capture_controller_projection_snapshot()
            .unwrap();
        assert_eq!(snapshot.retained_from_seq, plan.retained_from_seq);
        assert_eq!(snapshot.sourced_items.iter().filter(|item| matches!(
            &item.item, ProjectedItem::ToolResult { tool_call_id, status: ToolCallStatus::Completed, .. }
                if *tool_call_id == tool
        )).count(), 1);
        // A repeated delivery after reconnect must reuse the projected input and execution.
        // 重连后重投必须复用同一输入与执行记录。
        fixture
            .handle
            .mutate_durable_if_changed(
                SessionMutationAdmission::ExistingTurn,
                SessionFlushReason::MetadataChanged,
                |doc| {
                    let replay = doc.prepare_question_execution_before_api(
                        delivery,
                        crate::current_v1_unix_millis().unwrap(),
                    )?;
                    assert!(matches!(
                        replay,
                        vulcan_session_core::v1::document::IdempotentMutation::Idempotent(_)
                    ));
                    assert_eq!(replay.into_value().execution, owner);
                    Ok(crate::session_runtime_registry_v1::SessionMutationChange::Unchanged(()))
                },
            )
            .unwrap();
        let resumed = fixture.start(ApiPurposeKind::QuestionExecution);
        fixture.complete(resumed, ApiCallStatus::Completed, over_line_usage());
        assert!(fixture.observed().unwrap().should_compact());
        fixture
            .handle
            .mutate_durable(
                SessionMutationAdmission::ExistingTurn,
                SessionFlushReason::MetadataChanged,
                |doc| {
                    assert_eq!(
                        doc.collaboration_state().question_executions[&owner.execution_id],
                        owner
                    );
                    assert_eq!(
                        doc.active_turn().unwrap().turn_id,
                        owner.execution_turn_id.or(owner.parent_turn_id).unwrap()
                    );
                    assert_eq!(
                        doc.events()
                            .iter()
                            .filter(|event| matches!(&event.event, EventBody::ToolCall(_)))
                            .count(),
                        1
                    );
                    doc.complete_question_execution(CompleteQuestionExecutionInput {
                        operation_id: CollaborationOperationId::try_new("complete")?,
                        execution_id: owner.execution_id.clone(),
                        outcome: CollaborationQuestionExecutionOutcome::Unanswered,
                        completed_at_ms: crate::current_v1_unix_millis().unwrap(),
                    })?;
                    assert_eq!(doc.active_turn().unwrap().closed, !in_parent);
                    Ok(())
                },
            )
            .unwrap();
    }
}
