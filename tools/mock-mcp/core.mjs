export function handleRequest(msg, name) {
  const id = msg.id;
  switch (msg.method) {
    case "initialize":
      return { jsonrpc: "2.0", id, result: { protocolVersion: "2025-06-18", serverInfo: { name, version: "0.0.1" }, capabilities: { tools: {}, resources: {} } } };
    case "tools/list":
      return { jsonrpc: "2.0", id, result: { tools: [{ name: "search" }, { name: "fetch" }, { name: "extra" }] } };
    case "resources/list":
      return { jsonrpc: "2.0", id, result: { resources: [{ uri: "http://mock/res", name: "Res" }] } };
    case "resources/templates/list":
      return { jsonrpc: "2.0", id, result: { resourceTemplates: [] } };
    case "resources/read":
      return { jsonrpc: "2.0", id, result: { contents: [{ uri: msg.params?.uri, text: "hello from " + name }] } };
    default:
      return id === undefined ? { jsonrpc: "2.0", id: null, result: {} } : { jsonrpc: "2.0", id, error: { code: -32601, message: "Method not found" } };
  }
}
