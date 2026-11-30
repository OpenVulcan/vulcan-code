//! Exact model selection, global account fallback, and session lease-revocation rules.
//! 精确模型选择、全局账号回退与会话租约撤销规则。

use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use vulcan_provider_adapters::{
    ActiveAiModelSelection, ConnectionModelCatalog, PersistedAiConfiguration, PublicAiRuntime,
};
use vulcan_service_api::ServiceEventEmitter;
use vulcan_workbench_model::SessionPendingModelSelection;

use super::{
    PublicAiSettingsSnapshot, build_public_ai_settings_snapshot,
    public_ai_runtime_and_configuration,
    publication::{
        PublicAiWorkspaceReconciliation,
        mutate_public_ai_configuration_and_publish_using_in_transaction,
        publish_public_ai_workbench_with_workspace_reconciliation_and_commit,
    },
};
use crate::{SharedServiceBridgeState, begin_public_ai_configuration_transaction};

/// Selects one exact public AI model and account.
/// 选择一个精确公共 AI 模型与账号。
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct PublicAiModelSelectionRequest {
    /// Stable provider identifier.
    /// 稳定供应商标识。
    provider_id: String,
    /// Exact model identifier.
    /// 精确模型标识。
    model_id: String,
    /// Exact credential connection identifier.
    /// 精确凭据连接标识。
    connection_id: String,
    /// Optional persisted conversation receiving this model selection.
    /// 接收本次模型选择的可选持久化会话。
    #[serde(default)]
    conversation_id: Option<String>,
}

/// Plans an in-memory pending session selection without disturbing the currently frozen route.
/// 规划内存中的会话待生效选择，不干扰当前冻结路由。
///
/// # Parameters
/// 参数
/// `workspace` is the detached legacy mirror; `session_id` identifies its owner; `selection`
/// contains the exact provider, credential, and model requested for the next Provider boundary.
/// `workspace` 是独立的旧链镜像；`session_id` 标识其所有者；`selection`
/// 包含下一次 Provider 边界请求使用的精确供应商、凭据和模型。
///
/// # Returns
/// 返回值
/// An empty reconciliation plan because durable request authority is committed separately in V1 metadata.
/// 返回空协调计划，因为可靠请求权威由独立的 V1 metadata 提交持有。
/// An unchanged future target leaves the mirror untouched; missing session ownership is an explicit error.
/// 未来目标不变时不修改镜像；缺少会话所有权时返回显式错误。
fn plan_session_model_selection_for_next_provider_request(
    workspace: &mut vulcan_workspace_store::workspace_store::WorkspaceSnapshot,
    session_id: crate::SessionId,
    selection: &SessionPendingModelSelection,
) -> Result<PublicAiWorkspaceReconciliation, String> {
    // futureSelectionAlreadyMatches compares against pending authority first, then the active tuple.
    // futureSelectionAlreadyMatches 优先比较待生效权威，再比较当前活动三元组。
    let future_selection_already_matches = {
        // runtimeState is read before mutation so an idempotent picker action creates no duplicate record.
        // runtimeState 在修改前读取，确保幂等选择器操作不会创建重复记录。
        let runtime_state = workspace
            .session_runtime_state
            .get(&session_id)
            .ok_or_else(|| format!("Conversation `{session_id}` has no runtime state."))?;
        if let Some(pending) = runtime_state.pending_model_selection.as_ref() {
            pending == selection
        } else {
            runtime_state.active_provider_id.as_deref() == Some(selection.provider_id.as_str())
                && runtime_state.active_connection_id.as_deref()
                    == Some(selection.connection_id.as_str())
                && runtime_state.active_model_id.as_deref() == Some(selection.model_id.as_str())
        }
    };
    if future_selection_already_matches {
        return Ok(PublicAiWorkspaceReconciliation::default());
    }
    // runtimeState receives only pending authority; the active tuple and route lease remain frozen.
    // runtimeState 仅接收待生效权威；当前活动三元组与路由租约保持冻结。
    let runtime_state = workspace
        .session_runtime_state
        .get_mut(&session_id)
        .ok_or_else(|| format!("Conversation `{session_id}` has no runtime state."))?;
    runtime_state.pending_model_selection = Some(selection.clone());
    runtime_state.updated_at = crate::current_unix_millis_text();
    // The legacy pending row is an in-memory WebUI adapter only. V1 metadata is the durable authority,
    // and the typed request-switch display fact is appended only when Core promotes the pending request.
    // 旧待生效行仅作为内存 WebUI 适配器。V1 metadata 是可靠权威，强类型请求切换显示事实只在 Core
    // 提升待生效请求时追加。
    Ok(PublicAiWorkspaceReconciliation::default())
}

