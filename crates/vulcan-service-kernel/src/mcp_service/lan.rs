//! Lifecycle of the optional MCP-only listener on a private interface.
//! 私有网卡上可选的 MCP 专用监听器生命周期。

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use tokio::{net::TcpListener, runtime::Handle, sync::watch, task::JoinHandle};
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
    /// Returns after handing the bound socket to the HTTP runtime.
    /// 把已绑定套接字交给 HTTP 运行时后返回。
    pub(super) fn apply(&mut self, change: PreparedLanEndpoint) {
        self.startup_error = None;
        // Keep the current socket and its active streams when no address change is needed.
        // 地址不变时复用现有套接字及其活动流。
        let (address, listener) = match change {
            PreparedLanEndpoint::Keep => return,
            PreparedLanEndpoint::Close => {
                self.running = None;
                return;
            }
            PreparedLanEndpoint::Bind { address, listener } => (address, listener),
        };
        // Close the old request admission before the new listener starts dispatching.
        // 在新监听器开始分发前先关闭旧监听器的请求准入。
        self.running = None;
        // The listener can finish existing responses when the owner closes this channel.
        // 所有者关闭此通道时，监听器可以完成已有响应。
        let (retirement, retired) = watch::channel(());
        // Both transports use the same authenticated server and client grants.
        // 两种传输复用同一个经鉴权的服务和客户端授权。
        let endpoint = Arc::clone(&self.endpoint);
        // Hold the task so snapshots can distinguish a live socket from a stopped one.
        // 持有任务以便快照区分活动套接字和已停止的套接字。
        let task = self.runtime.spawn(async move {
            if let Err(error) = serve_mcp_lan_http_listener(listener, endpoint, retired).await {
                tracing::warn!(%address, %error, "MCP LAN listener stopped");
            }
        });
        self.running = Some(RunningLanEndpoint {
            address,
            _retirement: retirement,
            task,
        });
    }

    /// Restores the saved `ip` when Core becomes ready, recording a bind error for settings.
    /// 在 Core 就绪时恢复已保存的 `ip`，并记录绑定错误供设置页展示。
    /// Returns without blocking local Core startup when the network interface is unavailable.
    /// 网卡不可用时直接返回，使本机 Core 正常启动。
    pub(crate) fn restore(&mut self, ip: IpAddr) {
        match self.prepare(Some(ip)) {
            Ok(change) => self.apply(change),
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
    use super::*;

    /// Exercises the MCP-only TCP listener and socket retirement with an isolated test socket.
    /// 使用隔离测试套接字验证 MCP 专用 TCP 监听与套接字停用。
    /// Takes no parameters and returns unit after a real HTTP request and closure.
    /// 无参数，完成真实 HTTP 请求及关闭验证后返回单元值。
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
        // The test dispatcher accepts only its isolated fixture bearer token.
        // 测试分发器仅接受本测试的隔离令牌。
        let dispatcher: WebuiMcpEndpoint = Arc::new(|authorization, _| {
            vulcan_service_host::WebuiMcpDispatch::Ready(vulcan_service_api::ServiceMediaResponse {
                status: if authorization == Some("Bearer vmcp_lan_test") {
                    200
                } else {
                    401
                },
                headers: Vec::new(),
                body: Vec::new(),
            })
        });
        // Publish the prebound socket exactly as after a successful settings transaction.
        // 按设置事务成功后的实际方式发布已预绑定套接字。
        let mut endpoint = McpLanEndpoint::new(address.port(), dispatcher);
        endpoint.apply(PreparedLanEndpoint::Bind { address, listener });
        // Use the advertised URL to establish a physical HTTP connection.
        // 使用发布的地址建立真实 HTTP 连接。
        let url = endpoint.status(address.ip()).0.unwrap();
        // Local transport verification must bypass any user HTTP proxy.
        // 本地传输验证绕过用户 HTTP 代理。
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(std::time::Duration::from_secs(5))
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

        // Clearing the optional address withdraws the advertised endpoint and stops new TCP connections.
        // 清除可选地址会撤回已发布的端点并停止接受新的 TCP 连接。
        endpoint.apply(endpoint.prepare(None).unwrap());
        assert_eq!(endpoint.status(address.ip()), (None, None));
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while tokio::net::TcpStream::connect(address).await.is_ok() {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the retired listener must release its socket");
    }
}
