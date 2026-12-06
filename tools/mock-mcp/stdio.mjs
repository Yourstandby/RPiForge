import { createInterface } from "node:readline";
const rl = createInterface({ input: process.stdin });
const send = (obj) => process.stdout.write(JSON.stringify(obj) + "\n");
const handle = (msg) => {
  const id = msg.id;
  switch (msg.method) {
    case "initialize":
      return { jsonrpc: "2.0", id, result: { protocolVersion: "2025-06-18", serverInfo: { name: "mock-stdio", version: "0.0.1" }, capabilities: { tools: {}, resources: {} } } };
    case "tools/list":
      return { jsonrpc: "2.0", id, result: { tools: [{ name: "echo", description: "回显" }, { name: "add", description: "加法" }] } };
    case "resources/list":
      return { jsonrpc: "2.0", id, result: { resources: [{ uri: "mock://hello", name: "Hello", mimeType: "text/plain" }] } };
    case "resources/templates/list":
      return { jsonrpc: "2.0", id, result: { resourceTemplates: [] } };
    case "resources/read":
      return { jsonrpc: "2.0", id, result: { contents: [{ uri: msg.params?.uri, text: "hello from mock stdio" }] } };
    default:
      return id === undefined ? null : { jsonrpc: "2.0", id, error: { code: -32601, message: "Method not found" } };
  }
};
rl.on("line", (line) => {
  let msg;
  try { msg = JSON.parse(line); } catch { return; }
  if (msg.method && msg.method.startsWith("notifications/")) return;
  const reply = handle(msg);
  if (reply) send(reply);
});