/// Selects a global model or an exact pending session route and remembers its account.
/// 选择全局模型或精确的会话待生效路由，并记住其账号。
///
/// # Parameters
/// 参数
/// `app` publishes the result; `state` owns runtime and sessions; `request` identifies a global or session-scoped exact route.
/// `app` 发布结果；`state` 持有运行时和会话；`request` 标识全局或会话作用域的精确路由。
///
/// # Returns
/// 返回值
/// Returns the rebuilt settings snapshot after preferences and any V1 pending request commit successfully.
/// 账号偏好及可选 V1 待生效请求成功提交后返回重建的设置快照。
pub(crate) async fn service_select_public_ai_model(
    app: ServiceEventEmitter,
    state: SharedServiceBridgeState,
    request: PublicAiModelSelectionRequest,
) -> Result<PublicAiSettingsSnapshot, vulcan_service_api::WebuiServiceRpcError> {
    // conversation_id is the validated optional session scope for this selection.
    // conversation_id 是本次选择经过校验的可选会话作用域。
    let conversation_id = request
        .conversation_id
        .as_deref()
        .map(|value| {
            value
                .parse::<crate::SessionId>()
                .map_err(|error| format!("Invalid conversation id `{value}`: {error}"))
        })
        .transpose()?;
    // session_context_window_selection preserves the current session lock across models.
    // session_context_window_selection 在模型之间保留当前会话锁定节点。
    let (session_context_window_selection, session_request_fallback) =
        if let Some(session_id) = conversation_id {
            let guard = state
                .lock()
                .map_err(|error| format!("Failed to lock service state: {error}"))?;
            // session_exists prevents account-preference persistence when the target session is already gone.
            // session_exists 防止目标会话已经消失时仍持久化账号偏好。
            let session_exists = guard
                .workspace_snapshot
                .as_ref()
                .is_some_and(|workspace| workspace.session_runtime_state.contains_key(&session_id));
            if !session_exists {
                return Err(format!("Conversation `{session_id}` has no runtime state.").into());
            }
            let runtime_state = guard
                .workspace_snapshot
                .as_ref()
                .and_then(|workspace| workspace.session_runtime_state.get(&session_id))
                .ok_or_else(|| format!("Conversation `{session_id}` has no runtime state."))?;
            (
                runtime_state.context_window_selection,
                crate::session_request_config_v1::SessionRequestFallback {
                    provider: runtime_state.active_provider_id.clone(),
                    connection_id: runtime_state.active_connection_id.clone(),
                    model: runtime_state.active_model_id.clone(),
                    temperature: runtime_state.active_temperature,
                },
            )
        } else {
            (
                None,
                crate::session_request_config_v1::SessionRequestFallback::default(),
            )
        };
    let session_handle = if let Some(session_id) = conversation_id {
        Some(crate::session_goal_lifecycle::session_v1_handle_from_state(&state, session_id).await?)
    } else {
        None
    };
    // transaction serializes validation, durable preferences, pending intent, and publication.
    // transaction 串行化校验、持久偏好、待生效意图与发布。
    let transaction = begin_public_ai_configuration_transaction().await;
    // Resolve the service runtime before waiting without holding the bridge mutex.
    // 先取得服务运行时，等待目录期间不持有服务状态锁。
    let runtime = crate::service_state_access::public_ai_runtime_from_state(&state)?;
    // Queue behind account refreshes before validating the route or touching durable preferences.
    // 在校验路由或修改持久偏好前排队等待账号刷新，整个切换沿用同一目录事务。
    let catalog_transaction = runtime.begin_catalog_activation_transaction().await;
    // Validation and rollback now use the configuration visible after the preceding refresh.
    // 校验与回滚使用前序刷新完成后可见的配置。
    let current_configuration = runtime.configuration_snapshot()?;
    // selected_connection is the exact credential row requested by the composer account selector.
    // selected_connection 是输入区账号选择器请求的精确凭据行。
    let selected_connection = current_configuration
        .connection_graph
        .connections
        .get(request.connection_id.as_str())
        .ok_or_else(|| format!("Connection `{}` is not configured.", request.connection_id))?;
    if selected_connection.provider_id != request.provider_id {
        return Err(format!(
            "Connection `{}` does not belong to provider `{}`.",
            request.connection_id, request.provider_id
        )
        .into());
    }
    if !current_configuration.connection_is_enabled(request.connection_id.as_str()) {
        return Err(format!(
            "Connection `{}` is disabled and cannot be selected.",
            request.connection_id
        )
        .into());
    }
    if current_configuration.connection_is_pending_validation(request.connection_id.as_str()) {
        return Err(format!(
            "Connection `{}` is pending explicit model validation and cannot be selected for a conversation.",
            request.connection_id
        ).into());
    }
    if !runtime.model_is_enabled_for_connection(
        &current_configuration,
        request.connection_id.as_str(),
        request.model_id.as_str(),
    )? {
        return Err(format!(
            "Provider `{}` model `{}` is disabled.",
            request.provider_id, request.model_id
        )
        .into());
    }
    // selected_connection_exposes_model rejects mismatched account/model requests before mutation.
    // selected_connection_exposes_model 在修改前拒绝账号与模型不匹配的请求。
    let selected_connection_exposes_model = runtime
        .catalog_snapshot()?
        .get(request.connection_id.as_str())
        .is_some_and(|catalog| {
            catalog
                .models
                .iter()
                .any(|model| model.id == request.model_id)
        });
    if !selected_connection_exposes_model {
        return Err(format!(
            "Connection `{}` does not expose model `{}`.",
            request.connection_id, request.model_id
        )
        .into());
    }
    // selected_model is the exact target used to validate an existing session compression lock.
    // selected_model 是用于校验既有会话压缩锁定的精确目标。
    let selected_model = runtime.resolve_connection_model_selection(
        &current_configuration,
        request.connection_id.as_str(),
        request.provider_id.as_str(),
        request.model_id.as_str(),
    )?;
    if let Some(handle) = session_handle.as_ref()
        && handle
            .read(|document| document.metadata.id_frontier.next_seq > 1)
            .map_err(|error| error.to_string())?
    {
        // Check the exact history and target route before publishing any pending choice or account preference.
        // 发布待生效选择或账号偏好之前，校验精确历史和目标路由。
        let projection_handle = std::sync::Arc::clone(handle);
        // History encoding is CPU work, so keep it on the same blocking worker as the durable read.
        // 历史编码是 CPU 工作，因此与可靠读取一起放在阻塞工作线程。
        let replay_route = selected_model.route.clone();
        let replay_model_id = selected_model.model.id.clone();
        // The resolved model includes any user-configured output cap used by dispatch.
        // 已解析模型包含派发使用的用户自定义输出上限。
        let model_output_limit = selected_model.model.capabilities.output_limit;
        let precheck = tokio::task::spawn_blocking(move || {
            let (snapshot, active_api_started_seq) =
                projection_handle.capture_model_switch_projection()?;
            crate::agent_stream::precheck_projected_assistant_replay(
                &snapshot,
                active_api_started_seq,
                &replay_route,
                &replay_model_id,
                model_output_limit,
            )
        })
        .await
        .map_err(|error| error.to_string())?;
        match precheck {
            Ok(()) => {}
            Err(error @ crate::session_runtime_registry_v1::SessionRuntimeError::UnreplayableReasoningHistory(_)) => {
                tracing::warn!(session = %handle.session_id(), %error, "Rejected model switch before saving an unreplayable route");
                return Err(vulcan_service_api::WebuiServiceRpcError::UnreplayableReasoningHistory(
                    vulcan_service_api::WebuiLocalizedMessage::new("conversationActions.reasoningReplayBlocked"),
                ));
            }
            Err(error) => return Err(error.to_string().into()),
        }
    }
    let target_context_limit = selected_model.model.capabilities.context_limit;
    if let Some(session_id) = conversation_id
        && let Some(target_context_limit) = target_context_limit
        && let Some(current_budget) =
            crate::context_compaction::context_compaction_budget_snapshot_from_state(
                &state, session_id,
            )
        && model_switch_exceeds_target_context_limit(
            current_budget.active_context_tokens,
            target_context_limit,
        )
    {
        return Err(format!(
            "The current session context is about {} tokens, which reaches or exceeds the real context limit of target model `{}` ({} tokens); cannot switch to that model. Shorten the context or choose a model with enough capacity first.",
            current_budget.active_context_tokens, request.model_id, target_context_limit
        ).into());
    }
    // A session window that does not fit the target model falls back to following the model
    // together with this switch; a model without a declared window cannot hold any lock.
    // 放不进目标模型的会话窗口随本次切换回退为跟随模型；未声明窗口的模型不能保留任何锁定。
    let release_window_selection = model_switch_releases_window_selection(
        &current_configuration.context_compaction_window_nodes,
        session_context_window_selection,
        target_context_limit,
    )?;
    // remembered_reasoning comes from the exact target model, not the model being left.
    // remembered_reasoning 来自精确的目标模型，与正在离开的模型无关。
    let remembered_reasoning = {
        let guard = state
            .lock()
            .map_err(|error| format!("Failed to lock service state: {error}"))?;
        guard.agent_runtime.as_ref().and_then(|agent_runtime| {
            agent_runtime
                .provider_configuration
                .remembered_model_reasoning_effort(&request.provider_id, &request.model_id)
        })
    };
    // A model change resolves the target's remembered effort against the current route capabilities.
    // 切换模型时，按当前路线能力解析目标模型的记忆档位。
    let reasoning_override = session_handle
        .as_ref()
        .map(|handle| -> Result<_, String> {
            let next_request =
                crate::session_request_config_v1::capture_next_request_config_v1(handle.as_ref())?;
            if next_request.provider.as_deref() != Some(request.provider_id.as_str())
                || next_request.model.as_deref() != Some(request.model_id.as_str())
            {
                return Ok(Some(
                    vulcan_agent_runtime::agent_runtime::provider_reasoning::resolve_effective_reasoning_effort(
                        &selected_model.model.capabilities,
                        remembered_reasoning,
                    ),
                ));
            }
            let current_reasoning = next_request
                .thinking_level
                .as_deref()
                .map(|level| {
                    crate::workspace_persistence_versions::parse_reasoning_effort(level)
                        .ok_or_else(|| format!("Invalid V1 reasoning level: {level}"))
                })
                .transpose()?;
            Ok(
                crate::session_request_config_v1::next_request_reasoning_correction(
                    &selected_model.model.capabilities,
                    current_reasoning,
                ),
            )
        })
        .transpose()?
        .flatten();
    // selectedTarget is the exact future session tuple or process-wide active tuple.
    // selectedTarget 是精确的未来会话三元组或进程级活动三元组。
    let selected_target = ActiveAiModelSelection {
        provider_id: request.provider_id.clone(),
        model_id: request.model_id.clone(),
        connection_id: request.connection_id.clone(),
    };
    // pendingTarget keeps the session-scoped selection distinct from the current turn's active route.
    // pendingTarget 让会话作用域选择与当前回合的活动路由保持分离。
    let pending_target = SessionPendingModelSelection {
        provider_id: request.provider_id.clone(),
        connection_id: request.connection_id.clone(),
        model_id: request.model_id.clone(),
    };
    let pending_requested_at_ms = crate::session_goal_lifecycle::current_v1_goal_unix_millis()?;
    let v1_pending_target = session_handle.map(|handle| {
        (
            handle,
            request.provider_id.clone(),
            request.connection_id.clone(),
            request.model_id.clone(),
            reasoning_override,
            session_request_fallback,
            pending_requested_at_ms,
        )
    });
    let (_configuration, snapshot) =
        mutate_public_ai_configuration_and_publish_using_in_transaction(
            Some(&catalog_transaction),
            runtime.as_ref(),
            &current_configuration,
            "Failed to select the public AI model",
            |configuration| {
                configuration.connection_graph.remember_model_connection(
                    request.provider_id.as_str(),
                    request.model_id.as_str(),
                    request.connection_id.as_str(),
                )?;
                if conversation_id.is_none() {
                    configuration.active = Some(selected_target.clone());
                }
                // Validate the exact target against the published generation; the draft active
                // selection cannot be resolved until this transaction is committed.
                // 使用已发布代际校验精确目标；事务提交前不能解析草稿中的活动选择。
                runtime.resolve_connection_model_selection(
                    configuration,
                    request.connection_id.as_str(),
                    request.provider_id.as_str(),
                    request.model_id.as_str(),
                )?;
                Ok(())
            },
            |configuration| build_public_ai_settings_snapshot(runtime.as_ref(), configuration),
            |configuration| {
                publish_public_ai_workbench_with_workspace_reconciliation_and_commit(
                    &app,
                    &state,
                    runtime.as_ref(),
                    configuration,
                    |workspace| {
                        if let Some(session_id) = conversation_id {
                            let reconciliation =
                                plan_session_model_selection_for_next_provider_request(
                                    workspace,
                                    session_id,
                                    &pending_target,
                                )?;
                            if let Some(effort) = reasoning_override
                                && let Some(runtime_state) =
                                    workspace.session_runtime_state.get_mut(&session_id)
                            {
                                // The mirror tracks the pending picker; dispatch still reads the active V1 request.
                                // 镜像跟踪待生效选择器；分发仍读取活动 V1 请求。
                                runtime_state.active_reasoning_effort = Some(effort);
                            }
                            if release_window_selection
                                && let Some(runtime_state) =
                                    workspace.session_runtime_state.get_mut(&session_id)
                            {
                                runtime_state.context_window_selection = None;
                                runtime_state.live_context_budget_fingerprint = None;
                                runtime_state.anchor_context_budget_fingerprint = None;
                            }
                            Ok(reconciliation)
                        } else {
                            Ok(PublicAiWorkspaceReconciliation::default())
                        }
                    },
                    false,
                    "model_selection",
                    move || {
                        if let Some((
                            handle,
                            provider_id,
                            connection_id,
                            model_id,
                            reasoning_override,
                            fallback,
                            now_ms,
                        )) = v1_pending_target
                        {
                            crate::session_request_config_v1::set_pending_model_request_v1(
                                handle.as_ref(),
                                provider_id,
                                connection_id,
                                model_id,
                                reasoning_override,
                                fallback,
                                now_ms,
                            )?;
                            if release_window_selection {
                                release_session_window_selection_v1(handle.as_ref(), now_ms)?;
                            }
                        }
                        Ok(())
                    },
                )
                .map(|_| ())
            },
        )?;
    drop(catalog_transaction);
    drop(transaction);
    if release_window_selection && let Some(session_id) = conversation_id {
        state
            .lock()
            .map_err(|error| format!("Failed to lock service state: {error}"))?
            .live_context_budgets
            .remove(&session_id);
        // The usage orb and the composer window control re-read the released selection.
        // 用量圈与输入区窗口控件重新读取已释放的选择。
        crate::emit_session_context_usage_changed(&app, &state, session_id)?;
        crate::emit_session_addons_changed_delta(&app, &state, session_id)?;
    }
    Ok(snapshot)
}

