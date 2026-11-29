import React from "react";
import { useI18n } from "@/i18n";
import { errorMessage } from "@/lib/display-format";
import { serviceClient } from "@/service/webui-service-runtime";
import type { ConversationEventLiveDeltaV1 } from "@/service/conversation-event-window-client";
import { Badge } from "@/ui-kit/primitives/badge";
import { SegmentedControl, SegmentedControlItem } from "@/ui-kit/primitives/choice-controls";
import { toast } from "@/ui-kit/primitives/toast";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/ui-kit/primitives/tooltip";
import type { ComposerDraftSessionSettingsController } from "./composer-panel/use-composer-draft-session-settings";
import { useDedicatedComposer } from "./dedicated/dedicated-session-controls";

/** Committed preference and its optimistic concurrency token.
 * 已提交偏好及其并发更新修订。 */
interface Preference {
  enabled: boolean;
  pending: boolean;
  revision: number;
}

// ComposerEconomyModeProps binds the control to one persisted session or one unsent draft.
// ComposerEconomyModeProps 将控件绑定到一个持久会话或一个未发送的草稿。
interface ComposerEconomyModeProps {
  sessionId: string | null;
  draft: Pick<ComposerDraftSessionSettingsController, "economyEnabled" | "setEconomyEnabled">;
}

// ComposerEconomyMode renders the toolbar switch for the owner supplied by props.
// ComposerEconomyMode 为 props 指定的会话或草稿渲染工具栏切换器。
// The caller keys the control by composer owner so asynchronous state stays with that owner.
// 调用方以输入区归属为 key，使异步状态留在各自的会话或草稿。
export function ComposerEconomyMode({ sessionId, draft }: ComposerEconomyModeProps) {
  const { t } = useI18n();
  // Dedicated sessions have their own history policy.
  // 专职会话拥有独立的历史策略。
  const dedicated = useDedicatedComposer() !== null;
  // Preference reflects the latest committed selection for the displayed session.
  // preference 反映当前显示会话最新的已提交选择。
  const [preference, setPreference] = React.useState<Preference>();
  // Lock an explicit change before the next render can disable the radio group.
  // 在下一次渲染禁用单选组之前锁定显式变更。
  const changing = React.useRef(false);
  const [busy, setBusy] = React.useState(false);
  // The tooltip can show a read error without expanding the composer toolbar.
  // 提示框可显示读取错误，保持输入区工具栏的宽度。
  const [loadError, setLoadError] = React.useState<string | null>(null);

  // adopt accepts a service snapshot while preserving a newer selection or completed initialization.
  // adopt 接收服务快照，同时保留较新的选择或已完成的初始化。
  const adopt = React.useCallback((next: Preference) => {
    setPreference((current) => current && (current.revision > next.revision
      || (current.revision === next.revision && !current.pending && next.pending)) ? current : next);
    setLoadError(null);
  }, []);

  React.useEffect(() => {
    if (!sessionId || dedicated) return;
    // A session change ends the lifetime of its reads and scheduled refresh.
    // 切换会话时结束该会话读取和预定刷新的生命周期。
    let mounted = true;
    let refreshTimer: ReturnType<typeof setTimeout> | undefined;
    // Refreshes this session's selection from Core and applies it while the owner is mounted.
    // 从 Core 重新读取此会话的选择，在会话仍挂载时应用。
    async function refresh() {
      try {
        const value = await serviceClient.request<Preference>("service_session_economy_mode", { sessionId });
        if (mounted) adopt(value);
      } catch (reason) {
        if (mounted) setLoadError(errorMessage(reason));
      }
    }

    // Coalesce durable acknowledgements during tool calls into a single refresh after the burst.
    // 将工具调用期间密集的持久化确认合并为一轮刷新。
    const subscription = serviceClient.subscribe<ConversationEventLiveDeltaV1>("conversation.event.delta.v1", (event) => {
      if (!mounted || event.session_id !== sessionId || event.durability !== "durable") return;
      clearTimeout(refreshTimer);
      refreshTimer = setTimeout(() => void refresh(), 150);
    });
    void subscription.then(() => { if (mounted) void refresh(); }, () => { if (mounted) void refresh(); });
    return () => {
      mounted = false;
      clearTimeout(refreshTimer);
      void subscription.then((unsubscribe) => unsubscribe()).catch(() => {});
    };
  }, [adopt, dedicated, sessionId]);

  // change applies enabled to the selected owner and waits for a committed result for sessions.
  // change 将 enabled 应用到当前归属，持久会话需等待服务确认。
  async function change(enabled: boolean) {
    if (!sessionId) {
      draft.setEconomyEnabled(enabled);
      return;
    }
    if (!preference || changing.current || preference.enabled === enabled) return;
    changing.current = true;
    setBusy(true);
    try {
      adopt(await serviceClient.request<Preference>("service_set_session_economy_mode", {
        sessionId, enabled, expectedRevision: preference.revision,
      }));
    } catch (reason) {
      toast.error(errorMessage(reason));
      try {
        adopt(await serviceClient.request<Preference>("service_session_economy_mode", { sessionId }));
      } catch (reloadError) {
        setLoadError(errorMessage(reloadError));
      }
    } finally {
      changing.current = false;
      setBusy(false);
    }
  }

  // A draft starts in normal mode, while an existing session waits for its authoritative selection.
  // 草稿从常规模式开始，已有会话等待权威选择。
  const enabled = sessionId ? preference?.enabled : draft.economyEnabled;
  if (dedicated) return null;
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <SegmentedControl
          aria-busy={busy || (enabled === undefined && loadError === null)}
          aria-label={t("economy.mode")}
          className="vk-composer-economy"
          disabled={busy || enabled === undefined}
          onValueChange={(value) => void change(value === "economy")}
          orientation="horizontal"
          value={enabled === undefined ? "" : enabled ? "economy" : "normal"}
        >
          <SegmentedControlItem value="normal">{t("economy.disabled")}</SegmentedControlItem>
          <SegmentedControlItem value="economy">
            {t("economy.enabled")}
            <Badge aria-hidden="true" className="vk-economy-exp" variant="warning">{t("economy.experimentalBadge")}</Badge>
            <span className="vk-sr-only">{t("economy.experimental")}</span>
          </SegmentedControlItem>
        </SegmentedControl>
      </TooltipTrigger>
      <TooltipContent align="start">
        {loadError ?? (preference?.pending ? t("economy.pending") : t("economy.experimental"))}
        <br />{t("economy.switchHint")}
      </TooltipContent>
      <span className="vk-sr-only" role="status">{preference?.pending ? t("economy.pending") : ""}</span>
    </Tooltip>
  );
}
