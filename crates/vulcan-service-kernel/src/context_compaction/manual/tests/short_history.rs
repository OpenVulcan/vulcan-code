//! Verifies short-history compaction across the durable session and provider request.
//! 跨持久会话与供应商请求验证短历史压缩。

use super::*;

/// Verifies that economy initialization and automatic planning preserve a new prompt and its resource ID.
/// 验证节约模式初始化和自动压缩规划均保留新问题及其资源标识。
/// Runs both planners against a real session journal containing a single completed assistant reply.
/// 使用仅含一条已完成助手回复的真实会话日志运行两条规划路径。
#[test]
fn short_history_compaction_keeps_the_pending_root_and_attachment() {
    let executor = crate::service_bridge_io::webui_service_runtime_builder()
        .worker_threads(2)
        .build()
        .unwrap();
    executor
        .block_on(executor.spawn(Box::pin(verify_short_economy_history())))
        .unwrap();
}

/// Verifies the physical summary and the next replay for a short history and a pending attachment.
/// 验证短历史与待发送附件场景中的物理摘要请求和下一轮回放。
async fn verify_short_economy_history() {
    use crate::context_compaction::auto_compaction::capture_webui_context_compaction_plan;

    // Start with an empty durable journal so no earlier fixture rounds can satisfy the planner.
    // 从空的持久日志开始，避免夹具中其他回合意外满足压缩条件。
    let id = Uuid::new_v4();
    let root = TestHostRuntimeRoot::new(id);
    let mut service = test_service_state_with_parent_session(id);
    service.controller_runtime = Some(root.attached_host_runtime_handle().await);
    // Configure the same reasoning level in the launch state and the durable root, as the composer does.
    // 和输入框一样，在启动状态和持久根输入中使用相同的推理等级。
    service
        .workspace_snapshot
        .as_mut()
        .unwrap()
        .session_runtime_state
        .entry(id)
        .or_default()
        .active_reasoning_effort = Some(ReasoningEffortLevel::Low);
    let state = Arc::new(Mutex::new(service));
    let handle = crate::session_goal_lifecycle::session_v1_handle_from_state(&state, id)
        .await
        .unwrap();
    let server = crate::agent_collaboration::compaction_test_https::Server::start(
        "<summary>Previous review completed.</summary>",
    )
    .await;
    let runtime = compaction_runtime_for_server(&server);
    state.lock().unwrap().agent_runtime = Some(runtime.clone());
    handle
        .submit_root_input(
            ClientInputSubmission::new(
                ClientActionId::try_new("old-root").unwrap(),
                "Previous question",
                vec![],
            ),
            4,
        )
        .unwrap();
    assert!(
        capture_webui_context_compaction_plan(&state, id, Default::default(), "empty", false, None)
            .is_err()
    );
    seed_manual_replacement_history(&handle, false);
    handle
        .mutate_durable(
            SessionMutationAdmission::ExistingTurn,
            SessionFlushReason::MetadataChanged,
            |doc| doc.set_economy_mode(true, doc.metadata.config.economy.revision, 12),
        )
        .unwrap();

    // A pending attachment has a durable ID before any provider receives its bytes.
    // 待发送附件在供应商接收其字节前已具有持久标识。
    let attachment = vulcan_session_core::v1::ids::ResourceId::try_new(17).unwrap();
    let pending = "Inspect the new attachment";
    handle
        .submit_root_input(
            ClientInputSubmission::new(
                ClientActionId::try_new("new-root").unwrap(),
                pending,
                vec![attachment],
            )
            .with_bound_request_config(
                vulcan_session_core::v1::config::ActiveRequestConfig {
                    provider: Some("opencode-go".into()),
                    connection_id: Some("replacement-account".into()),
                    model: Some("deepseek-v4.1-flash".into()),
                    thinking_level: Some("low".into()),
                    temperature: None,
                },
            ),
            13,
        )
        .unwrap();
    let (owner, start, revision) = crate::economy_mode::prepare_root_window(&state, &runtime, id)
        .unwrap()
        .unwrap();
    let (_, target) = plan_manual_webui_context_compaction(&state, &runtime, id).unwrap();
    // Automatic budget compaction can use the same short prefix while preserving the new task.
    // 自动预算压缩也可选取这段短历史，并完整保留新任务。
    let ordinary = capture_webui_context_compaction_plan(
        &state,
        id,
        target.context_compaction_policy,
        "empty",
        false,
        None,
    )
    .unwrap();
    assert_eq!(ordinary.retained_from_seq, start);
    assert_eq!(ordinary.plan.source_messages.len(), 2);
    assert_eq!(
        ordinary.plan.tail_selection.retained_message_ids,
        [format!("v1-user-{}", start.value())]
    );
    // Exercise the same physical economy request and durable summary publication used before the next business request.
    // 验证下一次业务请求之前实际执行的节约模式请求与持久摘要发布。
    let planned = capture_webui_context_compaction_plan(
        &state,
        id,
        target.context_compaction_policy,
        "empty",
        false,
        Some(start),
    )
    .unwrap();
    let job = build_webui_context_compaction_job_request(
        &state,
        &runtime,
        id,
        planned.plan,
        planned.full_context_state,
        planned.media_projection,
        None,
        target,
    )
    .unwrap();
    let controller = state.lock().unwrap().controller_runtime.clone().unwrap();
    let section = append_webui_context_compaction_status_message_to_workspace(
        state.lock().unwrap().workspace_snapshot.as_mut().unwrap(),
        id,
        "",
        AUTO_CONTEXT_COMPACTION_TRIGGER,
    )
    .unwrap();
    let outcome = Box::pin(stream_webui_context_compaction_execution(
        &ServiceEventEmitter::new(vec![]),
        &state,
        &controller,
        job,
        id,
        planned.retained_from_seq,
        &section,
        "",
        AUTO_CONTEXT_COMPACTION_TRIGGER,
        None,
        None,
        Some(start),
    ))
    .await
    .unwrap();
    let input = crate::context_compaction::completion::verified_compaction_commit_input(
        &outcome.execution,
        &outcome.durability,
        outcome.retained_from_seq,
    )
    .unwrap();
    let now = crate::current_v1_unix_millis().unwrap();
    handle
        .mutate_durable(
            SessionMutationAdmission::ExistingTurn,
            SessionFlushReason::MetadataChanged,
            |doc| {
                doc.apply_atomic_transition(|doc| {
                    doc.record_compaction(input, now)?;
                    assert!(doc.finish_economy_initialization(owner, revision, now)?);
                    Ok(())
                })
            },
        )
        .unwrap();
    {
        // Capture at the transport proves the new task was excluded before serialization.
        // 在传输端捕获请求，确认新任务在序列化之前已排除。
        let requests = server.requests.lock().unwrap();
        assert_eq!(requests.len(), 1);
        let body = requests.first().unwrap().to_string();
        assert!(body.contains("Original review evidence and work items."));
        assert!(!body.contains(pending));
    }
    let replay = handle
        .capture_context_compaction_planning_snapshot()
        .unwrap();
    assert!(replay.items.iter().any(
        |item| matches!(item, ProjectedItem::UserInput{text, resource_ids}
        if text == pending && resource_ids == &[attachment])
    ));
    assert!(
        replay
            .items
            .iter()
            .any(|item| matches!(item, ProjectedItem::AssistantText{text, ..}
        if text.contains("Previous review completed.")))
    );
    assert!(
        crate::economy_mode::prepare_root_window(&state, &runtime, id)
            .unwrap()
            .is_none()
    );
    server.shutdown().await;
}
