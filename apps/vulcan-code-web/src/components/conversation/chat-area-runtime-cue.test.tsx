// @vitest-environment jsdom
import * as React from "react";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { resolve } from "node:path";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { I18nProvider } from "@/i18n";
import { browserFallbackSnapshot } from "@/service/browser-fallback-workbench";
import type { ConversationEventWindowControllerSnapshot } from "@/service/conversation-event-window-controller";
import type { ConversationEventBody, ConversationEventSummary } from "@/service/conversation-event-window-store";
import {
  ConversationEventWindowExternalStoreProvider,
  createConversationEventWindowExternalStore,
} from "@/state/conversation-event-window-react";
import { THINKING_OVERLAY_EXIT_MS } from "@/components/conversation/chat-area/visual-state";
import { formatWorkProcessDuration } from "@/components/conversation/conversation-timeline";
import { DEFAULT_THINKING_DISPLAY_MODE } from "@/components/conversation/thinking-display";
import type { ChatAreaProps } from "@/components/conversation/chat-area/types";
import type { ComposerSubmission } from "@/components/composer/composer-model";
import type { TransientReasoningStatus } from "@/types";
import { applyWorkbenchDelta } from "@/state/workbench-state";

// liveStatus lets each scenario choose which request-local status competes with the runtime cue.
// liveStatus 让每个场景选择与运行提示竞争的请求局部状态。
const liveStatus: { reasoning: TransientReasoningStatus | null } = { reasoning: null };

// dockRenders records the props ChatArea hands the composer layer on every render.
// dockRenders 记录 ChatArea 每次渲染时交给输入区层的属性。
const dockRenders: Record<string, unknown>[] = [];

// transcriptRenders counts structural transcript renders separately from leaf updates.
// transcriptRenders 单独统计转录结构渲染，不包含叶子更新。
let transcriptRenders = 0;

// The event window owns one visible user prompt for the selected session; no service is started.
// 事件窗口为选中会话持有一条可见用户提示；不启动任何服务。
let eventWindow: ConversationEventWindowControllerSnapshot = {
  owner: { session_id: "test-playwright", window_generation: 1 } as ConversationEventWindowControllerSnapshot["owner"],
  service_epoch: null,
  memory_revision: 1,
  durable_revision: 1,
  events: [{
    seq: 1,
    event_revision: 1,
    visibility: "model_visible",
    event: { kind: "user_input", client_action_id: "client-1", text: "run the tests" },
  } as unknown as ConversationEventSummary],
  older_before_seq: null,
  has_more: false,
  open_turn_id: null,
  open_turn_start_seq: null,
  session_config: null,
};

// initialEvents restores the default transcript after each synthetic lifecycle test.
// initialEvents 在每个合成生命周期测试后恢复默认转录。
const initialEvents = eventWindow.events;
const initialOwner = eventWindow.owner;

// eventWindowCommands is the owner-bound command surface; like the registry's, it keeps one identity per owner.
// eventWindowCommands 是绑定归属的命令面；与 registry 一样，每个归属保持同一身份。
const eventWindowCommands = { rehydrate: async () => true, prependOlder: async () => true };

// eventWindowListeners receive controller notifications; the real external store relays them to React.
// eventWindowListeners 接收控制器通知；真实外部存储把它们转发给 React。
const eventWindowListeners = new Set<() => void>();

/** Replaces the controller snapshot's events and notifies subscribers, as one streamed delta does.
 * 替换控制器快照的事件并通知订阅者，如同一次流式增量。
 * events is the complete next event list; returns nothing. events 为完整的下一份事件列表；无返回值。 */
function publishEvents(events: ConversationEventSummary[]) {
  publishWindow({ ...eventWindow, events });
}

/** Replaces the whole controller snapshot and notifies subscribers, as an owner switch does.
 * 替换整个控制器快照并通知订阅者，如同一次归属切换。
 * next is the complete next snapshot; returns nothing. next 为完整的下一份快照；无返回值。 */
function publishWindow(next: ConversationEventWindowControllerSnapshot) {
  eventWindow = next;
  for (const listener of Array.from(eventWindowListeners)) listener();
}

