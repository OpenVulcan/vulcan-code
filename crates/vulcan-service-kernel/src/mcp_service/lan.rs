//! Lifecycle of the optional MCP-only listener on a private interface.
//! 私有网卡上可选的 MCP 专用监听器生命周期。

use std::net::{IpAddr, SocketAddr};

use tokio::{
    net::TcpListener,
    runtime::Handle,
    sync::{oneshot, watch},
    task::JoinHandle,
};
use vulcan_provider_config::config::validate_mcp_service_lan_ip;
use vulcan_service_host::{MCP_SERVICE_HTTP_PATH, WebuiMcpEndpoint, serve_mcp_lan_http_listener};

/// Owns a LAN listener on the Core HTTP port and shares the local MCP dispatcher.
/// 持有使用 Core HTTP 端口的局域网监听器，并共用本机 MCP 分发器。
pub(crate) struct McpLanEndpoint {
    // Both addresses use the same selected port, including a startup port override.
    // 两个地址使用同一个已选择的端口，包含启动时的端口覆盖。
    port: u16,
    // Register and serve sockets on the HTTP bridge runtime, including during bootstrap.
    // 包括在引导期间，均在 HTTP 桥运行时注册和服务套接字。
    runtime: Handle,
    // The shared endpoint reads current client authorization on each request.
    // 共享端点每次请求都读取客户端的当前授权。
    endpoint: WebuiMcpEndpoint,
    // Dropping the running binding retires its admission and releases its socket.
    // 丢弃运行中的绑定会关闭其准入并释放套接字。
    running: Option<RunningLanEndpoint>,
    // A startup bind failure belongs to the configured address that failed.
    // 启动绑定失败归属于发生失败的已配置地址。
    startup_error: Option<(IpAddr, String)>,
}

/// Owns one serving socket and the signal that retires it when dropped.
/// 持有一个服务套接字以及在丢弃时停用它的信号。
struct RunningLanEndpoint {
    // Exact bound address advertised to clients.
    // 提供给客户端的精确绑定地址。
    address: SocketAddr,
    // The HTTP listener stops accepting when this sender is dropped.
    // 释放此发送端后，HTTP 监听器停止接收新请求。
    _retirement: watch::Sender<()>,
    // The transport closes this channel as soon as the bound socket is dropped.
    // 传输层在已绑定套接字释放后立即关闭此通道。
    socket_closed: oneshot::Receiver<()>,
    // A finished task can no longer advertise the address as live.
    // 已结束的任务不能再把地址发布为可用。
    task: JoinHandle<()>,
}

/// A socket change prepared ahead of the durable settings commit.
/// 在设置持久化提交前准备好的套接字变更。
pub(super) enum PreparedLanEndpoint {
    /// Reuse the existing listener on the exact requested address.
    /// 复用精确请求地址上的现有监听器。
    Keep,
    /// Close the optional listener.
    /// 关闭可选监听器。
    Close,
    /// A bound socket that begins serving only after the settings commit.
    /// 已绑定的套接字，仅在设置提交后开始提供服务。
    Bind {
        /// Address associated with this socket.
        /// 此套接字对应的地址。
        address: SocketAddr,
        /// Listener reserved on the HTTP bridge runtime.
        /// 已在 HTTP 桥运行时预留的监听器。
        listener: TcpListener,
    },
}

impl McpLanEndpoint {
    /// Creates the inactive LAN listener owner for `port` and the shared `endpoint`.
    /// 为 `port` 和共享 `endpoint` 创建尚未监听的局域网端点所有者。
    /// Returns an owner bound to the caller's HTTP runtime without opening a socket.
    /// 返回归属于调用方 HTTP 运行时的所有者，此时尚未打开套接字。
    pub(crate) fn new(port: u16, endpoint: WebuiMcpEndpoint) -> Self {
        Self {
            port,
            runtime: Handle::current(),
            endpoint,
            running: None,
            startup_error: None,
        }
    }

