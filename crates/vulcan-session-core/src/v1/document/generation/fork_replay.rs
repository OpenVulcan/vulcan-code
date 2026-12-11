//! Verified recovery of replay checkpoints omitted by legacy single-segment forks.
//! 校验并恢复旧版单段分叉遗漏的回放检查点。

use std::collections::BTreeMap;

use crate::v1::event::ProviderSource;
use crate::v1::projection::{ProjectedItem, project_provider_items_with_sources};

use super::*;

impl SessionDocument {
    /// Checks whether the retained fork prefix contains a replayable reasoning position missing its envelope.
    /// 检查分叉保留前缀是否存在需要回放却缺失封套的推理位置。
    /// The full durable fork is required. Returns whether an exact source lookup is warranted.
    /// 要求使用完整持久化分叉。返回是否需要查询精确来源。
    pub fn fork_needs_replay_recovery(&self) -> Result<bool, DomainError> {
        let Some(origin) = &self.metadata.fork_origin else {
            return Ok(false);
        };
        self.ensure_generation_source_ready()?;
        let retained = self.effective_context_compaction_id().and_then(|id| {
            self.compactions
                .iter()
                .find(|node| node.compaction_id == id)
                .map(|node| node.retained_from_seq)
        });
        let end = self
            .events
            .partition_point(|event| event.seq <= origin.source_target_seq);
        let items = project_provider_items_with_sources(&self.events[..end], retained, &[])?;
        Ok(items.iter().any(|entry| {
            matches!(&entry.item,
                ProjectedItem::AssistantText { reasoning: Some(_), provider_source, .. }
                  if provider_source.as_ref().and_then(|source| source.replay.as_ref()).is_none()
            )
        }))
    }

    /// Recovers a fork from its exact durable `source` generation and inherited prefix.
    /// 从精确持久的 `source` 代次及继承前缀恢复分叉。
    /// Returns repaired events in the same generation when the copied history and restored fingerprints verify.
    /// 已复制历史与恢复的指纹均通过校验时，返回同一代次内的修复事件。
    pub fn build_fork_replay_recovery(
        &self,
        source: &SessionDocument,
    ) -> Result<Option<GenerationBuildOutput>, DomainError> {
        self.ensure_generation_source_ready()?;
        source.ensure_generation_source_ready()?;
        let Some(origin) = &self.metadata.fork_origin else {
            return Ok(None);
        };
        if self.active_api().is_some()
            || origin.source_session_id != source.metadata.session_id
            || origin.source_segment_generation != source.segment_generation()
            || self.metadata.project_tag != source.metadata.project_tag
        {
            return Ok(None);
        }
        let target = origin.source_target_seq;
        let source_end = source.require_generation_turn_end_target(target)? + 1;
        let Some(fork_prefix) = self.events.get(..source_end) else {
            return Ok(None);
        };

        // Reproduce legitimate fork-local handoff retirement without copying unrelated source events.
        // 复现合法的分叉交接退休，避免复制无关的源事件。
        let source_prefix = &source.events[..source_end];
        let mut handoffs: Vec<_> = source_prefix
            .iter()
            .filter(|event| matches!(event.event, EventBody::QueuedInputResolution(_)))
            .cloned()
            .collect();
        source.retire_input_handoffs_outside_fork(
            &mut handoffs,
            target,
            self.metadata.created_at_ms,
        )?;
        let handoffs: BTreeMap<_, _> = handoffs.iter().map(|event| (event.seq, event)).collect();

        // The full prefix also proves inherited split points cannot cut through modified API groups.
        // 完整前缀也证明继承的起点不会切开后来改写的 API 组。
        let mut repairs = Vec::new();
        for (original, forked) in source_prefix.iter().zip(fork_prefix) {
            let expected = handoffs.get(&original.seq).copied().unwrap_or(original);
            if expected == forked {
                continue;
            }
            let mut copy = expected.clone();
            let Some(checkpoint) = replay_slot(&mut copy).and_then(Option::take) else {
                return Ok(None);
            };
            if copy != *forked {
                return Ok(None);
            }
            repairs.push((expected.seq, checkpoint));
        }
        if repairs.is_empty() {
            return Ok(None);
        }

        // Keep both sets of windows because requests after the fork may already own their own fingerprints.
        // 同时保留两套校验窗口，因为分叉后的请求可能已写入自己的指纹。
        let mut events = self.events.to_vec();
        for (seq, checkpoint) in repairs {
            let event = &mut events[(seq.value() - 1) as usize];
            *replay_slot(event).expect("verified copied checkpoint event") = Some(checkpoint);
        }
        // Active business records and memory anchors are bound to this generation and its event IDs.
        // 活动业务记录与记忆锚点绑定此代次及其中的事件 ID。
        let mut metadata = self.metadata.clone();
        metadata.split_list.extend(
            source
                .segment_catalog
                .iter()
                .take_while(|segment| segment.start_seq <= target)
                .cloned(),
        );
        metadata.split_list.sort_by_key(|entry| entry.start_seq);
        metadata.split_list.dedup_by_key(|entry| entry.start_seq);
        let segments = metadata.split_list.clone();
        let runtime_lock = self.runtime_lock.clone();
        let compactions = self.compactions.clone();
        let validated =
            SessionDocument::from_parts(metadata, runtime_lock, compactions, segments, events)?;
        Ok(Some(GenerationBuildOutput {
            metadata: validated.metadata,
            runtime_lock: validated.runtime_lock,
            compactions: validated.compactions,
            events: validated.events.into_vec(),
            history_target_seq: target,
        }))
    }
}

/// Returns the writable checkpoint slot when `event` can host Provider provenance.
/// 在 `event` 可以承载供应商来源时返回可写的检查点字段。
fn replay_slot(event: &mut ConversationEvent) -> Option<&mut Option<ProviderSource>> {
    match &mut event.event {
        EventBody::AssistantReasoning(reasoning) => Some(&mut reasoning.provider_source),
        EventBody::AssistantText(text) => Some(&mut text.provider_source),
        EventBody::ToolCall(tool) => Some(&mut tool.provider_source),
        _ => None,
    }
}