/// Identifies one recovery action and its exact source and target model.
/// 标识一次恢复操作及其精确来源和目标模型。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ReasoningRecoveryRequest {
    /// Stable action identity reused by the client after a lost response.
    /// 客户端在响应丢失后复用的稳定操作身份。
    action_id: String,
    /// Source conversation identifier.
    /// 来源会话标识。
    conversation_id: crate::SessionId,
    /// Target provider identifier.
    /// 目标供应商标识。
    provider_id: String,
    /// Target model identifier.
    /// 目标模型标识。
    model_id: String,
    /// Target credential connection identifier.
    /// 目标凭据连接标识。
    connection_id: String,
}

impl ReasoningRecoveryRequest {
    /// Derives a session UUID from a validated action and its complete immutable request tuple.
    /// 从已校验的操作及其完整不可变请求元组派生会话 UUID。
    fn session_id(&self) -> Result<crate::SessionId, String> {
        let action = vulcan_session_core::v1::ids::ClientActionId::try_new(self.action_id.as_str())
            .map_err(|error| error.to_string())?;
        // A versioned domain and structured encoding keep unrelated operations distinct without storing a new metadata field.
        // 带版本的命名域和结构化编码区分不同操作，无需新增持久元数据字段。
        let identity = serde_json::to_vec(&(
            "vulcan.reasoning-recovery.v1",
            action.as_str(),
            self.conversation_id,
            &self.provider_id,
            &self.model_id,
            &self.connection_id,
        ))
        .map_err(|error| error.to_string())?;
        let digest = Sha256::digest(identity);
        let mut bytes = [0; 16];
        bytes.copy_from_slice(&digest[..16]);
        Ok(uuid::Builder::from_custom_bytes(bytes).into_uuid())
    }
}

