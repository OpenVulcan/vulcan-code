//! Fork replay runs through the real storage writer and cold reload.
//! 分叉回放通过真实存储写入器及冷重载验证。

use super::*;
use crate::workspace_store::session_v1::writer::SEGMENT_MAX_BYTES;
use vulcan_ai_contract::{ContentItem, ProviderReplayEnvelope};

/// Verifies new forks retain segment-bound replay and old forks can publish a verified repair.
/// 验证新分叉保留绑定分段的回放，旧分叉可发布已校验修复。
/// Uses isolated storage and a synthetic completed API. No requests are dispatched.
/// 使用隔离存储与合成已完成 API。不分派任何请求。
#[test]
fn fork_replay_survives_rollover_and_legacy_repair_is_atomic() {
    // Build the source with a sealed prefix and a later API that owns a genuine durable envelope.
    // 构建有封存前缀的来源，较晚的 API 持有真实的持久回放封套。
    let (_root, layout) = fresh_layout("fork-replay");
    let now = 1_700_000_000_000;
    let mut source = SessionDocument::new(&layout.session_id, "project-1", "source", now);
    source.metadata = publish_initial(&layout, &source);
    submit_test_root(&mut source, "source-input", "request", now + 1);
    flush_with_limits(
        &layout,
        &mut source,
        &FlushLimits {
            max_lines: 1,
            max_bytes: SEGMENT_MAX_BYTES,
        },
        now + 1,
    );
    let mut source = load_session(&layout).unwrap().document;
    let segment_start = source.metadata.split_list.last().unwrap().start_seq;
    assert!(segment_start.value() > 1);
    let request = ApiRequestSnapshot {
        profile: Some("openai-responses.v1".into()),
        connection_id: Some("fixture-connection".into()),
        ..ApiRequestSnapshot::new("fixture-provider", "fixture-model")
    };
    let api = prepare_api(
        &mut source,
        ApiPurposeKind::MainGeneration,
        request.clone(),
        now + 2,
    );
    source
        .append_reasoning(
            api,
            "reasoning fixture",
            AssistantSemanticStatus::Completed,
            now + 3,
        )
        .unwrap();
    source
        .append_assistant_text(
            api,
            "answer fixture",
            AssistantSemanticStatus::Completed,
            now + 4,
        )
        .unwrap();
    let envelope = ProviderReplayEnvelope::new(
        &request.provider,
        request.connection_id.as_deref().unwrap(),
        "https://provider.invalid/responses",
        request.profile.as_deref().unwrap(),
        &request.model,
        vec![
            ContentItem::Reasoning {
                text: "reasoning fixture".into(),
                signature: None,
            },
            ContentItem::Text {
                text: "answer fixture".into(),
            },
        ],
        Vec::new(),
    );
    source
        .complete_api_group(
            api,
            ApiCompletion {
                provider_source: Some(ProviderSourceInput {
                    provider: request.provider.clone(),
                    model: request.model.clone(),
                    profile: request.profile.clone(),
                    connection_id: request.connection_id.clone(),
                    message_id: Some("fixture-message".into()),
                    response_id: None,
                    replay: Some(envelope.clone()),
                }),
                request,
                usage: UsageSnapshot::default(),
                status: ApiCallStatus::Completed,
                end_reason: Some(ApiEndReason::CompletedSuccessfully),
                error: None,
                continuation_eligibility: ContinuationEligibility::Forbidden,
                timing: ApiTimings::default(),
                completed_at_ms: now + 5,
            },
        )
        .unwrap();
    let target = source
        .close_turn(TurnOutcome::Completed, 4, now + 6)
        .unwrap();
    flush_candidate(&mut source, &layout, now + 6);
    let source = load_session(&layout).unwrap();
    let source_file = std::fs::read(layout.metadata_path()).unwrap();

    for legacy in [false, true] {
        // Each branch has its own directory and exact source cutoff.
        // 每条分叉拥有独立目录与精确的来源截断点。
        let id = if legacy {
            "legacy-fork"
        } else {
            "current-fork"
        };
        let child = SessionV1Layout::new(&layout.root, &layout.project_partition, "2026-12-11", id);
        let mut output = build_durable_fork_output(&layout, &child, target, now + 7);
        if legacy {
            // Reproduce the previous persisted shape before invoking its recovery path.
            // 在恢复之前复现旧版落盘结构。
            output.metadata.split_list.clear();
            for event in &mut output.events {
                if let EventBody::AssistantText(text) = &mut event.event {
                    text.provider_source = None;
                }
            }
        }
        create_session(
            &child,
            &output.metadata,
            &output.runtime_lock,
            now + 7,
            &output.compactions,
            &output.events,
        )
        .unwrap();
        let loaded = load_session(&child).unwrap();
        assert_eq!(
            loaded.document.fork_needs_replay_recovery().unwrap(),
            legacy
        );
        if legacy {
            // A failed metadata commit must leave the exact old fork usable for a later retry.
            // 元数据提交失败时须保留精确的旧分叉供后续重试。
            let repair = loaded
                .document
                .build_fork_replay_recovery(&source.document)
                .unwrap()
                .unwrap();
            test_hooks::fail_next_artifact(WriteStage::Rename, "fork replay recovery metadata");
            assert!(
                super::super::generation::publish_fork_replay_generation(
                    &child,
                    &loaded.metadata,
                    &repair
                )
                .is_err()
            );
            assert_eq!(load_session(&child).unwrap().metadata, loaded.metadata);
            super::super::generation::publish_fork_replay_generation(
                &child,
                &loaded.metadata,
                &repair,
            )
            .unwrap();
        }
        let cold = load_session(&child).unwrap();
        assert_eq!(
            cold.metadata.segment_generation,
            loaded.metadata.segment_generation
        );
        assert_eq!(
            cold.metadata.active_context_generation,
            loaded.metadata.active_context_generation
        );
        assert_eq!(
            cold.metadata.document_revision,
            loaded.metadata.document_revision
        );
        assert!(
            cold.metadata
                .split_list
                .iter()
                .any(|entry| entry.start_seq == segment_start)
        );
        assert_eq!(
            cold.document
                .events()
                .iter()
                .find_map(|event| match &event.event {
                    EventBody::AssistantText(text) => text
                        .provider_source
                        .as_ref()
                        .and_then(|source| source.replay.as_ref()),
                    _ => None,
                }),
            Some(&envelope)
        );
        assert!(!cold.document.fork_needs_replay_recovery().unwrap());
    }
    assert_eq!(std::fs::read(layout.metadata_path()).unwrap(), source_file);
}
