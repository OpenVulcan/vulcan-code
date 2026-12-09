//! MCP service: the kernel backend behind `/mcp` and the settings RPCs that manage its clients.
//! MCP 服务：`/mcp` 背后的内核后端，以及管理其客户端的设置 RPC。
//!
//! External AI clients authenticate with per-client bearer tokens whose SHA-256 digests live in
//! the global configuration. Each client carries its own session and media grants; the protocol
//! surface itself lives in `vulcan-mcp-service`.
//! 外部 AI 客户端使用逐客户端 Bearer 令牌鉴权，令牌的 SHA-256 摘要保存在全局配置中。每个客户端
//! 拥有各自的会话与媒体授权；协议表面本身位于 `vulcan-mcp-service`。

mod backend;
mod call_log;
mod contexts;
pub(crate) mod lan;
mod managed;
mod transcript;
mod workspace_tools;

use std::collections::BTreeSet;
use std::net::IpAddr;
use std::sync::Arc;

use tokio::sync::oneshot;
use vulcan_mcp_service::{McpServer, issue_client_token};
use vulcan_provider_adapters::{AvailableProviderToolTarget, ManifestSourceLayer};
use vulcan_provider_config::provider_config::{
    MAX_MCP_CLIENT_MEDIA_TARGETS, MAX_MCP_CLIENT_NAME_CHARS, MAX_MCP_CLIENT_PROJECTS,
    MAX_MCP_SERVICE_CLIENTS, McpMediaTargetGrant, McpProjectScope, McpServiceClient,
    McpSessionGrant, PersistedMcpServiceConfiguration, normalize_mcp_service_configuration,
    validate_mcp_service_lan_ip,
};
use vulcan_service_api::{
    McpMediaTargetCandidate, McpMediaTargetEntry, McpProjectScopeEntry,
    McpServiceClientSaveRequest, McpServiceClientSummary, McpServiceIssuedToken, McpServiceLimits,
    McpServiceSnapshot, McpSessionGrantEntry, ServiceEventEmitter,
};
use vulcan_service_host::MCP_SERVICE_HTTP_PATH;

use crate::SharedServiceBridgeState;
use crate::service_state_access::{
    ProviderConfigurationTransaction, begin_provider_configuration_transaction,
    mutate_provider_configuration, provider_configuration_from_state,
};

pub(crate) use backend::KernelMcpBackend;

/// Lists local MCP audit records for the settings surface.
/// 为设置界面列出本地 MCP 审计记录。
pub(crate) async fn service_mcp_call_logs(
    query: vulcan_service_api::McpCallLogQuery,
) -> Result<serde_json::Value, String> {
    call_log::list(&contexts::storage_root()?, query).await
}

/// Reads one explicitly opened local audit record.
/// 读取一条显式打开的本地审计记录。
pub(crate) async fn service_mcp_call_detail(id: i64) -> Result<serde_json::Value, String> {
    call_log::detail(&contexts::storage_root()?, id).await
}

/// Returns the process MCP server, creating it on first use.
/// 返回进程内的 MCP 服务器，首次使用时创建。
///
/// # Parameters
/// 参数
/// `app` and `state` are the kernel authorities the backend submits and reads through.
/// `app` 与 `state` 是后端提交与读取所经由的内核权威。
pub(crate) fn install_mcp_server(
    app: ServiceEventEmitter,
    state: &SharedServiceBridgeState,
) -> Result<Arc<McpServer>, String> {
    install_mcp_server_in(app, state, contexts::storage_root()?)
}

/// Installs the endpoint with an explicit profile storage directory.
/// 使用明确的配置环境存储目录安装端点。
pub(crate) fn install_mcp_server_in(
    app: ServiceEventEmitter,
    state: &SharedServiceBridgeState,
    storage_root: std::path::PathBuf,
) -> Result<Arc<McpServer>, String> {
    let mut guard = state
        .lock()
        .map_err(|error| format!("failed to lock service state: {error}"))?;
    if let Some(server) = guard.mcp_server.as_ref() {
        return Ok(Arc::clone(server));
    }
    let backend = KernelMcpBackend::new(app, Arc::downgrade(state), storage_root);
    let server = Arc::new(McpServer::new(
        Arc::new(backend),
        vulcan_product_info::version(),
    ));
    guard.mcp_server = Some(Arc::clone(&server));
    Ok(server)
}

