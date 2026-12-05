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
`--model <id>`、`--prompt <text>`、`--kernel <rpi>`、`--session-dir <dir>`、
`--where-kernel`（只打印内核解析结果，排障/打包自检，不开窗口）。

内核查找顺序：`PI_RPI_BINARY` / `RPI_BINARY_PATH` → 与壳同目录 → 同目录下的 `rpi/` → 仓库布局
`core/pi-rust/target/release`。后三条让`dist/RPiForge-win64/` 这种「壳与内核并排」的包双击即可跑，
开发时（exe 在 `target/debug`）仍落到仓库路径，行为不变。

**硬约定**：`--shot` 默认不启动内核。金图基线是在没有内核的情况下抓的，
一旦 shot 顺手起了内核，画面会随引擎状态漂，门禁就不再是同一帧对比。

## 模块

| 文件 | 职责 |
| --- | --- |
| `main.rs` | 窗口、CLI、截图模式、每帧取快照 |
| `shell.rs` | 壳骨架：标题栏 / 侧栏 / 标签栏 / 画布 / 分隔线。布局跟窗口走：多出来的宽度给画布（右栏贴右边缘），多出来的高度给转录区（状态行 / 输入卡 / 工具条那一簇按 `dy()` 贴下边缘）；`1320×880` 只是设计基线，不再当成硬边界 |
| `transcript.rs` | 转录区：空态（hero+提示）与消息流（角色标签 + 正文，换行交给 galley） |
| `composer.rs` | 状态行 + 输入卡 + 卡内工具行 + 底部工具条；连接态决定禁用/可用样式 |
| `controls.rs` | 控制面：模型菜单（set_model）+ 思考强度菜单（set_thinking_level）+ 分段控件；值以内核回读为准 |
| `settings.rs` | 设置：11 项菜单（照 Web 的 settingsMenu）+ 双栏弹窗（左导航 / 右内容）。每项只有「已接」与「未接」两种，未接写清 Web 是什么、这里缺什么命令，不摆假开关 |
| `rail.rs` | 右侧图标栏的选中态（bg-selected 底 + 2×24 强调色指示条） |
| `git.rs` | 右栏 Git 面板后端：跑 git 取 status/numstat、解析（区分已暂存/未暂存）、画改动清单与 diff |
| `files.rs` | files 标签：由 git ls-files 推导目录树（可折叠）、过滤、状态点、新建/重命名/删除 |
| `viewer.rs` | 浮层文件查看器：可拖动的标题栏、行号、滚轮、Esc/× 关闭；内容由后台线程读 |
| `bg.rs` | 后台取数：会话扫描 / git status / ls-files / 文件预览 / 命令统计都在工作线程，按 TTL 去重；绘制线程零 IO |

