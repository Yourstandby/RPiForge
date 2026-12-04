import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";
import { fileURLToPath, URL } from "node:url";

/**
 * RPiForge 的 UI 是 PiForge 的 UI 1:1 移植：目录结构、导入路径、设计系统都不动，
 * 只换运行环境（Tauri WebView 而不是 Electron 渲染进程）。
 *
 * - `@/*` 与 `@contract/*` 保持 PiForge 的别名语义，源码不必改一行导入
 * - Node 内建模块在浏览器里没有：指向 `src/rpiforge/node-stub.ts`，
 *   真的被调用时抛错（说明这段逻辑本该在 Rust 后端）
 */
const stub = fileURLToPath(new URL("./src/rpiforge/node-stub.ts", import.meta.url));

export default defineConfig({
  plugins: [react(), tailwindcss()],
  clearScreen: false,
  resolve: {
    alias: [
      { find: /^@\/contract\//, replacement: fileURLToPath(new URL("./src/contract/", import.meta.url)) },
      { find: /^@contract\//, replacement: fileURLToPath(new URL("./src/contract/", import.meta.url)) },
      { find: /^@\//, replacement: fileURLToPath(new URL("./src/", import.meta.url)) },
      { find: /^(node:)?(fs|path|os|util|crypto|child_process|readline|net|module|worker_threads|url)(\/.*)?$/, replacement: stub },
    ],
  },
  define: {
    "process.env.NODE_ENV": JSON.stringify(process.env.NODE_ENV ?? "development"),
    "process.platform": JSON.stringify("win32"),
    "process.versions": JSON.stringify({}),
    global: "globalThis",
  },
  server: { port: 5273, strictPort: true, host: "127.0.0.1" },
  build: { target: "chrome110", chunkSizeWarningLimit: 4096 },
});