/// Returns the settings snapshot.
/// 返回设置快照。
pub(crate) async fn service_mcp_service_snapshot(
    state: SharedServiceBridgeState,
) -> Result<McpServiceSnapshot, String> {
    let configuration = provider_configuration_from_state(&state)?;
    snapshot(&state, &configuration.mcp_service).await
}

/// Turns the endpoint on or off without touching any client.
/// 开启或关闭端点，不改动任何客户端。
pub(crate) async fn service_set_mcp_service_enabled(
    state: SharedServiceBridgeState,
    enabled: bool,
) -> Result<McpServiceSnapshot, String> {
    // The master switch also controls whether the saved LAN address listens.
    // 总开关同时控制已保存的局域网地址是否监听。
    let saved = save_endpoint_configuration(&state, |configuration| {
        configuration.enabled = enabled;
    })
    .await?;
    if !enabled && let Some(server) = installed_mcp_server(&state)? {
        for client in &saved.clients {
            server.retire_external_client(&client.id).await;
        }
    }
    snapshot(&state, &saved).await
}

/// Saves `lan_ip` for this service `state`; `None` removes the additional listener.
/// 为本服务 `state` 保存 `lan_ip`，`None` 表示移除附加监听器。
/// Returns settings with the active endpoint after persistence and binding succeed.
/// 持久化及绑定成功后返回包含活动端点的设置。
pub(crate) async fn service_set_mcp_service_lan_ip(
    state: SharedServiceBridgeState,
    lan_ip: Option<IpAddr>,
) -> Result<McpServiceSnapshot, String> {
    if let Some(ip) = lan_ip {
        validate_mcp_service_lan_ip(ip)?;
    }
    // Prepare an active address before saving so a failed edit cannot displace a working listener.
    // 保存前准备活动地址，确保编辑失败不会取代可用监听器。
    let saved = save_endpoint_configuration(&state, |configuration| {
        configuration.lan_ip = lan_ip;
    })
    .await?;
    snapshot(&state, &saved).await
}

/// Applies `change` to the MCP endpoint settings in the latest configuration held by `state`.
/// 将 `change` 应用到 `state` 持有的最新 MCP 端点配置。
/// Returns the saved settings after activating the prepared listener and releasing any retired socket.
/// 激活已准备的监听器并释放已停用的套接字后返回保存的设置。
async fn save_endpoint_configuration(
    state: &SharedServiceBridgeState,
    change: impl FnOnce(&mut PersistedMcpServiceConfiguration),
) -> Result<PersistedMcpServiceConfiguration, String> {
    // Share the same serialization and persistence as client and Provider settings writes.
    // 与客户端及 Provider 设置写入共用序列化和持久化事务。
    let transaction = begin_provider_configuration_transaction().await;
    // Publish the runtime and listener together, then release the service lock before awaiting socket closure.
    // 一并发布运行时与监听器，并在等待套接字关闭前释放服务锁。
    let (saved, retired_socket) = apply_mcp_endpoint_configuration(&transaction, state, change)?;
    if let Some(retired_socket) = retired_socket {
        // Keep the transaction until the port is reusable, even if the RPC caller disconnects.
        // 即使 RPC 客户端断开，也保留事务直到端口可再次绑定。
        tokio::spawn(async move {
            let _ = retired_socket.await;
            drop(transaction);
        })
        .await
        .map_err(|error| format!("Failed to confirm MCP LAN socket closure: {error}"))?;
    }
    Ok(saved)
}

/// Uses `transaction` to persist `change` in `state` and publish its prepared listener.
/// 使用 `transaction` 持久化 `state` 中的 `change`，并发布已准备的监听器。
/// Returns the saved settings and, if a socket was retired, its release receipt.
/// 返回保存的设置，若有已停用的套接字，同时返回释放回执。
fn apply_mcp_endpoint_configuration(
    transaction: &ProviderConfigurationTransaction,
    state: &SharedServiceBridgeState,
    change: impl FnOnce(&mut PersistedMcpServiceConfiguration),
) -> Result<
    (
        PersistedMcpServiceConfiguration,
        Option<oneshot::Receiver<()>>,
    ),
    String,
