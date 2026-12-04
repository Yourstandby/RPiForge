/**
 * PiForge 的 lib/session-export.ts 从 pi SDK 的 node_modules 相对路径引 HTML 导出器。
 * 移植后既没有那个相对路径、也没有 Node 侧 SDK；这个能力（会话导出成 HTML）尚未实现，
 * 所以给一个「调用即抛错」的替身：明确未接，而不是静默空实现。
 */
export interface ExportOptions {
  title?: string;
  includeThinking?: boolean;
}

export function exportSessionHtml(): never {
  throw new Error("会话导出为 HTML 尚未实现（等 Rust 侧做导出）");
}

export default { exportSessionHtml };
