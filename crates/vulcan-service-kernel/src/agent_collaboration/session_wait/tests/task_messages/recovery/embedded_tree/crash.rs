//! Exercise real process loss at publication boundaries without unwinding the worker.
//! 在发布边界直接退出工作进程，验证未执行析构时的冷恢复。

use super::*;
use vulcan_session_core::v1::collaboration::{
    ActivateChildTaskInput, CollaborationChildTaskTerminalOutcome as Outcome, SetRunControlInput,
};
use vulcan_session_core::v1::ids::SubagentTaskId;
use vulcan_workspace_store::workspace_store::{
    SessionV1StorageLocator, locate_embedded_task_session_v1,
};

const LABEL: &str = "exit-probe";
const EXIT: i32 = 77;

#[tokio::test]
#[ignore = "worker launched only by child_publication_survives_process_exit"]
async fn isolated_child_exit_worker() {
    let Ok(stage) = std::env::var("VSK_EXIT_STAGE") else {
        return;
    };
    let id = |name| Uuid::parse_str(&std::env::var(name).unwrap()).unwrap();
    let data_root = std::env::temp_dir().join(format!("vsk-{}", id("VSK_EXIT_ROOT")));
    let pid = id("VSK_EXIT_PARENT");
    let cid = id("VSK_EXIT_CHILD");
    let pl = SessionV1StorageLocator::for_test_fixture(&data_root, &pid.to_string(), 1).unwrap();
    let cl = locate_embedded_task_session_v1(&pl, &cid.to_string()).unwrap();
    let parent = SessionHandle::new(
        pid,
        pl.clone(),
        load_session_v1_for_runtime(&pl).unwrap().document,
    );
    let child = SessionHandle::new(
        cid,
        cl.clone(),
        load_session_v1_for_runtime(&cl).unwrap().document,
    );
    let execution = CollaborationExecutionId::try_new(LABEL).unwrap();
    match stage.as_str() {
        "parent-failed" => {
            start_api_at(&child, 6);
            parent
                .mutate_durable(
                    SessionMutationAdmission::ExistingTurn,
                    SessionFlushReason::DisplayBoundary,
                    |doc| doc.fail_execution_boundary_and_close_turn("test_failure", None, 7),
                )
                .unwrap();
        }
        "stop" => {
            start_api_at(&child, 6);
            parent
                .set_collaboration_run_control_durable(SetRunControlInput {
                    operation_id: CollaborationOperationId::try_new("probe-stop").unwrap(),
                    state: CollaborationRunControl::MainAndSubagents,
                    changed_at_ms: 7,
                })
                .unwrap();
        }
        "failed" | "pending" | "published" => {
            child
                .mutate_durable(
                    SessionMutationAdmission::ExistingTurn,
                    SessionFlushReason::DisplayBoundary,
                    |doc| {
                        doc.fail_execution_boundary_and_close_turn(
                            "test_failure",
                            Some("original failure"),
                            7,
                        )
                    },
                )
                .unwrap();
            if stage != "failed" {
                let input = child
                    .read_full_durable(|doc| doc.recover_child_task_non_success_input(execution))
                    .unwrap()
                    .unwrap()
                    .unwrap();
                parent
                    .mutate_in_memory(
                        SessionMutationAdmission::ControlPlane,
                        SessionFlushReason::SubagentReturned,
                        |doc| doc.record_child_task_non_success(input, 9),
                    )
                    .unwrap();
                assert!(
                    parent
                        .read(|doc| doc.memory_revision() > doc.durable_revision())
                        .unwrap()
                );
                if stage == "published" {
                    parent.flush_if_dirty().unwrap();
                }
            }
        }
        "completed" | "returned" | "parent-paused" | "resume-unbound" => {
            if matches!(stage.as_str(), "parent-paused" | "resume-unbound") {
                parent
                    .mutate_durable(
                        SessionMutationAdmission::ExistingTurn,
                        SessionFlushReason::DisplayBoundary,
                        |doc| {
                            doc.apply_atomic_transition(|doc| {
                                if stage == "resume-unbound" {
                                    doc.interrupt_active_api_for_process(7)?;
                                }
                                doc.settle_business_execution_failure("host_failure", None, 7)
                            })
                        },
                    )
                    .unwrap();
            }
            super::super::super::results::finish_business_response(&child);
            child.complete_successful_turn(10).await.unwrap();
            if stage == "resume-unbound" {
                parent
                    .continue_turn(
                        vulcan_session_core::v1::document::ContinuationRequest::new(
                            ClientActionId::try_new("before-exit").unwrap(),
                            "",
                            vec![],
                        ),
                        11,
                    )
                    .unwrap();
            }
            if stage == "returned" {
                let task = SubagentTaskId::try_new(cid.to_string()).unwrap();
                let input = child
                    .read_full_durable(|doc| {
                        let request = doc
                            .recover_completed_child_return_request(&execution, task)
                            .unwrap()
                            .unwrap();
                        doc.build_subagent_return_input_since(request, None)
                            .unwrap()
                    })
                    .unwrap();
                parent
                    .append_execution_subagent_return(execution, input, 11)
                    .unwrap();
            }
        }
        _ => panic!("unexpected exit stage"),
    }
    std::process::exit(EXIT)
}