实测（本仓库 fork 一次 git）：`git status` 820ms · `git ls-files` 400ms · `git diff --numstat` 660ms。这些以前都在绘制线程里（files 面板**每帧**一次 ls-files），现在是 0——「点击没反应」的解药就是这一条。
| `fileio.rs` | 文件 IO 服务：内核派 read/write 时按权限档位真去读写并应答（形状照 rpc/file_io.rs） |
| `markdown.rs` | 轻量 markdown（标题/列表/引用/粗体/行内代码/**表格**）+ 代码高亮 8 类 token（含类型/函数/属性、跨行三引号、Rust 原始字符串）+ diff/patch 行分类（转录按行上色） |
| `desktop.rs` | 桌面工具宿主：向内核注册并执行 open_url / clipboard_read / clipboard_write / notify |
| `journal.rs` | 壳侧日志：命令落盘 + 事件离线重放（--replay / --journal 排障入口） |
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

## 控制面（模型 / 思考强度 / 分段控件）

三个控件、两条内核命令、一条能力缺口：

| 控件 | 点下去发生什么 | 内核命令 |
| --- | --- | --- |
| 状态行的模型文本（315,458.5 一带） | 弹模型菜单（provider 分组 + 当前项打勾），选中就切 | set_model |
| 工具栏思考强度（369,586.3 图标 + chevron，命中区 363..403） | 弹档位菜单（内核档位表 + 当前项打勾） | get_available_thinking_levels / set_thinking_level |
| 标签栏「单 Agent / 协作」（外槽 703,43 104×24） | 选中块跟手移动（DOM 两块 705..767 / 767..805），文字粗细跟着换 | 无——v0.36.0 没有这条命令 |

三条实现规矩：

1. **界面值只来自回读**。点菜单只写 pending（状态行右侧显示「正在切换…」），内核
   get_state 回来才填模型与档位；命令失败写 error，状态行照实显示。没有「点了就当成功」
   的本地乐观值——那样面板显示均衡、实际按别的档位跑就是必然结局。
2. **能不能发以 ready 帧为准**（RpcSession::supports_command）。缺能力就写
   「内核未声明 <命令>」，不静默降级（契约 §5-3）。
3. **可选集合来自内核**。档位菜单直接吃 get_available_thinking_levels 的表，不抄 Web 的
   四档裁剪：内核的 ThinkingLevel 里**没有 auto**，摆一个点完没有任何回读变化的项等于骗人。

实机核对（core-rpc 的控制面探针，`cargo run -p rpiforge-core-rpc --example controls`）：

    get_state 键      activeOperation activeTools context leafId model modelId provider queue sessionId stats thinkingLevel
    可用思考档位      off minimal low medium high xhigh max
    set_thinking_level(high) 回读          high
    可用模型          9 个（anthropic ×7 + ICDeepSeek + qwopus）
    set_model(anthropic:claude-opus-4-8) 回读   claude-opus-4-8

协作模式为什么只到「写缺口」为止：Web 侧这个开关是纯客户端标签（hooks/useAgentCollaboration.ts，
连 localStorage 都不写），真正的多 agent 派发在上层。原生侧的内核 v0.36.0 的 52 条命令里
没有协作命令，所以切到「协作」= 改标签 + 状态行写「协作：内核未声明协作命令」。
等内核加了命令，runtime 在 ready 帧就能看到（supports_command），提示会自动消失，
这一段代码不用改。

同一套「接线」方式也用在了工具条剩下的三颗：

- **计划模式**（336..358）：不发「模式」这种内核没有的概念，切的是真实工具集
  （set_active_tools → get_state.activeTools 回读）。选中态 = 回读到的 activeTools 正好是
  只读子集；空集不算（那是没回读到，不是只读）。选中底色画在图标之前，否则会盖住图标。
- **压缩上下文**（406..444）：compact → 按回包 accepted 判受理 → 回读 get_state.context。
  未受理时不写「已压缩」，只写内核给的原话。
- **完成提示音**（466..504）：壳侧偏好（不下发内核）。触发靠 agent_settled 计数，
  比对在绘制线程做——响铃不占内核线程。

右栏 Git 面板（git.rs）是壳自己跑 git（内核没有 git 概念）：status --porcelain=v1 取短码、
diff --numstat 取增删行数，按路径合并后画「分支 + 状态码 + 路径 + +x -y」。
live 模式每 120 帧刷新一次（fork git 在 Windows 上 ~30ms，绝不能每帧做）；
shot 模式不读 git，所以金图基线仍是「暂无项目」那一帧。面板暂不做滚动、点行不展开 diff。

性能与视觉：菜单关着时每帧只有 4 次命中测试、零分配；打开时才按项数走一遍。
金图基线（shot 模式不连内核）**逐字节未变**（浅色/深色都比过），控制面没有污染基线那一帧。

## 还没做
- markdown 已支持标题/列表/引用/加粗/行内代码/围栏代码块/表格/任务列表；还缺脚注、HTML 块、嵌套列表缩进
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
| 计划模式 | 只读分析、不落改动 | 切真实工具集：read/docs 与内核声明取交集 → set_active_tools → 回读 activeTools 确认 |
| 压缩上下文 | 摘要旧对话 | 发 compact，按 accepted 判受理，再回读 get_state.context |
| 完成提示音 | 一轮结束响一声 | agent_settled 计数 → 绘制线程比对后 MessageBeep（开关在工具条最后一颗按钮） |
| 外部工具请求 | 壳裁决 | 立刻回 cancelled（原生壳没有宿主实现），原因写状态行，不让内核干等 |
| 权限档位（盾牌） | 决定允许哪些动作 | configure_file_io 声明 readText / writeText；只读档拒写、可写档落盘后回空 result |
| 文件 IO 请求 | 内核把读/写派给壳 | file_io_request 应答：读回 result.content（支持 line/limit/maxBytes），写回 result:{}，拒绝回 error{code,message} |
| 权限「询问」档 | 每次访问都要点一下 | 请求入队 + 画布顶部审批卡片（允许/拒绝），批准后按原请求执行 |
| 右栏 Git 面板 | 看改动、看 diff | 点行选中 → 下方显示 git diff；列表与 diff 各自滚轮滚动 |
| 会话行叉号 | 删除会话 | 悬停出现，点了从磁盘删掉内核会话文件并刷新列表 |
| 会话行用量 | 每个会话花了多少 | 行内 `12.3k tok · USD 0.03`；内核只给当前会话的 `get_stats`，历史会话由壳侧 `session-stats.json` 记账 |
| 会话双击 | 重命名 | 内联输入框，回车保存到 titles.json / Esc 取消 |
| 桌面工具 | 打开链接、剪贴板、提示 | configure_external_tools 注册四个工具；可写档直接执行，询问档走审批卡片 |
| @ 引用 / 拖拽 | 引用文件 | 草稿里 @ 触发 git ls-files 补全（最多 6 条）；拖文件进窗口追加 @路径 |
| 输入卡多行 | 长 prompt 展开 | 向上长（最多 4 行），工具行与发送键位置不动 |
| 输入卡附件按钮 | 引用文件 | 弹仓库文件列表（git ls-files 前 10 条），点一条把 @路径 追加进草稿 |
| Ctrl+K | 命令面板 | 输命令/会话/面板名过滤，↑↓ 选、Enter 执行（新建会话 / 压缩 / 切主题 / 导出 / 切会话 / 切面板） |
| Ctrl+F | 转录内搜索 | 命中块打强调底、显示「当前/总数」，Enter 逐个跳 |
| Ctrl+滚轮 | 整体缩放 0.8x–1.5x | 字小的时候不用改系统缩放；转录密度跟着一起变 |
| Ctrl+E | 导出会话 | 写成 Markdown 到 `session_dir/exports/session-<时间戳>.md`（含工具调用与结果），回执 toast |
| F1 | 快捷键帮助 | 居中卡片列出 Enter/Esc/@/拖拽/Home/End/双击改名/F1，Esc 或点空白关闭 |
| 工具调用行 | 看调了什么、结果如何 | 结构化存 `ToolCall{id,name,args,result,is_error}`；结果**按 toolCallId 配对**挂回调用（并行调用也不会串），默认 ✓/✗ + 摘要，点一行展开完整参数与结果 |
| 工具条 Git 按钮 | 看 git diff | 右栏在「文件」与「Git」面板之间切换（面板选择独立于图标栏选中项） |
| 右栏宽度 | 拖左边缘调整（380..760），松开后写 `session_dir/ui.json`，下次启动沿用 | 图标栏（x≈845..890）整体跟着平移，转录换行宽度跟着画布变；默认 475 与金图契约一致 |
| 主题切换 | 鼠标进标题栏 → 右侧出现月亮/太阳按钮，点了在浅/深之间切 | 切换后清空排版缓存（galley 里烤了颜色） |
| 标题栏窗口按钮 | 最小化 / 最大化 / 关闭 | 无边框窗口自己画：28×28 @y4，主题 1188 / 最大化 1220 / 最小化 1252 / 关闭 1284；**常显**（Web 由系统标题栏提供，藏起来就找不到）。最大化用 `ViewportCommand::Maximized(!当前)`，图标按回读切换「单个方框 / 两个叠框」。代价：金图基线里会多这三颗，ssim 0.9763 → 0.9756（门槛 0.97 仍过） |
| tab 栏右端按钮 | 折叠 / 展开右栏 | DOM 811,41 28×28；折叠时 `right_w=0`（右栏与图标栏一起移出视口，画布拿回 475px），按钮跟到画布右端并改画双栏图标；原来那颗从 icons.rs 绘制里跳过 |
| 侧栏底部四颗 | 插件 / Agents / 设置菜单 / 帮助 | 前两颗切到 10 插件、11 Agents 面板；设置弹 11 项菜单（General/Models/Auto/Aux/Scene/Provider/Plugins/Dev/Extensions/Skills/Help，与 Web 同序），点开双栏弹窗；帮助直接开 Help 分区。命中区照 DOM 32×32 @y840，x=28.59/85.2/141.8/198.39 |
| 监控面板 | 上下文 + token/费用/缓存命中/操作数 + 通知历史 + **最近 60 秒事件速率柱状图** + 最近事件 | 数据分别来自 get_state.context、get_stats、通知中心 |
| 插件面板 | 内核包命令清单（list_package_commands）+ 壳的桌面工具 | 包命令为空时明说"内核没装任何包命令" |
| 引擎失败 | 画布中央摊开原因卡片 | 不再只是一行状态行小字；附日志路径 |
| 转录键盘 | ↑/↓ 移光标、Enter 打开会话 | 光标是细边框，选中态是整块底色，两者分开 |
| 多 agent 冒烟 | `sh scripts/smoke-fleet.sh`：假模型 → 派 worker → 终态 + worktree 自动清理 | 进 `verify-all.sh` 门禁 |
| 舰队面板 | 派任务 → 独立 worktree + 独立内核进程 | 并发上限 3（多余排队，有空位自动补）；终态自动 `git worktree remove --force` + `prune`；状态含「排队中」 |
| Agents 面板 | worker 详情（worktree + 最近输出 + 失败原因） | 只是本轮派生的 worker，不是会话内派生树 |
| 服务网格面板 | 本项目 worker / worktree / 运行中汇总 + 项目登记表（可登记当前项目） | 跨项目派发未做：登记表只用于汇总与展示 |
| 浏览器面板 | 打开过的链接 + 手动打开 | 不内嵌 webview：链接来自模型调用 desktop_open_url，手动输入走系统浏览器 |
| 终端面板 | 壳侧终端（在项目目录跑一行命令） | 后台线程执行、输出截断 20k；没有 PTY/交互式程序 |
| 编排面板 | git worktree 列表（路径 + 分支） | 任务流（worker/merge）未接 |
| 右栏各面板 | 对齐 Web 的 FilePanel 标签 | 1 files（目录树：可折叠 + 文件名/**内容**搜索 + 状态点 + 浮层看内容 + 右键复制/定位 + 新建文件/新建目录/重命名/删除（二次确认，**支持 Ctrl 多选批量删**）+ 拖到目录里移动）/ 2 git（改动/历史视图 + 分支切换（**有脏改动要二次确认**）+ 已暂存/未暂存分段 + diff（复制 / 浮层打开 / 逐 hunk / **行级**暂存）+ 暂存·取消·丢弃 + 提交框 + 历史视图里的推送/拉取（二次确认））/ 3 browser / 4 processes（PID·内核·目录·事件）/ 5 terminal / 6 monitor（上下文·转录规模·最近事件）/ 7 fleet / 8 fabric / 9 orchestrator / 10 plugins / 11 agents。后 7 项内核没有能力，面板里逐条写明缺什么，不画空壳 |
| @ 补全 + Enter | 选文件而不是发出去 | 补全浮层开着时 Enter 采纳第一条，不发送 |
| 状态行 | 看上下文占用 | `上下文 12.3k/200k（6%）`，tokens 来自 get_state.context |

每个交互的判定逻辑都抽成了纯函数并单测（`should_send` / `sessions::matches` /
`rail::rect_at` / `state::reset_for_new_session`），不靠手点验证。

### 还没对上的交互（缺后端能力，不是缺界面）

- 分段控件「单 Agent / 协作」：交互与状态已接（标签级，见上节），但内核没有协作命令，
  切到「协作」只在状态行写缺口，不会真的多开 agent
- 权限「询问」档：要一条审批卡片（允许/拒绝按钮 + 待批准队列），现在只有
  只读 / 可写两档自动策略；「询问」等于把请求挂住，没有卡片就是死等，所以没做
- 外部工具（external_tool_request）：仍然只拒绝——「允许」要求壳自己执行浏览器/桌面这类工具，
  没有宿主实现时批准等于骗人
- 重命名落盘在壳侧 `titles.json`（不动内核会话文件）；内核那边看不到新标题
- 外部工具只做桌面四个；浏览器自动化、多机协作没有宿主实现
- 工具结果只在「一对一」时配对成功；内核没给 toolCallId 的老会话仍会退化成独立的一行
- 高亮是「规则 + 语汇表」，不是真正的语法分析（嵌套块注释、模板字符串插值不解析）
- 右栏选中的面板内容：原生侧只有「暂无项目」，文件/Git 面板未实现
- 附件、图片生成、派发到别处（@ 引用、拖拽）：需要文件对话框与多机协作
