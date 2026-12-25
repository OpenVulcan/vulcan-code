import { describe, expect, it } from "vitest";

import { selectClosedToolClockRecovery, selectConversationContinueCandidateV1, selectQueuedTurnDispatchCandidateV1 } from "./conversation-continuation-selector-v1";
import type { ConversationEventWindowControllerSnapshot } from "./conversation-event-window-controller";
import type {
  ApiPurposeKind,
  ClientActionId,
  ConversationEventBody,
  ConversationEventSummary,
} from "./conversation-event-window-store";

/** Stable open Turn used by every selector fixture.
 * 每个 selector 夹具使用的稳定开放 Turn。 */
const OPEN_TURN_ID = 7;

/** Strongly typed ApiStats body used by selector-only fixtures.
 * selector 专用夹具使用的强类型 ApiStats 事件体。 */
type ApiStatsEventBody = Extract<ConversationEventBody, { kind: "api_stats" }>;

/** Builds one canonical event summary in exact seq order.
 * 按精确 seq 顺序构建一条 canonical 事件摘要。 */
function summary(
  seq: number,
  event: ConversationEventBody,
  eventRevision = 1,
): ConversationEventSummary {
  return {
    seq,
    turn_id: OPEN_TURN_ID,
    created_at_ms: seq,
    updated_at_ms: seq,
    event_revision: eventRevision,
    visibility: event.kind === "api_stats" ? "ui_only" : "host_only",
    event,
  };
}

/** Builds one HostOnly physical API start boundary.
 * 构建一条 HostOnly 物理 API 起始边界。
 * @param apiCallId exact physical request identity; purpose distinguishes business from auxiliary work.
 *                 精确物理请求身份；purpose 区分业务与辅助请求。
 * @returns the canonical start event used by selector fixtures.
 *          选择器夹具使用的规范起始事件。 */
function apiStarted(apiCallId: number, purpose: ApiPurposeKind = "main_generation"): ConversationEventBody {
  return {
    kind: "api_started",
    api_call_id: apiCallId,
    purpose,
    request: { provider: "provider", model: "model" },
  };
}

/** Builds one typed API statistic with an explicit continuation policy.
 * 构建一条携带显式 Continue 策略的强类型 API 统计。
 * @param apiCallId physical identity; eligibility, status and endReason freeze its terminal policy.
 *                 物理身份；eligibility、status 与 endReason 固定其终态策略。
 * @param purpose canonical purpose of the matching request start.
 *                对应请求起始事件的规范用途。
 * @returns a canonical statistic paired with that physical request.
 *          与该物理请求配对的规范统计。 */
function apiStats(
  apiCallId: number,
  eligibility: "allowed" | "forbidden",
  status: ApiStatsEventBody["status"] = "interrupted",
  endReason: NonNullable<ApiStatsEventBody["end_reason"]> = status === "interrupted"
    ? "user_interrupted"
    : "completed_successfully",
  purpose: ApiPurposeKind = "main_generation",
): ConversationEventBody {
  return {
    kind: "api_stats",
    api_call_id: apiCallId,
    purpose,
    provider: "provider",
    model: "model",
    usage: {},
    status,
    end_reason: endReason,
    continuation_eligibility: eligibility,
    timing: { completed_at_ms: 20 },
  };
}

/** Builds one complete controller snapshot without consulting legacy summaries.
 * 在不查询旧摘要的情况下构建一份完整控制器快照。 */
function snapshot(
  events: readonly ConversationEventSummary[],
  options: {
    openTurnId?: number | null;
    windowGeneration?: number;
  } = {},
): ConversationEventWindowControllerSnapshot {
  return {
    owner: {
      session_id: "session-continue-v1",
      window_generation: options.windowGeneration ?? 1,
    },
    service_epoch: "service-continue-v1",
    memory_revision: 1,
    durable_revision: 1,
    events,
    older_before_seq: null,
    has_more: false,
    open_turn_id: options.openTurnId === undefined ? OPEN_TURN_ID : options.openTurnId,
    open_turn_start_seq: options.openTurnId === null ? null : 1,
    session_config: null,
  };
}