    /// Prepares the listener for the desired `ip`, with `None` requesting closure.
    /// 为期望的 `ip` 准备监听器，`None` 表示请求关闭。
    /// Returns a prepared change, or a bind error that leaves the existing listener usable.
    /// 返回准备好的变更，绑定失败时返回错误并保留现有监听器可用。
    pub(super) fn prepare(&self, ip: Option<IpAddr>) -> Result<PreparedLanEndpoint, String> {
        let Some(ip) = ip else {
            return Ok(PreparedLanEndpoint::Close);
        };
        validate_mcp_service_lan_ip(ip)?;
        // Reuse the actual port of the loopback Core service.
        // 复用回环 Core 服务实际选择的端口。
        let address = SocketAddr::new(ip, self.port);
        if self
            .running
            .as_ref()
            .is_some_and(|running| running.address == address && !running.task.is_finished())
        {
            return Ok(PreparedLanEndpoint::Keep);
        }
        // Reserve the exact socket before persisting, so a bind failure cannot publish a broken address.
        // 在持久化前预留精确套接字，避免绑定失败后发布不可用的地址。
        let listener = std::net::TcpListener::bind(address).and_then(|listener| {
            listener.set_nonblocking(true)?;
            // Bootstrap and settings RPCs can run on different runtimes.
            // 引导与设置 RPC 可能运行于不同运行时。
            let _http_runtime = self.runtime.enter();
            TcpListener::from_std(listener)
        });
        listener
            .map(|listener| PreparedLanEndpoint::Bind { address, listener })
            .map_err(|error| format!("Failed to listen for MCP on {address}: {error}"))
    }

    /// Publishes a prepared `change` after its settings are durable and retires any old address.
    /// 在设置持久化后发布已准备的 `change`，并停用旧地址。
    /// Returns a release receipt if this change retired a bound socket.
    /// 变更若停用了已绑定套接字，则返回其释放回执。
    pub(super) fn apply(&mut self, change: PreparedLanEndpoint) -> Option<oneshot::Receiver<()>> {
        self.startup_error = None;
        // Keep the current socket and its active streams when no address change is needed.
        // 地址不变时复用现有套接字及其活动流。
        if matches!(change, PreparedLanEndpoint::Keep) {
            return None;
        }
        // Taking the old owner closes its request admission while retaining the socket release receipt.
        // 取走旧所有者会关闭其请求准入，同时保留套接字释放回执。
        let retired_socket = self.running.take().map(|running| running.socket_closed);
        if let PreparedLanEndpoint::Bind { address, listener } = change {
            // Existing responses can finish after the owner closes new request admission.
            // 所有者关闭新请求准入后，已有应答仍可完成。
            let (retirement, retired) = watch::channel(());
            // Track the socket lifetime independently of accepted connections and their responses.
            // 监听套接字的生命周期与已接收连接及其应答独立跟踪。
            let (closed_signal, socket_closed) = oneshot::channel();
            // Capture the bound socket and its receipt in the same future before spawning it.
            // 在启动协程前，将已绑定套接字及其回执捕获在同一个协程内。
            let serving = serve_mcp_lan_http_listener(
                listener,
                self.endpoint.clone(),
                retired,
                closed_signal,
            );
            // Hold the task so snapshots can distinguish a live socket from a stopped one.
            // 持有任务以便快照区分活动套接字和已停止的套接字。
            let task = self.runtime.spawn(async move {
                if let Err(error) = serving.await {
                    tracing::warn!(%address, %error, "MCP LAN listener stopped");
                }
            });
            self.running = Some(RunningLanEndpoint {
                address,
                _retirement: retirement,
                socket_closed,
                task,
            });
        }
        retired_socket
    }

    /// Restores the saved `ip` when Core becomes ready, recording a bind error for settings.
    /// 在 Core 就绪时恢复已保存的 `ip`，并记录绑定错误供设置页展示。
    /// Returns without blocking local Core startup when the network interface is unavailable.
    /// 网卡不可用时直接返回，使本机 Core 正常启动。
    pub(crate) fn restore(&mut self, ip: IpAddr) {
        match self.prepare(Some(ip)) {
            Ok(change) => {
                let _ = self.apply(change);
            }
            Err(error) => {
                tracing::warn!(%error, "MCP LAN listener could not be restored");
                self.startup_error = Some((ip, error));
            }
        }
    }

