# 假 MCP server（验证壳侧 MCP 宿主用）

三条传输各一个入口，都不依赖任何 npm 包：

| 文件 | 用途 | 怎么用 |
| --- | --- | --- |
| stdio.mjs | stdio 传输（JSON-RPC 一行一条） | POST /api/mcp/test → {connection:{command:"node",args:["tools/mock-mcp/stdio.mjs"],transport:"stdio"}} |
| http.mjs | streamable HTTP：8799 回 JSON、8798 回 SSE | 先 node tools/mock-mcp/http.mjs，再 {connection:{url:"http://127.0.0.1:8799/mcp",transport:"http"}} |
| core.mjs | 上面两个共用的方法表 | — |

它实现的方法：initialize / tools/list / resources/list / resources/templates/list /
resources/read；未知方法回 -32601（正好用来验证错误帧变成人话）。

实测过的返回（2026-12）：

    test stdio            → 200 {"success":true,"message":"已连接 mock-stdio，2 个工具","tools":["echo","add"]}
    test http(json)       → 200 {"success":true,"toolsCount":3}
    test http(sse 响应)   → 200 {"success":true,"toolsCount":3}
    resources list        → 200 {"resources":[{"uri":"mock://hello",...}]}
    resources read        → 200 {"contents":[{"text":"hello from mock stdio"}]}
    transport:"sse"       → 200 {"success":false,"message":"老式 GET /sse 传输未接…"}
