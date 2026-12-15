//! Reproducible permutations of real parent mutations, including persistence and rejected deliveries.
//! 可重放的真实父会话变更排列，覆盖持久化和被拒绝的投递。
use super::*;

#[derive(Clone, Copy, Debug)]
enum Step {
    Publish,
    Retry,
    StopMain,
    StopTree,
    FailParent,
    CloseParent,
    Reload,
    Stale,
    WrongGeneration,
    Rollback,
    Continue,
    Insert,
}

type Fixture = (
    SessionDocument,
    TurnId,
    CollaborationExecutionId,
    SubagentReturnInput,
);

fn drive(fixture: &Fixture, steps: &[Step]) -> Result<(), String> {
    let (mut doc, turn, execution, input) = fixture.clone();
    let mut published = false;
    let mut closed = false;
    let mut pending = false;
    let mut admitted = false;
    let mut resumed = false;
    let mut control = doc.collaboration_run_control();
    for (index, &step) in steps.iter().enumerate() {
        let now = T0 + 100 + index as i64;
        let rev = doc.memory_revision();
        let check = (|| -> Result<(), DomainError> {
            match step {
                Step::Publish | Step::Retry => {
                    let result =
                        doc.complete_child_task_with_return(execution.clone(), input.clone(), now);
                    if !closed || published {
                        assert_eq!(result?.changed(), !published);
                        published = true;
                    } else {
                        assert!(result.is_err());
                        assert_eq!(doc.memory_revision(), rev);
                    }
                }
                Step::Stale | Step::WrongGeneration => {
                    let mut foreign = input.clone();
                    if matches!(step, Step::Stale) {
                        foreign.child_root_action_id = ClientActionId::try_new("stale")?;
                    } else {
                        foreign.child_segment_generation += 1;
                    }
                    assert!(
                        doc.complete_child_task_with_return(execution.clone(), foreign, now)
                            .is_err()
                    );
                    assert_eq!(doc.memory_revision(), rev);
                }
                Step::Rollback => {
                    let before = doc.clone();
                    let failed: Result<(), DomainError> = doc.apply_atomic_transition(|draft| {
                        draft.complete_child_task_with_return(
                            execution.clone(),
                            input.clone(),
                            now,
                        )?;
                        Err(DomainError::NoActiveTurn)
                    });
                    assert!(failed.is_err());
                    assert_eq!(before, doc);
                }
                Step::StopMain | Step::StopTree => {
                    control = if matches!(step, Step::StopTree) {
                        CollaborationRunControl::MainAndSubagents
                    } else {
                        CollaborationRunControl::MainOnly
                    };
                    doc.set_collaboration_run_control(SetRunControlInput {
                        operation_id: CollaborationOperationId::try_new(format!("stop-{index}"))?,
                        state: control,
                        changed_at_ms: now,
                    })?;
                }
                Step::FailParent => {
                    doc.settle_business_execution_failure("fixture", None, now)?;
                    if control == CollaborationRunControl::MainAndSubagents {
                        closed = true;
                    } else {
                        control = CollaborationRunControl::MainOnly;
                        assert_eq!(doc.paused_parent_turn(), Some(turn));
                    }
                }
                Step::CloseParent => {
                    doc.fail_execution_boundary_and_close_turn("fixture", None, now)?;
                    closed = true;
                    if control == CollaborationRunControl::Running {
                        control = CollaborationRunControl::NaturallyIdle;
                    }
                }
                Step::Reload => {
                    advance_fixture_durable(&mut doc)?;
                    doc = SessionDocument::from_parts(
                        doc.metadata.clone(),
                        doc.runtime_lock.clone(),
                        doc.compactions.clone(),
                        doc.segment_catalog().to_vec(),
                        doc.events().to_vec(),
                    )?;
                    doc.project_persisted_interruptions()?;
                    if resumed
                        && !closed
                        && matches!(
                            control,
                            CollaborationRunControl::Running
                                | CollaborationRunControl::NaturallyIdle
                        )
                    {
                        control = CollaborationRunControl::MainOnly;
                    }
                    assert_eq!(doc.project_persisted_interruptions()?, 0);
                }
                Step::Continue if !closed => {
                    let action =
                        ContinuationRequest::new(ClientActionId::try_new("resume")?, "", vec![]);
                    doc.continue_open_turn(action.clone(), now)?;
                    assert!(!doc.continue_open_turn(action, now)?.changed());
                    admitted = pending;
                    resumed = true;
                    if matches!(
                        control,
                        CollaborationRunControl::MainOnly
                            | CollaborationRunControl::MainAndSubagents
                    ) {
                        control = CollaborationRunControl::Running;
                    }
                }
                Step::Insert if !closed => {
                    doc.add_pending_in_turn_input(
                        ClientInputSubmission::new(
                            ClientActionId::try_new("insert")?,
                            "instruction",
                            vec![],
                        ),
                        now,
                    )?;
                    pending = true;
                }
                _ => {}
            }
            Ok(())
        })();
        check.map_err(|error| format!("{step:?} {error:?}"))?;
        let task = &doc.collaboration_state().child_tasks[&execution];
        let expected = if published {
            Some(CollaborationChildTaskTerminalOutcome::Completed)
        } else if closed {
            Some(CollaborationChildTaskTerminalOutcome::Stopped)
        } else {
            None
        };
        assert_eq!(task.terminal_outcome, expected);
        assert_eq!(doc.collaboration_run_control(), control);
        assert_eq!(
            doc.open_turn_awaits_continue(),
            !closed
                && (!resumed
                    || matches!(
                        control,
                        CollaborationRunControl::MainOnly
                            | CollaborationRunControl::MainAndSubagents
                    ))
        );
        assert_eq!(
            doc.completion_obligations(turn)
                .open_child_task_ids
                .is_empty(),
            published || closed
        );
        assert_eq!(
            doc.events()
                .iter()
                .filter(|e| matches!(e.event, EventBody::SubagentReturn(_)))
                .count(),
            usize::from(published)
        );
        let inserts=doc.events().iter().filter(|e|matches!(&e.event,EventBody::UserInput(u) if u.client_action_id.as_str()=="insert")).count();
        assert!(inserts <= 1 && (!admitted || inserts == 1));
        if control != CollaborationRunControl::Running || closed {
            assert!(doc.pending_collaboration_continuation().is_none());
        }
    }
    Ok(())
}