/// Creates a new idle session for the requested model using only the source session's visible text.
/// 为所请求模型创建新的空闲会话，仅携带来源会话的可见文本。
/// `app` delivers workbench events, `state` owns the projection, and `request` identifies the recovery.
/// `app` 传递工作台事件，`state` 持有投影，`request` 标识恢复操作。
/// Returns the indexed session ID after refreshing the workbench without dispatching a Provider request.
/// 在刷新工作台后返回已索引会话标识，期间不发出供应商请求。
pub(crate) async fn service_create_reasoning_recovery_session(
    app: ServiceEventEmitter,
    state: SharedServiceBridgeState,
    request: ReasoningRecoveryRequest,
) -> Result<String, String> {
    let session_id = request.session_id()?;
    let (controller, registry) = {
        let guard = state.lock().map_err(|error| error.to_string())?;
        (
            guard
                .controller_runtime
                .clone()
                .ok_or_else(|| String::from("Controller runtime is unavailable."))?,
            std::sync::Arc::clone(&guard.session_runtime_registry),
        )
    };
    // The task owns durable publication and the retained workbench update even if the RPC is dropped.
    // 即使 RPC 被取消，此任务仍负责可靠发布和更新保留的工作台。
    tokio::spawn(async move {
        // Keep target validation and publication atomic with respect to AI configuration changes.
        // 将目标校验和发布与 AI 配置变更串行化。
        let transaction = begin_public_ai_configuration_transaction().await;
        crate::session_v1_lifecycle::create_or_get_recovery_draft_session_v1(
            &state,
            &controller,
            &registry,
            session_id,
            async {
                // Retrying after publication needs neither the original history nor a still-enabled target.
                // 发布后的重试无需重新读取来源历史或要求目标仍然启用。
                let source = crate::session_goal_lifecycle::session_v1_handle_from_state(
                    &state,
                    request.conversation_id,
                )
                .await?;
                let draft =
                    tokio::task::spawn_blocking(move || recovery_conversation_text(&source))
                        .await
                        .map_err(|error| error.to_string())??;
                let (runtime, configuration) = public_ai_runtime_and_configuration(&state)?;
                let route = runtime.resolve_connection_model_selection(
                    &configuration,
                    &request.connection_id,
                    &request.provider_id,
                    &request.model_id,
                )?;
                Ok(crate::session_v1_lifecycle::RecoveryDraftSessionV1 {
                    project_id: draft.project_id,
                    title: draft.title,
                    text: draft.text,
                    selection: ActiveAiModelSelection {
                        provider_id: route.route.provider.id.clone(),
                        model_id: route.model.id,
                        connection_id: route.route.connection.id.clone(),
                    },
                    now_ms: crate::session_goal_lifecycle::current_v1_goal_unix_millis()?,
                })
            },
        )
        .await?;
        drop(transaction);

        crate::workbench_refresh::refresh_recovered_session(
            &app,
            &state,
            &controller,
            &registry,
            session_id,
        )
        .await?;
        Ok(session_id.to_string())
    })
    .await
    .map_err(|error| format!("Recovery session publication task failed: {error}"))?
}

/// Holds the source's project, display title, and text for an independent recovery draft.
/// 保存独立恢复草稿所需的来源项目、展示标题和正文。
struct ReasoningRecoveryDraft {
    /// Indexed project that owns the new conversation.
    /// 拥有新会话的已索引项目。
    project_id: String,
    /// Display title of the source at the captured revision.
    /// 捕获修订中来源会话的展示标题。
    title: String,
    /// Editable transcript of text visible to the user.
    /// 用户可见正文的可编辑问答。
    text: String,
}

/// Reads the source's exact published history and prepares an editable plain-text transcript.
/// 读取来源会话的精确已发布历史并准备可编辑的纯文本问答。
/// Returns the source's project and title, together with only human prompts and assistant text.
/// 返回来源项目与标题，以及仅包含人工提示词和助手正文的问答文本。
fn recovery_conversation_text(
    source: &crate::session_runtime_registry_v1::SessionHandle,
) -> Result<ReasoningRecoveryDraft, String> {
    use vulcan_session_core::v1::ids::Seq;
    // Read display history independently of whether the original Provider projection is replayable.
    // 独立读取展示历史，无论原供应商投影是否可以回放。
    source.flush_if_dirty().map_err(|error| error.to_string())?;
    let locator = source
        .storage_locator()
        .map_err(|error| error.to_string())?;
    let (metadata, _, cleaned) = locator
        .read_cleaned_history_snapshot()
        .map_err(|error| error.to_string())?;
    let events = if metadata.id_frontier.next_seq > 1 {
        let events = locator
            .load_event_range(
                Seq::try_new(1).map_err(|error| error.to_string())?,
                Seq::try_new(metadata.id_frontier.next_seq - 1)
                    .map_err(|error| error.to_string())?,
            )
            .map_err(|error| error.to_string())?;
        if events.state.segment_generation != metadata.segment_generation
            || events.state.document_revision != metadata.document_revision
            || events.state.next_seq != metadata.id_frontier.next_seq
        {
            return Err(String::from(
                "The source conversation changed while preparing recovery. Try again.",
            ));
        }
        events.events
    } else {
        Vec::new()
    };
    let text = recovery_transcript(&events, &cleaned, metadata.cleaned_history.as_ref());
    Ok(ReasoningRecoveryDraft {
        project_id: locator.project_id().to_owned(),
        title: metadata.title,
        text,
    })
}

