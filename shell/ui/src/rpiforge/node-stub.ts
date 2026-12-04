/**
 * 浏览器环境下的 Node 内建模块占位。
 *
 * PiForge 的 `lib/` 里混着服务端工具（读文件、跑子进程）。UI 移植过来后这些模块
 * 在 WebView 里没有实现，Vite 也无法打包。这里给一个「调用即抛错」的替身：
 * 起到两个作用 —— 让打包通过；真有代码在渲染进程里调用它时，错误信息直接说清
 * 「这段逻辑属于 Rust 后端」，而不是一个莫名其妙的 undefined。
 */
function refuse(name: string): never {
  throw new Error(
    `Node 内建模块 ${name} 在 WebView 里不可用：这段逻辑应当在 Rust 后端实现（见 src-tauri）。`,
  );
}

const handler: ProxyHandler<Record<string, unknown>> = {
  get(_target, property) {
    if (property === "default") return proxy;
    if (property === "__esModule") return true;
    if (typeof property === "symbol") return undefined;
    return () => refuse(String(property));
  },
};

const proxy = new Proxy({}, handler);

export default proxy;
export const join = () => refuse("path.join");
export const resolve = () => refuse("path.resolve");
export const dirname = () => refuse("path.dirname");
export const basename = () => refuse("path.basename");
export const existsSync = () => false;
export const readFileSync = () => refuse("fs.readFileSync");
export const writeFileSync = () => refuse("fs.writeFileSync");
export const mkdirSync = () => undefined;
export const promises = { readFile: () => refuse("fs.promises.readFile"), writeFile: () => refuse("fs.promises.writeFile") };
