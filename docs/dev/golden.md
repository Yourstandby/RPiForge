# 视觉门禁：设计令牌 + 金图

原生 UI 与 Web UI 不可能像素级一致（亚像素文字渲染、多层 box-shadow 模糊、
backdrop-filter、字体 fallback 链在原生框架里没有等价物）。能锁住的只有两件事：

1. 颜色/圆角/间距来自同一份源，不靠手抄 —— 令牌导出
2. 「像不像」是可计算的数字，掉下去就红 —— 金图门禁

## 一、设计令牌导出

    node scripts/export-theme-tokens.mjs           # globals.css → shell/crates/theme/src/tokens.rs
    node scripts/export-theme-tokens.mjs --check    # 只校验是否漂移（verify-all 第 4 步）

源是 shell/ui/src/app/globals.css 的三个块：@theme（浅色权威值）、:root（旧组件令牌与尺度）、
:root[data-theme="dark"]（深色覆盖）。分类规则：

| CSS | Rust |
| --- | --- |
| 颜色（#hex / rgb / rgba） | Palette 字段，浅深各一份，字段必须一一对应 |
| px 数值（--radius-*、--control-height） | METRICS |
| 字体栈 | FONT_SANS / FONT_MONO |
| 阴影、渐变（--shadow-popover、--empty-canvas） | RAW 原样字符串表 |

为什么能 100% 一致：native 侧只许用 rpiforge-theme 里的常量。写 Color32::from_rgb(0x3b,0x82,0xf6)
这类字面量就是 bug，因为没有任何门禁能发现它偏离了 Web。

漂移门禁的做法：生成文本里带 globals.css 的 sha256，任何一次上游改色而没重新生成，
--check 直接红。改了 globals.css 之后的正确动作是「重新生成 + 提交 tokens.rs」。

## 二、金图门禁

    sh scripts/golden.sh capture   # 抓当前构筑到 build/golden/actual
    sh scripts/golden.sh update    # 抓图并刷新基线（提交前必须人眼看过差异）
    sh scripts/golden.sh check     # 抓图 + 比对，超阈值就红（verify-all 第 7 步）
    sh scripts/golden.sh selfcheck        # 自检：浅色基线 vs 深色基线必须判红
    sh scripts/golden.sh show <x.png.b64>   # 把基线解成临时 PNG 打开

视口契约写在 shell/ui/goldens/manifest.json：1320×880 CSS 像素、dpr 2 → 截图必须是 2640×1760。
尺寸不符直接失败，不做缩放——缩放会把「布局错」模糊成「像素差」。

### 阈值怎么读

    ssim ≥ 0.97            结构相似性（8×8 窗口、步长 4、亮度平面）。主题色错、间距错、组件缺块都会掉
    mean_delta ≤ 0.6%      全图平均通道差，卡整体偏色（比如深色主题漏改了一半令牌）
    bad_pixel_ratio ≤ 2%   单通道差 > 12/255 的像素占比，卡局部错位

实测参考（本机）：同一构筑连抓两次 → ssim 1.0000、平均差 0.0000%；
浅色基线 vs 深色实际 → ssim 0.2319、平均差 83.9%、脏像素 99.94%（应红，红了才对）。

放宽阈值不是不行，但必须写在提交信息里说明为什么。默认值就是「肉眼看不出」的门槛。

所以 check 每次先跑 selfcheck：拿浅色基线当 golden、深色基线当 actual，比对必须判红。
如果有人把阈值放宽到「什么都放过」，selfcheck 会先红——门禁自己也要有门禁。

### 静帧：为什么抓图前要连抓两张

金图门禁曾经「一阵一阵地红」：同一份代码、同一台机器，两次 check 结果不同，
差异都是 1~3 个格子的 AA 级抖动。根因不是代码漂了，而是**抓到的是还没稳下来的那一帧**
（字体栅格、入场动画、光标闪烁都可能在两帧之间变）。

现在 capture.mjs 的做法：

1. 注入一段 style，把 `animation` / `transition` / `caret-color` 全关掉，再等两帧 rAF；
2. 连抓两张，**逐字节一致**才落盘；不一致就等 240ms 重来，最多 6 次；
3. 始终抓不到静帧就记一条 problem（抓取日志里带 `!`），门禁那边会看到异常计数。

