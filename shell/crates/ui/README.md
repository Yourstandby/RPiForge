# rpiforge-ui（原生外壳）

PiForge 界面的原生复刻。用 egui/eframe 0.38 画，几何与颜色全部来自「Web 侧 DOM 快照 + 设计令牌」，
视觉一致性由金图门禁度量（见 docs/dev/golden.md）。

## 跑起来

    # 连内核的窗口（会 spawn rpi，订阅事件，转录区显示消息）
    cargo run -p rpiforge-ui

    # 只渲染一帧（不连内核）——金图基线就是这个状态
    cargo run -p rpiforge-ui -- --shot build/golden/native/shell-light --theme light

    # 连内核、等 6 条事件后截图（验证事件链路，不是基线）
    sh scripts/smoke-native-live.sh

参数：`--theme light|dark`、`--shot <path>`、`--live`、`--wait-events N`、
`--model <id>`、`--prompt <text>`、`--kernel <rpi>`、`--session-dir <dir>`。

**硬约定**：`--shot` 默认不启动内核。金图基线是在没有内核的情况下抓的，
一旦 shot 顺手起了内核，画面会随引擎状态漂，门禁就不再是同一帧对比。

## 模块

| 文件 | 职责 |
| --- | --- |
| `main.rs` | 窗口、CLI、截图模式、每帧取快照 |
| `shell.rs` | 壳骨架：标题栏 / 侧栏 / 标签栏 / 画布 / 分隔线 |
| `transcript.rs` | 转录区：空态（hero+提示）与消息流（角色标签 + 正文，换行交给 galley） |
| `composer.rs` | 状态行 + 输入卡 + 卡内工具行 + 底部工具条；连接态决定禁用/可用样式 |
| `rail.rs` | 右侧图标栏的选中态（bg-selected 底 + 2×24 强调色指示条） |
| `icons.rs` | **生成文件**：Web 侧 39 个 svg 的位置/描边/颜色/path（scripts/export-icons.mjs） |
| `svg.rs` | SVG path 折线化渲染（M/L/H/V/C/S/Q/T/A/Z + CIRCLE/RECT/LINE 哨兵） |
| `theme.rs` | 令牌 → egui 类型的唯一转换点，原生侧不写颜色字面量 |
| `fonts.rs` | Inter(woff→ttf，随仓库) + 系统 YaHei(ttc 运行时抽取) + 真粗体族 |
| `assets.rs` | 品牌图标（RPiForge.ico → 256 位图 → 纹理 + 窗口图标） |
| `state.rs` / `runtime.rs` | 内核连接态与事件循环（见下） |
| `shot.rs` | 截图落盘：PNG 的 base64（裸 PNG 会被终端安全软件加密） |

## 内核事件（runtime.rs）

一个 std 线程跑 current_thread tokio：spawn `rpi` → 订阅事件 → 写 `UiState`；
绘制线程每帧只读 `Snapshot`，不持锁。原始帧落 `<session-dir>/events.jsonl`。

本机 mock 模型跑出来的真实 schema（25 条一帧会话）：

    session_entry_committed ×4   agent_start ×1     turn_start ×2
    message_start ×3             message_update ×6  message_end ×3
    tool_execution_start/end     turn_end ×2        agent_end ×1   agent_settled ×1

- 文本增量：`message_update.assistantMessageEvent.delta`（core-rpc 的 read_text_delta 两种嵌套都吃）
- 完整消息：`message_end.message.content` 是**内容块数组**：`{type:"text",text}` 拼起来，
  `{type:"toolCall",name}` 变成一行「[调用 name]」

## 输入（键盘 + IME）

输入框是 egui 的 `TextEdit`（`composer.rs` 的 `ui.put`），不是自己收键盘——IME 要处理
preedit、候选窗定位、组字中回车不上屏，这些 winit/egui 已接好，自己实现必然漏。

- Enter 发送、Shift+Enter 换行（判定抽成 `should_send()` 单测：空白/未聚焦/引擎未就绪都不发）
- 用户消息**乐观上屏**：点发送立刻进转录，不等内核回来
- 占位文字仍由 painter 画（不是 TextEdit 的 hint_text）：金图基线是「未聚焦 + 空输入」那一帧，
  让 TextEdit 画 hint 会引入亚像素差异
- 鼠标点发送键也能发；发送键在已就绪且草稿非空时是强调色，否则浅色 #e9e9e5 / 深色 #2e333c

## 深色模式的坑（已按测量修正）

浅色下各层表面正好是令牌，深色**不是同一组**（用 `capture --js` 探针量的实际值）：

| 表面 | 浅色 | 深色 |
| --- | --- | --- |
| 标题栏 | bg #fcfcfa | bg-elevated #1f232a |
| 侧栏 / 输入卡 | bg-elevated #ffffff | bg-elevated #1f232a |
| 标签栏 / 右面板 | #f7f7f9 / bg-panel | **bg-subtle #22262d** |
| body | #fcfcfa | bg #14161a |

照令牌直觉写（标题栏用 bg、面板用 bg-panel）会让整屏偏暗，实测深色 ssim 只有 0.947；
按测量映射后 0.9699（门槛 0.97，差 0.0001，剩余差异与浅色同源：字体 AA + logo 采样）。

## 还没做

- 会话切换、历史加载（session-store 已具备能力，未接）
- 滚动与虚拟化（消息多了会超出画布）
- markdown 只做了围栏代码块；标题/列表/加粗/行内代码仍按纯文本画
- 多行输入框只有一行高（会内部滚动），长 prompt 的展开没做
