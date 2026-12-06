import { createServer } from "node:http";
import { handleRequest } from "./mock-mcp-core.mjs";

function serve(port, sse) {
  createServer((req, res) => {
    let body = "";
    req.on("data", (chunk) => { body += chunk; });
    req.on("end", () => {
      let msg = {};
      try { msg = JSON.parse(body || "{}"); } catch { /* keep empty */ }
      const reply = handleRequest(msg, sse ? "mock-http-sse" : "mock-http-json");
      const text = JSON.stringify(reply);
      if (sse) {
        res.writeHead(200, { "content-type": "text/event-stream", "mcp-session-id": "sess-1" });
        res.end("event: message\ndata: " + text + "\n\n");
      } else {
        res.writeHead(200, { "content-type": "application/json", "mcp-session-id": "sess-1" });
        res.end(text);
      }
    });
  }).listen(port, "127.0.0.1", () => console.log("listening " + port + (sse ? " (sse)" : " (json)")));
}
serve(8799, false);
serve(8798, true);
