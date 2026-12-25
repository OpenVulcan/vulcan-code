//! Parent replay authority and atomic replacement across late child delivery.
//! 父回合重放权限与迟到子任务报告的原子接替。
use super::*;

#[test]
fn unbound_followup_after_success_survives_reload_without_restarting_the_completed_api()
-> Result<(), DomainError> {
    for cause in [
        "insert",
        "return",
        "return_during_api",
        "compaction",
        "no_work",
        "wrong_failure",
        "already_dispatched",
    ] {
        let (mut doc, turn, execution, child) = owned_return_fixture()?;
        let start = |doc: &mut SessionDocument, purpose, now| {
            doc.start_api(purpose, ApiRequestSnapshot::new("openai", "gpt-5"), now)
        };
        let api = start(&mut doc, ApiPurposeKind::MainGeneration, T0 + 3)?;
        let tool = doc.start_tool(
            api,
            "shell_command",
            ToolPayload::try_new(serde_json::json!({"command":"write-once"}))?,
            None,
            T0 + 4,
        )?;
        doc.finish_tool(
            api,
            tool,
            tool_completion(
                Some(ToolPayload::try_new(serde_json::json!({"exit":0}))?),
                ToolCallStatus::Completed,
                T0 + 5,
            ),
        )?;
        let mut child = Some(child);
        if cause == "return_during_api" {
            doc.complete_child_task_with_return(execution.clone(), child.take().unwrap(), T0 + 5)?;
        }
        complete_ok(&mut doc, api, None, T0 + 6)?;
        match cause {
            "return" => {
                doc.complete_child_task_with_return(
                    execution.clone(),
                    child.take().unwrap(),
                    T0 + 7,
                )?;
            }
            "compaction" => {
                let compact = start(&mut doc, ApiPurposeKind::Compaction, T0 + 7)?;
                complete_ok(&mut doc, compact, None, T0 + 8)?;
            }
            "no_work" | "return_during_api" => {}
            _ => {
                doc.add_pending_in_turn_input(
                    ClientInputSubmission::new(
                        ClientActionId::try_new("insert")?,
                        "next direction",
                        vec![],
                    ),
                    T0 + 7,
                )?;
                doc.promote_pending_in_turn_inputs_after_api(T0 + 8)?;
                if cause == "already_dispatched" {
                    let next = start(&mut doc, ApiPurposeKind::MainGeneration, T0 + 9)?;
                    complete_ok(&mut doc, next, None, T0 + 10)?;
                }
            }
        }
        let reason = if cause == "wrong_failure" {
            "stream_failed_after_v1_api_terminal"
        } else {
            "stream_finished_without_v1_api_terminal"
        };
        doc.settle_business_execution_failure(reason, Some("preparation failed"), T0 + 11)?;
        if let Some(child) = child {
            doc.complete_child_task_with_return(execution, child, T0 + 12)?;
        }
        advance_fixture_durable(&mut doc)?;
        let mut cold = SessionDocument::from_parts(
            doc.metadata.clone(),
            doc.runtime_lock.clone(),
            doc.compactions.clone(),
            doc.segment_catalog().to_vec(),
            doc.events().to_vec(),
        )?;
        cold.project_persisted_interruptions()?;
        let eligible = matches!(
            cause,
            "insert" | "return" | "return_during_api" | "compaction"
        );
        assert_eq!(cold.open_turn_awaits_continue(), eligible, "{cause}");
        let request = ContinuationRequest::new(ClientActionId::try_new("resume")?, "", vec![]);
        let outcome = cold.continue_open_turn(request.clone(), T0 + 13);
        if !eligible {
            assert!(matches!(
                outcome,
                Err(DomainError::ContinuationNotEligible { .. })
            ));
            continue;
        }
        assert_eq!(outcome?.into_value().turn_id, turn);
        assert!(!cold.continue_open_turn(request, T0 + 14)?.changed());
        assert!(!cold.open_turn_awaits_continue());
        let next = start(&mut cold, ApiPurposeKind::Continue, T0 + 15)?;
        assert_ne!(api, next);
        assert!(cold.pending_subagent_return_dispatch()?.is_none());
        complete_ok(&mut cold, next, None, T0 + 16)?;
        assert!(!cold.open_turn_awaits_continue());
        assert_eq!(
            cold.events()
                .iter()
                .filter(|entry| matches!(&entry.event, EventBody::ToolCall(_)))
                .count(),
            1
        );
        assert_eq!(
            cold.events()
                .iter()
                .filter(|entry| matches!(&entry.event, EventBody::SubagentReturn(_)))
                .count(),
            1
        );
    }
    Ok(())
}

