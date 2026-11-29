// @vitest-environment jsdom
import { act } from "react"
import { createRoot } from "react-dom/client"
import { describe, expect, it, vi } from "vitest"
import { I18nProvider } from "@/i18n"
import type { PublicAiContextWindowPolicyOverrides } from "@/types"
import { ContextBasicsSettingsArea } from "./context-basics-settings"

// service owns only synthetic policy and fixed-node snapshots used by these UI regressions.
// service 仅持有这些界面回归使用的合成策略与固定节点快照。
const service = vi.hoisted(() => {
  // snapshot supplies exactly the fields read by this page; media and retry editors are isolated below.
  // snapshot 提供此页读取的精确字段；媒体与重试编辑器在下方隔离。
  const snapshot = {
    contextWindowPolicyOverrides: {}, contextWindowPolicyDefaults: { effective_context_window_percent: 95, auto_compact_percent: 90, auto_compact_token_limit: null, auto_compact_scope: "total", fallback_buffer_tokens: 0 },
    contextCompactionWindowNodes: { nodes: [
      { id: "compression-window-1", tokens: 10000 },
      { id: "compression-window-2", tokens: 20000 },
      { id: "compression-window-3", tokens: 30000 },
      { id: "compression-window-4", tokens: 40000 },
      { id: "compression-window-5", tokens: 50000 },
    ] },
    newSessionContextCompactionWindowNodeId: null,
    modelContextWindowDefaults: [], modelContextWindowCandidates: [], customContextWindowMinTokens: 100_000,
    usageRefreshIntervalSeconds: 300,
    economyWindow: { triggerTurns: 40, batchTurns: 20 },
    defaultEconomyWindow: { triggerTurns: 40, batchTurns: 20 },
  }
  return { snapshot, load: vi.fn(async () => snapshot), savePolicy: vi.fn(async (policy: unknown) => ({ ...snapshot, contextWindowPolicyOverrides: policy })) }
})

vi.mock("@/service/settings-actions-service", () => ({
  loadPublicAiSettings: service.load,
  savePublicAiContextWindowPolicyOverrides: service.savePolicy,
  savePublicAiContextCompactionWindowNodes: vi.fn(),
  savePublicAiNewSessionContextWindowDefault: vi.fn(),
  savePublicAiModelContextWindowDefault: vi.fn(),
  savePublicAiUsageRefreshSettings: vi.fn(),
  saveEconomyWindow: vi.fn(),
}))
vi.mock("./provider-retry-settings", () => ({ ProviderRetrySettingsArea: () => <span>retry editor</span> }))
vi.mock("./media-delivery-policy-card", () => ({ MediaDeliveryPolicyCard: () => <span>media editor</span> }))
vi.mock("./context-window-policy-editor", () => ({
  // Editor makes one explicit policy edit while the page retains responsibility for draft ownership.
  // Editor 执行一次显式策略编辑，页面继续负责草稿归属。
  ContextWindowPolicyEditor: (props: { onChange: (policy: PublicAiContextWindowPolicyOverrides) => void; value?: PublicAiContextWindowPolicyOverrides }) => (
    <button type="button" aria-label="edit policy" onClick={() => props.onChange({ effective_context_window_percent: 80 })}>{props.value?.effective_context_window_percent ?? "inherit"}</button>
  ),
}))

describe("context settings draft navigation", () => {
  it("retains the context draft across task sections and saves the exact edited policy", async () => {
    Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true })
    // container and root are temporary test-owned UI resources.
    // container 和 root 是临时的测试自有界面资源。
    const container = document.createElement("div")
    const root = createRoot(container)
    document.body.append(container)
    try {
      await act(async () => root.render(<I18nProvider initialLocale="zh-CN"><ContextBasicsSettingsArea actions={{
        onSavePromptOutputStyle: vi.fn(async () => undefined),
        onSavePromptAnswerMode: vi.fn(async () => undefined),
        onSaveSessionTitleGeneration: vi.fn(async () => undefined),
        onSaveToolChainSettings: vi.fn(async () => undefined),
        onSaveGitCommitSettings: vi.fn(async () => undefined),
        onSaveDefaultCommandShell: vi.fn(async () => undefined),
        onSaveProviderRetrySettings: vi.fn(async () => undefined),
        onSaveProviderRequestTraceSettings: vi.fn(async () => undefined),
        onOpenSelectedProviderApiTraceDirectory: vi.fn(async () => undefined),
        onClearSelectedProviderApiTraceDirectory: vi.fn(async () => false),
        onRestoreArchivedConversations: vi.fn(async () => undefined),
        onDeleteArchivedConversations: vi.fn(async () => undefined),
      }} /></I18nProvider>))
      await act(async () => container.querySelector<HTMLButtonElement>('[aria-label="edit policy"]')?.click())
      // Directory actions change the visible category while keeping each editor mounted.
      // 目录操作切换可见分类，同时保持各编辑器挂载。
      const tabs = Array.from(container.querySelectorAll<HTMLButtonElement>('.vk-directory-nav button'))
      const retryTab = tabs.find((tab) => tab.textContent === "出错重试")
      const contextTab = tabs.find((tab) => tab.textContent === "对话长度与压缩")
      expect(retryTab).toBeDefined()
      expect(contextTab).toBeDefined()
      // Locate the two threshold controls in the visible Context panel, beside the mocked policy editor.
      // 在可见的上下文面板中定位两个历史窗口阈值，主上下文策略编辑器在测试中已替换。
      const economyFields = Array.from(container.querySelectorAll<HTMLInputElement>('.context-basics-tabs > section:not([hidden]) input[type="number"]'))
      expect(economyFields.map((field) => Number(field.value))).toEqual([
        service.snapshot.economyWindow.triggerTurns, service.snapshot.economyWindow.batchTurns,
      ])
      await act(async () => retryTab!.click())
      expect(retryTab!.getAttribute("aria-current")).toBe("page")
      expect(container.querySelector('[aria-label="edit policy"]')?.closest('section[hidden]')).not.toBeNull()
      expect(economyFields.every((field) => field.closest('section[hidden]') !== null)).toBe(true)
      await act(async () => contextTab!.click())
      expect(contextTab!.getAttribute("aria-current")).toBe("page")
      expect(container.querySelector('[aria-label="edit policy"]')?.textContent).toBe("80")
      // The dirty draft raises the action bar inside the active panel only.
      // 未保存草稿仅在活动面板内呼出操作栏。
      const activeBar = () => container.querySelector('.context-basics-tabs > section:not([hidden]) [data-slot="page-action-bar"]')
      expect(container.querySelectorAll('[data-slot="page-action-bar"]')).toHaveLength(1)
      const saveButton = activeBar()?.querySelector<HTMLButtonElement>("button")
      expect(saveButton).toBeTruthy()
      await act(async () => saveButton!.click())
      expect(service.savePolicy).toHaveBeenCalledExactlyOnceWith({ effective_context_window_percent: 80 })
      // Once the saved layer equals the draft, the action bar leaves.
      // 已保存层与草稿一致后，操作栏消失。
      expect(activeBar()).toBeNull()
    } finally {
      await act(async () => root.unmount())
      container.remove()
    }
  })
})
