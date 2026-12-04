# 0004 UI 一比一移植 PiForge

- 状态：已定（实施中）
- 日期：2026-12-05
- 取代：0002 里「先纯 CSS 最小界面」的做法

## 决定

RPiForge 的界面**不是重写**，而是把 PiForge 的 UI 源码树整体搬过来，用垫片换掉运行环境：

| PiForge | RPiForge |
| --- | --- |
| Electron 渲染进程 | Tauri WebView2 |
| `window.electronAPI`（preload 暴露） | Proxy → Tauri 命令 `electron_call` |
| 相对路径 `fetch("/api/...")`（78 条路由） | fetch 垫片 → Tauri 命令 `api_request` |
| Next.js app 目录 | Vite + 单个 `main.tsx` 入口（PiForge 本身 0 处 `next/` 引用） |
| `@/*` `@contract/*` 别名 | 同语义 alias，源码导入不改 |

## 为什么是移植而不是重写

1. PiForge 的 UI 是 52,897 行、80 个组件、121 个 lib 模块、16 个 hook。重写等于重新发明它的视觉与交互细节，永远对不齐。
2. 实测可行：PiForge 的 components/lib/hooks **没有任何 `next/` 引用**，本质已是纯 React SPA；
   Electron 依赖只有 7 处调用点，且都走同一个 `getElectronApi()`。
3. 移植后 `tsc --noEmit` **零错误**（52k 行全部通过），vite 打包通过 —— 说明这套代码本来就是环境无关的。

## 垫片的两条约束

1. **不改组件源码**。所有适配都在 `src/rpiforge/bridge.ts` 与 vite alias 里。这样 PiForge 上游更新时可以直接再同步一次。
2. **未实现的路由必须明确报错**，不能假装成功：`api_request` 对未接路由返回 501 +
   `{ code: "unimplemented", route }`；`electron_call` 对未实现方法返回带方法名的错误。
   UI 的 ErrorNotice 会把它们显示出来，于是「还差哪些路由」在界面上就是可见清单。

## 已知的处理

- Node 内建模块（`node:fs` `node:path` 等，PiForge 的服务端 utils 混在 lib 里）在 WebView 里没有：
  vite alias 指向 `src/rpiforge/node-stub.ts`，真被调用时抛「这段逻辑属于 Rust 后端」。
- 构建/安装需要 `NODE_OPTIONS=--max-old-space-size=8192`：本机 Node 24 在默认堆上会 OOM
  （npm install 与 vite build 都炸过）。
- 测试文件不入库（`*.test.ts(x)` 留在 PiForge），tsconfig 也排除，避免引入 vitest 依赖。

## 下一步（按可见收益排序）

1. `/api/sessions`、`/api/sessions/:id`、`/api/agent/:id` —— 会话列表与转录，壳已有 session-store 可直接供数据。
2. `getHostState` 等 electron 方法：返回真实内核状态（ready/基线/命令数），让状态灯如实反映。
3`/api/files/*`、`/api/models`、设置类路由：按 PiForge 的 `agent-host/api-router.ts` 逐条对齐形状。
