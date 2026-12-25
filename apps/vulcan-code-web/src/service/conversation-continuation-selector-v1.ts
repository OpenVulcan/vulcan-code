import {
  isTerminalApiStatsStatus,
  type ApiPurposeKind,
  type ConversationEventBody,
  type ConversationEventSummary,
} from "./conversation-event-window-store";
import type { ConversationEventWindowControllerSnapshot } from "./conversation-event-window-controller";

/** One terminal ApiStats event that may authorize an explicit V1 Continue action.
 * 一条可能授权显式 V1 Continue 操作的终态 ApiStats 事件。 */
type ApiStatsSummary = ConversationEventSummary & {
  event: Extract<ConversationEventBody, { kind: "api_stats" }>;
};

/** UI-only identity of one exact continuation candidate in the current event generation.
 * 当前事件代际中一个精确 Continue 候选的纯 UI 身份。 */
export interface ConversationContinueCandidateV1 {
  /** Unambiguous local identity; it is never included in the service request.
   * 无歧义的本地身份；绝不包含在服务请求中。 */
  ui_identity: string;
  /** Session that owns the open Turn.
   * 持有开放 Turn 的会话。 */
  session_id: string;
  /** Edit generation that owns the loaded event window.
   * 持有已加载事件窗口的编辑代际。 */
  window_generation: number;
  /** Exact open logical Turn selected by the controller boundary.
   * 控制器边界选中的精确开放逻辑 Turn。 */
  open_turn_id: number;
  /** Physical API call whose terminal policy allows continuation.
   * 终态策略允许继续的物理 API 调用。 */
  api_call_id: number;
  /** Seq of the authoritative terminal ApiStats event.
   * 权威终态 ApiStats 事件的 seq。 */
  api_stats_seq: number;
  /** In-place revision of the authoritative terminal ApiStats event.
   * 权威终态 ApiStats 事件的原位修订号。 */
  api_stats_event_revision: number;
}

/** Selects the continuation candidate authorized by the latest business API after all physical work stops.
 * 全部物理请求停止后，选择最近业务 API 授权的 Continue 候选。
 *
 * @param snapshot complete controller window including HostOnly events.
 *                 包含 HostOnly 事件的完整控制器窗口。
 * @returns one UI-only candidate, or null when the open Turn is not claimable.
 *          一条纯 UI 候选；开放 Turn 不可领取时返回 null。 */