#[test]
fn parent_clock_recovery_requires_saved_results_and_keeps_late_child_return()
-> Result<(), DomainError> {
    for saved in [false, true] {
        let (mut doc, turn, execution, input) = owned_return_fixture()?;
        let api = doc.start_api(
            ApiPurposeKind::MainGeneration,
            ApiRequestSnapshot::new("openai", "gpt-5"),
            T0 + 3,
        )?;
        let tool = doc.start_tool(
            api,
            "shell_command",
            ToolPayload::try_new(serde_json::json!({}))?,
            None,
            T0 + 4,
        )?;
        if saved {
            doc.finish_tool(
                api,
                tool,
                tool_completion(
                    Some(ToolPayload::try_new(serde_json::json!({"exit": 0}))?),
                    ToolCallStatus::Completed,
                    T0 + 5,
                ),
            )?;
        }
        doc.settle_business_execution_failure(
            "stream_finished_without_v1_api_terminal",
            Some("Tool recovery durability barrier was rejected before execution could advance: V1 session domain failure: invalid physical API terminal fact field timing.completed_at_ms"),
            T0 + 6,
        )?;
        doc.complete_child_task_with_return(execution, input, T0 + 7)?;
        doc.rebuild_derived_state()?;
        assert_eq!(doc.closed_tool_clock_failure(), None);
        assert_eq!(doc.open_turn_awaits_continue(), saved);
        assert!(doc.pending_subagent_return_dispatch()?.is_some());
        let request =
            ContinuationRequest::new(ClientActionId::try_new("resume-parent-clock")?, "", vec![]);
        let result = doc.continue_open_turn(request.clone(), T0 + 8);
        if saved {
            let receipt = result?.into_value();
            assert_eq!(receipt.turn_id, turn);
            assert_eq!(
                doc.continue_open_turn(request, T0 + 9)?,
                IdempotentMutation::Idempotent(receipt)
            );
            assert!(doc.pending_subagent_return_dispatch()?.is_some());
            doc.rebuild_derived_state()?;
            let saved = doc.recovery_tools(turn);
            assert_eq!(saved.len(), 1);
            assert_eq!(saved.first().unwrap().tool_call_id, tool);
        } else {
            assert!(matches!(
                result,
                Err(DomainError::ContinuationNotEligible { .. })
            ));
        }
    }
    Ok(())
}

#[test]
fn repeated_stops_preserve_policy_after_live_or_cold_failure() -> Result<(), DomainError> {
    for policy in [
        ContinuationEligibility::Allowed,
        ContinuationEligibility::Forbidden,
    ] {
        for cold in [false, true] {
            let (mut doc, turn, execution, input) = owned_return_fixture()?;
            let request = ApiRequestSnapshot::new("openai", "gpt-5");
            let api = doc.start_api(ApiPurposeKind::MainGeneration, request.clone(), T0 + 3)?;
            doc.complete_api_group(
                api,
                ApiCompletion {
                    request,
                    usage: UsageSnapshot::default(),
                    status: ApiCallStatus::Failed,
                    end_reason: Some(ApiEndReason::ProviderError),
                    error: Some(terminal_error(ApiEndReason::ProviderError)),
                    continuation_eligibility: policy,
                    timing: ApiTimings::default(),
                    provider_source: None,
                    completed_at_ms: T0 + 4,
                },
            )?;
            if cold {
                doc.rebuild_derived_state()?;
                assert!(doc.project_persisted_interruptions()? > 0);
            } else {
                doc.settle_business_execution_failure(
                    SessionDocument::PARENT_PROVIDER_FAILURE,
                    None,
                    T0 + 5,
                )?;
            }
            doc.complete_child_task_with_return(execution, input, T0 + 6)?;
            for state in [
                CollaborationRunControl::MainOnly,
                CollaborationRunControl::MainAndSubagents,
            ] {
                doc.set_collaboration_run_control(SetRunControlInput {
                    operation_id: CollaborationOperationId::try_new(format!("stop-{state:?}"))?,
                    state,
                    changed_at_ms: T0 + 7,
                })?;
                doc.rebuild_derived_state()?;
                assert_eq!(doc.project_persisted_interruptions()?, 0);
                assert_eq!(doc.paused_parent_turn(), Some(turn));
                assert_eq!(
                    doc.open_turn_awaits_continue(),
                    policy == ContinuationEligibility::Allowed
                );
                let mut attempt = doc.clone();
                let result = attempt.continue_open_turn(
                    ContinuationRequest::new(ClientActionId::try_new("retry")?, "", vec![]),
                    T0 + 8,
                );
                if policy == ContinuationEligibility::Forbidden {
                    assert!(matches!(
                        result,
                        Err(DomainError::ContinuationNotEligible { .. })
                    ));
                    assert_eq!(attempt, doc);
                } else {
                    assert_eq!(result?.into_value().turn_id, turn);
                    assert_eq!(attempt.paused_parent_turn(), None);
                    assert!(!attempt.stopped_parent_awaits_continue());
                    attempt.set_collaboration_run_control(SetRunControlInput {
                        operation_id: CollaborationOperationId::try_new("stop-before-bind")?,
                        state,
                        changed_at_ms: T0 + 9,
                    })?;
                    assert!(attempt.stopped_parent_awaits_continue());
                }
            }
        }
    }
    Ok(())
}

