//! Regression coverage for a durable child result interleaved with compaction replay.
//! 覆盖持久子代理回流穿插在压缩回放中的回归场景。

use super::*;
use vulcan_agent_runtime::agent_runtime::events::ProviderRequestMediaContext;
use vulcan_llm_core::LlmProtocolRuntime;
use vulcan_provider_adapters::execution::ProviderExecutionClient;
use vulcan_session_core::v1::event::{EventBody, ProviderSourceInput};

/// Uses `context` to bind `handle`'s candidate and request facts to one frozen Chat route.
/// 使用 `context` 将 `handle` 的候选和请求事实绑定到同一冻结 Chat 路由。
/// Returns the durable permit and matching request facts for `purpose` at `time` using `state`.
/// 使用 `state` 返回 `purpose` 在 `time` 的持久许可和对应请求事实。
async fn prepare_chat_request(
    handle: &Arc<SessionHandle>,
    state: &SharedServiceBridgeState,
    context: &ProviderRequestMediaContext,
    purpose: ApiPurposeKind,
    time: i64,
) -> (PreparedPhysicalApi, ApiRequestSnapshot) {
    // Read route identity from the same frozen execution used when rebuilding replay.
    // 从重建回放时使用的同一冻结执行中读取路由身份。
    let execution = &context.execution;
    let mut facts = facts(OPENAI_CHAT_PROFILE_ID, purpose, time);
    facts.request.provider = execution.route.provider.id.clone();
    facts.request.model = execution.model.id.clone();
    facts.request.connection_id = Some(execution.route.connection.id.clone());
    // Align the test candidate with the exact route chosen above.
    // 将测试候选与上面选定的精确路由对齐。
    let mut candidate = candidate(handle, OPENAI_CHAT_PROFILE_ID, None);
    candidate.exact_request.model_id = facts.request.model.clone();
    candidate.exact_request.cache_scope_id = Some(context.session_scope_id.clone());
    candidate.request_snapshot.provider_id = facts.request.provider.clone();
    candidate.request_snapshot.model_id = facts.request.model.clone();
    candidate.controller_config.provider_id = facts.request.provider.clone();
    candidate.controller_config.model_id = facts.request.model.clone();
    candidate.media_context = Some(context.clone());
    candidate.request_budget_guard = Some(ProviderRequestBudgetGuard::new_v1(
        facts.request.provider.clone(),
        facts.request.model.clone(),
        OPENAI_CHAT_PROFILE_ID,
        execution.frozen_route_revision().to_owned(),
        ModelCapabilities::default(),
        ProviderRuntimeReasoningResolution::default(),
        None,
        None,
        None,
    ));
    let request = facts.request.clone();
    (prepare(handle, state, facts, candidate).await, request)
}

