//! Verifies ChatGPT Plan turn routing on the actual outbound HTTP requests.
//! 在真实出站 HTTP 请求上验证 ChatGPT 套餐回合路由。

use super::*;
use crate::{ChatGptPlanTurnRouting, ProviderDispatchObservation};
use std::collections::BTreeMap;

/// Verifies session affinity, first-value replay, account and turn isolation, and trace redaction.
/// 验证会话亲和性、首个值回传、账号与回合隔离及追踪脱敏。
#[tokio::test]
async fn chatgpt_plan_http_reuses_the_first_state_only_within_the_admitted_turn() {
    // The listener receives the same requests produced by the normal HTTP transport.
    // 监听器接收日常 HTTP 传输路径实际生成的请求。
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    // The fixture replaces only the endpoint of the bundled production route.
    // 夹具仅替换随包生产线路的目标地址。
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let mut plan_route =
        bundled_manifest_route("openai", "chatgpt-plan", OPENAI_RESPONSES_PROFILE_ID);
    plan_route.protocol_route.base_url_override = Some(origin.clone());
    // A different connection must obtain its own routing value even in a continued turn.
    // 即使在续接回合中，更换连接也必须取得自身的路由值。
    let mut another_account = plan_route.clone();
    another_account.connection.id = String::from("other-account");
    // The API Key request uses the same Responses encoder without the plan's routing headers.
    // API Key 请求使用同一 Responses 编码器，同时保持原有请求头契约。
    let mut api_route = bundled_manifest_route("openai", "public-api", OPENAI_RESPONSES_PROFILE_ID);
    api_route.protocol_route.base_url_override = Some(origin);

    // All scenarios replay the complete input under the same conversation identity.
    // 所有用例在同一会话身份下重放完整输入。
    let mut request = minimal_request();
    request.model_id = String::from("gpt-6.2-sol");
    request.cache_scope_id = Some(String::from("conversation-scope"));
    // Build fresh and resumed scopes at the same boundary used by the runtime driver.
    // 在运行时驱动使用的同一边界创建新回合与续接作用域。
    let session_id = request.cache_scope_id.as_deref().unwrap();
    let turn =
        ChatGptPlanTurnRouting::for_turn(&plan_route, &request.model_id, session_id, None).unwrap();
    let continued = ChatGptPlanTurnRouting::for_turn(
        &plan_route,
        &request.model_id,
        session_id,
        Some(Arc::clone(&turn)),
    )
    .unwrap();
    let next_turn =
        ChatGptPlanTurnRouting::for_turn(&plan_route, &request.model_id, session_id, None).unwrap();
    let switched = ChatGptPlanTurnRouting::for_turn(
        &another_account,
        &request.model_id,
        session_id,
        Some(Arc::clone(&turn)),
    )
    .unwrap();
    assert!(Arc::ptr_eq(&turn, &continued));

    // The client consumes mock SSE through the actual request and response path.
    // 客户端通过真实请求与响应链路消费模拟 SSE。
    let client = ProviderExecutionClient::new(
        reqwest::Client::builder().no_proxy().build().unwrap(),
        Arc::new(ProtocolRegistry::first_batch().unwrap()),
    );
    // This fixture uses a synthetic bearer credential at the loopback endpoint.
    // 环回端点夹具使用合成 Bearer 凭据。
    let secret = crate::CredentialSecretEnvelope::new_api_key("test-key".into())
        .unwrap()
        .execution_secret()
        .unwrap();
    // A rejected response must not establish the scope, and later values must not replace it.
    // 被拒绝的响应不得建立作用域，后续下发值也不得替换已选定的值。
    let cases = [
        (&plan_route, &turn, false, "rejected-state", None),
        (&plan_route, &turn, true, "first-state", None),
        (
            &plan_route,
            &turn,
            true,
            "changed-state",
            Some("first-state"),
        ),
        (
            &plan_route,
            &continued,
            true,
            "late-state",
            Some("first-state"),
        ),
        (&plan_route, &next_turn, true, "fresh-state", None),
        (&another_account, &switched, true, "other-state", None),
        (&api_route, &turn, true, "api-key-state", None),
    ];
    for (route, routing, success, response_state, expected_state) in cases {
        // Serve and collect one complete raw request concurrently with the client.
        // 与客户端并行服务并收集一次完整原始请求。
        let request_peer = async {
            // This connection is independent of the previous physical HTTP request.
            // 此连接独立于上一个真实 HTTP 请求。
            let (mut socket, _) = listener.accept().await.unwrap();
            let raw_request = read_test_http_request(&mut socket).await;
            let (status, content_type, body) = if success {
                (
                    "200 OK",
                    "text/event-stream",
                    concat!(
                        "data: {\"type\":\"response.created\",\"response\":{\"id\":\"resp_fixture\"}}\n\n",
                        "data: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_fixture\"}}\n\n",
                    ),
                )
            } else {
                (
                    "401 Unauthorized",
                    "application/json",
                    r#"{"error":{"message":"rejected"}}"#,
                )
            };
            // The mock issues a different state on every response to exercise first-value capture.
            // 模拟上游每次响应下发不同状态，以验证仅捕获首次值。
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nx-codex-turn-state: {response_state}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(response.as_bytes()).await.unwrap();
            raw_request
        };
        // Observe and acknowledge the exact wire trace before the request is dispatched.
        // 在网络分派前观察并确认精确线路追踪。
        let (trace_sender, trace_receiver) = oneshot::channel::<ProviderWireRequestTraceDispatch>();
        let (response_sender, _response_receiver) = oneshot::channel();
        let trace_ack = async {
            let trace = trace_receiver.await.unwrap();
            trace.persistence_result.send(Ok(())).unwrap();
            trace.request
        };
        // Clone the original owner as a replacement adapter would do.
        // 像替代适配器一样克隆原始回合所有者。
        let execution = client.execute_with_dispatch_lease(
            route.clone(),
            request.clone(),
            secret.clone(),
            String::from("chatgpt-plan-http-turn-fixture"),
            ProviderDispatchObservation {
                trace: Some((trace_sender, response_sender)),
                chatgpt_plan_turn_routing: Some(Arc::clone(routing)),
                ..Default::default()
            },
            None,
        );
        // Join the peer, observer, and transport so that assertions use sent bytes and final events.
        // 同时等待对端、观察器及传输结束，使用已发送字节与终态事件进行断言。
        let (raw_request, trace, events) =
            tokio::join!(request_peer, trace_ack, execution.collect::<Vec<_>>());
        assert_eq!(
            matches!(events.last(), Some(Ok(AiStreamEvent::ResponseCompleted))),
            success
        );
        let (head, body) = raw_request.split_once("\r\n\r\n").unwrap();
        let headers: BTreeMap<_, _> = head
            .lines()
            .filter_map(|line| line.split_once(':'))
            .map(|(name, value)| (name.to_ascii_lowercase(), value.trim()))
            .collect();
        assert_eq!(
            headers.get("session-id").copied(),
            (route.entry.id == "chatgpt-plan").then_some(session_id),
        );
        assert_eq!(headers.get("x-codex-turn-state").copied(), expected_state);
        assert_eq!(
            trace.headers.get("x-codex-turn-state").map(String::as_str),
            expected_state.map(|_| "{APIKEY}"),
        );
        let sent_body: Value = serde_json::from_str(body).unwrap();
        assert_eq!(sent_body, trace.body);
        assert_eq!(
            sent_body["input"].as_array().unwrap().len(),
            request.messages.len()
        );
        assert!(sent_body.get("previous_response_id").is_none());
    }
}