原生 `--shot` 同样要求静帧：内容指纹（revision / 事件数 / beeps / 队列 / 提示条）连续
5 帧不变且至少画过 6 帧才截，否则流式增量或提示条过期会在抓图那一帧变。

实测（本机，同一份代码连跑三次）：

- 修复前：ssim 0.9860 / 0.9810 / 0.9995（出现过结构性红格）
- 修复后：0.9998 / 0.9998 / 1.0000，原生连抓两帧逐字节一致
- 基线未改：之前那几次「漂移」全是抓图噪声，不是代码变更

### 抓取怎么做的（为什么不装 Playwright）

本机 WebView2 就是 Edge，截图用同一引擎更不容易漂。scripts/golden/capture.mjs 直接走 CDP：

    Emulation.setDeviceMetricsOverride  定死视口与 dpr，不依赖窗口大小
    Page.addScriptToEvaluateOnNewDocument  在 app 模块 import @tauri-apps/api 之前注入桥替身
    document.fonts.ready                等字体就绪，否则同一页面两次抓图会差

桥替身 scripts/golden/mock-bridge.js 提供 window.__TAURI_INTERNALS__：api_request 按
shell/ui/goldens/fixtures.json 返回固定数据，列表接口默认 []、对象接口默认 {}。
哪个接口不补就渲染不对，就往 fixtures.json 补哪个——补的过程本身记录了「原生 UI 必须复刻哪些数据形状」。
React 没挂载时抓取直接失败并拒绝写基线：假装抓到了图是最坏的假绿。

## 三、本机那个坑：图片会被终端软件加密

截图一落盘，几十秒内文件头会被改写成 %TSD-Header-###%，任何图片解码器都读不了
（实测 2.6MB 的合成 PNG 也一样中招，与扩展名、大小、写入进程无关）。
因此：

- 基线权威形态是 <scene>.png.b64（PNG 的 base64 文本），提交进 git 的是它
- compare 两种都吃：先看 .png，PNG 头不对就退到 .png.b64
- 差异图同时写 .png 与 .png.b64，后者能长期存活
- 想肉眼看图：sh scripts/golden.sh show <file>.png.b64

## 四、原生 UI 起来之后怎么接

比对器不认识「谁产出的图」，只认识「目录里同名 PNG 是否一致」。所以原生侧只需要：

1. 按 manifest.json 里的场景名，把原生窗口按 1320×880@2x 渲染出来截图
2. 写进 build/golden/actual/<scene>.png（或 .png.b64）
3. sh scripts/golden.sh check 的结论就是「原生 vs Web 的偏差」

推荐顺序：先做壳骨架 + 转录 + Composer 三个场景，设置类面板留在按需创建的 WebView2 里。
这样金图覆盖的是用户 90% 时间在看的那块。

## 五、新增一个场景

往 manifest.json 的 scenes 加一项：name（同时是文件名）、可选 setup（在文档开始前执行的 JS，
比如写 localStorage 切主题）、actions（页面就绪后依次执行的 JS）、settleMs（等动画/懒加载）、
regions（归一化矩形 + 单独阈值，用来盯某个面板）。然后 sh scripts/golden.sh update，
看一遍差异，提交 shells/ui/goldens/web/<name>.png.b64。

## 六、失败时先看什么

- 缺基线 → 跑 update（不许跳过）
- 尺寸不符 → 视口被谁改坏了（CDP override 或窗口 dpr）
- 区域不达标 → 打开 build/golden/report/diff/<scene>.png.b64 看具体位置
- 抓取阶段报「React 没挂载」→ 看 capture.json 的 problems，多半是桥替身缺接口

## 六点五、严格模式（逐格检查）

全局 SSIM 会被大片相同背景稀释：少一个阴影、偏 2px 的文字，全局只掉 0.001，
但人眼看得很清楚。所以 compare 有 `--strict`：把画面切成 16×12 格，**逐格**算平均差。

三档语义（写进 manifest 的 `strict` 块）：

