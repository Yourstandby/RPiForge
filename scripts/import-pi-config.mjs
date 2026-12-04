import { readFileSync } from "node:fs";
const file = process.argv[2];
const data = JSON.parse(readFileSync(file, "utf8"));
const providers = data.providers ?? {};
let models = 0;
for (const entry of Object.values(providers)) models += (entry?.models ?? []).length;
console.log("provider " + Object.keys(providers).length + " 个，model " + models + " 个");
for (const [name, entry] of Object.entries(providers)) {
  const cred = entry?.apiKey ? "已配置" : entry?.apiKeyEnv ? "用环境变量" : "无凭据";
  console.log("  " + name + ": api=" + (entry?.api ?? "?") + " 凭据=" + cred);
}
