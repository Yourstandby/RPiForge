# 设置十一个分区：接了什么、没接什么

每一条都能在本机跑起来验证（`--settings <分区>` 直接出一帧）：

    cargo run -p rpiforge-ui -- --shot build/tmp/s --settings skills --theme light

判据只有两条：**数据来自磁盘 / 内核 / 真进程**，或者**明说没有**。不摆只改本地变量的假开关。

| 分区 | 状态 | 数据源 / 动作 | 没接的部分与原因 |
| --- | --- | --- | --- |
| General | 已接 | 主题切换、界面缩放、思考档位（内核回读）、完成提示音、文件权限三档、Enter 行为偏好（发送 / 排队）、**语言三档**（系统 / 中文 / English，写 `ui.json`；词条表 **253 条**，设置弹窗全部文案 + 面板标题/标签 + 状态行/通知；`format!` 拼出来的动态消息仍是中文） | `format!` 模板类动态消息仍是中文（Rust 要求 format! 模板是字面量）；「隐藏思考过程」「显示图片」没有对应通道 |
| Models | 已接（只读 + 切换） | 当前模型 / 思考档位来自内核 `get_state`；模型表 `get_available_models`；点行 `set_model` | 登录 / 账号体系在 Web 的 agent-host，内核凭据由它自己读 `models.json` |
| Auto | 已接（壳侧规则） | 快档 / 强档两套模型存 `ui.json`；发送前按「≥240 字 / 命中复杂词表」决定 `set_model`，状态行写理由；私密模式下目标 provider 非本地就整条跳过 | 规则是壳的启发式，不是模型难度判定；Web 侧由服务端路由 |
| Aux | 已接（仅标题） | 两条路：① 开着一轮跑完自动起标题（每会话只试一次，已重命名的不动）；② 分区里手点「用辅助模型生成」。都走 OpenAI 兼容 `/chat/completions`（reqwest + rustls，http / https 都支持；`no_proxy` 免得代理把本地服务误报成连不上；后台线程），结果写壳侧 `titles.json` 并进通知中心；`--aux-title` 可脱离界面联调 | 生图 / 决策两条通道本机没有 |
| Scene | 已接（真闸门） | 常规 / 私密写 `ui.json`；私密时 runtime 的 `set_model` 拿 `models.json` 真实 provider 表核对，公网或表里没有的一律不下发；Auto 两档同样受闸门约束 | 生图 / 决策通道不存在（标未接，不算漏洞） |
| Provider | 已接（只读 + 连通性） | 读内核自己的 `~/.rpi/agent/models.json`：provider / baseUrl / 本地或公网 / 模型数；每行「测试」真连一次 `GET <baseUrl>/models`（3 秒连接超时，结果就地显示）；`--probe <id>` 可脱离界面联调 | 壳不写内核配置（写它也不会即时生效） |
| Plugins | 已接 | `list_package_commands` 的每一行可点，走 `invoke_package_command`（内核渲染成 prompt 再跑一轮） | 包的安装 / 启停归内核 |
| Dev | 已接 | 工具链版本（后台线程探测 + 缓存 + 重新检测）；**浏览器读取**：`browser_read` 真抓页面折正文（本地/内网走 no_proxy），分区里可「试读一个链接」 | （交互已接，见下一行）https 页面读取走系统代理 |
| 浏览器交互 | 已接 | 壳找本机 Edge/Chrome，headless 起来后走 CDP（自带最小 WebSocket 客户端）：`browser_navigate`、`browser_eval`（点击/填表/读 DOM）、`browser_new_page`/`browser_pages`/`browser_use_page`（多页面）、`browser_upload`（真上传，DOM.setFileInputFiles）、`browser_downloads`（下载指到临时目录） | 下载目录固定在系统临时目录；不做代理设置与多浏览器实例 |
| Extensions | 已接 | 两个扩展目录的真实内容 + `extension_ui_request` 的 `notify` 折成通知；**MCP 宿主**：`mcp.json` 配 server，两种传输都支持——stdio（起子进程）与 streamable HTTP（POST JSON-RPC，回包 JSON/SSE 都行）；工具经 `mcp_servers`/`mcp_call` 桥给内核，30 秒超时 | 其它 method 只在状态行记名字；扩展加载归内核；只做 streamable HTTP（老式 GET /sse 长连接未做） |
| Skills | 已接（可改） | 扫四个技能根目录（带 `SKILL.md` 或 `SKILL.md.disabled` 都算）；停用/启用是真改名、安装是从本地目录复制到 `~/.agents/skills`（同名拒绝）、删除按两下才动手 | 项目级安装暂只支持全局；「内核何时重载技能表」由内核自己决定 |
| Help | 已接 | 功能总览卡（与 F1 同一张），文案按实际接线更新 | —— |

## 验证入口

    export CARGO_TARGET_DIR="$PWD/target"     # 本机全局 CARGO_TARGET_DIR 指向别的项目，必须显式覆盖
    cargo test -p rpiforge-ui                  # 113 项（含端点判定 / SKILL.md 解析 / merg 冲突回滚）
    ./target/debug/rpiforge-ui.exe --selftest  # 30 个点击目标，菜单与设置分区全覆盖
    ./target/debug/rpiforge-ui.exe --probe qwopus        # 真连 provider 的 /models
    ./target/debug/rpiforge-ui.exe --aux-title "重构登录"  # 真发一次辅助模型请求
    sh scripts/golden.sh check                 # 金图门禁（ssim 1.0000 才算没改坏基线）