#[test]
fn replacement_publishes_the_original_non_success_once_or_rolls_back() -> Result<(), DomainError> {
    use CollaborationChildTaskTerminalOutcome::{Failed, Stopped};
    for outcome in [Failed, Stopped] {
        let (mut parent, turn, execution, _) = owned_return_fixture()?;
        parent.start_api(
            ApiPurposeKind::MainGeneration,
            ApiRequestSnapshot::new("openai", "gpt-5"),
            T0 + 3,
        )?;
        parent.settle_business_execution_failure("host_error", None, T0 + 4)?;
        assert!(!parent.open_turn_awaits_continue());
        let action = ClientActionId::try_new("queued")?;
        parent.enqueue_input(
            ClientInputSubmission::new(action.clone(), "queued instruction", vec![]),
            T0 + 4,
        )?;
        let identity = parent.queued_input_identity_for_action(&action)?.unwrap();
        let before = parent.clone();
        assert!(
            parent
                .schedule_queued_input_after_parent_failure(turn, identity.clone(), T0 + 5)
                .is_err()
        );
        assert_eq!(parent, before);
        let mut child = SessionDocument::new("child-session", "project-1", "child", T0);
        let child_turn = child
            .submit_root_input(
                ClientInputSubmission::new(
                    ClientActionId::try_new(execution.as_str())?,
                    "work",
                    vec![],
                ),
                T0,
            )?
            .into_value();
        if outcome == Failed {
            child.fail_execution_boundary_and_close_turn("child_failed", None, T0 + 5)?;
        } else {
            child.close_turn(TurnOutcome::Stopped, 5, T0 + 5)?;
        }
        advance_fixture_durable(&mut child)?;
        let result =
            child.build_child_task_non_success_input(execution.clone(), child_turn, outcome)?;
        parent.record_child_task_non_success(result, T0 + 6)?;
        advance_fixture_durable(&mut parent)?;
        parent.rebuild_derived_state()?;
        let mut stale = identity.clone();
        stale.client_action_id = ClientActionId::try_new("stale")?;
        let before = parent.clone();
        assert!(
            parent
                .schedule_queued_input_after_parent_failure(turn, stale, T0 + 7)
                .is_err()
        );
        assert_eq!(parent, before);
        for from_queue in [true, false] {
            let mut doc = parent.clone();
            let next = if from_queue {
                doc.schedule_queued_input_after_parent_failure(turn, identity.clone(), T0 + 7)?
            } else {
                let input = ClientInputSubmission::new(
                    ClientActionId::try_new("fresh")?,
                    "please finish",
                    vec![],
                );
                let next = doc
                    .submit_root_input_after_execution_ended(input.clone(), T0 + 7)?
                    .into_value();
                assert!(
                    !doc.submit_root_input_after_execution_ended(input, T0 + 8)?
                        .changed()
                );
                next
            };
            assert_ne!(turn, next);
            advance_fixture_durable(&mut doc)?;
            doc.rebuild_derived_state()?;
            assert_eq!(doc.paused_parent_turn(), None);
            assert_eq!(
                doc.metadata
                    .input_state
                    .queued_inputs
                    .iter()
                    .any(|item| item.client_action_id == action),
                !from_queue
            );
            let projected = doc.collaboration_state().child_tasks[&execution]
                .non_success_projection
                .as_ref()
                .unwrap();
            assert_eq!(projected.parent_turn_id, turn);
            assert!(!projected.inputs.is_empty());
            for item in &projected.inputs {
                assert!(item.input_seq < doc.active_turn().unwrap().start_seq);
                assert_eq!(doc.events().iter().filter(|event|event.turn_id==Some(turn) && matches!(&event.event,EventBody::UserInput(input) if input.input_id==item.input_id)).count(),1);
            }
            assert!(
                !doc.project_child_task_non_success_before_api(execution.clone(), T0 + 9)?
                    .changed()
            );
            assert!(
                doc.schedule_queued_input_after_parent_failure(turn, identity.clone(), T0 + 9)
                    .is_err()
            );
        }
    }
    Ok(())
}
