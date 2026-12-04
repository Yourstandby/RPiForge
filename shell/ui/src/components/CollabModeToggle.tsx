"use client";

/**
 * 标签栏右端的「单 Agent / 协作」分段开关。
 *
 * 纯展示：值由调用方持有（见 hooks/useAgentCollaboration.ts），这里只负责
 * 视觉与可访问性。样式对齐设计稿——浅灰胶囊、选中项白底 + 细描边 + 轻阴影，
 * 未选中项只剩灰字，鼠标移上去变深，避免两个"按钮"并排时抢注意力。
 */
import type { TranslationKey } from "@/lib/i18n";
import { useI18n } from "./I18nProvider";

export type CollaborationMode = "single" | "collab";

const OPTIONS: ReadonlyArray<{ value: CollaborationMode; labelKey: TranslationKey; hintKey: TranslationKey }> = [
  { value: "single", labelKey: "collab.single", hintKey: "collab.singleHint" },
  { value: "collab", labelKey: "collab.collab", hintKey: "collab.collabHint" },
];

const OPTION_BASE =
  "flex h-5 items-center rounded-[7px] px-2 text-[11px] leading-none transition-colors duration-150";

interface Props {
  value: CollaborationMode;
  onChange: (next: CollaborationMode) => void;
}

export function CollabModeToggle({ value, onChange }: Props) {
  const { t } = useI18n();
  return (
    <div
      role="radiogroup"
      aria-label={t("collab.modeLabel")}
      className="flex h-6 shrink-0 items-center rounded-lg bg-[#F2F3F6] p-0.5"
    >
      {OPTIONS.map((option) => {
        const selected = option.value === value;
        return (
          <button
            key={option.value}
            type="button"
            role="radio"
            aria-checked={selected}
            title={t(option.hintKey)}
            onClick={() => onChange(option.value)}
            className={`${OPTION_BASE} ${
              selected
                ? "bg-white font-medium text-[#1F2937] shadow-[0_1px_2px_rgba(15,23,42,0.12)] ring-1 ring-black/[0.06]"
                : "font-normal text-[#8B93A1] hover:text-[#4B5563]"
            }`}
          >
            {t(option.labelKey)}
          </button>
        );
      })}
    </div>
  );
}

export default CollabModeToggle;