> {
    // Keep configuration, listener preparation, and publication ordered under the service lock.
    // 在服务锁内保持配置、监听器准备及发布顺序一致。
    let mut guard = state.lock().map_err(|error| error.to_string())?;
    if guard.service_lifecycle_state.shutdown_drain_active
        || guard.service_lifecycle_state.http_bridge_failed
    {
        return Err(String::from(
            "The MCP endpoint cannot be changed while Core is shutting down or its HTTP bridge is unavailable.",
        ));
    }
    // Borrow the runtime configuration and the listener owner as independent service fields.
    // 分别借用独立的运行时配置字段和监听器所有者字段。
    let crate::ServiceBridgeState {
        agent_runtime,
        mcp_lan_endpoint,
        ..
    } = &mut *guard;
    // The installed runtime is the authority for this global settings transaction.
    // 已安装运行时是此次全局设置事务的权威。
    let runtime = agent_runtime
        .as_mut()
        .ok_or("The agent runtime is not ready.")?;
    // The complete draft preserves concurrently configured clients and other settings.
    // 完整草稿保留并行配置的客户端和其他设置。
    let mut configuration = runtime.provider_configuration.clone();
    change(&mut configuration.mcp_service);
    // A disabled service may retain an IP without binding it.
    // 停用的服务可以保留 IP 而不绑定。
    let desired_ip = configuration.mcp_service.active_lan_ip();
    // A prepared socket is dropped if persistence fails, before any listener changes.
    // 持久化失败时释放已准备的套接字，现有监听器不发生变化。
    let prepared = match mcp_lan_endpoint.as_mut() {
        Some(endpoint) => {
            // Reserve the address with the actual Core HTTP port while the old listener is still serving.
            // 在旧监听器仍提供服务时，用 Core 的实际 HTTP 端口预留地址。
            let binding = endpoint.prepare(desired_ip)?;
            Some((endpoint, binding))
        }
        None if desired_ip.is_some() => {
            return Err(String::from("The MCP LAN listener is not available."));
        }
        None => None,
    };
    if configuration.mcp_service != runtime.provider_configuration.mcp_service {
        transaction.persist(&configuration, "Failed to save the MCP endpoint settings")?;
        runtime.provider_configuration = configuration;
    }
    // Capture release of the old socket separately from any accepted HTTP responses.
    // 分开跟踪旧套接字释放与已接收 HTTP 请求的应答。
    let retired_socket = prepared.and_then(|(endpoint, binding)| endpoint.apply(binding));
    Ok((
        runtime.provider_configuration.mcp_service.clone(),
        retired_socket,
    ))
}

/// Creates one client and returns its token, which is shown only this once.
/// 创建一个客户端并返回其令牌，令牌只展示这一次。
pub(crate) async fn service_create_mcp_client(
    state: SharedServiceBridgeState,
    request: McpServiceClientSaveRequest,
) -> Result<McpServiceIssuedToken, String> {
    if request.client_id.is_some() {
        return Err(String::from("A new MCP client must not carry a client id."));
    }
    let client_id = uuid::Uuid::new_v4().to_string();
    let issued = issue_client_token();
    validate_new_grants(&state, &request, None).await?;
    let mut client = McpServiceClient {
        id: client_id.clone(),
        name: request.name,
        token_sha256: issued.token_sha256,
        token_hint: issued.token_hint,
        created_at_ms: now_unix_millis(),
        enabled: request.enabled,
        record_calls: request.record_calls.unwrap_or(false),
        sessions: grant_from_entry(request.sessions),
        tool_ids: request.tool_ids,
        tool_project_ids: request.tool_project_ids.unwrap_or_default(),
        knowledge_libraries: request.knowledge_libraries.unwrap_or_default(),
        media_targets: request
            .media_targets
            .into_iter()
            .map(target_grant_from_entry)
            .collect(),
    };
    let saved = save_configuration(&state, move |mut next| {
        vulcan_mcp_service::reconcile_mcp_tool_selection(&mut client);
        next.clients.push(client);
        normalize_mcp_service_configuration(next)
    })
    .await?;
    Ok(McpServiceIssuedToken {
        snapshot: snapshot(&state, &saved).await?,
        client_id,
        token: issued.token,
    })
}