export function selectConversationContinueCandidateV1(
  snapshot: ConversationEventWindowControllerSnapshot,
): ConversationContinueCandidateV1 | null {
  // owner and openTurnId are the only authoritative session/Turn boundaries.
  // owner 与 openTurnId 是唯一权威的会话/Turn 边界。
  const owner = snapshot.owner;
  const openTurnId = snapshot.open_turn_id;
  if (owner === null || openTurnId === null) return null;

  // latestApiCallId includes auxiliaries because every active physical request remains exclusive.
  // latestApiCallId 包含辅助请求，因为每个活动物理请求都仍保持排他。
  let latestApiCallId: number | null = null;
  // latestApiIsTerminal prevents a business candidate from bypassing an active auxiliary request.
  // latestApiIsTerminal 防止业务候选绕过仍活动的辅助请求。
  let latestApiIsTerminal = false;
  // latestBusinessApiCallId mirrors Core: auxiliary requests cannot grant or revoke business Continue.
  // latestBusinessApiCallId 对齐 Core：辅助请求不能授予或撤销业务 Continue。
  let latestBusinessApiCallId: number | null = null;
  let businessStart: number | null = null;
  // terminalStats retains only the exact latest business terminal, never an auxiliary terminal.
  // terminalStats 只保留精确的最近业务终态，不采用辅助终态。
  let terminalStats: ApiStatsSummary | null = null;
  for (const summary of snapshot.events) {
    if (summary.turn_id !== openTurnId) continue;
    if (summary.event.kind === "api_started") {
      latestApiCallId = summary.event.api_call_id;
      latestApiIsTerminal = false;
      if (isBusinessApiPurpose(summary.event.purpose)) {
        latestBusinessApiCallId = summary.event.api_call_id;
        businessStart = summary.seq;
        terminalStats = null;
      }
      continue;
    }
    if (summary.event.kind === "api_stats") {
      if (summary.event.api_call_id === latestApiCallId) {
        latestApiIsTerminal = isTerminalApiStatsStatus(summary.event.status);
      }
      if (summary.event.api_call_id === latestBusinessApiCallId) {
        terminalStats = summary as ApiStatsSummary;
      }
    }
  }

  if (
    !latestApiIsTerminal
    || terminalStats === null
    || (terminalStats.event.continuation_eligibility !== "allowed"
      && !savedToolClockFailure(snapshot, terminalStats)
      && !hasUndispatchedFollowup(snapshot, terminalStats, businessStart))
    || !isTerminalApiStatsStatus(terminalStats.event.status)
  ) {
    return null;
  }

  // Auxiliary work does not supersede the business boundary or undo an admitted Continue action.
  // 辅助工作不会替代业务边界，也不能撤销已准入的 Continue 动作。
  // Session-level Stop events have no turn_id. Only a later explicit stop releases a claimed action.
  // 会话级停止事件没有 turn_id，只有后续明确停止才能释放已领取的动作。
  let claimedSeq: number | null = null;
  let stopSeq: number | null = null;
  for (const summary of snapshot.events) {
    if (summary.seq <= terminalStats.seq) continue;
    if (summary.event.kind === "collaboration" && summary.event.after_state.kind === "run_control") {
      const state = summary.event.after_state.transition.state;
      stopSeq = state === "main_only" || state === "main_and_subagents" ? summary.seq : null;
    }
    if (summary.turn_id !== openTurnId) continue;
    if (summary.event.kind === "api_started" && isBusinessApiPurpose(summary.event.purpose)) return null;
    if (
      summary.event.kind === "execution_control"
      && (
        summary.event.control_kind === "turn_continue_requested"
        || summary.event.control_kind === "turn_resumed"
      )
    ) {
      claimedSeq = summary.seq;
    }
  }
  if (claimedSeq !== null && (stopSeq === null || stopSeq <= claimedSeq)) return null;

  // uiIdentity is an unambiguous JSON tuple and never becomes transport authorization.
  // uiIdentity 是无歧义 JSON 元组，绝不会成为传输授权信息。
  const uiIdentity = JSON.stringify([
    owner.session_id,
    owner.window_generation,
    openTurnId,
    terminalStats.seq,
    terminalStats.event_revision,
    ...(claimedSeq === null ? [] : [stopSeq]),
  ]);
  return {
    ui_identity: uiIdentity,
    session_id: owner.session_id,
    window_generation: owner.window_generation,
    open_turn_id: openTurnId,
    api_call_id: terminalStats.event.api_call_id,
    api_stats_seq: terminalStats.seq,
    api_stats_event_revision: terminalStats.event_revision,
  };
}

/** Mirror Core's parent preparation failure check. The new input owns the next API.
 * 与 Core 的父回合准备失败校验一致。下一条 API 由尚未派发的新输入触发。 */
function hasUndispatchedFollowup(
  snapshot: ConversationEventWindowControllerSnapshot,
  stats: ApiStatsSummary,
  businessStart: number | null,
): boolean {
  if (!snapshot.owner || businessStart === null || stats.event.status !== "completed"
    || stats.event.end_reason !== "completed_successfully" || stats.event.error) return false;
  let boundary = businessStart;
  let pending = false;
  let failed = false;
  let paused = false;
  for (const { seq, turn_id, event } of snapshot.events) {
    if (event.kind === "collaboration" && event.after_state.kind === "run_control") {
      const transition = event.after_state.transition;
      const prefix = `parent-failure:${stats.turn_id}:${snapshot.owner.window_generation}:${boundary}:`;
      paused = failed && transition.state === "main_only" && transition.operation_id.startsWith(prefix);
    }
    if (turn_id !== stats.turn_id) continue;
    if (event.kind === "tool_call" && (event.output === undefined || event.finished_at_ms === undefined
      || !["completed", "failed", "cancelled", "stopped"].includes(event.status))) return false;
    if (seq <= businessStart) continue;
    if (event.kind === "execution_control" && event.control_kind === "turn_resumed") boundary = seq;
    if ((event.kind === "user_input" && (event.input_source === "pending_in_turn" || event.input_source === "agent_message"))
      || event.kind === "subagent_return"
      || (event.kind === "api_stats" && event.purpose === "compaction" && event.status === "completed")) {
      pending = true;
    }
    if (seq > stats.seq && pending && event.kind === "display_note" && event.notice_kind === "system_error"
      && event.reason_code === "stream_finished_without_v1_api_terminal" && event.api_call_id === undefined) {
      failed = true;
    }
  }
  return paused;
}

/** Core rechecks the exact durable tool batch before admitting recovery.
 * Core 准入恢复前会重新校验该批工具的可靠结果。 */
