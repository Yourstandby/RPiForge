# 对 vendored PiForge 源码的改动清单

`shell/ui/src/{components,lib,hooks,contract,app}` 是 1:1 移植的 PiForge 源码。任何改动都必须
记在这里，因为同步上游时要手工保留（见 ADR 0004）。

| 文件 | 改动 | 原因 |
| --- | --- | --- |
| `components/Workbench.tsx` | 14 个重面板改为 `lazy()` + 整块包 `Suspense` | 主包 2.55 MB → 1.48 MB（gzip 782 → 459 KB）。这些面板（设置/模型/MCP/技能/导出…）只有点开才用 |
| `lib/session-export.ts` | pi SDK 的 HTML 导出器改成 `src/rpiforge/session-export-stub.ts` | 原实现用 `../node_modules/...` 相对路径引 Node 侧包，移植后不存在 |

移植时补的、不属于 PiForge 的文件：

- `src/app/api/skills/search/{route.ts,skills-api-url.ts}`：SkillsConfig 直接 import 的服务端模块（只为类型）
- `src/agent-host/follow-up-queue.ts`：`lib/follow-up-queue.ts` 的相对引用目标

垫片（不属于 PiForge，独立维护）：`src/rpiforge/{bridge,event-source,diagnostics,node-stub}.ts`、`src/main.tsx`。