| 档 | 默认 | 含义 |
| --- | --- | --- |
| `cell_delta` | 1% | 超过就**报告**（列出最差几格）——这一档基本都是文字 AA 差异 |
| `cell_hard` | 7% | 超过就**判红**——这一档意味着结构上少了/多了东西（整块元素、面板、阴影带） |
| `ssim / bad_pixel_ratio / mean_delta` | 0.97 / 2% / 0.8% | 同主门禁 |

为什么 AA 不判红：Chromium 用 subpixel 渲染 + hinting，egui 是灰度 AA，同一行文字
墨量能差 10~25%，但**墨迹包围盒一致**。判红的门槛设成 7%，就是为了「红 = 缺东西」而不是
「红 = 渲染器不同」。实测当前 4 个 >3% 的格：两个是字体 AA（bbox 完全一致），
两个是 logo 采样与按钮字重。

用法：`sh scripts/golden.sh compare-native light`（已经默认带 --strict）。

## 七、原生复刻进度（实时数字 + 偏差台账）

一条命令出结果：

    sh scripts/golden.sh compare-native light     # 或 dark

它做三件事：抓原生一帧 → 与 Web 基线比对 → 打出最差区块（css 坐标 + 两侧平均色）。

当前（shell/crates/ui 第一版壳骨架）：

    ssim 0.9658（门槛 0.97）  平均差 0.80%（≤0.60%）  脏像素 1.84%（≤2.00%）

最差区块与原因（这是下一步的工单，不是估算）：

| css 区块 | Δ | web 均值 / 原生均值 | 原因 | 修法 |
| --- | --- | --- | --- | --- |
| x82..165 y0..73 | 6.15% | 242,243,243 / 234,235,236 | 侧栏「新建会话」按钮内的标签：字重/基线偏移，原生这边墨量偏多 | 用 DOM 的 line box 高度算基线，而不是按 top 摆 |
| x495..578 y365..438 | 5.45% | 240,241,243 / 247,248,250 | 空态 hero 位置的 64×64 图是 /logo.svg，仓库里没这个文件，Web 侧本身是破图 | 补 shell/ui/public/logo.svg（缺失是上游 vendoring 丢的），然后跑 scripts/export-icon.mjs |
| x412..495 y438..511 | 4.18% | 247,243,244 / 248,249,251 | 状态行「（发送已停用…）」：字体回退位置差 | 已换 Inter+YaHei 同源字体，剩下是 subpixel 与基线 1-2px |
| x412..660 y511..584 | 3.2-3.5% | 246..247 / 248..250 | 底部工具条 6 个按钮只有边框、没有图标与标签 | 补图标（DOM 里有 svg 位置，见 capture --dom 1） |

已经对上的部分（可以当成基础设施用）：视口 2640×1760、标题栏/侧栏/标签栏/画布/右面板的分割线位置、
39 个令牌颜色、Composer 卡 521×80 r16、搜索行与输入框占位文本、状态行的 danger 图标与左对齐说明文字。

### 字体（已同源，别再用 SSIM 微调它）

- 拉丁：scripts/export-fonts.mjs 把 @fontsource 的 woff 解包成 ttf（Inter OFL，随仓库提交）
- 中文：运行时从 C:/Windows/Fonts/msyh.ttc 抽第 0 个字体（微软字体不能分发，所以不落盘）
- 粗体：egui 不做合成粗体，fw>=600 走单独的 bold 族（Inter-600 + msyhbd）

换同源字体后 SSIM 反而掉了 0.0002（subpixel 渲染差异），但字形与 Web 一致了。
这类差异不应该再靠调字号/位置去追 SSIM——那是在拟合指标，不是复刻界面。

### 墨迹探针（看不见图时怎么对齐文字）

    ./target/debug/rpiforge-golden.exe ink --manifest shell/ui/goldens/selfcheck.json \
        --golden build/golden/cross/golden --actual build/golden/cross/actual \
        --rect 292,452,790,480

给一个 css 矩形，输出两侧「暗像素」的数量、包围盒与行列分布。包围盒的 x/y 起止就是
文字实际占位——位置偏移、字宽差异一眼看出来，不用靠眼睛。这一轮就是靠它把状态行
从 y457 校准到 458.5（墨迹顶从 459.0 对齐到 web 的 460.0），SSIM 从 0.9662 到 0.9681。