fn schedules(count: u64) -> Result<(), DomainError> {
    let mut fixture = owned_return_fixture()?;
    let api = fixture.0.start_api(
        ApiPurposeKind::MainGeneration,
        ApiRequestSnapshot::new("openai", "gpt-5"),
        T0 + 4,
    )?;
    complete_user_interrupted(&mut fixture.0, api, T0 + 5)?;
    let seed = std::env::var("VULCAN_TEST_RETURN_SEED")
        .map(|s| s.parse::<u64>().expect("numeric seed"))
        .unwrap_or(0x45f1);
    for offset in 0..count {
        use Step::*;
        let mut steps = vec![
            Publish,
            Retry,
            StopMain,
            StopTree,
            if offset % 4 == 0 {
                CloseParent
            } else {
                FailParent
            },
            Reload,
            Stale,
            WrongGeneration,
            Rollback,
            Continue,
            Insert,
        ];
        // A coprime stride permutes factorial ranks without repeating a schedule.
        // 互质步长打乱阶乘序号，避免重复调度。
        let mut rank = seed.wrapping_add(offset * 1_000_003);
        for i in (1..steps.len()).rev() {
            steps.swap(i, (rank % (i + 1) as u64) as usize);
            rank /= (i + 1) as u64;
        }
        let fails = |trace: &[Step]| {
            !matches!(
                std::panic::catch_unwind(|| drive(&fixture, trace)),
                Ok(Ok(()))
            )
        };
        if fails(&steps) {
            let original = steps.clone();
            loop {
                let mut shrunk = false;
                for index in 0..steps.len() {
                    let mut candidate = steps.clone();
                    candidate.remove(index);
                    if fails(&candidate) {
                        steps = candidate;
                        shrunk = true;
                        break;
                    }
                }
                if !shrunk {
                    break;
                }
            }
            eprintln!("seed={seed} offset={offset} original={original:?} minimal={steps:?}");
            panic!("schedule violation: {:?}", drive(&fixture, &steps));
        }
    }
    Ok(())
}

#[test]
fn return_schedule_smoke() -> Result<(), DomainError> {
    schedules(128)
}

#[test]
#[ignore = "extended deterministic schedule sweep"]
fn return_schedule_sweep() -> Result<(), DomainError> {
    schedules(100_000)
}