// eventWindowStore is the production external store over a synthetic controller; each frame flushes on the next
// microtask, which act() drains, so one publication reaches React per streamed delta.
// eventWindowStore 是基于合成控制器的生产外部存储；每帧在下一个微任务刷新（由 act() 排空），使每个流式增量向 React 发布一次。
const eventWindowStore = createConversationEventWindowExternalStore({
  snapshot: () => eventWindow,
  subscribe: (listener) => {
    eventWindowListeners.add(listener);
    return () => eventWindowListeners.delete(listener);
  },
  commands: () => eventWindowCommands,
  status: () => ({ kind: "ready", session_id: "test-playwright" }),
}, (flush) => {
  let cancelled = false;
  queueMicrotask(() => {
    if (!cancelled) flush();
  });
  return () => {
    cancelled = true;
  };
});
vi.mock("@/state/conversation-live-stream-context", () => ({
  useConversationProviderRetryStatus: () => null,
  useConversationTransientReasoningStatus: () => liveStatus.reasoning,
  useConversationTailStatusKind: () => liveStatus.reasoning ? "transientReasoning" : null,
}));
// The transcript and composer stop at their slots: the transcript shows its tail status, the dock its floating status.
// 转录与输入区止于各自插槽：转录显示尾部状态，停靠层显示悬浮状态。
vi.mock("@/components/conversation/conversation-branch-workspace-v1", () => ({
  ConversationBranchWorkspaceV1: (props: { transientReasoningStatus?: React.ReactNode; footer?: React.ReactNode }) => {
    transcriptRenders += 1;
    return <section data-testid="transcript">{props.transientReasoningStatus}{props.footer}</section>;
  },
}));
vi.mock("@/components/conversation/chat-area/composer-dock-layer", () => ({
  ChatAreaComposerDockLayer: (props: { runtimeStatus?: React.ReactNode }) => {
    dockRenders.push(props);
    return <div data-testid="composer-dock">{props.runtimeStatus}</div>;
  },
}));
vi.mock("@/components/conversation/conversation-find-bar", () => ({ ConversationFindBar: () => null }));
vi.mock("@/components/conversation/conversation-generation-dialog-v1", () => ({ ConversationGenerationDialogV1: () => null }));
vi.mock("@/components/composer/composer-panel", () => ({
  ComposerPanel: () => <div className="vk-composer" />,
  ComposerSessionProgressCapsule: () => null,
}));
vi.mock("@/components/file-windows/file-window-taskbar", () => ({ default: () => null }));

const { ChatArea } = await import("@/components/conversation/chat-area");

/** Builds ChatArea props for a running session in the given backend run phase.
 * 为处于指定后端运行阶段的运行中会话构建 ChatArea 属性。
 * runPhase is the backend phase text; returns detached synthetic props whose callbacks are never invoked.
 * runPhase 为后端阶段文本；返回独立的合成属性，其回调从不被调用。
 */
function chatAreaProps(runPhase: string): ChatAreaProps {
  const workbench = browserFallbackSnapshot();
  workbench.conversations = workbench.conversations.map((conversation) => (
    conversation.id === "test-playwright" ? { ...conversation, status: "Running", runPhase } : conversation
  ));
  workbench.selectedConversationId = "test-playwright";
  return { workbench, selectedConversationId: "test-playwright" } as unknown as ChatAreaProps;
}

/** Stubs popup viewport observation in jsdom. Takes no inputs and returns nothing.
 * 在 jsdom 中替换浮层视区观察。无参数和返回值。 */
function stubPopupResizeObserver() {
  vi.stubGlobal("ResizeObserver", class {
    // Accepts an observed element without delivering geometry notifications.
    // 接收被观察的元素，不发送几何变化通知。
    observe() {}
    // Releases the synthetic observer without retaining any elements.
    // 释放模拟观察器，不保留任何元素。
    disconnect() {}
  });
}