describe("V1 conversation continuation selector", () => {
  it("allows one unclaimed follow-up after a pre-dispatch failure, never a replay of the previous API", () => {
    const started = summary(1, apiStarted(11));
    const stats = summary(3, apiStats(11, "forbidden", "completed"));
    const insert = summary(4, {
      kind: "user_input", input_source: "pending_in_turn", input_id: 17,
      client_action_id: "insert" as ClientActionId, text: "next task",
    });
    const child = summary(5, {
      kind: "subagent_return", child_segment_generation: 1, child_root_action_id: "root",
      child_session_id: "child", child_task_id: "task", content: "done", source_assistant_text_seq: 4,
      source_from_seq: 4, source_to_seq: 4, child_turn_stats_seq: 6,
    });
    const failure = summary(6, {
      kind: "display_note", notice_kind: "system_error", severity: "error",
      reason_code: "stream_finished_without_v1_api_terminal",
    });
    const operation_id = `parent-failure:${OPEN_TURN_ID}:1:1:settlement`;
    const pause = {
      ...summary(7, {
        kind: "collaboration", version: 1, operation_id, event_kind: "run_control_changed",
        after_state: { kind: "run_control", transition: { operation_id, state: "main_only", changed_at_ms: 7 } },
      }),
      turn_id: null,
    };
    const compact = [
      summary(4, apiStarted(12, "compaction")),
      summary(5, apiStats(12, "forbidden", "completed", "completed_successfully", "compaction")),
    ];
    const interleaved = [started, { ...child, seq: 2 }, stats, failure, pause];
    expect(selectConversationContinueCandidateV1(snapshot(interleaved))?.api_call_id).toBe(11);
    for (const pending of [[insert], [child], compact]) {
      const events = [started, stats, ...pending, failure, pause];
      expect(selectConversationContinueCandidateV1(snapshot(events))?.api_call_id).toBe(11);
      expect(selectConversationContinueCandidateV1(snapshot(events, { windowGeneration: 2 }))).toBeNull();
      expect(selectConversationContinueCandidateV1(snapshot([...events, summary(8, apiStarted(13))]))).toBeNull();
      const resumed = summary(8, { kind: "execution_control", control_kind: "turn_resumed" });
      expect(selectConversationContinueCandidateV1(snapshot([...events, resumed]))).toBeNull();
    }
    const incomplete = summary(2, {
      kind: "tool_call", api_call_id: 11, tool_call_id: 15, tool_name: "shell_command",
      request_stream_id: "call", input: {}, status: "interrupted",
    });
    for (const events of [
      [started, stats, failure, pause, { ...child, seq: 8 }],
      [started, stats, insert, pause],
      [started, incomplete, stats, insert, failure, pause],
      [started, summary(3, apiStats(11, "forbidden", "failed", "provider_error")), insert, failure, pause],
    ]) expect(selectConversationContinueCandidateV1(snapshot(events))).toBeNull();
  });

  it("offers explicit recovery only for a saved tool batch and the matching legacy clock failure", () => {
    const started = summary(1, apiStarted(3));
    const tool = summary(2, {
      kind: "tool_call", api_call_id: 3, tool_call_id: 4, request_stream_id: "item",
      tool_name: "shell_command", status: "completed", input: {}, output: { ok: true }, finished_at_ms: 18,
    });
    const stats = summary(3, {
      ...apiStats(3, "forbidden", "failed", "unknown") as ApiStatsEventBody,
      error: {
        category: "unknown", error_code: "stream_finished_without_v1_api_terminal",
        message: "Tool recovery durability barrier was rejected before execution could advance: V1 session domain failure: invalid physical API terminal fact field timing.completed_at_ms",
      },
    });
    const boundary = summary(4, { kind: "turn_boundary", purpose: "business", reason: "failed", outcome: "stopped" });
    const closed = (events: ConversationEventSummary[]) => snapshot(events, { openTurnId: null });
    const candidate = selectClosedToolClockRecovery(closed([started, tool, stats, boundary]));
    expect(candidate?.recoveryActionId).toBe(`tool-clock:${OPEN_TURN_ID}:3:${stats.seq}:${stats.created_at_ms}`);
    const changed = { ...stats, created_at_ms: stats.created_at_ms + 1 };
    expect(selectClosedToolClockRecovery(closed([started, tool, changed, boundary]))?.recoveryActionId)
      .not.toBe(candidate?.recoveryActionId);
    const interrupted = summary(5, { ...tool.event as Extract<ConversationEventBody, { kind: "tool_call" }>, status: "interrupted", tool_call_id: 7 });
    expect(selectClosedToolClockRecovery(closed([started, tool, interrupted, stats, boundary]))).toBeNull();
    expect(selectConversationContinueCandidateV1(snapshot([started, tool, stats]))).not.toBeNull();
    expect(selectClosedToolClockRecovery(closed([started, stats, boundary]))).toBeNull();
    expect(selectClosedToolClockRecovery(closed([started, tool, stats, boundary, { ...summary(5, apiStarted(6)), turn_id: 99 }]))).toBeNull();
    expect(selectClosedToolClockRecovery(closed([started, tool, summary(3, apiStats(3, "forbidden", "failed", "unknown")), boundary]))).toBeNull();
  });

  it("recovers only the original queued root before a business request starts", () => {
    // queuedInput identifies the durable root and retains its action across auxiliary APIs.
    // queuedInput 标识可靠根输入，在辅助 API 前后保持原始动作身份。
    const queuedInput = summary(1, {
      kind: "user_input", input_id: 3, input_source: "queued_scheduled",
      client_action_id: "original-queued" as ClientActionId, text: "queued input",
    });
    expect(selectQueuedTurnDispatchCandidateV1(snapshot([
      queuedInput, summary(2, apiStarted(4, "compaction")),
      summary(3, apiStats(4, "forbidden", "completed", "completed_successfully", "compaction")),
    ]))).toMatchObject({ queuedInputActionId: "original-queued" });
    expect(selectQueuedTurnDispatchCandidateV1(snapshot([queuedInput, summary(2, apiStarted(5))]))).toBeNull();
    expect(selectQueuedTurnDispatchCandidateV1(snapshot([queuedInput], { openTurnId: null }))).toBeNull();
  });
  it("returns the latest terminal allowed ApiStats as one UI-only identity", () => {
    // controllerSnapshot contains one complete claimable physical API boundary.
    // controllerSnapshot 包含一个完整可领取的物理 API 边界。
    const controllerSnapshot = snapshot([
      summary(1, apiStarted(11)),
      summary(2, apiStats(11, "allowed"), 3),
    ]);

    expect(selectConversationContinueCandidateV1(controllerSnapshot)).toEqual({
      ui_identity: JSON.stringify(["session-continue-v1", 1, OPEN_TURN_ID, 2, 3]),
      session_id: "session-continue-v1",
      window_generation: 1,
      open_turn_id: OPEN_TURN_ID,
      api_call_id: 11,
      api_stats_seq: 2,
      api_stats_event_revision: 3,
    });
  });

  it("rejects forbidden, non-terminal, and missing-open-Turn snapshots", () => {
    // forbidden carries a terminal API policy that explicitly disallows Continue.
    // forbidden 携带明确禁止 Continue 的终态 API 策略。
    const forbidden = snapshot([
      summary(1, apiStarted(11)),
      summary(2, apiStats(11, "forbidden")),
    ]);
    // inFlight proves an allowed label cannot bypass the terminal-status requirement.
    // inFlight 证明 allowed 标签不能绕过终态状态要求。
    const inFlight = snapshot([
      summary(1, apiStarted(11)),
      summary(2, apiStats(11, "allowed", "in_progress")),
    ]);
    // closed has no authoritative open Turn even though old events remain loaded.
    // closed 虽然仍加载旧事件，但没有权威开放 Turn。
    const closed = snapshot(forbidden.events, { openTurnId: null });

    expect(selectConversationContinueCandidateV1(forbidden)).toBeNull();
    expect(selectConversationContinueCandidateV1(inFlight)).toBeNull();
    expect(selectConversationContinueCandidateV1(closed)).toBeNull();
  });

  it.each([
    ["allowed", true],
    ["forbidden", false],
  ] as const)(
    "uses persisted %s eligibility for a process-interrupted API instead of recomputing from reason",
    (eligibility, expectedCandidate) => {
      // crashed closes with the exact process-interrupted reason and an independently persisted policy.
      // crashed 使用精确的进程中断原因与独立持久化策略闭合。
      const crashed = snapshot([
        summary(1, apiStarted(11)),
        summary(2, apiStats(11, eligibility, "interrupted", "process_interrupted")),
      ]);

      expect(selectConversationContinueCandidateV1(crashed) !== null).toBe(expectedCandidate);
    },
  );

  it("uses only the last physical API boundary in the open Turn", () => {
    // awaitingLatest starts a newer physical API after an older allowed terminal boundary.
    // awaitingLatest 在旧 allowed 终态边界后启动更新的物理 API。
    const awaitingLatest = snapshot([
      summary(1, apiStarted(11)),
      summary(2, apiStats(11, "allowed")),
      summary(3, apiStarted(12)),
    ]);
    // forbiddenLatest closes the newer boundary with a forbidden policy.
    // forbiddenLatest 使用 forbidden 策略闭合更新边界。
    const forbiddenLatest = snapshot([
      ...awaitingLatest.events,
      summary(4, apiStats(12, "forbidden")),
    ]);
    // allowedLatest closes the newer boundary with the only eligible policy.
    // allowedLatest 使用唯一可领取策略闭合更新边界。
    const allowedLatest = snapshot([
      ...awaitingLatest.events,
      summary(4, apiStats(12, "allowed"), 2),
    ]);

    expect(selectConversationContinueCandidateV1(awaitingLatest)).toBeNull();
    expect(selectConversationContinueCandidateV1(forbiddenLatest)).toBeNull();
    expect(selectConversationContinueCandidateV1(allowedLatest)).toMatchObject({
      api_call_id: 12,
      api_stats_seq: 4,
      api_stats_event_revision: 2,
    });
  });

  it.each(["compaction", "question_execution"] as const)(
    "does not let interrupted %s authorize Continue after a completed business request",
    (purpose) => {
      // The auxiliary interruption must leave new composer input on the ordinary root-input path.
      // 辅助中断必须让新的输入区消息沿普通根输入路径发送。
      const stoppedAuxiliary = snapshot([
        summary(1, apiStarted(11)),
        summary(2, apiStats(11, "forbidden", "completed")),
        summary(3, apiStarted(12, purpose)),
        summary(4, apiStats(12, "allowed", "interrupted", "user_interrupted", purpose)),
      ]);

      expect(selectConversationContinueCandidateV1(stoppedAuxiliary)).toBeNull();
    },
  );

  it.each(["compaction", "question_execution"] as const)(
    "preserves the business continuation identity after terminal %s",
    (purpose) => {
      // Auxiliary completion cannot revoke an otherwise recoverable business boundary.
      // 辅助请求完成不能撤销原本可恢复的业务边界。
      const completedAuxiliary = snapshot([
        summary(1, apiStarted(11)),
        summary(2, apiStats(11, "allowed"), 3),
        summary(3, apiStarted(12, purpose)),
        summary(4, apiStats(12, "forbidden", "completed", "completed_successfully", purpose)),
      ]);

      expect(selectConversationContinueCandidateV1(completedAuxiliary)).toMatchObject({
        api_call_id: 11,
        api_stats_seq: 2,
        api_stats_event_revision: 3,
      });
    },
  );

  it.each(["compaction", "question_execution"] as const)(
    "keeps active %s exclusive and cannot infer a missing business boundary",
    (purpose) => {
      // An auxiliary start still owns the physical execution until its matching terminal arrives.
      // 辅助起始事件在匹配终态到达之前仍拥有物理执行权。
      const activeAuxiliary = snapshot([
        summary(1, apiStarted(11)),
        summary(2, apiStats(11, "allowed")),
        summary(3, apiStarted(12, purpose)),
      ]);
      // A window containing only auxiliary work provides no business continuation authority.
      // 仅包含辅助工作的窗口不提供业务继续许可。
      const auxiliaryOnly = snapshot([
        summary(1, apiStarted(12, purpose)),
        summary(2, apiStats(12, "allowed", "interrupted", "user_interrupted", purpose)),
      ]);

      expect(selectConversationContinueCandidateV1(activeAuxiliary)).toBeNull();
      expect(selectConversationContinueCandidateV1(auxiliaryOnly)).toBeNull();
    },
  );

  it.each(["compaction", "question_execution"] as const)(
    "does not revive a consumed Continue action after interrupted %s",
    (purpose) => {
      // A preparation-time auxiliary request cannot undo the existing Continue admission.
      // 准备阶段的辅助请求不能撤销既有 Continue 准入。
      const consumed = snapshot([
        summary(1, apiStarted(11)),
        summary(2, apiStats(11, "allowed")),
        summary(3, { kind: "execution_control", control_kind: "turn_resumed", api_call_id: 11 }),
        summary(4, apiStarted(12, purpose)),
        summary(5, apiStats(12, "allowed", "interrupted", "user_interrupted", purpose)),
      ]);

      expect(selectConversationContinueCandidateV1(consumed)).toBeNull();
    },
  );

  it.each(["main_only", "main_and_subagents"] as const)("preserves replay policy after a parent failure and %s", (state) => {
    const control = (seq: number, operation_id: string, status: typeof state) => ({
      ...summary(seq, {
        kind: "collaboration", version: 1, operation_id, event_kind: "run_control_changed",
        after_state: { kind: "run_control", transition: { operation_id, state: status, changed_at_ms: seq } },
      }),
      turn_id: null,
    });
    const pause = control(3, `parent-failure:${OPEN_TURN_ID}:1:1:settle-one`, "main_only");
    const stop = control(4, "conversation-stop:user", state);
    for (const policy of ["allowed", "forbidden"] as const) {
      const events = [summary(1, apiStarted(11)), summary(2, apiStats(11, policy, "failed", "provider_error")), pause];
      for (const history of [events, [...events, stop]]) {
        expect(selectConversationContinueCandidateV1(snapshot(history))?.api_call_id).toBe(policy === "allowed" ? 11 : undefined);
        expect(selectConversationContinueCandidateV1(snapshot([...history, summary(5, apiStarted(12))]))).toBeNull();
      }
    }
  });

  it.each(["main_only", "main_and_subagents"] as const)("releases an unbound resume after %s", (state) => {
    const original = [summary(1, apiStarted(11)), summary(2, apiStats(11, "allowed"))];
    const stop = {
      ...summary(4, {
        kind: "collaboration", version: 1, operation_id: "stop", event_kind: "run_control_changed",
        after_state: { kind: "run_control", transition: { operation_id: "stop", state, changed_at_ms: 4 } },
      }),
      turn_id: null,
    };
    const resumed = summary(3, { kind: "execution_control", control_kind: "turn_resumed" });
    const events = [...original, resumed, stop];
    const recovered = selectConversationContinueCandidateV1(snapshot(events));
    expect(recovered?.api_call_id).toBe(11);
    expect(recovered?.ui_identity).not.toBe(selectConversationContinueCandidateV1(snapshot(original))?.ui_identity);
    expect(selectConversationContinueCandidateV1(snapshot([...events, { ...resumed, seq: 5 }]))).toBeNull();
    expect(selectConversationContinueCandidateV1(snapshot([...events, summary(5, apiStarted(12))]))).toBeNull();
    expect(selectConversationContinueCandidateV1(snapshot([original[0], summary(2, apiStats(11, "forbidden")), resumed, stop]))).toBeNull();
  });

  it.each(["turn_continue_requested", "turn_resumed"] as const)(
    "consumes an allowed candidate after %s",
    (controlKind) => {
      // consumed appends the exact same-Turn execution control after terminal ApiStats.
      // consumed 在终态 ApiStats 后追加精确的同 Turn 执行控制。
      const consumed = snapshot([
        summary(1, apiStarted(11)),
        summary(2, apiStats(11, "allowed")),
        summary(3, { kind: "execution_control", control_kind: controlKind, api_call_id: 11 }),
      ]);

      expect(selectConversationContinueCandidateV1(consumed)).toBeNull();
    },
  );

  it("changes identity after edit generation and preserves it across reconnect reload", () => {
    // events represents the same durable open-Turn facts before and after reconnect.
    // events 表示重连前后相同的可靠开放 Turn 事实。
    const events = [
      summary(1, apiStarted(11)),
      summary(2, apiStats(11, "allowed"), 4),
    ];
    // original is the first hydrated owner generation.
    // original 是首次 hydration 的 owner 代际。
    const original = selectConversationContinueCandidateV1(snapshot(events));
    // reloaded is a byte-equivalent durable hydration in the same generation.
    // reloaded 是同一代际中按字节等价的可靠 hydration。
    const reloaded = selectConversationContinueCandidateV1(snapshot(structuredClone(events)));
    // edited belongs to a newer segment generation after explicit rebase.
    // edited 属于显式 rebase 后更新的 segment 代际。
    const edited = selectConversationContinueCandidateV1(snapshot(events, { windowGeneration: 2 }));

    expect(reloaded).toEqual(original);
    expect(edited?.ui_identity).not.toBe(original?.ui_identity);
    expect(edited?.window_generation).toBe(2);
  });
});