/// Formats the published display questions and answers while omitting auxiliary compaction output.
/// 格式化已发布的展示问答，并排除辅助压缩输出。
/// The publication identifies ledger rows replaced by cleaned history; the result is editable draft text.
/// 历史发布记录标识已被精简历史替换的账本行；返回可编辑草稿文本。
fn recovery_transcript(
    events: &[vulcan_session_core::v1::event::ConversationEvent],
    cleaned: &vulcan_session_core::v1::history_cleanup::CleanedHistory,
    publication: Option<&vulcan_session_core::v1::history_cleanup::HistoryPublication>,
) -> String {
    use vulcan_session_core::v1::event::{
        ApiPurposeKind, EventBody, EventVisibility, UserInputSource,
    };
    // Both durable API facts identify the same compaction group, just as in the timeline.
    // 与时间线一致，两种可靠 API 记录均可标识同一个压缩组。
    let compaction_calls = events
        .iter()
        .filter_map(|event| match &event.event {
            EventBody::ApiStarted(start) if start.purpose == ApiPurposeKind::Compaction => {
                Some(start.api_call_id)
            }
            EventBody::ApiStats(stats) if stats.purpose == ApiPurposeKind::Compaction => {
                Some(stats.api_call_id)
            }
            _ => None,
        })
        .collect::<BTreeSet<_>>();
    // entries preserve the published display history and exclude the ledger rows it replaces.
    // entries 保留已发布的展示历史，并排除由它替代的账本条目。
    let mut entries = Vec::new();
    for turn in &cleaned.turns {
        for input in &turn.inputs {
            if !input.text.trim().is_empty() {
                entries.push(format!("User:\n{}", input.text));
            }
        }
        if let Some(answer) = &turn.answer
            && !answer.text.trim().is_empty()
        {
            entries.push(format!("Assistant:\n{}", answer.text));
        }
    }
    for event in events {
        if event.visibility == EventVisibility::HostOnly
            || publication.is_some_and(|history| {
                history
                    .ranges
                    .iter()
                    .any(|range| range.from <= event.seq && event.seq <= range.through)
            })
        {
            continue;
        }
        let (role, text) = match &event.event {
            EventBody::UserInput(input) if input.input_source != UserInputSource::AgentMessage => {
                ("User", &input.text)
            }
            EventBody::AssistantText(answer) if !compaction_calls.contains(&answer.api_call_id) => {
                ("Assistant", &answer.text)
            }
            _ => continue,
        };
        if !text.trim().is_empty() {
            entries.push(format!("{role}:\n{text}"));
        }
    }
    entries.join("\n\n")
}

/// Durably clears a session window selection so the session follows its (new) model.
/// 持久清除会话窗口选择，使会话跟随其（新）模型。
fn release_session_window_selection_v1(
    handle: &crate::session_runtime_registry_v1::SessionHandle,
    now_ms: i64,
) -> Result<(), String> {
    use crate::session_runtime_registry_v1::{
        SessionFlushReason, SessionMutationAdmission, SessionMutationChange,
    };
    handle
        .mutate_durable_if_changed(
            SessionMutationAdmission::MetadataOnly,
            SessionFlushReason::MetadataChanged,
            move |document| {
                Ok(if document.set_context_window_selection(None, now_ms) {
                    SessionMutationChange::Changed(())
                } else {
                    SessionMutationChange::Unchanged(())
                })
            },
        )
        .map(|_| ())
        .map_err(|error| format!("Failed to release the V1 context compaction window: {error}"))
}

/// Reports whether a model switch must release the session window back to following the model.
/// 报告一次模型切换是否必须把会话窗口释放回跟随模型。
///
/// `nodes` resolves node selections to tokens; `selection` is the session's current window;
/// `target_limit` is the target model's declared window, where `None` cannot hold any lock.
/// `nodes` 把节点选择解析为 Token；`selection` 是会话当前窗口；`target_limit` 是目标模型声明的窗口，
/// 为 `None` 时不能保留任何锁定。
fn model_switch_releases_window_selection(
    nodes: &vulcan_provider_adapters::ContextCompactionWindowConfiguration,
    selection: Option<vulcan_ai_contract::ContextWindowSelection>,
    target_limit: Option<u64>,
) -> Result<bool, String> {
    let Some(selection) = selection else {
        return Ok(false);
    };
    let tokens = nodes.tokens_for_selection(selection)?;
    Ok(!target_limit
        .is_some_and(|limit| vulcan_ai_contract::context_window_fits_model(tokens, limit)))
}

/// Reports whether current session context cannot fit the target model's real maximum window.
/// 报告当前会话上下文是否无法放入目标模型的真实最大窗口。
///
/// `active_context_tokens` is the latest live or reconstructed session budget; `target_limit`
/// is the target model's declared capability.
/// `active_context_tokens` 是最新实时或重建会话预算；`target_limit` 是目标模型声明的能力。
fn model_switch_exceeds_target_context_limit(
    active_context_tokens: usize,
    target_limit: u64,
) -> bool {
    match u64::try_from(active_context_tokens) {
        Ok(active_context_tokens) => active_context_tokens >= target_limit,
        Err(_) => true,
    }
}

