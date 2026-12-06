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

## 新建会话延迟（内核启动是硬成本）

实测内核进程从 spawn 到 ready 帧：**520–830ms**（`build/tmp/kernel-boot.py`，三次）；
ready 之后一条 `get_state` 往返只要 **1ms** —— 也就是说延迟几乎全在「起进程」。

壳侧做法：**预热内核池（1 条）**

| 场景 | 改前 | 改后 |
| --- | --- | --- |
| 新建会话（预热已就绪，接管） | 447–1269ms | **41ms** |
| 新建会话（预热还没就绪，等它） | — | 794ms |
| 连续新建第二条 | 500ms+ | 794–975ms（等补货） |

实现要点：

- 启动时后台 `prewarm_kernel()`：用预留的 session id 起一条内核，放进 `AppState.warm`。
- `create_session` 接管它（id 已是预留的，直接落 meta/journal 并挂事件转发）。
  provider/model 差异不阻挡接管：接管后补一条 `set_model`（1ms 级）。
- 路径比较要归一化（前端给 `D:/x`、`default_cwd` 给 `D:\x`，直接 `==` 永远不相等）。
- `warm_pending` 标志：预热在飞时**等它**，不要另起第二个内核 —— 两个内核抢 IO 实测 1.6s。
- 90 秒没用掉就回收（空闲内核占内存；再起一次的代价 0.6s）。

**已知短板**：池子只有 1 条。连开第二个会话仍要等 0.6–0.8s 补货。
要再压就得把池子扩到 2–3 条（代价：常驻 2–3 个内核进程，各 ~50MB）。


## 受管进程面板（/api/processes）

数据源是工作目录下的 `.pi-tasks`（run_bg 扩展的 runner 写的 meta + log），壳只是**只读视图**：

| 面板字段 | 来源 |
| --- | --- |
| `status` | `queued→starting`、`running→running`、`done→exited`、`failed/timeout/conflict→crashed`、`cancelled→stopped` |
| `exitReason` | natural / crashed / stopped |
| `logs` / `logLineCount` | `<id>.log` 的最后 40 行 |
| `pid` / `endpoint` / `cleanup` | **一律 null**：壳看不到 runner 的进程，不编造 |

事件流 `/api/processes/events`：Rust 侧每秒看被订阅过的 cwd（面板请求过的，最多 8 个）的
`.pi-tasks` mtime，变了就 `emit processes:changed`（形状 `{type:"processes", processes:[…]}`），
前端 EventSource 垫片按 pathname 分流成一条 message。实测：改一次 meta.json → 收到 1 帧。

写动作（stop / force-stop / restart / remove）**明确 501**：run_bg 的生命周期归扩展 runner，
壳停不了它 —— 面板会显示这句原因，而不是假装停掉了。