describe("session runtime cue placement", () => {
  let host: HTMLDivElement;
  let root: ReturnType<typeof createRoot>;

  beforeEach(() => {
    vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
    host = document.createElement("div");
    document.body.append(host);
    root = createRoot(host);
    liveStatus.reasoning = null;
    dockRenders.length = 0;
    transcriptRenders = 0;
  });

  afterEach(async () => {
    await React.act(async () => root.unmount());
    host.remove();
    eventWindow = { ...eventWindow, owner: initialOwner, events: initialEvents, open_turn_id: null, open_turn_start_seq: null, session_config: null };
    vi.useRealTimers();
    vi.unstubAllGlobals();
  });

  /** Renders ChatArea with props, optionally observing commits with onRender; returns after the DOM settles.
   * 用 props 渲染 ChatArea，可选用 onRender 观察提交；DOM 稳定后返回。 */
  async function render(props: ChatAreaProps, onRender?: React.ProfilerOnRenderCallback) {
    // area is the real conversation surface under test.
    // area 是受测的真实会话界面。
    const area = <ChatArea {...props} />;
    await React.act(async () => root.render(
      <ConversationEventWindowExternalStoreProvider store={eventWindowStore}>
        <I18nProvider initialLocale="en-US">
          {onRender ? <React.Profiler id="chat" onRender={onRender}>{area}</React.Profiler> : area}
        </I18nProvider>
      </ConversationEventWindowExternalStoreProvider>,
    ));
  }

  /** Publishes one streamed delta through the external store and waits for React to commit it.
   * 通过外部存储发布一次流式增量，并等待 React 提交。
   * events is the complete next event list. events 为完整的下一份事件列表。 */
  async function stream(events: ConversationEventSummary[]) {
    await React.act(async () => publishEvents(events));
  }

  it("binds retries of the closed clock failure to the same terminal across window reloads", async () => {
    const events: ConversationEventSummary[] = [];
    const add = (seq: number, event: ConversationEventBody) => events.push({
      seq, event, turn_id: 7, event_revision: 1, created_at_ms: seq + 100, updated_at_ms: seq + 100, visibility: "ui_only",
    });
    add(2, { kind: "api_started", api_call_id: 8, purpose: "main_generation", request: { provider: "test", model: "test" } });
    add(3, { kind: "tool_call", api_call_id: 8, tool_call_id: 9, tool_name: "file_write", request_stream_id: "stream",
      status: "completed", input: {}, output: { ok: true }, finished_at_ms: 103 });
    add(4, {
      kind: "api_stats", api_call_id: 8, purpose: "main_generation", provider: "test", model: "test",
      usage: {}, status: "failed", end_reason: "unknown", continuation_eligibility: "forbidden", timing: { completed_at_ms: 104 },
      error: {
        category: "unknown", error_code: "stream_finished_without_v1_api_terminal",
        message: "Tool recovery durability barrier was rejected before execution could advance: V1 session domain failure: invalid physical API terminal fact field timing.completed_at_ms",
      },
    });
    add(5, { kind: "turn_boundary", purpose: "business", reason: "failed", outcome: "stopped" });
    const onContinueConversation = vi.fn(async () => false);
    await render({ ...chatAreaProps("stopped"), onContinueConversation });
    for (const window_generation of [1, 2]) {
      await React.act(async () => publishWindow({
        ...eventWindow, events, owner: { session_id: "test-playwright", window_generation },
      }));
      const button = host.querySelector<HTMLButtonElement>("button[data-continue]");
      expect(button?.disabled).toBe(false);
      await React.act(async () => { button?.click(); });
      expect(onContinueConversation).toHaveBeenLastCalledWith("test-playwright", "tool-clock:7:8:4:104", null, undefined);
    }
    expect(onContinueConversation).toHaveBeenCalledTimes(2);
  });

  // The live run can resume before the event window receives the end of the interrupted state.
  // 实时执行可能先恢复，事件窗口稍后才收到中断状态已解除的事件。
  it.each([false, true])("routes running-turn input through submission when insert=%s", async (insert) => {
    // The open turn retains the interrupted API that would ordinarily allow Continue.
    // 开放回合保留原本允许继续的中断 API。
    const turnId = 1;
    const started: ConversationEventSummary = {
      seq: 2, turn_id: turnId, event_revision: 1, created_at_ms: 2, updated_at_ms: 2,
      visibility: "host_only",
      event: { kind: "api_started", api_call_id: 1, purpose: "main_generation", request: { provider: "test", model: "test" } },
    };
    const terminal: ConversationEventSummary = {
      ...started, seq: 3, updated_at_ms: 3, visibility: "ui_only",
      event: {
        kind: "api_stats", api_call_id: 1, purpose: "main_generation", provider: "test", model: "test",
        usage: {}, status: "interrupted", end_reason: "user_interrupted", continuation_eligibility: "allowed",
        timing: { completed_at_ms: 3 },
      },
    };
    // The two callbacks distinguish normal admission from continuation, including the original insertion intent.
    // 两个回调用于区分普通准入与继续，并检查原始插队意图。
    const onSubmitPrompt = vi.fn(async () => true);
    const onContinueConversation = vi.fn(async () => true);
    const submission: ComposerSubmission = {
      ...(insert ? { insertIntoCurrentTurn: true } : {}),
      draftSlotKey: "test-draft", prompt: "Use the current project", attachments: [],
      executionMode: "build", reasoningEffort: null, modelSelection: null, sessionSettings: null,
    };
    await React.act(async () => publishWindow({
      ...eventWindow, events: [...initialEvents, started, terminal], open_turn_id: turnId, open_turn_start_seq: 1,
    }));
    // The composer must use the regular submit callback while the current run owns execution.
    // 当前运行拥有执行权时，输入区必须使用普通提交回调。
    await render({ ...chatAreaProps("toolRunning"), onSubmitPrompt, onContinueConversation });
    const submitWhileRunning = dockRenders.at(-1)?.onSubmitPrompt as ChatAreaProps["onSubmitPrompt"];
    await React.act(async () => { expect(await submitWhileRunning(submission)).toBe(true); });
    expect(onSubmitPrompt).toHaveBeenCalledExactlyOnceWith(submission);
    expect(onContinueConversation).not.toHaveBeenCalled();

    // The same durable candidate can still accept a supplement once the conversation is stopped.
    // 会话停止后，同一个可靠候选仍可接收补充消息。
    await render({ ...chatAreaProps("stopped"), onSubmitPrompt, onContinueConversation });
    const submitAfterStop = dockRenders.at(-1)?.onSubmitPrompt as ChatAreaProps["onSubmitPrompt"];
    await React.act(async () => { expect(await submitAfterStop(submission)).toBe(true); });
    expect(onContinueConversation).toHaveBeenCalledWith("test-playwright", expect.any(String), submission, undefined);
    expect(onSubmitPrompt).toHaveBeenCalledTimes(1);
  });

  it.each(["toolCalling", "requesting", "memoryRecall"])("floats the %s cue over the composer, never in the transcript", async (phase) => {
    await render(chatAreaProps(phase));
    const transcript = host.querySelector("[data-testid=transcript]")!;
    const dock = host.querySelector("[data-testid=composer-dock]")!;
    expect(transcript.querySelector("[data-runtime-cue]")).toBeNull();
    const cue = dock.querySelector("[data-runtime-cue]");
    expect(cue).not.toBeNull();
    expect(cue!.getAttribute("role")).toBe("status");
  });

  it("shows no cue while the phase has none", async () => {
    await render(chatAreaProps("toolRunning"));
    expect(host.querySelector("[data-runtime-cue]")).toBeNull();
  });

  // Use the real dock so the test exercises how the dedicated memory controls and cue share space.
  // 使用真实停靠层，验证专职记忆控件与运行提示如何共用布局区域。
  it("places the dedicated runtime cue beside the memory strip until the cue goes away", async () => {
    // Only the selected session's hydrated dedicated profile enables this layout.
    // 仅选中会话已加载的专职配置启用此布局。
    eventWindow = { ...eventWindow, session_config: {
      answer_mode: { mode: "standard", revision: 0, prepared: null },
      permission_mode: "workspace_write",
      current_request: { provider: null, connection_id: null, model: null, thinking_level: null, temperature: null, set_at_ms: null },
      next_request: null,
      context_window_selection: null,
      dedicated: { tool_access: "none", base_prompt: "Translate", locked_spans: [{ locked_at_seq: 1, unlocked_at_seq: null }] },
    } };
    // The real layer supplies composer props while the editor and file windows stay outside this test.
    // 真实输入区层提供组件参数；编辑器和文件窗口不参与此测试。
    const { ChatAreaComposerDockLayer } = await vi.importActual<typeof import("@/components/conversation/chat-area/composer-dock-layer")>("@/components/conversation/chat-area/composer-dock-layer");
    // Render only the dock with the selected session's event window and the given runtime cue.
    // 使用选中会话的事件窗口和给定运行提示，仅渲染停靠层。
    async function renderDock(runtimeStatus: React.ReactNode) {
      await React.act(async () => root.render(
        <ConversationEventWindowExternalStoreProvider store={eventWindowStore}>
          <I18nProvider initialLocale="en-US">
            <ChatAreaComposerDockLayer chatAreaProps={chatAreaProps("requesting")} projectId={null} conversationId="test-playwright"
              isEmptyConversation={false} startProjectName="" isConversationRunning={runtimeStatus !== null} showScrollToBottom={false}
              todolistStatusHost={null} sessionTodolist={null} thinkingDisplayMode={DEFAULT_THINKING_DISPLAY_MODE} sessionReviewSummary={null}
              onComposerDockHeightChange={vi.fn()} runtimeStatus={runtimeStatus} onScrollToBottom={vi.fn()}
              onThinkingDisplayModeChange={vi.fn()} onSubmitPrompt={async () => true} />
          </I18nProvider>
        </ConversationEventWindowExternalStoreProvider>,
      ));
    }
    await renderDock(<div className="vk-runtime-cue" data-runtime-cue="" />);
    expect(host.querySelector("[data-runtime-cue] + .vk-memory[data-locked]")).not.toBeNull();
    expect(host.querySelector(".vk-dock-status")).toBeNull();
    await renderDock(null);
    expect(host.querySelector("[data-runtime-cue]")).toBeNull();
    expect(host.querySelector<HTMLButtonElement>(".vk-memory button")?.disabled).toBe(false);
  });

  it("keeps a reasoning status in the transcript and suppresses the floating cue", async () => {
    liveStatus.reasoning = { kind: "encrypted" };
    await render(chatAreaProps("toolCalling"));
    expect(host.querySelector("[data-testid=transcript]")!.childElementCount).toBe(1);
    expect(host.querySelector("[data-runtime-cue]")).toBeNull();
  });

  it("streams reasoning without rendering ChatArea and restores the runtime cue after exit", async () => {
    vi.useFakeTimers();
    stubPopupResizeObserver();
    // reasoning keeps one canonical event identity as the stream appends text.
    // reasoning 在流式追加正文时保持同一个规范事件标识。
    const reasoning: ConversationEventSummary = {
      seq: 2, turn_id: 1, event_revision: 1, created_at_ms: 2, updated_at_ms: 2, visibility: "provider",
      event: { kind: "assistant_reasoning", api_call_id: 2, status: "streaming", text: "first" },
    };
    // commits counts the whole chat surface's commits, including any caused by popup state updates.
    // commits 统计整个会话界面的提交，包括浮层状态更新触发的提交。
    const commits = vi.fn<React.ProfilerOnRenderCallback>();
    // props keeps the workbench snapshot stable while only the reasoning event changes.
    // props 让工作台快照在只有思考事件变化时保持稳定。
    const props = chatAreaProps("requesting");
    await render(props, commits);
    expect(host.querySelector("[data-runtime-cue]")).not.toBeNull();
    await stream([...initialEvents, reasoning]);
    expect(host.querySelector("[data-runtime-cue]")).toBeNull();

    // liveBody stays mounted throughout streaming and exit to preserve the reader's viewport.
    // liveBody 在流式更新和退场期间保持挂载，以保留阅读者的视区。
    const liveBody = host.querySelector(".vk-think-float-content");
    // The unmemoized dock test double renders every time ChatArea creates the dock element.
    // 未使用缓存的停靠层测试替身会在 ChatArea 每次创建该元素时渲染。
    const dockBefore = dockRenders.length;
    // finalText and revision advance with every cumulative reasoning update.
    // finalText 与 revision 随每次累积思考更新递进。
    let finalText = "first";
    let revision = reasoning.event_revision;
    for (const fragment of Array.from({ length: 8 }, () => "\n\nReasoning paragraph. ".repeat(256))) {
      finalText += fragment;
      revision += 1;
      commits.mockClear();
      await stream([...initialEvents, {
        ...reasoning, event_revision: revision,
        event: { kind: "assistant_reasoning", api_call_id: 2, status: "streaming", text: finalText },
      }]);
      expect(commits).toHaveBeenCalledTimes(1);
      expect(dockRenders).toHaveLength(dockBefore);
      expect(liveBody?.textContent).toBe(finalText);
    }

    await stream([...initialEvents, {
      ...reasoning, event_revision: revision + 1,
      event: { kind: "assistant_reasoning", api_call_id: 2, status: "completed", text: finalText },
    }]);
    expect(host.querySelector(".vk-think-float-content")).toBe(liveBody);
    expect(liveBody?.textContent).toBe(finalText);
    await React.act(async () => vi.advanceTimersByTimeAsync(THINKING_OVERLAY_EXIT_MS));
    expect(host.querySelector(".vk-think-float[data-leaving]")).not.toBeNull();
    expect(host.querySelector("[data-runtime-cue]")).toBeNull();
    await React.act(async () => vi.advanceTimersByTimeAsync(THINKING_OVERLAY_EXIT_MS));
    expect(host.querySelector(".vk-think-float")).toBeNull();
    expect(host.querySelector("[data-runtime-cue]")).not.toBeNull();
  });

  it("keeps the transcript and composer stable until the reply structure changes", async () => {
    // reply is one streaming answer row whose text grows in place.
    // reply 是一条正文原位增长的流式回答记录。
    const reply: ConversationEventSummary = {
      seq: 2, turn_id: 1, event_revision: 1, created_at_ms: 2, updated_at_ms: 2, visibility: "provider",
      event: { kind: "assistant_text", api_call_id: 2, status: "streaming", text: "first" },
    };
    eventWindow = { ...eventWindow, events: [...initialEvents, reply] };
    await render(chatAreaProps("requesting"));
    // dockBefore and transcriptBefore are the render counts of the frame preceding the deltas.
    // dockBefore 与 transcriptBefore 是增量之前那一帧的渲染次数。
    const dockBefore = dockRenders.length;
    const transcriptBefore = transcriptRenders;
    for (const [revision, text] of [[2, "first second"], [3, "first second third"]] as const) {
      await stream([...initialEvents, {
        ...reply, event_revision: revision,
        event: { kind: "assistant_text", api_call_id: 2, status: "streaming", text },
      }]);
    }
    expect(transcriptRenders).toBe(transcriptBefore);
    expect(dockRenders.length).toBe(dockBefore);
    await stream([...initialEvents, {
      ...reply, event_revision: 4,
      event: { kind: "assistant_text", api_call_id: 2, status: "completed", text: "first second third" },
    }]);
    expect(transcriptRenders).toBeGreaterThan(transcriptBefore);
  });

  it("shows the selected session's reasoning when another session streamed the same row identity", async () => {
    stubPopupResizeObserver();
    // reasoningRow builds one streaming reasoning row whose seq and revision are identical in both sessions.
    // reasoningRow 构建一条流式思考行，其 seq 与修订号在两个会话中相同。
    const reasoningRow = (text: string): ConversationEventSummary => ({
      seq: 2, turn_id: 1, event_revision: 1, created_at_ms: 2, updated_at_ms: 2, visibility: "provider",
      event: { kind: "assistant_reasoning", api_call_id: 2, status: "streaming", text },
    });
    // switchedProps selects the second session, which is running in the same phase.
    // switchedProps 选中同样处于该阶段运行中的第二个会话。
    const switchedProps = chatAreaProps("requesting");
    switchedProps.workbench.conversations = switchedProps.workbench.conversations.map((conversation) => (
      conversation.id === "test-tools" ? { ...conversation, status: "Running", runPhase: "requesting" } : conversation
    ));
    switchedProps.workbench.selectedConversationId = "test-tools";
    eventWindow = { ...eventWindow, events: [...initialEvents, reasoningRow("Session A reasoning")] };
    await render(chatAreaProps("requesting"));
    expect(host.querySelector(".vk-think-float-content")?.textContent).toBe("Session A reasoning");

    await React.act(async () => publishWindow({
      ...eventWindow,
      owner: { session_id: "test-tools", window_generation: 1 },
      events: [...initialEvents, reasoningRow("Session B reasoning")],
    }));
    await render({ ...switchedProps, selectedConversationId: "test-tools" });
    expect(host.querySelector(".vk-think-float-content")?.textContent).toBe("Session B reasoning");
  });

  it.each([
    {
      kind: "api_stats", api_call_id: 2, purpose: "main_generation", provider: "test", model: "test",
      usage: {}, status: "completed", continuation_eligibility: "forbidden", timing: {},
    },
    { kind: "turn_boundary", reason: "completed", outcome: "completed", purpose: "business" },
    { kind: "api_started", api_call_id: 3, purpose: "main_generation", request: { provider: "test", model: "test" } },
  ] satisfies ConversationEventBody[])("closes stale reasoning after $kind and stays closed on remount", async (boundary) => {
    vi.useFakeTimers();
    stubPopupResizeObserver();
    // reasoning is the live row whose terminal revision is deliberately omitted.
    // reasoning 是刻意省略终态修订的实时事件。
    const reasoning: ConversationEventSummary = {
      seq: 2, turn_id: 1, event_revision: 1, created_at_ms: 2, updated_at_ms: 2, visibility: "provider",
      event: { kind: "assistant_reasoning", api_call_id: 2, status: "streaming", text: "Reasoning in flight" },
    };
    eventWindow = { ...eventWindow, events: [...initialEvents, reasoning] };
    await render(chatAreaProps("requesting"));
    expect(host.querySelector(".vk-think-float")).not.toBeNull();

    await stream([...eventWindow.events, {
      seq: 3, turn_id: reasoning.turn_id, event_revision: 1, created_at_ms: 3, updated_at_ms: 3,
      visibility: "provider", event: { kind: "assistant_text", api_call_id: 2, status: "completed", text: "Answer" },
    }, {
      seq: 4, turn_id: reasoning.turn_id, event_revision: 1, created_at_ms: 4, updated_at_ms: 4,
      visibility: boundary.kind === "api_started" ? "host_only" : "ui_only", event: boundary,
    }]);
    await React.act(async () => vi.advanceTimersByTimeAsync(THINKING_OVERLAY_EXIT_MS * 2));
    expect(host.querySelector(".vk-think-float")).toBeNull();

    await React.act(async () => root.unmount());
    root = createRoot(host);
    await render(chatAreaProps("requesting"));
    expect(host.querySelector(".vk-think-float")).toBeNull();
  });

  it("resumes the Core request clock on a session switch and hides elapsed time after terminal stats", async () => {
    vi.useFakeTimers();
    // The window retains one precise API start that predates mounting the composer.
    // 窗口保留一条先于输入区挂载的精确 API 起点。
    const startedAtMs = Date.now() - 65_000;
    const started: ConversationEventSummary = {
      seq: 2, turn_id: 1, event_revision: 1, created_at_ms: startedAtMs, updated_at_ms: startedAtMs,
      visibility: "host_only",
      event: { kind: "api_started", api_call_id: 3, purpose: "main_generation", request: { provider: "test", model: "test" } },
    };
    const originalWindow = { ...eventWindow, events: [...initialEvents, started], open_turn_id: 1, open_turn_start_seq: 1 };
    await React.act(async () => publishWindow(originalWindow));
    await render(chatAreaProps("requesting"));
    expect(host.querySelector(".vk-runtime-cue-elapsed")?.textContent).toBe(formatWorkProcessDuration(65_000, "en-US"));

    // Switch to a different session with no physical request and later hydrate the original one again.
    // 切换至没有物理请求的另一会话，随后重新水合原会话。
    const other = { ...chatAreaProps("idle"), selectedConversationId: "test-tools" };
    await React.act(async () => publishWindow({ ...originalWindow, owner: { session_id: "test-tools", window_generation: 1 }, events: initialEvents, open_turn_id: null, open_turn_start_seq: null }));
    await render(other);
    await React.act(async () => vi.advanceTimersByTimeAsync(5_000));
    await React.act(async () => publishWindow(originalWindow));
    await render(chatAreaProps("requesting"));
    expect(host.querySelector(".vk-runtime-cue-elapsed")?.textContent).toBe(formatWorkProcessDuration(70_000, "en-US"));

    const cue = host.querySelector("[data-runtime-cue]")!;
    // The live region announces only the phase text; every other child is hidden from assistive technology.
    // 实时区域只播报阶段文本；其余子节点都对辅助技术隐藏。
    const announced = [...cue.children].filter((child) => child.getAttribute("aria-hidden") !== "true");
    expect(announced).toHaveLength(1);
    await stream([...originalWindow.events, {
      ...started, seq: 3, visibility: "ui_only", event: {
        kind: "api_stats", api_call_id: 3, purpose: "main_generation", provider: "test", model: "test",
        usage: {}, status: "completed", continuation_eligibility: "forbidden", timing: {},
      },
    }]);
    expect(host.querySelector(".vk-runtime-cue-elapsed")).toBeNull();
  });

  // Uses the actual phase delta for the live clock and an independent selection snapshot on return.
  // 实时计时使用真实阶段增量，返回会话时使用独立的选择快照。
  it("keeps the Core tool request clock through progress updates and switching away and back", async () => {
    vi.useFakeTimers();
    // The tool formation started before the UI received its first phase update.
    // 工具构造先于界面收到首条阶段增量开始。
    const startedAtMs = Date.now() - 12_000;
    const props = chatAreaProps("requesting");
    const toolCalling = applyWorkbenchDelta(props.workbench, {
      generation: (props.workbench.revision ?? 0) + 1,
      delta: { kind: "updateConversationRunPhase", payload: {
        conversationId: "test-playwright", runPhase: "toolCalling", toolRequestStartedAtMs: startedAtMs,
      } },
    });
    await render({ ...props, workbench: toolCalling });
    expect(host.querySelector(".vk-runtime-cue-elapsed")?.textContent).toBe(formatWorkProcessDuration(12_000, "en-US"));
    await React.act(async () => vi.advanceTimersByTimeAsync(2_000));
    // A progress update during formation retains the exact start supplied by Core.
    // 构造期间收到的进度更新保留 Core 提供的精确起点。
    const progress = applyWorkbenchDelta(toolCalling, {
      generation: (toolCalling.revision ?? 0) + 1,
      delta: { kind: "updateConversationRunPhase", payload: {
        conversationId: "test-playwright", runPhase: "toolCalling", toolRequestStartedAtMs: startedAtMs,
      } },
    });
    await render({ ...props, workbench: progress });
    expect(host.querySelector(".vk-runtime-cue-elapsed")?.textContent).toBe(formatWorkProcessDuration(14_000, "en-US"));

    await render({ ...chatAreaProps("idle"), selectedConversationId: "test-tools" });
    await React.act(async () => vi.advanceTimersByTimeAsync(5_000));
    // Core selection restores the phase clock even when no live argument fragment arrives during the switch.
    // 切换期间即使没有新的参数片段，Core 选择快照也恢复阶段计时。
    const selected = chatAreaProps("toolCalling");
    selected.workbench.conversations = selected.workbench.conversations.map((conversation) => (
      conversation.id === "test-playwright" ? { ...conversation, toolRequestStartedAtMs: startedAtMs } : conversation
    ));
    await render(selected);
    expect(host.querySelector(".vk-runtime-cue-elapsed")?.textContent).toBe(formatWorkProcessDuration(19_000, "en-US"));

    await render(chatAreaProps("toolCalling"));
    expect(host.querySelector("[data-runtime-cue]")).not.toBeNull();
    expect(host.querySelector(".vk-runtime-cue-elapsed")).toBeNull();
    await render(chatAreaProps("toolRunning"));
    expect(host.querySelector("[data-runtime-cue]")).toBeNull();
  });
});

