"use client";

import { X } from "lucide-react";
import type { TranslationKey } from "@/lib/i18n";
import { ModalSurface } from "./ModalSurface";
import { useI18n } from "./I18nProvider";

interface HelpSection {
  titleKey: TranslationKey;
  hintKey: TranslationKey;
  items: Array<{ nameKey: TranslationKey; descriptionKey: TranslationKey }>;
}

/**
 * 「帮助」面板：把 PiForge 的核心能力用中文讲清楚。
 * 内容按「左侧栏 / 右侧面板 / 底部状态栏 / 设置」四块组织，和实际 UI 位置对应，
 * 这样用户看到不认识的图标时能直接对上号。
 */
const SECTIONS: HelpSection[] = [
  {
    titleKey: "help.g1.title",
    hintKey: "help.g1.hint",
    items: [
      { nameKey: "help.g1.i1.name", descriptionKey: "help.g1.i1.desc" },
      { nameKey: "help.g1.i2.name", descriptionKey: "help.g1.i2.desc" },
      { nameKey: "help.g1.i3.name", descriptionKey: "help.g1.i3.desc" },
      { nameKey: "help.g1.i4.name", descriptionKey: "help.g1.i4.desc" },
      { nameKey: "help.g1.i5.name", descriptionKey: "help.g1.i5.desc" },
    ],
  },
  {
    titleKey: "help.g2.title",
    hintKey: "help.g2.hint",
    items: [
      { nameKey: "help.g2.i1.name", descriptionKey: "help.g2.i1.desc" },
      { nameKey: "help.g2.i2.name", descriptionKey: "help.g2.i2.desc" },
      { nameKey: "help.g2.i3.name", descriptionKey: "help.g2.i3.desc" },
      { nameKey: "help.g2.i4.name", descriptionKey: "help.g2.i4.desc" },
      { nameKey: "help.g2.i5.name", descriptionKey: "help.g2.i5.desc" },
      { nameKey: "help.g2.i6.name", descriptionKey: "help.g2.i6.desc" },
    ],
  },
  {
    titleKey: "help.g3.title",
    hintKey: "help.g3.hint",
    items: [
      { nameKey: "help.g3.i1.name", descriptionKey: "help.g3.i1.desc" },
      { nameKey: "help.g3.i2.name", descriptionKey: "help.g3.i2.desc" },
      { nameKey: "help.g3.i3.name", descriptionKey: "help.g3.i3.desc" },
      { nameKey: "help.g3.i4.name", descriptionKey: "help.g3.i4.desc" },
    ],
  },
  {
    titleKey: "help.g4.title",
    hintKey: "help.g4.hint",
    items: [
      { nameKey: "help.g4.i1.name", descriptionKey: "help.g4.i1.desc" },
      { nameKey: "help.g4.i2.name", descriptionKey: "help.g4.i2.desc" },
      { nameKey: "help.g4.i3.name", descriptionKey: "help.g4.i3.desc" },
      { nameKey: "help.g4.i4.name", descriptionKey: "help.g4.i4.desc" },
      { nameKey: "help.g4.i5.name", descriptionKey: "help.g4.i5.desc" },
      { nameKey: "help.g4.i6.name", descriptionKey: "help.g4.i6.desc" },
      { nameKey: "help.g4.i7.name", descriptionKey: "help.g4.i7.desc" },
    ],
  },
];

export function HelpModal({ open, onClose }: { open: boolean; onClose: () => void }) {
  const { t } = useI18n();
  if (!open) return null;
  return (
    <ModalSurface ariaLabelledBy="piforge-help-title">
      <div className="flex max-h-[82vh] w-[min(760px,94vw)] flex-col overflow-hidden rounded-2xl bg-white">
        <div className="flex shrink-0 items-center justify-between border-b border-[#EBEDF1] px-4 py-2">
          <div className="min-w-0">
            <span
              id="piforge-help-title"
              className="text-[11px] font-medium uppercase tracking-wider text-ink-faint"
            >
              {t("help.title")}
            </span>
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label={t("common.close")}
            title={t("common.close")}
            className="flex h-7 w-7 items-center justify-center rounded-md text-ink-faint transition-colors duration-150 hover:bg-[#ECECEF] hover:text-ink"
          >
            <X size={15} strokeWidth={1.75} />
          </button>
        </div>

        <div className="min-h-0 flex-1 space-y-5 overflow-y-auto px-4 py-4">
          <p className="text-[12px] leading-relaxed text-ink-muted">
            {t("help.intro")}
          </p>
          {SECTIONS.map((section) => (
            <section key={section.titleKey}>
              <div className="mb-2 flex items-baseline gap-2">
                <h3 className="text-[13px] font-semibold text-ink">{t(section.titleKey)}</h3>
                <span className="text-[10.5px] text-ink-faint">{t(section.hintKey)}</span>
              </div>
              <div className="overflow-hidden rounded-xl border border-[#E7E9EE]">
                {section.items.map((item, index) => (
                  <div
                    key={item.nameKey}
                    className={`flex gap-3 px-3 py-2 ${index > 0 ? "border-t border-[#EEF0F4]" : ""}`}
                  >
                    <span className="w-[92px] shrink-0 text-[12px] font-medium text-ink-soft">
                      {t(item.nameKey)}
                    </span>
                    <span className="min-w-0 flex-1 text-[12px] leading-relaxed text-ink-muted">
                      {t(item.descriptionKey)}
                    </span>
                  </div>
                ))}
              </div>
            </section>
          ))}
        </div>

        <div className="flex shrink-0 items-center justify-between gap-2 border-t border-[#EBEDF1] px-4 py-2.5">
          <span className="text-[11px] text-ink-faint">
            {t("help.tip")}
          </span>
          <button
            type="button"
            onClick={onClose}
            className="rounded-md bg-accent px-3 py-1.5 text-[12px] font-medium text-white transition-colors duration-150 hover:bg-accent-strong"
          >
            {t("help.gotIt")}
          </button>
        </div>
      </div>
    </ModalSurface>
  );
}

export default HelpModal;
