/*
 * 金图抓取用的 Tauri 桥替身。
 *
 * 注入时机由 capture.mjs 决定：Page.addScriptToEvaluateOnNewDocument，
 * 早于 app 模块 import @tauri-apps/api。所以真机（Tauri）里这段代码根本不会跑，
 * 只在无头浏览器抓图时顶上，让 PiForge 的 UI 不依赖 Rust 内核也能渲染固定数据。
 *
 * 两件事：
 * 1. window.__TAURI_INTERNALS__：@tauri-apps/api v2 的 invoke 直接读它
 * 2. api_request / electron_call 的返回值按 window.__GOLDEN_FIXTURES__ 给
 *
 * 默认值刻意保守：列表接口给 []（组件 .map 不会炸），对象接口给 {}，其余给 null。
 * 缺哪个就往 fixtures.json 补哪个——补的过程本身就记录了
 * 「原生 UI 必须复刻哪些数据形状」。
 */
(function () {
  if (window.__TAURI_INTERNALS__) return;

  var fixtures = window.__GOLDEN_FIXTURES__ || {};
  var COLLECTION = /(sessions|skills|extensions|mcp|plugins|providers|models|processes|fabric|bg-tasks|herdr|subagents|orchestrator|files|search|versions|projects|upstream)$/;

  function fixtureFor(path) {
    var clean = String(path || "/").split("?")[0].replace(/\/+$/, "") || "/api";
    if (Object.prototype.hasOwnProperty.call(fixtures, clean)) return fixtures[clean];
    var keys = Object.keys(fixtures);
    for (var i = 0; i < keys.length; i++) {
      var key = keys[i];
      if (key.slice(-2) === "/*" && clean.indexOf(key.slice(0, -1)) === 0) return fixtures[key];
    }
    return COLLECTION.test(clean) ? [] : {};
  }

  function electronDefault(method) {
    if (!method) return null;
    var parts = String(method).split(".");
    var last = parts[parts.length - 1];
    if (/^(on[A-Z]|subscribe|watch)/.test(last)) return 0; // 订阅类：返回可退订的 id
    if (/^(is[A-Z]|has[A-Z]|can[A-Z])/.test(last)) return false;
    if (/^(platform|getPlatform)$/.test(last)) return "win32";
    if (/version/i.test(last)) return "0.1.0-golden";
    return null;
  }

  function invoke(cmd, payload) {
    return Promise.resolve().then(function () {
      if (cmd === "api_request") {
        var path = payload && payload.path;
        return { status: 200, body: fixtureFor(path), headers: {} };
      }
      if (cmd === "electron_call") return electronDefault(payload && payload.method);
      if (cmd.indexOf("plugin:event|") === 0) return cmd.slice(-6) === "listen" ? 0 : null;
      return null;
    });
  }

  window.__TAURI_INTERNALS__ = {
    metadata: { currentWindow: { label: "main" }, currentWebview: { windowLabel: "main", label: "main" } },
    invoke: invoke,
    transformCallback: function (callback) {
      var id = Math.floor(Math.random() * 1e9);
      window["_" + id] = callback;
      return id;
    },
    convertFileSrc: function (p) { return p; },
    plugins: {},
    ipc: { postMessage: function () {} },
  };
})();