注意：探针能对位置，但**对不出 AA 差异**。同一行文字两边包围盒一致时，剩下的差异
来自渲染器（Chromium subpixel vs egui grayscale），继续微调只会拟合指标。

### 品牌图标（RPiForge.ico → 两边同一张图）

- 源：仓库根 `RPiForge.ico/RPiForge.ico`（实际是 1376×1696、无 alpha 的 PNG，扩展名不准）
- `scripts/export-icon.mjs`：以四角像素比色找内容包围盒 → 裁切 → 等比放进 256×256 透明画布 →
  同时写两处产物：`shell/crates/ui/assets/icon.png.b64`（原生纹理 + eframe 窗口图标）与
  `shell/ui/public/logo.svg`（Web 侧 `<img src="/logo.svg">`）
- 为什么必须一个脚本产两处：标题栏 22×22 与空态 hero 64×64 在 Web 和原生都得是**同一张图**，
  否则那块差异永远消不掉。换图标只改 `RPiForge.ico` + 重跑脚本 + `golden.sh update`。
- 上游 PiForge 的 `public/logo.svg` 已不再使用（文件名沿用，内容换成本项目图标）

待办：打包 exe 用的图标（`shell/src-tauri/icons/`）还是旧的。`npx tauri icon` 会往仓库写一堆 PNG，
而本机终端安全软件会把落盘图片改写成 `%TSD-Header-###%` 密文，所以这一步要么生成后立刻转 base64，
要么先写到 build/ 再拷入 —— 需要单独处理，别和界面截图混在一起。

### 图标子系统（stroke 几何，不是位图）

Web 侧每个 `<svg>` 的 path 都能读到，所以原生侧不需要位图或 SVG 光栅化器：

    node scripts/golden/capture.mjs --out build/golden/actual --js build/probe-icons.js   # 抽出每个 svg 的 rect/viewBox/stroke/path
    node scripts/export-icons.mjs build/golden/actual/js-shell-light.json                 # → shell/crates/ui/src/icons.rs

`icons.rs`（生成文件）给出 39 个图标的位置、描边宽度、颜色的令牌名与 path 数据；
`svg.rs` 把 path 折线化（M/L/H/V/C/S/Q/T/A/Z + CIRCLE/RECT/LINE 哨兵，含椭圆弧采样），
按 rect 等比缩放描边后画出来。换颜色/尺寸都不失真，也不需要图标字体。

这一步把底部工具条与右侧图标栏的暗像素从 0 补到与 Web 重合：

    web  bbox x301.5..485.0 y587.0..598.5（801 暗像素）
    原生 bbox x301.5..484.5 y586.5..598.5（871 暗像素）   ← 差 0.5px，剩下是 AA

ssim 因此从 0.9679 升到 **0.9722**，首次越过 0.97 门槛。

### 打包图标（exe 资源图标）

`node scripts/export-tauri-icons.mjs` 从同一张品牌图生成 `shell/src-tauri/icons/icon.ico`（16/24/32/48/64/128/256 多尺寸，条目内 PNG 压缩）。

⚠ 实测过：仓库里的 **PNG 会在 70 秒内被终端安全软件改写成 %TSD-Header-###%（32/128/256/512 全中招），而 .ico 完好**。
所以仓库里只提交 `icon.ico`；需要 PNG（打 msi/nsis 包）时用 `--png` 输出到 `build/tauri-icons`（gitignore）。
`tauri.conf.json` 的 `bundle.icon` 因此只列 `icons/icon.ico`。
如果哪天 `icon.ico` 读出来是密文，用 `git checkout -- shell/src-tauri/icons/icon.ico` 还原（git 里的字节是好的）。

### 仍未解释的一块

右侧图标栏 x846..861.5、y89..489.5 有 409 个 web 暗像素，原生只有 255（在 x860..861.5）。
图标本身（x860 起）已经对上，缺的是这一条 15px 宽、400px 高的东西——还需要一次更细的 ink 探针切片才能判断是选中态指示条还是别的。

### 位移扫描：把「渲染器差异」和「半个像素的错位」分开

图看着不一样时，先别改布局——先判断是**错位**还是**真的不一样**：
把原生图在设备像素上整体平移 -2..+2，看平均差怎么变。