/// Replaces one client's name, switch, and grants; its token is unchanged.
/// 替换一个客户端的名称、开关与授权；其令牌保持不变。
pub(crate) async fn service_update_mcp_client(
    state: SharedServiceBridgeState,
    request: McpServiceClientSaveRequest,
) -> Result<McpServiceSnapshot, String> {
    let client_id = request
        .client_id
        .clone()
        .ok_or_else(|| String::from("Updating an MCP client requires its client id."))?;
    let disabled_client = (!request.enabled).then(|| client_id.clone());
    let current = provider_configuration_from_state(&state)?.mcp_service;
    validate_new_grants(
        &state,
        &request,
        Some(&current.clients[client_position(&current, &client_id)?]),
    )
    .await?;
    let saved = save_configuration(&state, move |mut next| {
        let position = client_position(&next, &client_id)?;
        let client = &mut next.clients[position];
        client.name = request.name;
        client.enabled = request.enabled;
        if let Some(record_calls) = request.record_calls {
            client.record_calls = record_calls;
        }
        client.sessions = grant_from_entry(request.sessions);
        if let Some(tool_ids) = request.tool_ids {
            client.tool_ids = Some(tool_ids);
        }
        if let Some(project_ids) = request.tool_project_ids {
            client.tool_project_ids = project_ids;
        }
        if let Some(libraries) = request.knowledge_libraries {
            client.knowledge_libraries = libraries;
        }
        vulcan_mcp_service::reconcile_mcp_tool_selection(client);
        client.media_targets = request
            .media_targets
            .into_iter()
            .map(target_grant_from_entry)
            .collect();
        normalize_mcp_service_configuration(next)
    })
    .await?;
    if let Some(id) = disabled_client
        && let Some(server) = installed_mcp_server(&state)?
    {
        server.retire_external_client(&id).await;
    }
    snapshot(&state, &saved).await
}

/// Issues a new token for one client; the previous token stops working immediately.
/// 为一个客户端签发新令牌；旧令牌立即失效。
pub(crate) async fn service_rotate_mcp_client_token(
    state: SharedServiceBridgeState,
    client_id: String,
) -> Result<McpServiceIssuedToken, String> {
    let issued = issue_client_token();
    let rotated_client_id = client_id.clone();
    let saved = save_configuration(&state, move |mut next| {
        let position = client_position(&next, &rotated_client_id)?;
        next.clients[position].token_sha256 = issued.token_sha256;
        next.clients[position].token_hint = issued.token_hint;
        normalize_mcp_service_configuration(next)
    })
    .await?;
    tracing::info!(%client_id, "External MCP client token rotated");
    Ok(McpServiceIssuedToken {
        snapshot: snapshot(&state, &saved).await?,
        client_id,
        token: issued.token,
    })
}

/// Deletes one client; its token stops working and its media jobs are cancelled.
/// 删除一个客户端；其令牌失效，其媒体任务被取消。
pub(crate) async fn service_delete_mcp_client(
    state: SharedServiceBridgeState,
    client_id: String,
) -> Result<McpServiceSnapshot, String> {
    let removed = client_id.clone();
    let saved = save_configuration(&state, move |mut next| {
        let position = client_position(&next, &client_id)?;
        next.clients.remove(position);
        Ok(next)
    })
    .await?;
    if let Some(server) = installed_mcp_server(&state)? {
        server.retire_external_client(&removed).await;
    }
    snapshot(&state, &saved).await
}

/// Reads the already installed endpoint without opening an endpoint during settings writes.
/// 读取已安装的端点，设置写入时不会新建端点。
fn installed_mcp_server(
    state: &SharedServiceBridgeState,
) -> Result<Option<Arc<McpServer>>, String> {
    state
        .lock()
        .map(|guard| guard.mcp_server.clone())
        .map_err(|error| error.to_string())
}