// Match production admission before allowing the child to publish success.
// 子任务成功回流前必须完成与正式运行一致的激活。
fn activate_probe_child(parent: &SessionHandle, child: &SessionHandle) -> CollaborationExecutionId {
    let execution = CollaborationExecutionId::try_new(LABEL).unwrap();
    parent
        .mutate_durable(
            SessionMutationAdmission::ControlPlane,
            SessionFlushReason::MetadataChanged,
            |doc| {
                doc.activate_child_task(ActivateChildTaskInput {
                    operation_id: CollaborationOperationId::try_new("probe-start").unwrap(),
                    execution_id: execution.clone(),
                    task_id: SubagentTaskId::try_new(child.session_id().to_string()).unwrap(),
                    active_at_ms: 6,
                })
            },
        )
        .unwrap();
    execution
}

#[tokio::test]
async fn child_publication_survives_process_exit() {
    for stage in [
        "parent-paused",
        "resume-unbound",
        "parent-failed",
        "stop",
        "failed",
        "pending",
        "published",
        "completed",
        "returned",
    ] {
        let (root, invocation, _target, _) = message_fixture(false).await;
        let parent = &invocation.source_handle;
        let child = reserved_child(&invocation, parent, LABEL).await;
        let execution = activate_probe_child(parent, &child);
        let root_id = root
            .data_root()
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .strip_prefix("vsk-")
            .unwrap();
        let worker = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "isolated_child_exit_worker",
                "--ignored",
                "--test-threads=1",
                "--nocapture",
            ])
            .env("VSK_EXIT_STAGE", stage)
            .env("VSK_EXIT_ROOT", root_id)
            .env("VSK_EXIT_PARENT", parent.session_id().to_string())
            .env("VSK_EXIT_CHILD", child.session_id().to_string())
            .output()
            .unwrap();
        assert_eq!(worker.status.code(), Some(EXIT), "{stage}: {worker:?}");
        let mut revisions = None;
        for _ in 0..2 {
            invocation.state.lock().unwrap().session_runtime_registry =
                Arc::new(SessionRuntimeRegistry::default());
            recover_tree_with_missing_main_hook(&invocation).await;
            let doc = load_session_v1_for_runtime(&parent.storage_locator().unwrap())
                .unwrap()
                .document;
            let source = load_session_v1_for_runtime(&child.storage_locator().unwrap())
                .unwrap()
                .document;
            let record = &doc.collaboration_state().child_tasks[&execution];
            let outcome = match stage {
                "parent-failed" | "stop" => Outcome::Stopped,
                "parent-paused" | "resume-unbound" => {
                    assert_eq!(
                        doc.open_turn_awaits_continue(),
                        stage == "resume-unbound",
                        "{stage}"
                    );
                    assert_eq!(
                        doc.collaboration_run_control(),
                        CollaborationRunControl::MainOnly
                    );
                    assert!(doc.pending_subagent_return_dispatch().unwrap().is_some());
                    Outcome::Completed
                }
                "completed" | "returned" => Outcome::Completed,
                _ => Outcome::Failed,
            };
            assert_eq!(record.terminal_outcome, Some(outcome), "{stage}");
            let count = doc
                .events()
                .iter()
                .filter(|event| matches!(event.event, EventBody::SubagentReturn(_)))
                .count();
            assert_eq!(count, usize::from(outcome == Outcome::Completed), "{stage}");
            assert_eq!(
                record.non_success_result.is_some(),
                outcome != Outcome::Completed && stage != "parent-failed",
                "{stage}"
            );
            assert!(source.active_turn().is_none_or(|t| t.closed), "{stage}");
            let pair = (doc.durable_revision(), source.durable_revision());
            assert_eq!(*revisions.get_or_insert(pair), pair, "{stage}");
        }
    }
}

