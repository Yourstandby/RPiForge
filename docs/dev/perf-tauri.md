# 接口延迟（Tauri 壳）

口径：真窗口 + CDP 里 `performance.now()` 包住 `fetch`，每条约 7 次取 p50；
dev 构建（`[profile.dev] debug = 1`，依赖零调试信息），机器是同一台 Windows。
复现：`node build/tmp/cdp-perf.mjs`（脚本见仓库外的临时目录，等价代码在提交信息里）。

## 现在（2026-12，修完两处之后）

| 接口 | p50 | 说明 |
| --- | --- | --- |
| `/api/health` · `/api/sessions` · `/api/providers` | 12–15ms | 壳内存快照 |
| `/api/models` | 13ms | 内核模型目录缓存 10 分钟 |
| `/api/skills` · `/api/mcp` | 15–26ms | 扫目录 / 读 mcp.json |
| `/api/git/status` | **13–19ms**（修前 **584ms**） | 见下 |
| `/api/file-index` | 14–15ms（冷 330ms） | git ls-files 缓存 |
| `/api/search/sessions` | 23ms | 只读日志尾部 4MB |
| `/api/tool-outputs` · `/api/processes` | 15–24ms | 读盘 |

冷启动一次性成本（缓存未命中）：`git status --porcelain --branch` ≈ **1.0s**、
`git ls-files` ≈ **0.33s**。这台机器上**起一个 git 进程就要 100–200ms**
（`git rev-parse` 实测 400ms 级），所以结论是：**不要靠减少 spawn 数达标，要靠缓存**。

## 两个修改

1. **git status 缓存 + 单次 spawn**
   - 三次 spawn（status / rev-parse HEAD / rev-parse toplevel）合成一次：
     `status --porcelain=v1 -z --branch` 自带头行 `## main...origin/main`；
     repoRoot 单独缓存 60s（它基本不变）。
   - 缓存键 = 工作目录 + `.git/HEAD` 的 mtime，TTL 1.2s；`?cache=no` 强制穿透。
   - 584ms → 13–19ms（p50），冷路径仍在 1s 级。

2. **文件索引缓存 5s → 30s + 指纹**
   - 键 = 工作目录 + `.git/index` 的 mtime；git add / commit / checkout 会改它，
     单纯改文件不会（补全列表本来也不变）。
   - 启动时后台预热一次（`api::prewarm`）：@ 引用补全第一次不再等 git。
   - 冷 503ms → 330ms，热 6ms → 14ms（预热 + 指纹命中）。

3. **会话内容搜索只读尾部**
   - `events.jsonl` 可能是几百 MB：改成读最后 4MB，并丢掉被切开的半行 JSON。
   - 1.5s 级 → 23–46ms（取决于会话日志大小）。

## 踩到的坑

- **系统代理**：开着代理时 reqwest 连 `127.0.0.1` 也走代理，本地服务会报「拒绝连接」。
  一律对本地/内网地址 `no_proxy`（`api::is_local_url`）。
- **git status 会摸 `.git/index`**：拿 index 的 mtime 当指纹时，跑一次 status 就让别人的缓存失效。
  所以 status 缓存用 HEAD 的 mtime + 短 TTL（1.2s），文件索引用 index 的 mtime + 长 TTL（30s）。
- 前端首帧（dev 构建 + 接了 CDP）：`domContentLoaded` 700–900ms，主包 1.48MB。
  还没做按路由拆包 / 预取；要压这段得先量 production 构建（CDP 会拖慢）。

## 没做的（诚实的待办）

- 内核会话启动延迟（`POST /api/agent/new` → ready）没量：要真模型凭据才能跑完握手。
- 事件流到 UI 的端到端延迟（prompt → 首个 delta 出现在屏上）也没量，同一个原因。
- `git status --cache=no` 的 1s 冷路径没有优化空间可言（git 自身启动慢），除非常驻一个 git 服务。