/// Applies one change to the MCP configuration read inside the configuration transaction, saves
/// it, and drops runtime state of removed clients.
/// 在配置事务内读取 MCP 配置并应用一次变更后保存，同时丢弃已移除客户端的运行时状态。
/// Reading inside the transaction keeps concurrent edits from overwriting each other.
/// 在事务内读取可防止并发编辑互相覆盖。
async fn save_configuration<Apply>(
    state: &SharedServiceBridgeState,
    apply: Apply,
) -> Result<PersistedMcpServiceConfiguration, String>
where
    Apply: FnOnce(
        PersistedMcpServiceConfiguration,
    ) -> Result<PersistedMcpServiceConfiguration, String>,
{
    let saved = mutate_provider_configuration(
        state,
        "Failed to save the MCP service clients",
        |configuration| {
            configuration.mcp_service = apply(configuration.mcp_service.clone())?;
            Ok(())
        },
        |guard, configuration| {
            if let Some(server) = guard.mcp_server.as_ref() {
                let live = configuration
                    .mcp_service
                    .clients
                    .iter()
                    .map(|client| client.id.as_str())
                    .collect::<Vec<_>>();
                server.retain_clients(&live);
            }
            configuration.mcp_service.clone()
        },
    )
    .await?;
    Ok(saved)
}

/// Finds one client by id.
/// 按标识查找一个客户端。
fn client_position(
    configuration: &PersistedMcpServiceConfiguration,
    client_id: &str,
) -> Result<usize, String> {
    configuration
        .clients
        .iter()
        .position(|client| client.id == client_id)
        .ok_or_else(|| format!("MCP client `{client_id}` was not found."))
}

/// Rejects grants added by this request that point at unknown projects or unavailable media
/// targets. Grants the client already held stay valid even after their target disappears, so an
/// unrelated edit never fails on stale data.
/// 拒绝本次请求新增的、指向未知项目或不可用媒体目标的授权。客户端原有的授权即使其目标已消失也
/// 仍然有效，因此无关编辑绝不会因过期数据而失败。
async fn validate_new_grants(
    state: &SharedServiceBridgeState,
    request: &McpServiceClientSaveRequest,
    previous: Option<&McpServiceClient>,
) -> Result<(), String> {
    if let Some(ids) = &request.tool_ids
        && ids
            .iter()
            .any(|id| !vulcan_mcp_service::mcp_tool_names().any(|name| name == id.trim()))
    {
        return Err("Unknown MCP tool grant.".into());
    }
    if let Some(ids) = &request.tool_project_ids {
        let guard = state.lock().map_err(|error| error.to_string())?;
        if ids.iter().any(|id| {
            !guard
                .workbench
                .projects
                .iter()
                .any(|project| project.id == id.trim())
                && !previous.is_some_and(|client| {
                    client.tool_project_ids.iter().any(|held| held == id.trim())
                })
        }) {
            return Err("An MCP tool project was not found.".into());
        }
    }
    if let Some(libraries) = &request.knowledge_libraries
        && !libraries.is_empty()
    {
        let known = knowledge_candidates(state).await?;
        if libraries.iter().any(|(id, write)| {
            !known.contains_key(id)
                && previous.and_then(|client| client.knowledge_libraries.get(id)) != Some(write)
        }) {
            return Err("An MCP knowledge library was not found.".into());
        }
    }
    if let McpProjectScopeEntry::Selected { project_ids } = &request.sessions.projects {
        let held = previous
            .map(|client| match &client.sessions.projects {
                McpProjectScope::All => BTreeSet::new(),
                McpProjectScope::Selected { project_ids } => {
                    project_ids.iter().cloned().collect::<BTreeSet<_>>()
                }
            })
            .unwrap_or_default();
        let known = {
            let guard = state
                .lock()
                .map_err(|error| format!("failed to lock service state: {error}"))?;
            guard
                .workbench
                .projects
                .iter()
                .map(|project| project.id.clone())
                .collect::<BTreeSet<_>>()
        };
        if let Some(unknown) = project_ids
            .iter()
            .map(|project_id| project_id.trim())
            .find(|project_id| !held.contains(*project_id) && !known.contains(*project_id))
        {
            return Err(format!("Project `{unknown}` was not found."));
        }
    }
    let held_targets = previous
        .map(|client| client.media_targets.clone())
        .unwrap_or_default();
    let added = request
        .media_targets
        .iter()
        .map(|entry| target_grant_from_entry(entry.clone()))
        .filter(|grant| !held_targets.contains(grant))
        .collect::<Vec<_>>();
    if added.is_empty() {
        return Ok(());
    }
    let candidates = media_candidates(state)?;
    for grant in added {
        if !candidates.iter().any(|candidate| {
            candidate.connection_id == grant.connection_id && candidate.target_id == grant.target_id
        }) {
            return Err(format!(
                "Media target `{}` is not available through account `{}`.",
                grant.target_id, grant.connection_id
            ));
        }
    }
    Ok(())
}

