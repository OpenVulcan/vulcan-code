//! ChatGPT Plan HTTP routing scoped to one admitted conversation turn.
//! 作用域限于一次已准入会话回合的 ChatGPT 套餐 HTTP 路由。

use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use std::{
    fmt,
    sync::{Arc, OnceLock},
};

use super::ProviderExecutionRoute;

/// HTTP header carrying the stable session identity on the ChatGPT Plan route.
/// ChatGPT 套餐线路中承载稳定会话身份的 HTTP 请求头。
pub(super) const SESSION_ID_HEADER: HeaderName = HeaderName::from_static("session-id");

/// HTTP header issued by OpenAI and replayed within the same turn.
/// 由 OpenAI 下发且在同一回合内原样回传的 HTTP 请求头。
pub(super) const TURN_STATE_HEADER: HeaderName = HeaderName::from_static("x-codex-turn-state");

/// Holds the first upstream routing value for one session, account, route, and model.
/// 为同一会话、账号、路由和模型持有上游首次下发的路由值。
#[derive(PartialEq, Eq)]
pub struct ChatGptPlanTurnRouting {
    /// Stable conversation identity supplied by the host.
    /// 由宿主提供的稳定会话身份。
    session_id: String,
    /// Exact credential connection bound to the turn.
    /// 回合绑定的精确凭据连接。
    connection_id: String,
    /// Content-addressed identity of the frozen provider route.
    /// 已冻结 Provider 路由的内容寻址身份。
    route_revision: String,
    /// Exact requested model on the frozen route.
    /// 冻结路由上实际请求的模型。
    model_id: String,
    /// First usable routing value learned from an accepted upstream response.
    /// 从已接受的上游响应中首次取得的可用路由值。
    state: OnceLock<HeaderValue>,
}

impl fmt::Debug for ChatGptPlanTurnRouting {
    /// Formats a routing scope without exposing its identity or upstream value.
    /// 格式化路由作用域，同时隐藏其身份及上游值。
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ChatGptPlanTurnRouting")
            .finish_non_exhaustive()
    }
}

impl ChatGptPlanTurnRouting {
    /// Selects the routing state to share across physical requests in one admitted turn.
    /// 选出同一已准入回合的真实请求应共享的路由状态。
    ///
    /// `route`, `model_id`, and `session_id` identify the frozen execution.
    /// `retained` comes from an in-process continuation of this turn, if there is one.
    /// `route`、`model_id` 与 `session_id` 标识冻结执行。
    /// `retained` 由本回合的进程内续接提供，若无续接则为空。
    ///
    /// Returns routing state only for ChatGPT Plan Responses.
    /// 仅为 ChatGPT 套餐 Responses 线路返回路由状态。
    pub fn for_turn(
        route: &ProviderExecutionRoute,
        model_id: &str,
        session_id: &str,
        retained: Option<Arc<Self>>,
    ) -> Option<Arc<Self>> {
        if !crate::is_openai_chatgpt_plan(&route.connection.provider_id, &route.entry.id) {
            return None;
        }
        Some(
            retained
                .filter(|routing| routing.matches_request(route, model_id, Some(session_id)))
                .unwrap_or_else(|| {
                    Arc::new(Self {
                        session_id: session_id.to_owned(),
                        connection_id: route.connection.id.clone(),
                        route_revision: route.route_revision.clone(),
                        model_id: model_id.to_owned(),
                        state: OnceLock::new(),
                    })
                }),
        )
    }

    /// Tests whether a physical request still belongs to the frozen routing scope.
    /// 判断真实请求是否仍属于已冻结的路由作用域。
    ///
    /// Returns true for the same ChatGPT Plan connection, route, model, and session.
    /// 仅在 ChatGPT 套餐连接、路由、模型与会话一致时返回 true。
    pub(super) fn matches_request(
        &self,
        route: &ProviderExecutionRoute,
        model_id: &str,
        session_id: Option<&str>,
    ) -> bool {
        crate::is_openai_chatgpt_plan(&route.connection.provider_id, &route.entry.id)
            && self.connection_id == route.connection.id
            && self.route_revision == route.route_revision
            && self.model_id == model_id
            && session_id == Some(self.session_id.as_str())
    }

    /// Writes the captured turn state to the final outbound HTTP headers, if available.
    /// 若已捕获回合状态，则将其写入最终出站 HTTP 请求头。
    pub(super) fn apply(&self, headers: &mut HeaderMap) {
        if let Some(state) = self.state.get() {
            headers.insert(TURN_STATE_HEADER, state.clone());
        }
    }

    /// Keeps the first valid value from accepted response headers for this turn.
    /// 为本回合保留从已接受响应头中收到的首个有效值。
    pub(super) fn observe(&self, headers: &HeaderMap) {
        if let Some(mut state) = headers
            .get(TURN_STATE_HEADER)
            .filter(|value| !value.is_empty() && value.to_str().is_ok())
            .cloned()
        {
            // Honor OpenAI's first-value contract and keep the routing value out of request traces.
            // 遵循 OpenAI 的首次值契约，并使请求追踪不保留路由值。
            state.set_sensitive(true);
            let _ = self.state.set(state);
        }
    }
}
