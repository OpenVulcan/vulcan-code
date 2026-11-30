use vulcan_context::{SessionMessageEntry, SessionMessageKind};

use super::tail::{
    select_compaction_tail, session_api_round_segments, tail_selection_at_boundary,
    tail_selection_for_explicit_start,
};
use super::time::current_unix_millis_text;
use super::{CompactionPlan, CompactionPlanInput};
/// Plans the compaction step and returns the source slice plus checkpoint metadata when compaction is needed.
/// 规划压缩步骤，并在需要压缩时返回源消息切片与检查点元数据。
pub fn plan_context_compaction(input: CompactionPlanInput<'_>) -> Option<CompactionPlan> {
    plan_compaction(input, TailMode::Recent)
}

/// Plans an image-only retirement even when the complete text tail fits and must be retained.
/// 在完整文字尾部可容纳且必须保留时，仍规划仅退役图片的压缩。
pub fn plan_conversation_image_compaction(
    input: CompactionPlanInput<'_>,
) -> Option<CompactionPlan> {
    plan_compaction(input, TailMode::ImageRetirement)
}

/// Plans `input` with a durable closed-turn boundary. An explicit source must match that boundary.
/// 使用持久化的已闭合回合边界规划 `input`。显式指定的来源终点必须与该边界一致。
/// `completed_through` identifies the last eligible history message. Returns no plan for live input alone.
/// `completed_through` 标识最后一条合格历史消息。仅有当前待处理输入时返回空计划。
pub fn plan_session_context_compaction<'a>(
    input: CompactionPlanInput<'a>,
    completed_through: Option<&'a str>,
) -> Option<CompactionPlan> {
    if input.source_until_message_id.is_some() && input.source_until_message_id != completed_through
    {
        return None;
    }
    plan_compaction(input, TailMode::Session { completed_through })
}

/// Distinguishes adaptive retention, image retirement, and an authoritative session turn boundary.
/// 区分自适应保留、图片退役以及持久会话的权威回合边界。
enum TailMode<'a> {
    /// Keeps whole recent API rounds under the configured policy.
    /// 根据配置策略保留完整的近期 API 执行段。
    Recent,
    /// Allows a media operation to retain the entire text history.
    /// 允许媒体操作保留全部文本历史。
    ImageRetirement,
    /// Permits the completed prefix ending at `completed_through` to be summarized at any length.
    /// 允许总结截止到 `completed_through` 的任意长度已完成历史。
    Session { completed_through: Option<&'a str> },
}

/// Builds the source and replay suffix of `input` using `mode`, returning None for an ineligible source.
/// 通过 `mode` 确定 `input` 的摘要来源和回放后缀，来源不满足条件时返回空。
fn plan_compaction(input: CompactionPlanInput<'_>, mode: TailMode<'_>) -> Option<CompactionPlan> {
    let context_start_index = input
        .context_start_message_id
        .and_then(|context_start_message_id| {
            input
                .messages
                .iter()
                .position(|message| message.id == context_start_message_id)
        })
        .unwrap_or(0);
    let context_candidates = input.messages[context_start_index..]
        .iter()
        .filter(|message| message.contributes_to_context())
        .cloned()
        .collect::<Vec<_>>();

    let tail_selection = match input.source_until_message_id {
        Some(source_until_message_id) => {
            let retained_tail_start = context_candidates
                .iter()
                .position(|message| message.id == source_until_message_id)
                .map(|index| index.saturating_add(1))?;
            if matches!(mode, TailMode::Session { .. }) {
                tail_selection_at_boundary(&context_candidates, retained_tail_start, input.policy)
            } else {
                tail_selection_for_explicit_start(
                    &context_candidates,
                    retained_tail_start,
                    input.policy,
                )?
            }
        }
        None => {
            // Retain recent context when possible. A requested compaction may still consume short closed history.
            // 优先保留近期上下文。明确需要压缩时，短小的已闭合历史也可作为来源。
            let recent = select_compaction_tail(&context_candidates, input.policy);
            if recent.start_index == 0
                && let TailMode::Session { completed_through } = mode
            {
                // Within one active turn, retain its newest complete API segment including its tool results.
                // 只有活动回合时，完整保留最新的 API 执行段及其工具结果。
                let start = match completed_through {
                    Some(id) => {
                        context_candidates
                            .iter()
                            .position(|message| message.id == id)?
                            + 1
                    }
                    None => {
                        session_api_round_segments(&context_candidates)
                            .last()?
                            .start
                    }
                };
                tail_selection_at_boundary(&context_candidates, start, input.policy)
            } else {
                recent
            }
        }
    };
    let retained_tail_start = tail_selection.start_index;
    if retained_tail_start == 0
        && (!matches!(mode, TailMode::ImageRetirement) || context_candidates.is_empty())
    {
        return None;
    }

    let compaction_source = &context_candidates[..retained_tail_start];
    let source_until_message_id = compaction_source.last().map(|message| message.id.clone());
    let source_until_turn_index = source_until_message_id
        .as_deref()
        .and_then(|message_id| absolute_turn_index_for_message(input.all_messages, message_id));
    let retained_tail_start_turn_index = context_candidates
        .get(retained_tail_start)
        .and_then(|message| absolute_turn_index_for_message(input.all_messages, &message.id));
    let created_at = current_unix_millis_text();

    Some(CompactionPlan {
        source_messages: compaction_source.to_vec(),
        source_until_message_id,
        source_until_turn_index,
        retained_tail_start_turn_index,
        compaction_id: format!("session-{}-compaction-{created_at}", input.session_label),
        created_at,
        policy: input.policy,
        tail_selection: tail_selection.report,
    })
}

fn absolute_turn_index_for_message(
    messages: &[SessionMessageEntry],
    message_id: &str,
) -> Option<i64> {
    let mut current_turn_index = -1_i64;

    for message in messages {
        if matches!(message.kind, SessionMessageKind::User) {
            current_turn_index = current_turn_index.saturating_add(1);
        }
        if message.id == message_id {
            return Some(current_turn_index.max(0));
        }
    }

    None
}