/// Builds the settings snapshot with endpoint, candidates, limits, and in-memory usage.
/// 构建包含端点、候选、上限与内存用量的设置快照。
async fn snapshot(
    state: &SharedServiceBridgeState,
    configuration: &PersistedMcpServiceConfiguration,
) -> Result<McpServiceSnapshot, String> {
    let (server, endpoint_url, (lan_endpoint_url, lan_bind_error)) = {
        let guard = state
            .lock()
            .map_err(|error| format!("failed to lock service state: {error}"))?;
        let endpoint_url = guard
            .webui_service_discovery
            .as_ref()
            .and_then(|discovery| {
                discovery
                    .lock()
                    .ok()
                    .map(|snapshot| snapshot.base_url.clone())
            })
            .filter(|base_url| !base_url.is_empty())
            .map(|base_url| format!("{}{MCP_SERVICE_HTTP_PATH}", base_url.trim_end_matches('/')));
        // Report only a listener for the address this configuration requests.
        // 只报告与此配置所请求地址对应的监听器。
        let lan_status = configuration
            .active_lan_ip()
            .zip(guard.mcp_lan_endpoint.as_ref())
            .map(|(ip, endpoint)| endpoint.status(ip))
            .unwrap_or_default();
        (guard.mcp_server.clone(), endpoint_url, lan_status)
    };
    // Candidates are best effort: a runtime that is still starting shows an empty list.
    // 候选为尽力而为：仍在启动的运行时显示空列表。
    let media_candidates = media_candidates(state).unwrap_or_default();
    let clients = configuration
        .clients
        .iter()
        .map(|client| {
            let usage = server
                .as_ref()
                .map(|server| server.client_usage(&client.id))
                .unwrap_or_default();
            McpServiceClientSummary {
                id: client.id.clone(),
                name: client.name.clone(),
                token_hint: client.token_hint.clone(),
                created_at_ms: client.created_at_ms,
                enabled: client.enabled,
                sessions: entry_from_grant(&client.sessions),
                media_targets: client
                    .media_targets
                    .iter()
                    .map(|grant| McpMediaTargetEntry {
                        connection_id: grant.connection_id.clone(),
                        target_id: grant.target_id.clone(),
                    })
                    .collect(),
                last_used_at_ms: usage.last_used_at_ms,
                call_count: usage.call_count,
                tool_ids: vulcan_mcp_service::mcp_client_tool_selection(client),
                record_calls: client.record_calls,
                tool_project_ids: client.tool_project_ids.clone(),
                knowledge_libraries: client.knowledge_libraries.clone(),
            }
        })
        .collect();
    Ok(McpServiceSnapshot {
        enabled: configuration.enabled,
        endpoint_url,
        lan_ip: configuration.lan_ip,
        lan_endpoint_url,
        lan_bind_error,
        clients,
        media_candidates,
        tool_candidates: vulcan_mcp_service::mcp_tool_names()
            .map(str::to_owned)
            .collect(),
        knowledge_candidates: knowledge_candidates(state).await.unwrap_or_default(),
        limits: McpServiceLimits {
            max_clients: MAX_MCP_SERVICE_CLIENTS,
            max_name_chars: MAX_MCP_CLIENT_NAME_CHARS,
            max_projects: MAX_MCP_CLIENT_PROJECTS,
            max_media_targets: MAX_MCP_CLIENT_MEDIA_TARGETS,
        },
    })
}

