import React from "react";
import { useI18n } from "@/i18n";
import { toast } from "@/ui-kit/primitives/toast";
import { composerAttachmentIdentity } from "@/service/composer-attachment-reference";
import type { ComposerAttachmentSummary } from "@/types";
import type { ComposerAttachmentPreparationController } from "./use-composer-attachment-preparation";

// ComposerAttachmentRemovalOptions binds removal to a committed draft and its existing preparation controller.
// ComposerAttachmentRemovalOptions 将移除绑定到已提交草稿及其现有准备控制器。
interface ComposerAttachmentRemovalOptions {
  // draftSlotKey identifies the owner that must not change across asynchronous removal.
  // draftSlotKey 标识异步移除期间不得变化的所有者。
  draftSlotKey: string;
  // attachments are the canonical objects currently rendered in this draft.
  // attachments 是当前草稿渲染的规范对象。
  attachments: ComposerAttachmentSummary[];
  // preparation provides settled cancellation and serialized lease replacement.
  // preparation 提供已结算取消与串行租约替换。
  preparation: ComposerAttachmentPreparationController;
  // remove removes the exact captured object using a functional state update.
  // remove 通过函数式状态更新移除精确捕获对象。
  remove: (attachment: ComposerAttachmentSummary) => ComposerAttachmentSummary[] | null;
}

// useComposerAttachmentRemoval keeps source release and UI removal behind confirmed cancellation.
// useComposerAttachmentRemoval 将来源释放与界面移除保持在已确认取消之后。
// Parameter: options supplies the current owner and existing mutations; returns an awaitable index handler.
// 参数：options 提供当前所有者与现有变更方法；返回可等待的索引处理函数。
// Only the original occurrence can be detached after cancellation.
// 取消完成后只允许移除原来的附件。
export function useComposerAttachmentRemoval(options: ComposerAttachmentRemovalOptions): (index: number) => Promise<void> {
  // The retry remains bound to the owner even when a toast outlives its original tile.
  // 即使提示比原附件卡片存续更久，重试也始终绑定原草稿。
  const { t } = useI18n();
  // latest contains committed UI facts, not an abandoned concurrent render.
  // latest 包含已提交界面事实，而非被放弃的并发渲染。
  const latest = React.useRef<ComposerAttachmentRemovalOptions | null>(options);
  React.useLayoutEffect(() => {
    latest.current = options;
    return () => { latest.current = null; };
  }, [options]);
  return React.useCallback(async (index: number) => {
    // owner and attachment freeze the exact click target before cancellation can yield.
    // owner 与 attachment 在取消让出执行前冻结精确点击目标。
    const owner = latest.current;
    if (!owner) return;
    const attachment = owner.attachments[index];
    if (!attachment) return;
    // attachmentId uses the same occurrence identity as the preparation controller.
    // attachmentId 使用与准备控制器相同的出现身份。
    const attachmentId = composerAttachmentIdentity(attachment, index);
    if (attachmentId) await owner.preparation.cancel(attachmentId);
    // Commit the user's edit before releasing its lease. Core can reclaim the last copy during
    // reconciliation, so a later render must never try to put the released asset back.
    // 先提交用户的删除，再释放引用。Core 可在同步时回收最后一份暂存文件，
    // 后续渲染因此绝不能再尝试把已释放的资产放回草稿。
    const current = latest.current;
    if (!current || current.draftSlotKey !== owner.draftSlotKey || !current.attachments.includes(attachment)) return;
    const remaining = current.remove(attachment);
    if (remaining === null) return;
    // Retry only with the same owner's latest set so newer screenshots keep their leases.
    // 重试时只使用同一草稿的最新集合，保留后来加入的截图。
    const slot = current.draftSlotKey;
    async function synchronize(preparation: ComposerAttachmentPreparationController, images: ComposerAttachmentSummary[]): Promise<void> {
      try {
        await preparation.reconcileDraft(images);
      } catch (error) {
        const active = latest.current;
        if (active?.draftSlotKey !== slot) return;
        toast.error(error instanceof Error ? error.message : String(error), {
          id: `attachment-removal:${slot}`,
          action: { label: t("requestContext.retry"), onClick: () => {
            const retryOwner = latest.current;
            if (retryOwner?.draftSlotKey === slot) void synchronize(retryOwner.preparation, retryOwner.attachments);
          } },
        });
      }
    }
    await synchronize(current.preparation, remaining);
  }, [t]);
}