/// Reports whether one exact provider-model-account selection is still executable.
/// 报告一个精确的供应商、模型、账号选择是否仍可执行。
///
/// # Parameters
/// 参数
/// `runtime` supplies the authoritative scoped access and lease validation services.
/// `runtime` 提供权威的作用域访问与租约校验服务。
/// `configuration` owns model access and connections; `catalogs` owns process-local models; `selection`
/// identifies the exact persisted choice.
/// `configuration` 持有模型访问与连接；`catalogs` 持有进程内模型；`selection` 标识精确持久化选择。
///
/// # Returns
/// 返回值
/// `true` only when the exact connection, provider, scoped enabled state, and text conversation
/// model remain available; runtime snapshot failures are returned explicitly.
/// 仅当精确连接、供应商、作用域启用状态及文本会话模型仍可用时返回 `true`；运行时快照失败会显式返回。
fn model_selection_is_available(
    runtime: &PublicAiRuntime,
    configuration: &PersistedAiConfiguration,
    catalogs: &BTreeMap<String, ConnectionModelCatalog>,
    selection: &ActiveAiModelSelection,
) -> Result<bool, String> {
    let Some(connection) = configuration
        .connection_graph
        .connections
        .get(selection.connection_id.as_str())
    else {
        return Ok(false);
    };
    if connection.provider_id != selection.provider_id
        || !configuration.connection_is_enabled(selection.connection_id.as_str())
        || configuration.connection_is_pending_validation(selection.connection_id.as_str())
        || !configuration.connection_model_is_enabled(
            selection.connection_id.as_str(),
            selection.model_id.as_str(),
        )
    {
        return Ok(false);
    }
    if !runtime.model_is_enabled_for_connection(
        configuration,
        selection.connection_id.as_str(),
        selection.model_id.as_str(),
    )? {
        return Ok(false);
    }
    Ok(catalogs
        .get(selection.connection_id.as_str())
        .is_some_and(|catalog| {
            catalog.models.iter().any(|model| {
                model.id == selection.model_id
                    && vulcan_provider_adapters::model_supports_text_conversation(
                        &model.capabilities,
                    )
            })
        }))
}

/// Resolves the persisted active model or the first stable enabled model as a fallback.
/// 解析持久化当前模型；若其失效，则回退到稳定排序的首个启用模型。
///
/// # Parameters
/// 参数
/// `runtime` validates model access; `configuration` supplies the active choice; `catalogs` supplies exact account inventory.
/// `runtime` 校验模型访问；`configuration` 提供当前选择；`catalogs` 提供精确账号目录。
///
/// # Returns
/// 返回值
/// Returns the available active route or the stable first enabled route, with failures propagated.
/// 返回可用当前路由或稳定首个启用路由，并显式传播失败。
#[cfg(test)]
fn preferred_fallback_model_selection(
    runtime: &PublicAiRuntime,
    configuration: &PersistedAiConfiguration,
    catalogs: &BTreeMap<String, ConnectionModelCatalog>,
) -> Result<Option<ActiveAiModelSelection>, String> {
    if let Some(selection) = configuration.active.as_ref()
        && model_selection_is_available(runtime, configuration, catalogs, selection)?
    {
        return Ok(Some(selection.clone()));
    }
    first_enabled_model_selection(runtime, configuration, catalogs)
}

/// Rebinds an invalid global account to the same model before considering a stable fallback.
/// 全局账号失效时先重绑同一模型，再考虑稳定替代项。
///
/// # Parameters
/// 参数
/// `runtime` validates model access; `configuration` owns the mutable global choice; `catalogs` supplies account inventory.
/// `runtime` 校验模型访问；`configuration` 持有可变全局选择；`catalogs` 提供账号目录。
///
/// # Returns
/// 返回值
/// Keeps a valid or absent global choice unchanged; otherwise rebinds the same model before stable fallback.
/// 保留有效或不存在的全局选择；否则先重绑同一模型，再选择稳定替代项。
pub(super) fn ensure_active_model_selection(
    runtime: &PublicAiRuntime,
    configuration: &mut PersistedAiConfiguration,
    catalogs: &BTreeMap<String, ConnectionModelCatalog>,
) -> Result<(), String> {
    // activeSelection is cloned so the invalid exact account can be replaced without extending
    // an immutable borrow of the configuration.
    // activeSelection 通过克隆避免在替换无效精确账号时延长配置的不可变借用。
    let Some(active_selection) = configuration.active.clone() else {
        return Ok(());
    };
    if model_selection_is_available(runtime, configuration, catalogs, &active_selection)? {
        return Ok(());
    }
    // sameModelSelection preserves the user's model choice when another credential account still
    // exposes it; only a provider/model disappearance falls back to the first enabled model.
    // sameModelSelection 在其他凭据账号仍公开该模型时保留用户模型选择；只有供应商/模型消失时
    // 才回退到首个启用模型。
    let same_model_selection = preferred_available_connection_for_model(
        runtime,
        configuration,
        catalogs,
        active_selection.provider_id.as_str(),
        active_selection.model_id.as_str(),
    )?;
    configuration.active = match same_model_selection {
        Some(selection) => Some(selection),
        None => first_enabled_model_selection(runtime, configuration, catalogs)?,
    };
    Ok(())
}

/// Resolves the preferred available credential for one existing provider/model choice.
/// 为一个既有供应商/模型选择解析首选的可用凭据。
///
/// # Parameters
/// 参数
/// `runtime` validates provider-level access, `configuration` owns account preferences,
/// `catalogs` is the effective account inventory, and the identifiers name the model.
/// `runtime` 校验供应商级访问，`configuration` 持有账号偏好，`catalogs` 是有效账号目录，
/// 两个标识用于指定模型。
///
/// # Returns
/// 返回值
/// The exact preferred available selection, or `None` when no account exposes the model.
/// 返回精确的首选可用选择；没有账号公开该模型时返回 `None`。
fn preferred_available_connection_for_model(
    runtime: &PublicAiRuntime,
    configuration: &PersistedAiConfiguration,
    catalogs: &BTreeMap<String, ConnectionModelCatalog>,
    provider_id: &str,
    model_id: &str,
) -> Result<Option<ActiveAiModelSelection>, String> {
    // eligibleCatalogs excludes credentials that cannot participate in normal conversation routing.
    // eligibleCatalogs 排除不能参与常规会话路由的凭据。
    let mut eligible_catalogs = catalogs.clone();
    eligible_catalogs.retain(|connection_id, _| {
        configuration.connection_is_enabled(connection_id.as_str())
            && !configuration.connection_is_pending_validation(connection_id.as_str())
    });
    let eligible_catalogs =
        vulcan_provider_adapters::RuntimeConnectionCatalogs::from_snapshot(eligible_catalogs);
    // modelExists proves resolveConnection has a valid deterministic candidate rather than
    // converting its no-candidate error into control flow.
    // modelExists 先证明 resolveConnection 存在确定候选，避免把无候选错误当作控制流吞掉。
    let model_exists = configuration
        .connection_graph
        .connections
        .values()
        .filter(|connection| connection.provider_id == provider_id)
        .any(|connection| {
            eligible_catalogs
                .get(connection.id.as_str())
                .is_some_and(|catalog| catalog.models.iter().any(|model| model.id == model_id))
        });
    if !model_exists {
        return Ok(None);
    }
    let connection = configuration.connection_graph.resolve_connection(
        provider_id,
        model_id,
        &eligible_catalogs,
    )?;
    let selection = ActiveAiModelSelection {
        provider_id: provider_id.to_string(),
        model_id: model_id.to_string(),
        connection_id: connection.id.clone(),
    };
    model_selection_is_available(runtime, configuration, catalogs, &selection)
        .map(|available| available.then_some(selection))
}

