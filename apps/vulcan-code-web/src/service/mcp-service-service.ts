import { serviceClient } from "@/service/webui-service-runtime";
import type { McpCallDetail, McpCallLogPage, McpCallLogQuery, McpServiceClientSaveRequest, McpServiceIssuedToken, McpServiceSnapshot } from "@/types";

// Lists local audit summaries for the selected filters.
// 按所选条件列出本地审计摘要。
export function loadMcpCallLogs(query: McpCallLogQuery): Promise<McpCallLogPage> {
  return serviceClient.request("service_mcp_call_logs", { query });
}

// Loads the explicitly selected call's request and response.
// 读取显式选中的调用请求和响应。
export function loadMcpCallDetail(id: number): Promise<McpCallDetail> {
  return serviceClient.request("service_mcp_call_detail", { id });
}

// loadMcpService reads the MCP endpoint switch, its clients, and the grantable media models.
// loadMcpService 读取 MCP 端点开关、客户端与可授权的媒体模型。
export async function loadMcpService(): Promise<McpServiceSnapshot> {
  return serviceClient.request<McpServiceSnapshot>("service_mcp_service_snapshot", {});
}

// setMcpServiceEnabled turns the endpoint on or off without changing any client.
// setMcpServiceEnabled 开启或关闭端点，不改动任何客户端。
export async function setMcpServiceEnabled(enabled: boolean): Promise<McpServiceSnapshot> {
  return serviceClient.request<McpServiceSnapshot>("service_set_mcp_service_enabled", { enabled });
}

/** Sets the private `lanIp`, or clears it with null, and returns the committed settings snapshot.
 * 设置私有 `lanIp`，或以 null 清除，并返回已提交的设置快照。 */
export async function setMcpServiceLanIp(lanIp: string | null): Promise<McpServiceSnapshot> {
  return serviceClient.request<McpServiceSnapshot>("service_set_mcp_service_lan_ip", { lanIp });
}

// createMcpClient adds one client and returns its token, which is shown only this once.
// createMcpClient 新增一个客户端并返回其令牌，令牌只展示这一次。
export async function createMcpClient(request: McpServiceClientSaveRequest): Promise<McpServiceIssuedToken> {
  return serviceClient.request<McpServiceIssuedToken>("service_create_mcp_client", { request });
}

// updateMcpClient replaces one client's name, switch, and grants; the token is unchanged.
// updateMcpClient 替换一个客户端的名称、开关与授权；令牌保持不变。
export async function updateMcpClient(request: McpServiceClientSaveRequest): Promise<McpServiceSnapshot> {
  return serviceClient.request<McpServiceSnapshot>("service_update_mcp_client", { request });
}

// rotateMcpClientToken issues a new token; the old one stops working immediately.
// rotateMcpClientToken 签发新令牌；旧令牌立即失效。
export async function rotateMcpClientToken(clientId: string): Promise<McpServiceIssuedToken> {
  return serviceClient.request<McpServiceIssuedToken>("service_rotate_mcp_client_token", { clientId });
}

// deleteMcpClient removes one client; its token stops working.
// deleteMcpClient 删除一个客户端；其令牌失效。
export async function deleteMcpClient(clientId: string): Promise<McpServiceSnapshot> {
  return serviceClient.request<McpServiceSnapshot>("service_delete_mcp_client", { clientId });
}
