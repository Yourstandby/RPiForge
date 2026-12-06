#!/usr/bin/env node
/**
 * 金图抓取器（web 一侧）：用本机 Edge/Chrome 的无头模式 + CDP 抓固定视口截图。
 *
 * 为什么不装 Playwright：
 * - 本机已经有 WebView2 的同源引擎（Edge），截图渲染路径与 Tauri 窗口一致
 * - 少 300MB 依赖、少一层版本漂移；需要的能力（固定视口、dpr=2、注入桥替身、
 *   等字体就绪、截屏）CDP 全都给
 *
 * 关键点：
 * - 注入发生在 `Page.addScriptToEvaluateOnNewDocument`，早于 app 模块 import
 *   `@tauri-apps/api`，所以 Tauri 桥替身必须先就位（见 mock-bridge.js）
 * - 视口由 `Emulation.setDeviceMetricsOverride` 定死，不依赖窗口大小
 * - 等 `document.fonts.ready`，否则同一次抓取里字体可能还没加载完
 * - 任何 JS 异常都会打印出来：渲染炸了却「抓到了图」是最坏的假绿
 *
 * 抓取产物：`<out>/<scene>.png` + `<out>/capture.json`（浏览器版本、UA、异常）
 */
import { spawn } from "node:child_process";
import { createServer } from "node:http";
import { existsSync, mkdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { createReadStream } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, extname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const repo = resolve(here, "../..");

function parseArgs(argv) {
  const out = { dist: join(repo, "shell/ui/dist"), out: join(repo, "build/golden/actual"), manifest: join(repo, "shell/ui/goldens/manifest.json"), fixtures: join(repo, "shell/ui/goldens/fixtures.json"), mock: join(repo, "scripts/golden/mock-bridge.js"), scene: null, keepOpen: false };
  for (let i = 0; i < argv.length; i++) {
    const key = argv[i].replace(/^--/, "");
    if (key === "keep-open") { out.keepOpen = true; continue; }
    out[key] = argv[++i];
  }
  return out;
}

const args = parseArgs(process.argv.slice(2));

function findBrowser() {
  const candidates = [
    process.env.GOLDEN_BROWSER,
    "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe",
    "C:/Program Files/Microsoft/Edge/Application/msedge.exe",
    "C:/Program Files/Google/Chrome/Application/chrome.exe",
    "C:/Program Files (x86)/Google/Chrome/Application/chrome.exe",
    "/usr/bin/microsoft-edge",
    "/usr/bin/google-chrome",
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
  ].filter(Boolean);
  return candidates.find((p) => existsSync(p)) ?? null;
}

const MIME = { ".html": "text/html; charset=utf-8", ".js": "text/javascript", ".mjs": "text/javascript", ".css": "text/css", ".png": "image/png", ".jpg": "image/jpeg", ".svg": "image/svg+xml", ".json": "application/json", ".woff2": "font/woff2", ".woff": "font/woff", ".ttf": "font/ttf", ".wasm": "application/wasm", ".map": "application/json" };

function serve(root) {
  const server = createServer((req, res) => {
    let file = join(root, decodeURIComponent((req.url ?? "/").split("?")[0]));
    if (!existsSync(file) || statSync(file).isDirectory()) file = join(root, "index.html");
    res.writeHead(200, { "content-type": MIME[extname(file)] ?? "application/octet-stream", "cache-control": "no-store" });
    createReadStream(file).pipe(res);
  });
  return new Promise((ok) => server.listen(0, "127.0.0.1", () => ok({ server, port: server.address().port })));
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

/**
 * 页面几何快照：把布局骨架（元素的 rect 与关键计算样式）dump 出来。
 * 没有这个，原生侧只能「照着感觉」摆——而 1:1 需要的是数字。
 * 用法：capture.mjs --dom 1，产物 <out>/dom-<scene>.json。
 */
function domWalk() {
  const rows = [];
  const walk = (el, depth) => {
    if (depth > 16) return;
    const r = el.getBoundingClientRect();
    if (r.width < 4 || r.height < 4) return;
    const cs = getComputedStyle(el);
    rows.push({
      d: depth,
      tag: el.tagName.toLowerCase(),
      cls: String(el.className || "").slice(0, 140),
      x: Math.round(r.x * 100) / 100,
      y: Math.round(r.y * 100) / 100,
      w: Math.round(r.width * 100) / 100,
      h: Math.round(r.height * 100) / 100,
      bg: cs.backgroundColor,
      fg: cs.color,
      fs: cs.fontSize,
      lh: cs.lineHeight,
      fw: cs.fontWeight,
      br: cs.borderTopLeftRadius,
      bd: cs.borderTopWidth + " " + cs.borderTopColor,
      pad: cs.paddingTop + " " + cs.paddingRight + " " + cs.paddingBottom + " " + cs.paddingLeft,
      sh: cs.boxShadow === "none" ? "" : cs.boxShadow.slice(0, 60),
      txt: el.childElementCount === 0 ? (el.textContent || "").trim().slice(0, 70) : "",
      src: el.getAttribute && el.tagName === "IMG" ? (el.getAttribute("src") || "").slice(0, 120) : "",
      ph: el.getAttribute ? (el.getAttribute("placeholder") || "").slice(0, 60) : "",
      // 直接文本节点：按钮/行这类有子元素的节点，label 往往就在这里，
      // 只抓 childElementCount===0 的 textContent 会漏掉它们。
      dt: Array.from(el.childNodes)
        .filter((n) => n.nodeType === 3)
        .map((n) => n.textContent.trim())
        .join(" ")
        .slice(0, 80),
    });
    for (const c of el.children) walk(c, depth + 1);
  };
  walk(document.body, 0);
  return rows.slice(0, 2500);
}

/** 极简 CDP 客户端：一个 WebSocket，id→promise，事件进 handlers。 */
class CDP {
  constructor(url) {
    this.ws = new WebSocket(url);
    this.nextId = 1;
    this.pending = new Map();
    this.handlers = [];
    this.ready = new Promise((ok, fail) => {
      this.ws.onopen = ok;
      this.ws.onerror = (e) => fail(new Error("CDP 连接失败：" + (e.message ?? e.type)));
    });
    this.ws.onmessage = (event) => {
      const msg = JSON.parse(event.data);
      if (msg.id && this.pending.has(msg.id)) {
        const { ok, fail } = this.pending.get(msg.id);
        this.pending.delete(msg.id);
        msg.error ? fail(new Error(msg.error.message + " (" + (msg.error.data ?? "") + ")")) : ok(msg.result);
      } else {
        for (const h of this.handlers) h(msg);
      }
    };
  }

  async send(method, params = {}, sessionId) {
    await this.ready;
    const id = this.nextId++;
    const payload = { id, method, params };
    if (sessionId) payload.sessionId = sessionId;
    return new Promise((ok, fail) => {
      this.pending.set(id, { ok, fail });
      this.ws.send(JSON.stringify(payload));
      setTimeout(() => {
        if (this.pending.delete(id)) fail(new Error("CDP 超时：" + method));
      }, 30000);
    });
  }

  on(fn) {
    this.handlers.push(fn);
  }

  close() {
    try { this.ws.close(); } catch {}
  }
}

async function httpJson(url) {
  const res = await fetch(url);
  return res.json();
}

async function main() {
  const manifest = JSON.parse(readFileSync(args.manifest, "utf8"));
  const { width, height, dpr } = manifest.viewport;
  const scenes = manifest.scenes.filter((s) => !args.scene || s.name === args.scene);
  if (!scenes.length) throw new Error("没有可抓取的场景（--scene 过滤后为空）");

  const browser = findBrowser();
  // --probe：verify-all.sh 用它判断「本机到底能不能抓图」，不产出任何文件
  if (process.argv.includes("--probe")) {
    if (browser) {
      console.log(browser);
      process.exit(0);
    }
    console.error("找不到 Edge/Chrome。设 GOLDEN_BROWSER=<可执行文件路径>。");
    process.exit(2);
  }
  if (!browser) throw new Error("找不到 Edge/Chrome。设 GOLDEN_BROWSER=<可执行文件路径>。");
  if (!existsSync(join(args.dist, "index.html"))) throw new Error("缺前端产物：" + args.dist + "（先 npm --prefix shell/ui run build）");

  const fixtures = existsSync(args.fixtures) ? readFileSync(args.fixtures, "utf8") : "{}";
  const mock = readFileSync(args.mock, "utf8");
  const injected = `window.__GOLDEN_FIXTURES__ = ${fixtures};\n${mock}`;

  mkdirSync(args.out, { recursive: true });
  const { server, port } = await serve(args.dist);
  const origin = `http://127.0.0.1:${port}`;

  const userDataDir = join(tmpdir(), "rpiforge-golden-" + process.pid);
  const child = spawn(browser, [
    "--headless=new",
    "--disable-gpu",
    "--hide-scrollbars",
    "--no-first-run",
    "--no-default-browser-check",
    "--disable-extensions",
    "--disable-background-networking",
    "--disable-sync",
    "--force-device-scale-factor=" + dpr,
    `--window-size=${width},${height}`,
    "--user-data-dir=" + userDataDir,
    "--remote-debugging-port=0",
    "about:blank",
  ], { stdio: ["ignore", "ignore", "pipe"] });

  let stderr = "";
  child.stderr.on("data", (d) => { stderr += d.toString(); });

  const cleanup = () => {
    try { child.kill("SIGKILL"); } catch {}
    server.close();
  };
  process.on("exit", cleanup);
  process.on("SIGINT", () => { cleanup(); process.exit(130); });

  // 等 DevTools 端口：Edge 把实际端口写进 user-data-dir/DevToolsActivePort
  let cdpPort = null;
  for (let i = 0; i < 150 && !cdpPort; i++) {
    try {
      const line = readFileSync(join(userDataDir, "DevToolsActivePort"), "utf8").split("\n")[0].trim();
      if (/^\d+$/.test(line)) cdpPort = Number(line);
    } catch {}
    if (!cdpPort) await sleep(100);
  }
  if (!cdpPort) throw new Error("浏览器没起来（DevToolsActivePort 缺失）：\n" + stderr.slice(-2000));

  const version = await httpJson(`http://127.0.0.1:${cdpPort}/json/version`);
  const cdp = new CDP(version.webSocketDebuggerUrl);

  const problems = [];
  cdp.on((msg) => {
    if (msg.method === "Runtime.exceptionThrown") {
      const d = msg.params.exceptionDetails;
      problems.push(`${d.text ?? "异常"} ${d.exception?.description ?? d.url ?? ""}`.slice(0, 500));
    } else if (msg.method === "Runtime.consoleAPICalled" && msg.params.type === "error") {
      problems.push(msg.params.args.map((a) => a.value ?? a.description ?? a.type).join(" ").slice(0, 500));
    }
  });

  const { targetId } = await cdp.send("Target.createTarget", { url: "about:blank" });
  const { sessionId } = await cdp.send("Target.attachToTarget", { targetId, flatten: true });
  const S = (m, p) => cdp.send(m, p, sessionId);
  await S("Page.enable");
  await S("Runtime.enable");
  await S("Log.enable");
  await S("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: dpr, mobile: false, screenWidth: width, screenHeight: height });

  const evaluate = async (expression, awaitPromise = true) => {
    const r = await S("Runtime.evaluate", { expression, awaitPromise, returnByValue: true, userGesture: true });
    if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text);
    return r.result?.value;
  };

  const captured = [];
  for (const scene of scenes) {
    const before = problems.length;
    const script = [scene.setup ?? "", injected].join("\n");
    const { identifier } = await S("Page.addScriptToEvaluateOnNewDocument", { source: script });
    if (scene.colorScheme) {
      await S("Emulation.setEmulatedMedia", { features: [{ name: "prefers-color-scheme", value: scene.colorScheme }] });
    }
    await S("Page.navigate", { url: origin + (scene.path ?? "/") });

    let ready = false;
    for (let i = 0; i < 150 && !ready; i++) {
      await sleep(100);
      try {
        ready = (await evaluate(`document.documentElement.dataset.rpiforgeMounted === "1"`)) === true;
      } catch (e) {
        if (i > 20) throw e;
      }
    }
    if (!ready) {
      const text = await evaluate("document.body.innerText.slice(0, 400)").catch(() => "");
      problems.push(`场景 ${scene.name}: React 没挂载。页面文字：${text}`);
    }
    await evaluate("document.fonts.ready.then(() => true)");
    for (const action of scene.actions ?? []) await evaluate(action);
    await sleep(scene.settleMs ?? 350);
    if (args.js) {
      // 任意页面内 JS：返回 JSON 就写 <out>/js-<scene>.json。
      // 比 domWalk 那种全树 dump 精准得多——查什么就查什么，也不会有截断问题。
      const expr = readFileSync(args.js, "utf8");
      const result = await evaluate(expr);
      writeFileSync(join(args.out, "js-" + scene.name + ".json"), JSON.stringify(result, null, 1));
      console.log("  js → " + join(args.out, "js-" + scene.name + ".json"));
    }
    if (args.dom) {
      const rows = await evaluate("(" + domWalk.toString() + ")()");
      writeFileSync(join(args.out, "dom-" + scene.name + ".json"), JSON.stringify(rows, null, 1));
    }

    // ---- 静帧：先冻结动画/光标，再连抓两张，逐字节一致才落盘 ----
    // 金图门禁曾经一阵一阵地红：同一份代码、同一台机器，两次 check 结果不同，
    // 差异都是 1~3 个格子的 AA 级抖动——抓到的是还没稳下来的那一帧。
    await evaluate(
      "(async () => {" +
        "const s = document.createElement('style');" +
        "s.textContent = '*,*::before,*::after{animation:none !important;transition:none !important;caret-color:transparent !important}';" +
        "document.head.appendChild(s);" +
        "await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));" +
        "return true;" +
      "})()",
    );
    const grab = async () =>
      (await S("Page.captureScreenshot", { format: "png", fromSurface: true, captureBeyondViewport: false })).data;
    let png = null;
    let stable = false;
    for (let attempt = 0; attempt < 6; attempt++) {
      const first = await grab();
      await sleep(160);
      const second = await grab();
      png = Buffer.from(second, "base64");
      if (first === second) {
        stable = true;
        break;
      }
      console.log("  … " + scene.name + " 还在动（第 " + (attempt + 1) + " 次），等一会儿再抓");
      await sleep(240);
    }
    if (!stable) problems.push("场景 " + scene.name + ": 连抓两次都不一致（抓不到静帧）");
    if (!png || png.length < 8 || png.readUInt32BE(0) !== 0x89504e47) throw new Error("CDP 返回的不是 PNG：" + scene.name);
    // 权威产物是 base64 文本：本机终端安全软件会在几十秒内把仓库里的图片
    // 改写成 %TSD-Header-###% 开头的密文（实测 2.6MB 合成图同样中招），PNG 存不住。
    // 同一帧再落一份 PNG 方便肉眼比，但门禁只读 .b64。
    const file = join(args.out, scene.name + ".png");
    writeFileSync(file + ".b64", png.toString("base64"));
    try { writeFileSync(file, png); } catch {}
    await S("Page.removeScriptToEvaluateOnNewDocument", { identifier });
    const newProblems = problems.length - before;
    captured.push({ name: scene.name, file: file + ".b64", ready, newProblems });
    console.log(`  ${ready && newProblems === 0 ? "✓" : "!"} ${scene.name.padEnd(24)} ${file}${newProblems ? `  (${newProblems} 条异常)` : ""}`);
  }

  writeFileSync(join(args.out, "capture.json"), JSON.stringify({
    browser: { path: browser, version: version.Browser, userAgent: version["User-Agent"] },
    viewport: { width, height, dpr },
    captured,
    problems,
  }, null, 2) + "\n");

  if (!args.keepOpen) cleanup();
  if (problems.length) {
    // 异常不一定意味着画面错（桥替身覆盖不到的函数会抛，布局照样对）。
    // 但必须打印：抓到一张全黑图却显示通过，是最坏的假绿。
    console.error("\n抓取期间有 " + problems.length + " 条异常（不直接判红，交给像素比对）：");
    for (const p of problems.slice(0, 10)) console.error("  - " + p);
  }
  const broken = captured.filter((c) => !c.ready);
  if (broken.length) {
    console.error("\n这些场景 React 根本没挂载，拒绝产出基线：" + broken.map((c) => c.name).join(", "));
    process.exit(1);
  }
  console.log("抓取完成：" + captured.length + " 个场景 → " + args.out);
}

main().catch((e) => {
  console.error(String(e.message ?? e));
  process.exit(1);
});