/// Preserves every explicitly selected session model across catalog-only reconciliation.
/// 在仅目录协调期间保留每个显式选择的会话模型。
///
/// # Parameters
/// 参数
/// `workspace` owns active and archived session runtime selections; the remaining arguments identify
/// the catalog generation that must not rewrite those user-owned tuples.
/// `workspace` 持有活动及归档会话运行态选择；其余参数标识不得改写这些用户自有三元组的目录代际。
///
/// # Returns
/// 返回值
/// An unchanged detached workspace candidate and an empty changed-session set.
/// 返回一份未改写的独立工作区候选与空的会话变更集合。
pub(super) fn plan_reconciled_session_model_selections(
    workspace: vulcan_workspace_store::workspace_store::WorkspaceSnapshot,
    _runtime: &PublicAiRuntime,
    _configuration: &PersistedAiConfiguration,
    _catalogs: &BTreeMap<String, ConnectionModelCatalog>,
) -> Result<
    (
        vulcan_workspace_store::workspace_store::WorkspaceSnapshot,
        BTreeSet<crate::SessionId>,
    ),
    String,
> {
    // Catalog refresh is observational for established sessions. An unavailable exact tuple is
    // hidden by projection and requires explicit reselection; it is never rewritten to another
    // provider, account, or model.
    // 对已有会话而言，目录刷新只负责观测。不可用的精确三元组由投影隐藏并要求显式重选，
    // 绝不会被改写成其他供应商、账号或模型。
    Ok((workspace, BTreeSet::new()))
}

/// Applies observational catalog reconciliation without rewriting explicit session selections.
/// 应用仅观测的目录协调，不改写显式会话选择。
///
/// # Parameters
/// 参数
/// `runtime` supplies the authoritative scoped access and lease validation services.
/// `runtime` 提供权威的作用域访问与租约校验服务。
/// `workspace` owns active and archived session runtime selections; `configuration` and `catalogs`
/// identify the observed generation whose availability is handled by projection.
/// `workspace` 持有活动及归档会话运行态选择；`configuration` 与 `catalogs` 标识由投影处理
/// 可用性的观测代际。
///
/// # Returns
/// 返回值
/// An empty changed-session set while preserving every exact tuple. Any planning or lease-lock
/// failure leaves the caller's workspace unchanged.
/// 返回空的会话变更集合并保留每个精确三元组；规划或租约锁失败时，调用方工作区保持不变。
#[cfg(test)]
pub(crate) fn reconcile_missing_session_model_selections(
    workspace: &mut vulcan_workspace_store::workspace_store::WorkspaceSnapshot,
    runtime: &PublicAiRuntime,
    configuration: &PersistedAiConfiguration,
    catalogs: &BTreeMap<String, ConnectionModelCatalog>,
) -> Result<BTreeSet<crate::SessionId>, String> {
    // plannedWorkspace is detached until every fallible lease operation succeeds.
    // plannedWorkspace 在全部可失败租约操作成功前保持独立。
    let (planned_workspace, changed_session_ids) = plan_reconciled_session_model_selections(
        workspace.clone(),
        runtime,
        configuration,
        catalogs,
    )?;
    // leaseScopeIds materializes stable strings for one exact absence/exclusion transaction.
    // leaseScopeIds 为一次精确的缺失校验/排除事务物化稳定字符串。
    let lease_scope_ids = changed_session_ids
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>();
    // leaseGuard prevents a concurrent turn from installing a route between planning and commit.
    // leaseGuard 防止并发回合在规划与提交之间安装路由。
    let _lease_guard = runtime.acquire_session_selection_lease_absence_guard(&lease_scope_ids)?;
    *workspace = planned_workspace;
    Ok(changed_session_ids)
}

/// Selects the first stable enabled provider-model-account tuple from runtime catalogs.
/// 从运行时目录选择首个稳定的已启用供应商模型账号组合。
///
/// # Parameters
/// 参数
/// `runtime` supplies the authoritative scoped access and lease validation services.
/// `runtime` 提供权威的作用域访问与租约校验服务。
/// `configuration` owns model access and connections; `catalogs` owns process-local models.
/// `configuration` 持有模型访问与连接；`catalogs` 持有进程内模型。
///
/// # Returns
/// 返回值
/// The lexicographically first enabled tuple, `None` when no model remains, or an explicit runtime
/// snapshot error.
/// 返回按字典序排列的首个启用组合、没有剩余模型时返回 `None`，或显式运行时快照错误。
pub(super) fn first_enabled_model_selection(
    runtime: &PublicAiRuntime,
    configuration: &PersistedAiConfiguration,
    catalogs: &BTreeMap<String, ConnectionModelCatalog>,
) -> Result<Option<ActiveAiModelSelection>, String> {
    let mut candidates = Vec::new();
    for connection in configuration.connection_graph.connections.values() {
        if !configuration.connection_is_enabled(connection.id.as_str())
            || configuration.connection_is_pending_validation(connection.id.as_str())
        {
            continue;
        }
        let Some(catalog) = catalogs.get(connection.id.as_str()) else {
            continue;
        };
        for model in &catalog.models {
            if runtime.model_is_enabled_for_connection(
                configuration,
                connection.id.as_str(),
                model.id.as_str(),
            )? && configuration
                .connection_model_is_enabled(connection.id.as_str(), model.id.as_str())
                && vulcan_provider_adapters::model_supports_text_conversation(&model.capabilities)
            {
                candidates.push(ActiveAiModelSelection {
                    provider_id: connection.provider_id.clone(),
                    model_id: model.id.clone(),
                    connection_id: connection.id.clone(),
                });
            }
        }
    }
    candidates.sort_by(|left, right| {
        left.provider_id
            .cmp(&right.provider_id)
            .then_with(|| left.model_id.cmp(&right.model_id))
            .then_with(|| left.connection_id.cmp(&right.connection_id))
    });
    Ok(candidates.into_iter().next())
}