hero logo 的实测（Δ = 与 web 的平均差）：

    位移      0,0     -1,0    -1,+1    0,+1
    Δ        5.37%   3.28%   6.20%    3.38%

注意 (-1,+1) 组合起来反而更差——**x 与 y 必须分开扫**。真实最优是 -0.5css x / +0.5css y：
Web 侧那个 img 是 flex 居中对齐算出来的，getBoundingClientRect 把它四舍五入到了 521/341。
按半个像素校准后该格 Δ 6.10% → 掉出前 3，全局 ssim 0.9751 → 0.9760。
这条经验通用：**先扫位移，再怀疑渲染**。

### 中文粗体：不为了指标换字体

同一行「新建会话」的墨量实测：Web 1645、常规 YaHei 1223、等线 Bold 1299、YaHei Bold 1884。
Web 落在常规与 YaHei Bold 之间（Chrome 对 CJK bold 的渲染比真 Bold 字面轻）。
三个候选的全局差别都在 ±0.0002（噪声级），所以保留语义正确的 YaHei Bold，
只把这个已知偏差（那格 Δ5.7%）记在台账里。

### 本轮收尾数字

    浅色  ssim 0.9724 → 0.9760   平均差 0.7406% → 0.7004%   脏像素 1.68% → 1.35%
    深色  ssim 0.9699 → 0.9717   平均差 0.7451% → 0.7043%   脏像素 2.09% → 1.98%

同时删掉了一批「凭空造」的装饰：卡内工具行与底部工具条的 6 个按钮在 Web 里**没有边框**，
之前我给它们画了 1px 方框；侧栏的加号/折叠/放大镜图标我手搓了近似版，而 icons.rs 里本来就有
真实 path —— 双重绘制。这些都删了，那一带的 Δ 立刻下来。

## 已知取舍：条件图标按状态隐藏，代价是 ssim -0.0001

Web 的图标表是从一次**完整**抓取导出的，里面混着条件图标：
（① 画布右侧 (789.5,421.3) 的「滚动到底」箭头；② 输入卡工具行 (745.5 / 777.5,535.3) 的附件/多模态按钮；
③ 标题栏 (130.5,10.5) 的「有活动」蓝点）。它们只在该出现时才出现，无条件画出来的结果是：
空会话里飘一个 ↓、卡片里两个看不懂的字形、就绪空闲时一颗像脏点的蓝点。

按状态隐掉之后：浅色 ssim 0.9760 → 0.9759、深色 0.9723 → 0.9722（各 -0.0001），
换掉的是三处明确的观感缺陷。这个取舍记在这里，避免以后有人「为了涨 0.0001」把它们画回来。

## 逐元素审计（parity）：SSIM 说不出「哪个元素没画」

门禁只知道「整体 0.976」，说不出缺的是哪一行。工具里加了第二个 bin：

    cargo run -p rpiforge-golden --bin parity -- \
      --dom build/golden/actual/dom-shell-light.json \
      --web build/golden/actual/shell-light.png.b64 \
      --native build/golden/native/shell-light.png.b64 \
      --out docs/dev/ui-parity.md

做法：把 Web 的 DOM 快照当清单，对每个叶子节点（有文字 / 按钮 / 输入框 / 图片，
容器节点先按深度算掉）在两张截图里各量一次「对比像素占比」（与整块中位亮度差 > 18 的像素）。
输出三类：缺元素（Web 有、原生几乎没有）、多画（原生有、Web 没有）、偏差 > 3 个百分点。

两条踩过的坑，写下来免得再踩：

1. 容器不能参与比对：按钮本身没有墨迹（图标是子节点），拿按钮矩形比会把原生判成「多画」。
   所以先用「下一个节点的深度更大」算掉所有容器。
2. 阈值不能取大：Web 的 disabled 图标是 opacity-50 的淡灰，对比度只有 50 上下。
   阈值 50 时整行工具按钮被判成「Web 没画」，改 18 才正确识别。

结论（当前）：浅色 0 缺元素 / 0 多画 / 5 处偏差；深色最初的 3 处「缺元素」是工具条按钮
缺实底（DOM 量到 rgb(39,44,52)），补上后深色 ssim 0.9717 → 0.9723、平均差 0.7047% → 0.6905%。