/// Lists the system image and video model targets that may be granted, one row per account.
/// 列出可以授权的系统图片与视频模型目标，每个账号一行。
fn media_candidates(
    state: &SharedServiceBridgeState,
) -> Result<Vec<McpMediaTargetCandidate>, String> {
    let (runtime, configuration) = crate::public_ai_runtime_and_configuration(state)?;
    let mut candidates = runtime
        .available_provider_tool_targets(&configuration)?
        .iter()
        .filter_map(|target| {
            let capability = grantable_capability(target)?;
            Some(McpMediaTargetCandidate {
                connection_id: target.connection_id.clone(),
                target_id: target.target.target_id.clone(),
                capability,
                model: vulcan_agent_runtime::model_extension_public_model_id(target),
                display_name: target.target.display_name.clone(),
                account_name: target.connection_display_name.clone(),
            })
        })
        .collect::<Vec<_>>();
    candidates.sort_by(|left, right| {
        (&left.model, &left.capability, &left.account_name).cmp(&(
            &right.model,
            &right.capability,
            &right.account_name,
        ))
    });
    Ok(candidates)
}

/// Returns the capability name when a target is a reviewed system media model extension.
/// 当目标是已审核的系统媒体模型扩展时返回其能力名称。
pub(super) fn grantable_capability(target: &AvailableProviderToolTarget) -> Option<String> {
    if target.manifest_source_layer == ManifestSourceLayer::Custom
        || target.target.contract.extension_profile.is_none()
    {
        return None;
    }
    let capability = serde_json::to_value(target.target.contract.capability)
        .ok()?
        .as_str()?
        .to_string();
    vulcan_mcp_service::MCP_MEDIA_CAPABILITIES
        .contains(&capability.as_str())
        .then_some(capability)
}

/// Converts the wire grant into the stored grant.
/// 将线上授权转换为存储授权。
fn grant_from_entry(entry: McpSessionGrantEntry) -> McpSessionGrant {
    McpSessionGrant {
        read: entry.read,
        send: entry.send,
        create: entry.create,
        stop: entry.stop,
        answer_questions: entry.answer_questions,
        projects: match entry.projects {
            McpProjectScopeEntry::All => McpProjectScope::All,
            McpProjectScopeEntry::Selected { project_ids } => {
                McpProjectScope::Selected { project_ids }
            }
        },
    }
}

/// Converts the stored grant into the wire grant.
/// 将存储授权转换为线上授权。
fn entry_from_grant(grant: &McpSessionGrant) -> McpSessionGrantEntry {
    McpSessionGrantEntry {
        read: grant.read,
        send: grant.send,
        create: grant.create,
        stop: grant.stop,
        answer_questions: grant.answer_questions,
        projects: match &grant.projects {
            McpProjectScope::All => McpProjectScopeEntry::All,
            McpProjectScope::Selected { project_ids } => McpProjectScopeEntry::Selected {
                project_ids: project_ids.clone(),
            },
        },
    }
}

/// Converts one wire media grant into the stored grant.
/// 将一个线上媒体授权转换为存储授权。
fn target_grant_from_entry(entry: McpMediaTargetEntry) -> McpMediaTargetGrant {
    McpMediaTargetGrant {
        connection_id: entry.connection_id,
        target_id: entry.target_id,
    }
}

/// Current Unix time in milliseconds.
/// 当前 Unix 毫秒时间。
fn now_unix_millis() -> u64 {
    u64::try_from(crate::current_unix_millis_value()).unwrap_or_default()
}

/// Returns active library IDs and name labels to the local MCP grant editor.
/// 向本地 MCP 授权编辑器返回活动知识库的 ID 与名称。
async fn knowledge_candidates(
    state: &SharedServiceBridgeState,
) -> Result<std::collections::BTreeMap<String, String>, String> {
    // Retain the store handle before awaiting storage.
    // 在等待存储操作前获取存储句柄。
    let controller = state
        .lock()
        .map_err(|error| error.to_string())?
        .controller_runtime
        .clone();
    let Some(controller) = controller else {
        return Ok(Default::default());
    };
    Ok(
        vulcan_workspace_store::knowledge_base::KnowledgeBaseRuntime::new(controller)
            .list_libraries(None)
            .await?
            .into_iter()
            .filter(|library| library.lifecycle_state == "active")
            .map(|library| (library.id, library.name))
            .collect(),
    )
}
