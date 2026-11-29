import * as React from "react";
import { LoaderCircle, RotateCcw } from "lucide-react";
import { PageActionBar } from "@/components/page";
import { formatMessage, useI18n } from "@/i18n";
import { errorMessage } from "@/lib/display-format";
import { saveEconomyWindow } from "@/service/settings-actions-service";
import type { PublicAiSettingsSnapshot } from "@/types";
import { Badge } from "@/ui-kit/primitives/badge";
import { Button } from "@/ui-kit/primitives/button";
import { Input } from "@/ui-kit/primitives/input";

// EconomyWindow is the pair of thresholds returned by the shared Basic Settings snapshot.
// EconomyWindow 是基础设置共享快照返回的一对阈值。
type EconomyWindow = PublicAiSettingsSnapshot["economyWindow"];

// EconomySettingsAreaProps supplies saved and default thresholds and receives the committed window.
// EconomySettingsAreaProps 提供已保存和默认阈值，并接收已提交的历史窗口。
interface EconomySettingsAreaProps {
  window: EconomyWindow;
  defaults: EconomyWindow;
  onSaved: (window: EconomyWindow) => void;
}

// EconomySettingsArea renders the history-window editor in the Basic Settings context tab.
// EconomySettingsArea 在基础设置的上下文页签中展示历史窗口编辑器。
export function EconomySettingsArea({ window, defaults, onSaved }: EconomySettingsAreaProps) {
  const { t } = useI18n();
  // Keep text drafts so clearing a number can be represented until the user saves or resets it.
  // 使用文本草稿，允许用户清空数值并继续编辑，直到保存或重置。
  const [trigger, setTrigger] = React.useState(String(window.triggerTurns));
  const [batch, setBatch] = React.useState(String(window.batchTurns));
  // Lock the pair before the current controls reflect the pending save.
  // 当前控件显示保存中之前先锁定这对阈值。
  const savingRef = React.useRef(false);
  const [saving, setSaving] = React.useState(false);
  // An error describes the last explicit save attempt.
  // error 描述上一次显式保存失败。
  const [error, setError] = React.useState<string | null>(null);
  // Both fields share the validation and retained-turn preview.
  // 两个字段共用校验提示及保留轮数预览。
  const previewId = React.useId();

  // Reload the draft only when Core's saved window changes.
  // 仅当 Core 保存的窗口发生变化时重载草稿。
  React.useEffect(() => {
    setTrigger(String(window.triggerTurns));
    setBatch(String(window.batchTurns));
  }, [window.triggerTurns, window.batchTurns]);

  // Interpret both numeric fields together before previewing or committing the batch.
  // 在预览或提交这批设置前组合解析两个数字字段。
  const triggerTurns = Number(trigger);
  const batchTurns = Number(batch);
  const valid = [triggerTurns, batchTurns].every((n) => Number.isSafeInteger(n) && n > 0 && n <= 0xffffffff) && batchTurns < triggerTurns;
  // Dirty and default comparisons keep reset and save tied to the current edit buffer.
  // 保存和还原可用性由当前编辑内容与保存值、默认值的比较决定。
  const dirty = triggerTurns !== window.triggerTurns || batchTurns !== window.batchTurns;
  const atDefaults = triggerTurns === defaults.triggerTurns && batchTurns === defaults.batchTurns;

  // resetDraft fills the factory thresholds and leaves the choice to save with the user.
  // resetDraft 填入出厂阈值，由用户决定是否保存。
  function resetDraft() {
    setTrigger(String(defaults.triggerTurns));
    setBatch(String(defaults.batchTurns));
    setError(null);
  }

  // save commits the pair atomically and updates only the economy window in the parent snapshot.
  // save 原子保存两个阈值，仅更新父快照中的节约模式窗口。
  async function save() {
    if (!valid || !dirty || savingRef.current) return;
    savingRef.current = true;
    setSaving(true);
    setError(null);
    try {
      const next = await saveEconomyWindow({ triggerTurns, batchTurns });
      onSaved(next.economyWindow);
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      savingRef.current = false;
      setSaving(false);
    }
  }

  return (
    <section className="context-basics-section">
      <header className="context-basics-head">
        <div>
          <h3 className="context-basics-economy-title">
            {t("economy.title")}
            <Badge aria-label={t("economy.experimental")} variant="warning">{t("economy.experimentalBadge")}</Badge>
          </h3>
          <p>{t("economy.scope")}</p>
        </div>
        <Button disabled={saving || atDefaults} onClick={resetDraft} size="sm" type="button" variant="ghost">
          <RotateCcw aria-hidden="true" />{t("projectIcon.resetDefault")}
        </Button>
      </header>
      <fieldset disabled={saving} className="vk-form-prefs context-basics-rows">
        <label className="vk-form-pref">
          <span className="vk-form-pref-text"><strong>{t("economy.trigger")}</strong></span>
          <Input aria-describedby={previewId} className="vk-form-w-sm" inputMode="numeric" min={2} step={1}
            type="number" value={trigger} onChange={(event) => setTrigger(event.currentTarget.value)} />
        </label>
        <label className="vk-form-pref">
          <span className="vk-form-pref-text"><strong>{t("economy.batch")}</strong></span>
          <Input aria-describedby={previewId} className="vk-form-w-sm" inputMode="numeric" min={1} step={1}
            type="number" value={batch} onChange={(event) => setBatch(event.currentTarget.value)} />
        </label>
      </fieldset>
      {valid ? (
        <p className="vk-form-note" id={previewId}>{formatMessage(t("economy.preview"), { keep: triggerTurns - batchTurns, batch: batchTurns })}</p>
      ) : <p className="vk-field-error" id={previewId} role="alert">{t("economy.invalid")}</p>}
      {error ? <p className="vk-field-error" role="alert">{error}</p> : null}
      {dirty || saving ? (
        <PageActionBar pending={dirty} actions={
          <Button disabled={saving || !valid || !dirty} onClick={() => void save()} size="sm" type="button">
            {saving ? <LoaderCircle aria-hidden="true" className="vk-spin" /> : null}
            {t(saving ? "settings.misc.saving" : "settings.misc.save")}
          </Button>
        }>{t("settings.misc.unsavedChanges")}</PageActionBar>
      ) : null}
    </section>
  );
}