/// The real terminal owner must be released without stopping an unfinished embedded child.
/// 真实终态所有者必须释放，同时保留未完成的嵌入子任务。
#[tokio::test]
async fn failed_stream_releases_parent_and_preserves_child_until_new_root() {
    use crate::state::{
        SessionTerminalPersistenceOwner, SessionTerminalPersistenceOwnerGuard,
        register_session_terminal_persistence_owner,
    };
    let (_root, invocation, _target, _) = message_fixture(false).await;
    let parent = &invocation.source_handle;
    let child = reserved_child(&invocation, parent, LABEL).await;
    activate_probe_child(parent, &child);
    let id = parent.session_id();
    let turn = parent
        .read(|doc| doc.active_turn().unwrap().turn_id)
        .unwrap();
    let owner = SessionTerminalPersistenceOwner::StreamTask(Uuid::new_v4());
    register_session_terminal_persistence_owner(
        &mut invocation.state.lock().unwrap(),
        id,
        owner.clone(),
    )
    .unwrap();
    let guard =
        SessionTerminalPersistenceOwnerGuard::adopt_registered(invocation.state.clone(), id, owner)
            .unwrap();
    assert!(
        crate::settle_stream_terminal_authority(
            &invocation.state,
            id,
            false,
            "stream_finished_without_v1_api_terminal",
            None,
            guard
        )
        .await
    );
    assert!(
        !invocation
            .state
            .lock()
            .unwrap()
            .session_terminal_persistence_owners
            .contains_key(&id)
    );
    parent
        .read_full_durable(|doc| {
            assert!(doc.terminal_settlement_record().is_none());
            assert!(!doc.open_turn_awaits_continue());
            assert_eq!(
                doc.completion_obligations(turn).open_child_task_ids.len(),
                1
            );
        })
        .unwrap();
    super::super::super::results::finish_business_response(&child);
    child.complete_successful_turn(10).await.unwrap();
    let registry = Arc::new(SessionRuntimeRegistry::default());
    invocation.state.lock().unwrap().session_runtime_registry = registry.clone();
    recover_tree_with_missing_main_hook(&invocation).await;
    let restored = registry.get(id).unwrap();
    let now = crate::session_goal_lifecycle::current_v1_goal_unix_millis().unwrap();
    assert!(
        restored
            .continue_turn(
                vulcan_session_core::v1::document::ContinuationRequest::new(
                    ClientActionId::try_new("resume-after-host-error").unwrap(),
                    "",
                    vec![]
                ),
                now
            )
            .is_err()
    );
    assert_ne!(
        restored
            .submit_root_input_after_execution_ended(
                vulcan_session_core::v1::ClientInputSubmission::new(
                    ClientActionId::try_new("fresh-after-host-error").unwrap(),
                    "use the child result",
                    vec![]
                ),
                now
            )
            .unwrap()
            .value,
        turn
    );
    restored
        .read_full_durable(|doc| {
            assert_eq!(
                doc.collaboration_run_control(),
                CollaborationRunControl::Running
            );
            assert!(doc.pending_subagent_return_dispatch().unwrap().is_none());
            assert_eq!(
                doc.events()
                    .iter()
                    .filter(|event| event.turn_id == Some(turn)
                        && matches!(
                            event.event,
                            vulcan_session_core::v1::event::EventBody::SubagentReturn(_)
                        ))
                    .count(),
                1
            );
            assert!(
                doc.completion_obligations(turn)
                    .open_child_task_ids
                    .is_empty()
            );
        })
        .unwrap();
}

