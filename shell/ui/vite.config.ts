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

// Tauri 的自定义协议（tauri://localhost）会把 Vite 默认的 <script crossorigin>
// 当成 CORS 请求处理，release 构建里前端 JS 于是完全不执行（白窗，dev 模式看不出来）。
// 这里在产出 HTML 时去掉 crossorigin，并把资源路径改成相对路径。
function stripCrossOrigin() {
  return {
    name: "rpiforge-strip-crossorigin",
    enforce: "post" as const,
    transformIndexHtml(html: string) {
      const cleaned = html.replace(/\s+crossorigin/g, "");
      // 内联启动探针：release 模式下前端 JS 若因协议/CORS 问题根本没执行，
      // 窗口标题会停在 RPiForge；执行了就会变成 BOOT-OK。用来区分「资源没加载」
      // 与「加载了但 React 崩了」。
      const probe = `<script>
        document.title = "BOOT-OK";
        window.addEventListener("error", (e) => {
          document.title = "BOOT-ERR " + (e.message || "unknown");
        });
      </script>`;
      return cleaned.replace("</head>", probe + "</head>");
    },
  };
}

export default defineConfig({
  plugins: [react(), tailwindcss(), stripCrossOrigin()],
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
  // Tauri 从 tauri://localhost 提供资源，绝对路径 .// 会指向协议根，必须相对。
  base: "./",
});
