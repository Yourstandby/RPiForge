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

## 性能（虚拟化 + 缓存）

转录区三件事，都是为了让「消息再多也不掉帧」：

1. **排版缓存**：每条消息的 galley 只排一次（缓存键 = revision + 消息数 + 换行宽度），
   之后每帧只按 y 画。galley 是转录里最贵的东西。
2. **可视裁剪**：只画与视口相交的块，其余连 Shape 都不生成。
3. **O(1) 快照**：消息存 `Arc<Vec<..>>`、流式文本存 `Arc<str>`，每帧克隆只拷指针。

另外两处白捡的：

- 39 个 SVG 图标的折线化结果进了 `OnceLock`（原先每帧解析 ~2400 字符的 path + 上千次弧采样）
- 空态渐变从每帧 384 个 `rect_filled`（= 384 次 tessellation）换成**一次 mesh 绘制**（浅/深各建一次）

### 测量的数字

    cargo run -p rpiforge-ui -- --stress 800  --bench 40                 # 优化后
    cargo run -p rpiforge-ui -- --stress 800  --bench 40 --baseline-render   # 关掉缓存与裁剪

| 消息数 | 基线（无缓存/无裁剪） | 优化后 | 倍数 |
| --- | --- | --- | --- |
| 800 | p50 8.90ms / p95 10.04ms（≈111 fps） | p50 0.39ms / p95 0.48ms | **23×** |
| 4000 | p50 38.68ms / p95 42.37ms（≈26 fps） | p50 0.44ms / p95 0.54ms | **88×** |

注意口径：bench 只量 `shell::draw` 的 CPU 时间（排版 + 生成 Shape），不含 egui 的
tessellation 与 GPU 上传，也不含 vsync。优化后 800 → 4000 条基本不变（0.39 → 0.44ms），
说明成本已经与消息总数解耦。

这套压测顺手抓到一个真 bug：`Fonts` 的等宽族注册名是 `"mono"`，却往 family 里插了文件
stem `"consola"`——只要渲染代码块（唯一的等宽文本）就 panic。已经修掉。

## 滚动

- 滚轮：`smooth_scroll_delta.y`，向上为正
- `Home` / `End`：跳顶 / 贴底（有输入焦点时让给输入框）
- 跟随底部：默认开启，用户手动上滚后关闭，回到 End 重新打开

## 会话与历史

数据源是**内核自己的会话文件**：`<session-dir>/<cwd-slug>/<时间戳>_<uuid>.jsonl`，
一行一个事件帧。壳只认 `message_end.message.content` 的内容块——
和实时渲染走同一条解析路径（`runtime::extract_message`），所以历史与实时长得一样。

- 侧栏列出发现的会话（标题取「第一条真正的助手文字」，纯工具调用行不当标题；副标题 = 轮数 + 相对时间）
- 点一行 → 回填转录（`sessions::history`）+ **带 `--resume` 重启内核**接着聊
- 列表每 120 帧刷一次（切完会话、内核写入新文件都能自己出现）
- 排障：`rpiforge-ui --list-sessions` 只打印扫描结果，不开窗口

为什么不用 rpiforge-session-store 的 `fold`：那是**壳自己**的日志（需要壳主动写 prompt 记录），
原生外壳目前只被动收事件、没写壳日志。直接读内核会话文件更短，也不用改内核。
等原生侧开始写壳日志（离线可重建能力）时再切。

**注意**：shot 模式（金图基线）**不扫会话**——列表一有内容，侧栏就不是基线那一帧了。

## 还没做
- markdown 只做了围栏代码块；标题/列表/加粗/行内代码仍按纯文本画
- 会话列表没有滚动（最多显示 18 行），也没有新建/删除/重命名
- 多行输入框只有一行高（会内部滚动），长 prompt 的展开没做
- 代码块没有语法高亮，也没有真正可用的「复制」按钮（现在是文字标签）

## 交互（与 Web 侧一一对应的部分）

| 元素 | Web 行为 | 原生实现 |
| --- | --- | --- |
| 侧栏「新建会话」 | 开新会话 | 清空转录 + 丢掉旧内核会话 + 起一个不带 resume 的内核 |
| 标签页 × | 关掉当前标签 | 同上（回到新会话） |
| 侧栏搜索框 | 按项目/会话名过滤 | 真实输入框（IME 走 egui）+ `sessions::matches` 按标题过滤，120 帧内自动刷新 |
| 右栏图标 | 切换右侧面板 | 命中区按 DOM 网格（顶部 32×32 @851.5,40；项 36×36，间距 38）；选中态 = bg-selected 底 + 2×24 指示条 |
| 发送键 | 有内容可发；运行中变「停止」 | Enter/点击发送；`snap.running()` 时变停止键，点击或 Esc 发 `{"type":"abort"}` |
| 滚轮 / Home / End | 转录滚动 | 虚拟化滚动，跟随底部可开关 |

每个交互的判定逻辑都抽成了纯函数并单测（`should_send` / `sessions::matches` /
`rail::rect_at` / `state::reset_for_new_session`），不靠手点验证。

### 还没对上的交互（缺后端能力，不是缺界面）

- 分段控件「单 Agent / 协作」：切换只改本地状态，内核没有协作模式
- 工具栏 6 个按钮（Agent 模式 / 计划模式 / 思考强度 / 压缩上下文 / Git Diff / 提示音）：
  前三个需要 set_model / 思考参数下的 UI，后三个需要 git 面板与音频，都还没接
- 右栏选中的面板内容：原生侧只有「暂无项目」，文件/Git 面板未实现
- 附件、图片生成、派发到别处（@ 引用、拖拽）：需要文件对话框与多机协作