#[tokio::test]
async fn tree_stop_closes_nested_source_after_parent_resumes() {
    let (_root, invocation, _target, _) = message_fixture(false).await;
    let parent = &invocation.source_handle;
    let direct = reserved_child(&invocation, parent, "direct-stop").await;
    let leaf = reserved_child(&invocation, &direct, "nested-stop").await;
    start_api_at(&leaf, 6);
    parent
        .set_collaboration_run_control_durable(SetRunControlInput {
            operation_id: CollaborationOperationId::try_new("stop-tree").unwrap(),
            state: CollaborationRunControl::MainAndSubagents,
            changed_at_ms: 7,
        })
        .unwrap();
    parent
        .mutate_durable(
            SessionMutationAdmission::ExistingTurn,
            SessionFlushReason::ApiCompleted,
            |doc| doc.interrupt_active_api(8),
        )
        .unwrap();
    parent
        .continue_turn(
            vulcan_session_core::v1::document::ContinuationRequest::new(
                ClientActionId::try_new("resume-root").unwrap(),
                "",
                vec![],
            ),
            9,
        )
        .unwrap();
    invocation.state.lock().unwrap().session_runtime_registry =
        Arc::new(SessionRuntimeRegistry::default());
    recover_tree_with_missing_main_hook(&invocation).await;
    for (owner, source, label) in [
        (parent, &direct, "direct-stop"),
        (&direct, &leaf, "nested-stop"),
    ] {
        let doc = load_session_v1_for_runtime(&owner.storage_locator().unwrap())
            .unwrap()
            .document;
        let child = load_session_v1_for_runtime(&source.storage_locator().unwrap())
            .unwrap()
            .document;
        let id = CollaborationExecutionId::try_new(label).unwrap();
        assert_eq!(
            doc.collaboration_state().child_tasks[&id].terminal_outcome,
            Some(Outcome::Stopped),
            "{label}"
        );
        assert!(child.active_turn().is_none_or(|t| t.closed), "{label}");
    }
}

#[tokio::test]
async fn stopped_parent_does_not_close_reused_child_or_live_owner() {
    let (_root, invocation, _target, _) = message_fixture(false).await;
    let parent = &invocation.source_handle;
    let child = reserved_child(&invocation, parent, LABEL).await;
    parent
        .mutate_durable(
            SessionMutationAdmission::ExistingTurn,
            SessionFlushReason::DisplayBoundary,
            |doc| doc.fail_execution_boundary_and_close_turn("test_failure", None, 7),
        )
        .unwrap();
    invocation
        .state
        .lock()
        .unwrap()
        .detached_subagent_task_listeners
        .insert(child.session_id(), LABEL.to_owned());
    recover_tree_with_missing_main_hook(&invocation).await;
    assert!(
        child
            .read(|doc| doc.active_turn().is_some_and(|t| !t.closed))
            .unwrap()
    );
    super::super::super::results::finish_business_response(&child);
    child.complete_successful_turn(10).await.unwrap();
    child
        .submit_root_input(
            ClientInputSubmission::new(
                ClientActionId::try_new("new-owner").unwrap(),
                "new",
                vec![],
            ),
            11,
        )
        .unwrap();
    let revision = child.read(|doc| doc.durable_revision()).unwrap();
    {
        let mut state = invocation.state.lock().unwrap();
        state.detached_subagent_task_listeners.clear();
        state.session_runtime_registry = Arc::new(SessionRuntimeRegistry::default());
    }
    recover_tree_with_missing_main_hook(&invocation).await;
    let loaded = load_session_v1_for_runtime(&child.storage_locator().unwrap())
        .unwrap()
        .document;
    assert_eq!(loaded.durable_revision(), revision);
    assert!(loaded.active_turn().is_some_and(|t| !t.closed));
}
