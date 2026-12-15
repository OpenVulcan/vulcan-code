//! Opt-in real-store benchmark. Run serially with --ignored --nocapture.
//! 按需执行的真实存储基准。使用 --ignored --nocapture 串行运行。
use super::*;
use crate::session_runtime_registry_v1::{RETURN_LOADS, RETURN_WAIT_US};
use std::sync::atomic::Ordering::Relaxed;
use vulcan_session_core::v1::collaboration::{
    ActivateChildTaskInput, CollaborationChildTaskTerminalOutcome, TerminalChildTaskInput,
};
use vulcan_session_core::v1::event::{DisplayNoticeKind, NoticeSeverity};
use vulcan_session_core::v1::ids::SubagentTaskId;

#[tokio::test]
#[ignore = "real file IO benchmark, run separately"]
async fn benchmark_parallel_child_publication() {
    let (_root, mut invocation, _) = fixture(false).await;
    let parent = invocation.source_handle.clone();
    parent.initialize_root_usage(true, 1);
    // Seal history before opening the business turn so each result writes only the active tail.
    // 在业务回合前封存历史，确保每次结果写入只修改活动尾段。
    for _ in 0..17 {
        parent
            .mutate_durable(
                SessionMutationAdmission::ControlPlane,
                SessionFlushReason::DisplayBoundary,
                |doc| {
                    doc.apply_atomic_transition(|doc| {
                        for _ in 0..1680 {
                            doc.append_display_note(
                                None,
                                DisplayNoticeKind::SystemError,
                                NoticeSeverity::Info,
                                "fixture",
                                Some("x".repeat(4770)),
                                None,
                                None,
                                None,
                                1,
                            )?;
                        }
                        Ok(())
                    })
                },
            )
            .unwrap();
    }
    invocation.source_turn_id = parent
        .submit_root_input(
            ClientInputSubmission::new(ClientActionId::try_new("delegate").unwrap(), "run", vec![]),
            2,
        )
        .unwrap()
        .value
        .value();
    let mut children = Vec::new();
    let batches = [5, 10, 20].repeat(3);
    let live: usize = batches.iter().sum();
    for index in 0..157 {
        let label = format!("bench-{index}");
        let child = reserved_child(&invocation, &parent, &label).await;
        let execution_id = CollaborationExecutionId::try_new(&label).unwrap();
        let task_id = SubagentTaskId::try_new(child.session_id().to_string()).unwrap();
        let operation_id =
            CollaborationOperationId::try_new(format!("transition-{label}")).unwrap();
        parent
            .mutate_durable(
                SessionMutationAdmission::ControlPlane,
                SessionFlushReason::MetadataChanged,
                |doc| {
                    if index < live {
                        doc.activate_child_task(ActivateChildTaskInput {
                            operation_id,
                            execution_id,
                            task_id,
                            active_at_ms: 6,
                        })?;
                    } else {
                        doc.terminal_child_task(TerminalChildTaskInput {
                            operation_id,
                            execution_id,
                            task_id,
                            outcome: CollaborationChildTaskTerminalOutcome::Stopped,
                            terminal_at_ms: 6,
                        })?;
                    }
                    Ok(())
                },
            )
            .unwrap();
        if index < live {
            super::super::super::results::finish_business_response(&child);
            child.complete_successful_turn(10).await.unwrap();
            let text = child
                .read(|doc| {
                    doc.events()
                        .iter()
                        .find_map(|e| match &e.event {
                            EventBody::AssistantText(a) => {
                                Some(crate::agent_stream::ProviderV1CompletedAssistantText {
                                    seq: e.seq,
                                    api_call_id: a.api_call_id,
                                    text: a.text.clone(),
                                })
                            }
                            _ => None,
                        })
                        .unwrap()
                })
                .unwrap();
            children.push((child, label, text));
        }
    }
    let (bytes, events, segments) = parent
        .read(|doc| {
            (
                doc.segment_catalog()
                    .iter()
                    .map(|s| s.byte_len)
                    .sum::<u64>(),
                doc.events().len(),
                doc.segment_catalog().len(),
            )
        })
        .unwrap();
    println!("history bytes={bytes} events={events} segments={segments} tasks=157");
    assert!(segments >= 17);
    let reload = std::time::Instant::now();
    let registry = Arc::new(SessionRuntimeRegistry::default());
    let id = parent.session_id();
    let locator = parent.storage_locator().unwrap();
    let cold = SessionHandle::new(
        id,
        locator.clone(),
        load_session_v1_for_runtime(&locator).unwrap().document,
    );
    registry.register(cold.clone()).unwrap();
    invocation.state.lock().unwrap().session_runtime_registry = registry;
    println!("reload_us={}", reload.elapsed().as_micros());
    for size in batches {
        RETURN_LOADS.store(0, Relaxed);
        RETURN_WAIT_US.store(0, Relaxed);
        let gate = std::sync::Barrier::new(size);
        println!("BEGIN {size}");
        let samples = std::thread::scope(|scope| {
            let mut jobs = Vec::new();
            for (child, label, text) in children.drain(..size) {
                let gate = &gate;
                let state = &invocation.state;
                jobs.push(
                    std::thread::Builder::new()
                        .stack_size(8 * 1024 * 1024)
                        .spawn_scoped(scope, move || {
                            gate.wait();
                            let start = std::time::Instant::now();
                            let receipt = crate::agent_stream::append_exact_v1_subagent_return(
                                state,
                                id,
                                child.session_id(),
                                &label,
                                &child,
                                Some(&text),
                            )
                            .unwrap()
                            .unwrap();
                            assert_eq!(receipt.child_session_id, child.session_id().to_string());
                            start.elapsed().as_micros()
                        })
                        .unwrap(),
                );
            }
            jobs.into_iter()
                .map(|j| j.join().unwrap())
                .collect::<Vec<_>>()
        });
        println!(
            "END {size} loads={} wait_us={} samples_us={samples:?}",
            RETURN_LOADS.load(Relaxed),
            RETURN_WAIT_US.load(Relaxed)
        );
    }
    cold.read_full_durable(|doc| {
        assert_eq!(
            doc.events()
                .iter()
                .filter(|e| matches!(e.event, EventBody::SubagentReturn(_)))
                .count(),
            live
        );
        assert!(
            doc.collaboration_state()
                .child_tasks
                .values()
                .all(|task| task.terminal_outcome.is_some())
        );
    })
    .unwrap();
}