/// Verifies first request after compaction and admission after reopening an old failed session.
/// 验证压缩后的首次请求，以及重新加载旧失败会话后的请求准入。
/// Runs both paths with durable history and the Chat encoder, without external provider calls.
/// 两条路径均使用持久历史和 Chat 编码器，不执行外部供应商调用。
#[tokio::test]
async fn interleaved_child_return_preserves_compaction_replay_and_failed_session_recovery() {
    // Unique semantic markers let the assertions find messages without relying on array positions.
    // 独立语义标记便于定位消息，无需依赖数组下标。
    const REASONING: &str = "Interleaved compaction reasoning";
    const SUMMARY: &str = "Interleaved compaction summary";
    const FAILURE_CODE: &str = "stream_finished_without_v1_api_terminal";

    // The offline execution carries the same Chat protocol used by the failing session.
    // 离线执行使用与故障会话相同的 Chat 协议。
    let mut context = media::tests::native_input_context().await.unwrap();
    let execution = Arc::get_mut(&mut context.execution).unwrap();
    execution.route.protocol_route.protocol_profile_id = OPENAI_CHAT_PROFILE_ID.into();
    let route = V1ReplayRouteIdentity::for_execution(&execution.route, &execution.model.id);
    let encoder = ProviderExecutionClient::new(
        reqwest::Client::new(),
        Arc::new(LlmProtocolRuntime::first_batch().unwrap()),
    );
    // The envelope keeps the Chat response's normalized reasoning and text together.
    // 封套将 Chat 响应的规范化推理与正文保存在一起。
    let replay_content = vec![
        ContentItem::Reasoning {
            text: REASONING.into(),
            signature: None,
        },
        ContentItem::Text {
            text: SUMMARY.into(),
        },
    ];

    for reopen_failed_session in [false, true] {
        // Each case starts with an isolated persistent session and its registered owner.
        // 每种场景从独立持久会话及其已注册归属方开始。
        let (_directory, handle) = published_stored_open_turn();
        let state = registered_state(&handle);
        let (PreparedPhysicalApi::SessionV1 { core_start, .. }, request) = prepare_chat_request(
            &handle,
            &state,
            &context,
            ApiPurposeKind::MainGeneration,
            10,
        )
        .await
        else {
            panic!("initial business permit");
        };
        finish(&handle, core_start.api_call_id, request, "Prior work", 11);
        let (
            PreparedPhysicalApi::SessionV1 {
                core_start: summary_start,
                ..
            },
            request,
        ) = prepare_chat_request(&handle, &state, &context, ApiPurposeKind::Compaction, 20).await
        else {
            panic!("compaction permit");
        };
        let api = summary_start.api_call_id;

        // Persist the observed order: reasoning, child result, then assistant text with its envelope.
        // 按观测顺序持久化：推理、子代理结果、最后是带回放封套的助手正文。
        let reasoning_seq = handle
            .mutate_durable(
                SessionMutationAdmission::ExistingTurn,
                SessionFlushReason::DisplayBoundary,
                |document| {
                    document.append_reasoning(
                        api,
                        REASONING,
                        AssistantSemanticStatus::Completed,
                        21,
                    )
                },
            )
            .unwrap()
            .value
            .into_value();
        handle
            .append_subagent_return(
                super::super::insertion_continuation::completed_child_return().await,
                22,
            )
            .unwrap();
        let summary_seq = handle
            .mutate_durable(
                SessionMutationAdmission::ExistingTurn,
                SessionFlushReason::ApiCompleted,
                |document| {
                    document.apply_atomic_transition(|document| {
                        let summary_seq = document
                            .append_assistant_text(
                                api,
                                SUMMARY,
                                AssistantSemanticStatus::Completed,
                                23,
                            )?
                            .into_value();
                        document.complete_api_group(
                            api,
                            ApiCompletion {
                                provider_source: Some(ProviderSourceInput {
                                    provider: request.provider.clone(),
                                    model: request.model.clone(),
                                    profile: request.profile.clone(),
                                    connection_id: request.connection_id.clone(),
                                    message_id: Some("interleaved-assistant".into()),
                                    response_id: None,
                                    replay: Some(ProviderReplayEnvelope::new(
                                        &route.provider_id,
                                        &route.connection_id,
                                        &route.route_fingerprint,
                                        &route.protocol_profile_id,
                                        &route.model_id,
                                        replay_content.clone(),
                                        Vec::new(),
                                    )),
                                }),
                                request,
                                usage: Default::default(),
                                status: ApiCallStatus::Completed,
                                end_reason: Some(ApiEndReason::CompletedSuccessfully),
                                error: None,
                                continuation_eligibility: ContinuationEligibility::Forbidden,
                                timing: Default::default(),
                                completed_at_ms: 24,
                            },
                        )?;
                        Ok(summary_seq)
                    })
                },
            )
            .unwrap()
            .value;
        handle
            .record_compaction(
                CompactionCommitInput::new(
                    api,
                    summary_seq,
                    reasoning_seq,
                    SUMMARY,
                    super::super::super::memory_acceptance::host_guided_locked_baseline(),
                ),
                25,
            )
            .unwrap();

        // Recreate the old client's durable failure before attempting a new request in the same session.
        // 在同一会话尝试新请求前，复现旧版本留下的持久化失败状态。
        let (handle, state) = if reopen_failed_session {
            handle
                .mutate_durable(
                    SessionMutationAdmission::ExistingTurn,
                    SessionFlushReason::DisplayBoundary,
                    |document| {
                        document.fail_execution_boundary_and_close_turn(
                            FAILURE_CODE,
                            Some("Projected reasoning has no durable replay envelope"),
                            26,
                        )
                    },
                )
                .unwrap();
            // Reload from storage so the saved checkpoint and failed turn must both validate.
            // 从持久存储重载，确保已保存的检查点和失败回合均通过校验。
            let locator = handle.storage_locator().unwrap();
            let loaded =
                vulcan_workspace_store::workspace_store::load_session_v1_full(&locator).unwrap();
            assert!(loaded.document.active_turn().is_none_or(|turn| turn.closed));
            assert!(loaded.document.events().iter().any(|event| matches!(
                &event.event, EventBody::DisplayNote(note) if note.reason_code == FAILURE_CODE
            )));
            let cold = SessionHandle::new(handle.session_id(), locator, loaded.document);
            cold.submit_root_input(
                ClientInputSubmission::new(
                    ClientActionId::try_new("resume-failed-compaction").unwrap(),
                    "Continue the previous work",
                    Vec::new(),
                ),
                30,
            )
            .unwrap();
            let cold_state = registered_state(&cold);
            (cold, cold_state)
        } else {
            (handle, state)
        };

        // The prepare gate must replay the reasoning and summary in one assistant message.
        // 准备闸门必须在同一条助手消息中回放推理与摘要。
        let (
            PreparedPhysicalApi::SessionV1 {
                exact_request,
                core_start,
                ..
            },
            request,
        ) = prepare_chat_request(
            &handle,
            &state,
            &context,
            ApiPurposeKind::MainGeneration,
            31,
        )
        .await
        else {
            panic!("post-compaction business permit");
        };
        assert_eq!(
            exact_request
                .messages
                .iter()
                .filter(|message| {
                    message.role == MessageRole::Assistant && message.content == replay_content
                })
                .count(),
            1
        );
        // Encode with the frozen route to verify the physical message order and one child result.
        // 使用冻结路由编码，验证物理消息顺序与唯一子代理结果。
        let encoded = encoder
            .encode_request(&context.execution.route, &exact_request)
            .unwrap();
        let messages = encoded.body["messages"].as_array().unwrap();
        let summary_index = messages
            .iter()
            .position(|message| {
                message["role"] == "assistant"
                    && message["content"].as_array().is_some_and(|parts| {
                        parts
                            .iter()
                            .any(|part| part["type"] == "text" && part["text"] == SUMMARY)
                    })
            })
            .expect("wire must retain the prior summary");
        let child_indices = messages
            .iter()
            .enumerate()
            .filter_map(|(index, message)| {
                message["content"]
                    .as_array()
                    .is_some_and(|parts| {
                        parts.iter().any(|part| {
                            part["type"] == "text"
                                && part["text"]
                                    .as_str()
                                    .is_some_and(|text| text.contains("child-result-marker"))
                        })
                    })
                    .then_some(index)
            })
            .collect::<Vec<_>>();
        assert_eq!(child_indices.len(), 1);
        assert!(summary_index < child_indices[0]);
        assert_eq!(messages.last().unwrap()["role"], "user");
        finish(&handle, core_start.api_call_id, request, "Resumed work", 32);
    }
}

/// Creates isolated service state registered with the exact `handle` for request admission.
/// 创建隔离服务状态并注册精确的 `handle` 以供请求准入。
fn registered_state(handle: &Arc<SessionHandle>) -> SharedServiceBridgeState {
    // The service registry resolves session ownership during durable request and failure writes.
    // 服务注册表在持久化请求和失败记录时解析会话归属。
    let service =
        crate::tests::test_support::test_service_state_with_parent_session(handle.session_id());
    service
        .session_runtime_registry
        .register(handle.clone())
        .unwrap();
    Arc::new(std::sync::Mutex::new(service))
}
