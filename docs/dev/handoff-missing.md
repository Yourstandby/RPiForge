# 交接提示词：把「真正缺的功能」补完（新会话直接复制这一段）

> 用法：新开一个会话，把下面「提示词正文」整段粘进去。仓库在 D:/Pi/RPiForge，分支 main。

---

## 提示词正文

你在 D:/Pi/RPiForge（Rust 原生外壳，一比一复刻 PiForge；内核是 core/pi-rust 的 rpi.exe）里继续完成剩余功能。先读 README.md、docs/decisions/0004-ui-scope.md、docs/decisions/0005-multi-tab.md、docs/dev/settings-wiring.md、docs/dev/golden.md、docs/dev/plan-remaining.json，再看 `git log --oneline -20` 确认做到哪一步。

### 铁律
1. 内核零改动：core/pi-rust 只当外部进程用。内核没给的能力就在壳侧实现并写清边界，不允许摆只改本地变量的假开关。
2. 界面不撒谎：做不到就写「未接 + 原因」，不搞假成功/假进度/假数据。
3. 每完成一个可验证的小步就提交（git add -A && git commit -m "..."），信息写清改了什么、为什么、怎么验的。
4. 金图基线不要随手 update：先连跑三次 golden check 确认是稳定差异再刷新，提交信息里说明。
5. 每个改动都过三道门：cargo test、--selftest、golden check。

### 环境坑（都踩过）
- 本机全局 CARGO_TARGET_DIR 指向别的项目，构建前必须 `export CARGO_TARGET_DIR="$PWD/target"`，否则跑的是旧二进制。
- 安全软件会把仓库里的 .txt/.png 改写成 %TSD-Header-###% 密文：图片一律存 .png.b64；给模型看的临时文件写到 $TEMP 也会被加密，改用 `PYTHONIOENCODING=utf-8 python -c ...` 直接打印。
- 中文控制台是 GBK，python 打印中文必须带 PYTHONIOENCODING=utf-8。
- `--selftest` 不要接管道（`| head`/`| grep` 会卡住），重定向到文件再读。
- 后台线程绝不阻塞绘制线程：网络与子进程探测一律 std::thread + 回填（参考 mcp.rs / browser.rs / envprobe.rs）。
- reqwest 请求本地/内网地址必须 `.no_proxy()`，否则系统代理会把「服务没开」误报成「网络有问题」。
- 抓图/截图必须等静帧（见 docs/dev/golden.md），否则金图会随机红。

### 已完成（别重复做）
设置 11 个分区全部接通；MCP 宿主（stdio + streamable HTTP，工具 mcp_servers/mcp_call）；浏览器（browser_read 抓正文、CDP 交互 browser_navigate/browser_eval、多页面/上传/下载）；技能停用/启用/安装/删除（全局+项目）；协作模式（壳侧并行派 worker）；计划模式（先出计划、再点「执行计划」）；消息队列（排队/回读/取消）；多标签真并发（每标签一套内核 + UiState，持久化，上限 5）；i18n（词条表 ~320 条 + itext! 宏处理 format! 动态消息）；命令面板 9 类动作；金图静帧稳定。

### 真正缺的（按顺序做，每项都要有验证）

1. **终端 PTY**：现在只是「跑一行命令」。目标：右栏「终端」是持久交互 shell，cd/环境变量跨命令保持，能连续发命令、能中断。Windows 走 ConPTY（先查 registry 缓存有没有 portable-pty，否则自己绑 CreatePseudoConsole，或用 cmd.exe + 持久 stdin/stdout 的退化方案）。代码在 bg.rs 的 Job::Terminal。验收：连续三条命令（cd 子目录 / pwd / echo）在同一会话生效。
2. **全文搜索**：现在只过滤文件名。目标：搜文件内容（git grep -n 或自遍历，尊重 .gitignore，跳过 node_modules/target/release），结果按文件分组、点行跳到对应行（viewer.rs 已有行号）。后台取数进 bg::BgView。验收：搜已知字符串出结果并能定位；大仓库不卡 UI。
3. **隐藏思考过程 / 显示图片**：先确认内核事件里有没有 reasoning 增量，没有就如实写未接；有就加 General 开关（关=不渲染，不是不接收）。图片：markdown 图片语法 → 读盘或 URL → egui 纹理，设置可关，失败有占位。
4. **队列编辑单条**：内核支持 cancel_queued + queue_message，「编辑」= 取消 + 重新入队；队列面板每条给「编辑/取消」。验收：编辑后 get_queue 回读是新内容。
5. **Auto 路由升级**（可选）：把长度+词表的启发式换成更真实的判定（本地小模型走 auxmodel 的 HTTP 通道，或用工具需求特征）。规则必须可读可关，状态行给理由。
6. **金图逐屏**：现在只锁 shell-light / shell-dark 两帧。把设置各分区、右栏各标签、帮助卡、命令面板纳入基线（--shot 已有 --settings/--tabs 参数，manifest.json 加场景，Web 侧 capture.mjs 同步截）。验收：check 覆盖 >= 8 个场景且全绿。
7. **安装包 / 签名 / 自动更新**：现在只有 cargo build --release。做 Windows 打包（zip 或 NSIS/msi）、图标、版本号、更新检查（GitHub Releases + 手动下载，不做静默更新）。验收：解压到别的目录能启动，resolve_kernel 认得「与壳同目录」的内核。
8. **协作两路共享上下文 / MCP 老式 SSE**：共享上下文要内核加协作命令（零改动前提下先别碰，能做的是两路转录并排 + 一键择优合并，fleet 已有合并）；MCP 老式 GET /sse 传输在 mcp.rs 加 SSE 客户端（解析 event: endpoint 与 data 行）。做不到的写清未接。

### 验证命令（每个提交前跑）
    export CARGO_TARGET_DIR="$PWD/target"
    cargo test -p rpiforge-ui
    ./target/debug/rpiforge-ui.exe --selftest > build/tmp/self.txt 2>&1; tail -1 build/tmp/self.txt
    sh scripts/golden.sh check

联调入口：--shot <path> --settings <分区>、--tabs a,b、--probe <provider>、--aux-title <文本>、--read <url>、--browser-nav <url>、--browser-eval <js>、--browser-smoke <url>、--mcp-tools。

### 交付要求
每项完成后：跑三道门 → 提交 → 更新 docs/dev/plan-remaining.json 与 docs/decisions/0004-ui-scope.md（从「未接」挪到「已接」并写新边界）→ 最后 git push origin main。

回复风格：不要客套话，先给结论与证据（命令、数字、提交号），再给操作步骤。