/// Selects an enabled replacement while preferring the same provider and model on another account.
/// 选择一个已启用替代项，并优先保留相同供应商与模型的其他账号。
///
/// # Parameters
/// 参数
/// `runtime` supplies the authoritative scoped access and lease validation services.
/// `runtime` 提供权威的作用域访问与租约校验服务。
/// `configuration` and `catalogs` describe the candidate state; `provider_id` and `model_id`
/// identify the user's current model intent.
/// `configuration` 与 `catalogs` 描述候选状态；`provider_id` 与 `model_id` 标识用户当前模型意图。
///
/// # Returns
/// 返回值
/// The first same-model account, otherwise the stable global fallback; scoped runtime failures are
/// returned explicitly.
/// 返回首个同模型账号，否则返回稳定的全局降级项；作用域运行时失败会显式返回。
pub(super) fn preferred_replacement_model_selection(
    runtime: &PublicAiRuntime,
    configuration: &PersistedAiConfiguration,
    catalogs: &BTreeMap<String, ConnectionModelCatalog>,
    provider_id: &str,
    model_id: &str,
) -> Result<Option<ActiveAiModelSelection>, String> {
    let mut same_model_candidates = Vec::new();
    for connection in configuration
        .connection_graph
        .connections
        .values()
        .filter(|connection| connection.provider_id == provider_id)
    {
        if !configuration.connection_is_enabled(connection.id.as_str())
            || configuration.connection_is_pending_validation(connection.id.as_str())
            || !runtime.model_is_enabled_for_connection(
                configuration,
                connection.id.as_str(),
                model_id,
            )?
            || !configuration.connection_model_is_enabled(connection.id.as_str(), model_id)
        {
            continue;
        }
        let supports_model = catalogs.get(connection.id.as_str()).is_some_and(|catalog| {
            catalog.models.iter().any(|model| {
                model.id == model_id
                    && vulcan_provider_adapters::model_supports_text_conversation(
                        &model.capabilities,
                    )
            })
        });
        if supports_model {
            same_model_candidates.push(ActiveAiModelSelection {
                provider_id: provider_id.to_string(),
                model_id: model_id.to_string(),
                connection_id: connection.id.clone(),
            });
        }
    }
    same_model_candidates.sort_by(|left, right| left.connection_id.cmp(&right.connection_id));
    if let Some(selection) = same_model_candidates.into_iter().next() {
        return Ok(Some(selection));
    }
    first_enabled_model_selection(runtime, configuration, catalogs)
}

/// Revokes exact loaded-session leases for one credential and an optional model.
/// 为一个凭据及可选模型撤销已加载会话的精确租约。
///
/// # Parameters
/// 参数
/// `workspace` is the detached loaded-session candidate; `connection_id` selects the affected account;
/// `model_id` narrows revocation to one model when present.
/// `workspace` 是独立的已加载会话候选；`connection_id` 选择受影响账号；
/// 存在 `model_id` 时将撤销范围收窄到一个模型。
///
/// # Returns
/// 返回值
/// The complete active and archived session set whose exact connection route was revoked.
/// 返回精确连接路由已被撤销的完整活动与归档会话集合。
pub(super) fn reconcile_disabled_connection_sessions(
    workspace: &mut vulcan_workspace_store::workspace_store::WorkspaceSnapshot,
    connection_id: &str,
    model_id: Option<&str>,
) -> BTreeSet<crate::SessionId> {
    let mut changed_session_ids = reconcile_explicitly_revoked_session_model_selections(
        workspace,
        |_session_id, runtime_state| {
            let exact_connection =
                runtime_state.active_connection_id.as_deref() == Some(connection_id);
            let exact_model = model_id
                .is_none_or(|model_id| runtime_state.active_model_id.as_deref() == Some(model_id));
            exact_connection && exact_model
        },
    );
    // revokePending removes future authority for the disabled connection even when the current
    // session route belongs to another account and therefore keeps its live lease.
    // revokePending 即使当前会话路由属于另一个账号并保留其活动租约，也会移除已停用连接的未来权限。
    let mut revoke_pending = |states: &mut BTreeMap<
        crate::SessionId,
        vulcan_workbench_model::SessionRuntimeStateEntry,
    >| {
        for (session_id, runtime_state) in states.iter_mut() {
            let pending_matches =
                runtime_state
                    .pending_model_selection
                    .as_ref()
                    .is_some_and(|selection| {
                        selection.connection_id == connection_id
                            && model_id
                                .is_none_or(|model_id| selection.model_id.as_str() == model_id)
                    });
            if pending_matches {
                runtime_state.pending_model_selection = None;
                changed_session_ids.insert(*session_id);
            }
        }
    };
    revoke_pending(&mut workspace.session_runtime_state);
    revoke_pending(&mut workspace.archived_session_runtime_state);
    changed_session_ids
}

/// Revokes process-local route leases without rewriting exact session-owned route facts.
/// 撤销进程内路由租约，同时不改写会话持有的精确路由事实。
///
/// # Parameters
/// 参数
/// `workspace` is the detached candidate; `matches` identifies the complete set whose current
/// route authority was revoked.
/// `workspace` 是独立候选；`matches` 标识当前路由权威已被撤销的完整会话集合。
///
/// # Returns
/// 返回值
/// The exact active and archived session identifiers whose process-local lease was revoked.
/// 返回进程内租约已被撤销的精确活动及归档会话标识集合。
pub(super) fn reconcile_explicitly_revoked_session_model_selections<Matches>(
    workspace: &mut vulcan_workspace_store::workspace_store::WorkspaceSnapshot,
    matches: Matches,
) -> BTreeSet<crate::SessionId>
where
    Matches: Fn(crate::SessionId, &vulcan_workbench_model::SessionRuntimeStateEntry) -> bool,
{
    // changedSessionIds records the complete lease-revocation and persistence scope.
    // changedSessionIds 记录完整租约撤销与持久化范围。
    let mut changed_session_ids = BTreeSet::new();
    // reconcileStates applies the same closed transition to active and archived stores.
    // reconcileStates 对活动与归档存储应用相同的封闭转换。
    let mut reconcile_states = |states: &mut BTreeMap<
        crate::SessionId,
        vulcan_workbench_model::SessionRuntimeStateEntry,
    >| {
        for (session_id, runtime_state) in states.iter_mut() {
            if !matches(*session_id, runtime_state) {
                continue;
            }
            // The exact V1 route is user-owned and may only change through an explicit pending
            // request selection at an admitted user-input or Continue boundary. Revocation removes only the
            // process-local lease so projection becomes unavailable and requires reselection.
            // 精确 V1 路由由用户持有，只能通过显式待生效请求在已准入用户输入或 Continue 边界修改。
            // 撤销仅移除进程内租约，使投影变为不可用并要求用户重新选择。
            runtime_state.provider_route_lease = None;
            changed_session_ids.insert(*session_id);
        }
    };
    reconcile_states(&mut workspace.session_runtime_state);
    reconcile_states(&mut workspace.archived_session_runtime_state);
    changed_session_ids
}

#[cfg(test)]
mod tests;