    /// Reads the active URL and any recorded bind error for the requested `ip`.
    /// 读取请求 `ip` 的活动地址及已记录的绑定错误。
    /// Returns only state for the requested address, preserving the settings snapshot's identity.
    /// 只返回该请求地址的状态，保持设置快照身份一致。
    pub(super) fn status(&self, ip: IpAddr) -> (Option<String>, Option<String>) {
        if let Some(running) = self
            .running
            .as_ref()
            .filter(|listener| listener.address.ip() == ip)
        {
            if running.task.is_finished() {
                return (None, Some(String::from("The MCP LAN listener stopped.")));
            }
            return (
                Some(format!("http://{}{MCP_SERVICE_HTTP_PATH}", running.address)),
                None,
            );
        }
        (
            None,
            self.startup_error
                .as_ref()
                .filter(|(address, _)| *address == ip)
                .map(|(_, error)| error.clone()),
        )
    }
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{Arc, Mutex},
        time::Duration,
    };

    use super::*;
    use crate::mcp_service::service_set_mcp_service_lan_ip;
    use crate::tests::{
        provider_configuration_persistence_scope::PROVIDER_CONFIGURATION_PATH,
        test_support::{test_agent_runtime_bridge, test_service_state_with_parent_session},
    };
    use tokio::sync::Notify;
    use vulcan_provider_config::provider_config::PersistedMcpServiceConfiguration;
    use vulcan_service_api::ServiceMediaResponse;
    use vulcan_service_host::WebuiMcpDispatch;
    use vulcan_workbench_model::SessionId;

    /// Checks that clearing the saved address releases the TCP listener before the settings RPC completes.
    /// 验证清除已保存地址时，TCP 监听套接字在设置 RPC 完成前释放。
    /// Takes no parameters and returns unit after rebinding with a real HTTP response still pending.
    /// 无参数，在真实 HTTP 应答仍待完成时重新绑定，随后返回单元值。
    #[tokio::test]
    async fn prepared_lan_socket_serves_mcp_and_stops_after_clear() {
        // Inject a bound loopback socket so the transport test needs no private interface in CI.
        // 注入已绑定的回环套接字，使 CI 中的传输测试无需私网网卡。
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        // The actual bound port must appear in the advertised address and HTTP Host checks.
        // 实际绑定端口必须用于发布地址与检查 HTTP Host。
        let address = listener.local_addr().unwrap();
        // Bound each local network wait so a lifecycle regression fails promptly.
        // 限制每次本地网络等待的时间，使生命周期回归尽快失败。
        let deadline = Duration::from_secs(5);
        // Let the test observe and then release a tool dispatched through the old listener.
        // 让测试先观察，再放行由旧监听器分发的工具调用。
        let entered = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        // Retain both signals independently of the router's lifetime.
        // 保留两个信号，各自独立于路由的生命周期。
        let dispatched = Arc::clone(&entered);
        let completion = Arc::clone(&release);
        // The test dispatcher accepts an isolated bearer token and can hold one response open.
        // 测试分发器接受隔离的 Bearer 令牌，并能保持一条应答处于等待状态。
        let dispatcher = WebuiMcpEndpoint::new(
            |authorization| {
                if authorization == Some("Bearer vmcp_lan_test") {
                    Ok(())
                } else {
                    Err(ServiceMediaResponse {
                        status: 401,
                        headers: Vec::new(),
                        body: Vec::new(),
                    })
                }
            },
            move |_, body| {
                // Both requests send the same response envelope when done.
                // 两种请求完成时都发送相同的应答信封。
                let response = ServiceMediaResponse {
                    status: 200,
                    headers: Vec::new(),
                    body: Vec::new(),
                };
                if body == b"hold" {
                    // Keep this accepted request pending until the socket has been rebound.
                    // 让此已接收请求一直待完成，直到套接字被重新绑定。
                    let completion = Arc::clone(&completion);
                    dispatched.notify_one();
                    WebuiMcpDispatch::ToolCall(Box::pin(async move {
                        completion.notified().await;
                        response
                    }))
                } else {
                    WebuiMcpDispatch::Ready(response)
                }
            },
        );
        // Publish the prebound socket exactly as after a successful settings transaction.
        // 按设置事务成功后的实际方式发布已预绑定套接字。
        let mut endpoint = McpLanEndpoint::new(address.port(), dispatcher);
        assert!(
            endpoint
                .apply(PreparedLanEndpoint::Bind { address, listener })
                .is_none()
        );
        // Use the advertised URL to establish a physical HTTP connection.
        // 使用发布的地址建立真实 HTTP 连接。
        let url = endpoint.status(address.ip()).0.unwrap();
        // Local transport verification must bypass any user HTTP proxy.
        // 本地传输验证绕过用户 HTTP 代理。
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(deadline)
            .build()
            .unwrap();
        assert_eq!(
            client.post(&url).send().await.unwrap().status(),
            reqwest::StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            client
                .post(&url)
                .bearer_auth("vmcp_lan_test")
                .body("{}")
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::OK
        );
        assert_eq!(
            client
                .get(format!("http://{address}/health"))
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::NOT_FOUND
        );

        // Establish an already-admitted request on the original listener before clearing it.
        // 清除监听器前，在原监听器上建立一个已准入的请求。
        let request = client.post(&url).bearer_auth("vmcp_lan_test").body("hold");
        // Keep the client alive to observe the response independently from the listener owner.
        // 保持客户端存活，使其独立于监听器所有者观察应答。
        let pending = tokio::spawn(request.send());
        tokio::time::timeout(deadline, entered.notified())
            .await
            .expect("the MCP request should enter dispatch");

        // Clear the address through the production RPC, using the loopback socket as the private listener fixture.
        // 通过实际 RPC 清除地址，使用回环套接字作为私网监听夹具。
        let mut service_state = test_service_state_with_parent_session(SessionId::new_v4());
        // Install an active configuration whose private address is represented by the fixture socket.
        // 安装一个已启用的配置，使用夹具套接字代表其私网地址。
        let mut runtime = test_agent_runtime_bridge();
        runtime.provider_configuration.mcp_service = PersistedMcpServiceConfiguration {
            enabled: true,
            lan_ip: Some("192.168.20.3".parse().unwrap()),
            ..Default::default()
        };
        service_state.agent_runtime = Some(runtime);
        service_state.mcp_lan_endpoint = Some(endpoint);
        // Isolate the settings RPC's state from the test process's other service instances.
        // 将设置 RPC 的状态与测试进程的其他服务实例隔离。
        let state = Arc::new(Mutex::new(service_state));
        // Save the change inside the test-owned directory.
        // 将变更保存到本测试自己的目录中。
        let directory = tempfile::tempdir().unwrap();
        // Wait for the actual settings result while the MCP tool still holds its response open.
        // MCP 工具应答仍待完成时，等待实际的设置操作结果。
        let saved = tokio::time::timeout(
            deadline,
            PROVIDER_CONFIGURATION_PATH.scope(
                directory.path().join("provider.json"),
                service_set_mcp_service_lan_ip(state, None),
            ),
        )
        .await
        .expect("clearing the LAN address must finish with an active response")
        .unwrap();
        assert!(saved.lan_ip.is_none() && saved.lan_endpoint_url.is_none());
        // Rebind the identical address on the first attempt, while the original response is pending.
        // 在旧应答仍待完成时，首次尝试即重新绑定完全相同的地址。
        let _rebound = std::net::TcpListener::bind(address)
            .expect("the socket closure receipt must permit an immediate rebind");
        assert!(!pending.is_finished());
        release.notify_one();
        assert_eq!(
            pending.await.unwrap().unwrap().status(),
            reqwest::StatusCode::OK
        );
    }
}