it("keeps the floating status out of layout flow and click-through", () => {
  // rules are the kit's real top-level composer rules; viewport and container branches are excluded.
  // rules 是套件真实的输入区顶层规则，排除视口与容器分支。
  const load = createRequire(import.meta.url);
  const postcss = createRequire(load.resolve("vite"))("postcss");
  const rules = postcss.parse(readFileSync(resolve("src/ui-kit/styles/composer.css"), "utf8")).nodes
    .filter((node: { type: string }) => node.type === "rule");
  // declaration returns the last value the rule for selector declares for property.
  // declaration 返回该选择器规则为该属性声明的最后取值。
  const declaration = (selector: string, property: string): string | undefined => rules
    .filter((node: { selectors: string[] }) => node.selectors.includes(selector))
    .flatMap((node: { nodes: { prop: string; value: string }[] }) => node.nodes.filter((decl) => decl.prop === property))
    .map((decl: { value: string }) => decl.value)
    .at(-1);
  // The anchor takes no room: no height, and a bottom margin that cancels the dock gap it adds.
  // 锚点不占空间：没有高度，且底部外边距抵消它带来的停靠层间距。
  expect(declaration(".vk-dock-status", "height")).toBe("0");
  expect(declaration(".vk-dock-status", "margin-bottom")).toBe(declaration(".vk-dock", "gap")?.replace("* ", "* -"));
  expect(declaration(".vk-dock-status > .vk-runtime-cue", "position")).toBe("absolute");
  expect(declaration(".vk-dock-status", "pointer-events")).toBe("none");
});