function savedToolClockFailure(snapshot: ConversationEventWindowControllerSnapshot, stats: ApiStatsSummary): boolean {
  const { error, status, purpose, api_call_id } = stats.event;
  if (status !== "failed" || stats.event.end_reason !== "unknown" || error?.category !== "unknown"
    || stats.event.continuation_eligibility !== "forbidden" || !isBusinessApiPurpose(purpose)
    || !error?.message.includes("Tool recovery durability barrier was rejected before execution could advance: V1 session domain failure: invalid physical API terminal fact field timing.")
    || !["stream_finished_without_v1_api_terminal", "stream_failed_after_v1_api_terminal", "tool_result_persistence_failed"].includes(error.error_code ?? "")) return false;
  let found = false;
  for (const { event, turn_id } of snapshot.events) {
    if (turn_id !== stats.turn_id || event.kind !== "tool_call" || event.api_call_id !== api_call_id) continue;
    if (event.output === undefined || event.finished_at_ms === undefined
      || !["completed", "failed", "cancelled", "stopped"].includes(event.status)) return false;
    found = true;
  }
  return found;
}

/** A closed legacy turn requires a fresh follow-up, never an in-turn supplement.
 * 旧版已关闭回合只可显式创建后继，不接收回合内补充输入。 */
export function selectClosedToolClockRecovery(snapshot: ConversationEventWindowControllerSnapshot) {
  if (snapshot.open_turn_id !== null || !snapshot.owner) return null;
  const { session_id, window_generation } = snapshot.owner;
  let turn: number | null = null;
  let failed = false;
  for (let i = snapshot.events.length - 1; i >= 0; i--) {
    const item = snapshot.events[i];
    if (item.turn_id === null) continue;
    turn ??= item.turn_id;
    if (turn !== item.turn_id) return null;
    const event = item.event;
    if (event.kind === "turn_boundary") {
      failed = event.reason === "failed" && event.purpose === "business";
    }
    if (event.kind === "api_stats") {
      if (!failed || !savedToolClockFailure(snapshot, { ...item, event })) return null;
      return {
        session_id,
        ui_identity: JSON.stringify([session_id, window_generation, turn, item.seq, "tool-clock"]),
        closedClockRecovery: true,
        recoveryActionId: `tool-clock:${turn}:${event.api_call_id}:${item.seq}:${item.created_at_ms}`,
      };
    }
  }
  return null;
}

/** Selects a durable queued root that can be dispatched without resending its input.
 * 选择可以直接派发、无需重发输入的可靠排程根回合。
 * @param snapshot the current open turn and its authoritative root sequence.
 *                 当前开放回合及其权威根序号。
 * @returns the original queued action and UI owner, or null after business has started.
 *          原排程动作与界面归属。业务启动后返回 null。 */
export function selectQueuedTurnDispatchCandidateV1(snapshot: ConversationEventWindowControllerSnapshot) {
  // owner and openTurnId bind the action to the current V1 generation.
  // owner 和 openTurnId 将动作绑定到当前 V1 代次。
  const owner = snapshot.owner;
  const openTurnId = snapshot.open_turn_id;
  if (!owner || openTurnId === null || snapshot.open_turn_start_seq === null) return null;
  // root identifies the exact input rather than a later queued message in the same turn.
  // root 标识精确根输入，避免使用同一回合中较晚的排队消息。
  const root = snapshot.events.find((event) => event.turn_id === openTurnId && event.seq === snapshot.open_turn_start_seq);
  if (root?.event.kind !== "user_input" || root.event.input_source !== "queued_scheduled") return null;
  if (snapshot.events.some(({ event, turn_id }) => turn_id === openTurnId
    && event.kind === "api_started" && isBusinessApiPurpose(event.purpose))) return null;
  return {
    session_id: owner.session_id,
    ui_identity: JSON.stringify([owner.session_id, owner.window_generation, openTurnId, root.seq, root.event.client_action_id]),
    queuedInputActionId: root.event.client_action_id,
  };
}

/** Classifies the canonical purpose using the same business boundary as Session Core.
 * 使用与 Session Core 相同的业务边界划分规范请求用途。
 * @param purpose the declared purpose from ApiStarted, never inferred from status or model.
 *                ApiStarted 声明的用途，绝不从状态或模型推断。
 * @returns false for compaction and question execution, which cannot authorize business Continue.
 *          压缩与答疑返回 false，因为它们不能授权业务 Continue。 */
function isBusinessApiPurpose(purpose: ApiPurposeKind): boolean {
  return purpose !== "compaction" && purpose !== "question_execution";
}
