/// Local safety budget for an entire ChatGPT Plan HTTP body, including history, tool definitions and media.
/// ChatGPT 套餐单个完整 HTTP 请求的本地安全预算，包含历史、工具定义与媒体。
pub(super) const CHATGPT_REQUEST_BODY_LIMIT: usize = 64 * 1024 * 1024;

/// Measures the final JSON against limit and returns its UTF-8 body or an explicit pre-dispatch failure.
/// 按上限计量最终 JSON，返回 UTF-8 正文或明确的发送前错误。
pub(super) fn chatgpt_request_bytes(
    value: &serde_json::Value,
    limit: usize,
) -> Result<Vec<u8>, crate::execution::ProviderExecutionFailure> {
    // Measure the final encoding before reserving a body, including string escaping and Base64.
    // 分配正文缓冲区前计量最终编码字节数，包含字符串转义及 Base64。
    struct Remaining(usize);
    impl std::io::Write for Remaining {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            self.0 = self
                .0
                .checked_sub(data.len())
                .ok_or(std::io::ErrorKind::FileTooLarge)?;
            Ok(data.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    // All writes debit the same inclusive UTF-8 byte allowance.
    // 所有写入共享同一份包含边界的 UTF-8 字节额度。
    let mut remaining = Remaining(limit);
    if let Err(error) = serde_json::to_writer(&mut remaining, value) {
        if error.io_error_kind() == Some(std::io::ErrorKind::FileTooLarge) {
            let mut failure = crate::execution::failure::pre_dispatch_failure(format!(
                "ChatGPT Plan request exceeds the local {limit}-byte JSON limit. Compact the conversation or reduce the included images before continuing."
            ));
            failure.error.subcategory = Some(String::from("request_body_too_large"));
            return Err(failure);
        }
        return Err(crate::execution::failure::pre_dispatch_failure(
            error.to_string(),
        ));
    }
    // Reserve only the measured size; a rejected request allocates no encoded body.
    // 只预留实测长度，拒绝超限请求时无需分配编码正文。
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(limit - remaining.0)
        .map_err(|error| {
            crate::execution::failure::pre_dispatch_failure(format!(
                "Unable to allocate the ChatGPT Plan request body: {error}"
            ))
        })?;
    serde_json::to_writer(&mut bytes, value)
        .map_err(|error| crate::execution::failure::pre_dispatch_failure(error.to_string()))?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies exact UTF-8 and escaping costs, including a failure before dispatch above the inclusive limit.
    /// 验证 UTF-8 与转义后的精确字节数，以及超过包含边界时在发送前失败。
    #[test]
    fn chatgpt_body_limit_counts_final_json_bytes() {
        let value = serde_json::json!({"content":"🟦\n"});
        let expected = serde_json::to_vec(&value).unwrap();
        assert_eq!(
            chatgpt_request_bytes(&value, expected.len()).unwrap(),
            expected
        );
        let error = chatgpt_request_bytes(&value, expected.len() - 1)
            .unwrap_err()
            .error;
        assert_eq!(error.subcategory.as_deref(), Some("request_body_too_large"));
        assert_eq!(
            error.dispatch_outcome,
            vulcan_ai_contract::DispatchOutcome::NotDispatched
        );
        assert!(!error.retryable);
    }

    /// Sends a ChatGPT Plan request through the real adapter to an oversized-request response carrying HTML.
    /// 通过真实套餐适配器发送请求，验证 HTML 格式的超限响应仍归类为不可重试的 413。
    #[tokio::test]
    async fn chatgpt_413_skips_json_and_retry() {
        use crate::execution::{
            ProviderExecutionClient,
            test_support::{bundled_manifest_route, minimal_request, read_test_http_request},
        };
        use futures_util::StreamExt;
        use tokio::io::AsyncWriteExt;
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut route = bundled_manifest_route(
            "openai",
            "chatgpt-plan",
            vulcan_llm_core::OPENAI_RESPONSES_PROFILE_ID,
        );
        route.protocol_route.base_url_override =
            Some(format!("http://{}", server.local_addr().unwrap()));
        let peer = tokio::spawn(async move {
            let (mut socket, _) = server.accept().await.unwrap();
            let request = read_test_http_request(&mut socket).await;
            let (headers, body) = request.split_once("\r\n\r\n").unwrap();
            assert_eq!(
                headers
                    .lines()
                    .filter(|line| line.to_ascii_lowercase().starts_with("content-type:"))
                    .count(),
                1
            );
            assert!(serde_json::from_str::<serde_json::Value>(body).is_ok());
            socket.write_all(b"HTTP/1.1 413 Payload Too Large\r\nContent-Type: text/html\r\nContent-Length: 256\r\nConnection: close\r\n\r\n<html>").await.unwrap();
        });
        let client = ProviderExecutionClient::new(
            reqwest::Client::builder().no_proxy().build().unwrap(),
            std::sync::Arc::new(vulcan_llm_core::ProtocolRegistry::first_batch().unwrap()),
        );
        let secret = crate::CredentialSecretEnvelope::new_api_key("fixture".into())
            .unwrap()
            .execution_secret()
            .unwrap();
        let mut stream = client.execute(
            route,
            minimal_request(),
            secret,
            "size-limit-fixture".into(),
        );
        let mut failure = None;
        while let Some(event) = stream.next().await {
            if let Err(error) = event {
                failure = Some(error.error);
            }
        }
        peer.await.unwrap();
        let error = failure.expect("expected the HTTP 413 rejection");
        assert_eq!(error.subcategory.as_deref(), Some("request_body_too_large"));
        assert_eq!(error.http_status, Some(413));
        assert!(!error.retryable);
    }
}
