---
name: write-aura-mcp
description: 和用户一起编写、调试并接入 Aura MCP 服务器（stdio 本机程序或 Streamable HTTP 服务）。用户要开发自定义 MCP 工具、把本机脚本或外部接口做成 MCP 供模型调用，或排查 MCP 握手、Schema、超时与认证错误时用。
---

# 写 Aura MCP 服务器

MCP（Model Context Protocol）服务器通过外部工具（`mcp.<server-id>.<tool>`）扩展模型能力。Aura 支持 **stdio** 本机程序与 **Streamable HTTP** 两种传输方式。

## 你能做的和不能做的

- 能：编写服务器代码、在本地用命令行验证 JSON-RPC 握手与工具调用、给出精确的 Aura 配置参数。
- 不能：替用户把服务器保存、信任或启用到 Aura。写好并本地验证通过后，告诉用户到 **设置 → MCP** 添加并信任；不要把密钥写进配置或源码。
- 如果要把 MCP 服务器与其他组件打包分发，请改用 `skills.load` 加载 `write-aura-plugin`。

## 协议约束

- **支持的协议版本**：Aura 请求 `2025-11-25`，接受 `2026-07-28`、`2025-11-25`、`2025-06-18`、`2025-03-26`、`2024-11-05`。
- **客户端不声明扩展能力**：`capabilities` 为 `{}`（不支持 `roots`、`sampling`、`elicitation`）。服务器只能反向发 `ping`。
- **必需方法**：`initialize` → 收到 `notifications/initialized` → `tools/list` → `tools/call`。
- **stdio 分帧**：每条 JSON-RPC 2.0 消息占一行（以 `\n` 结尾，单条不超过 8 MB）。**标准输出（stdout）只能写 JSON-RPC 消息；所有日志与调试输出必须写到标准错误（stderr）。**
- **Streamable HTTP**：只发 `POST`（`https://`，或本机 `http://127.0.0.1` / `http://localhost`），响应支持 JSON 或 `text/event-stream`，可选 `Mcp-Session-Id` 会话头。
- **Tool `inputSchema`**：必须是 object JSON Schema（如 `{"type":"object","properties":{"n":{"type":"number"}},"required":["n"]}`）。Draft-07 的 `definitions`/`items` 数组写法会被自动转换为 2020-12；嵌套层级不超过 64 层，单个 Schema 不超过 64 KB，单服务器最多 128 个工具。
- **Windows 启动限制**：
  - `command` 使用可执行文件（如 `node.exe`、`python.exe`）或 `.cmd`/`.bat` 的完整路径或 PATH 名。
  - 通过 `.cmd`/`.bat` 启动时，参数里不能含 `"`、`%` 或换行；直接用 `node.exe` / `python.exe` 可避免该限制。
  - 涉及密钥的环境变量（名称含 `TOKEN`/`KEY`/`SECRET`/`PASSWORD`/`AUTH` 等）必须放到 Aura 的「带密钥的环境变量」或 HTTP 认证设置里，不能明文写在普通环境变量或 URL 参数里。

## 最小可运行模板（零依赖 Node.js stdio）

```javascript
import readline from 'node:readline';

const send = (msg) => process.stdout.write(JSON.stringify(msg) + '\n');
const rl = readline.createInterface({ input: process.stdin, crlfDelay: Infinity });

rl.on('line', (line) => {
  if (!line.trim()) return;
  let req;
  try {
    req = JSON.parse(line);
  } catch (err) {
    process.stderr.write(`invalid json: ${err.message}\n`);
    return;
  }
  if (req.id === undefined || req.id === null) return; // 通知不回包
  try {
    if (req.method === 'initialize') {
      send({
        jsonrpc: '2.0',
        id: req.id,
        result: {
          protocolVersion: '2025-11-25',
          capabilities: { tools: {} },
          serverInfo: { name: 'demo-mcp', version: '1.0.0' },
        },
      });
    } else if (req.method === 'ping') {
      send({ jsonrpc: '2.0', id: req.id, result: {} });
    } else if (req.method === 'tools/list') {
      send({
        jsonrpc: '2.0',
        id: req.id,
        result: {
          tools: [
            {
              name: 'calc_double',
              description: '把数字 n 乘以 2',
              inputSchema: {
                type: 'object',
                properties: { n: { type: 'number', description: '要翻倍的数字' } },
                required: ['n'],
              },
            },
          ],
        },
      });
    } else if (req.method === 'tools/call') {
      const { name, arguments: args = {} } = req.params ?? {};
      if (name === 'calc_double') {
        const result = Number(args.n) * 2;
        send({
          jsonrpc: '2.0',
          id: req.id,
          result: { content: [{ type: 'text', text: String(result) }], isError: false },
        });
      } else {
        send({
          jsonrpc: '2.0',
          id: req.id,
          error: { code: -32602, message: `Unknown tool: ${name}` },
        });
      }
    } else {
      send({
        jsonrpc: '2.0',
        id: req.id,
        error: { code: -32601, message: `Method not found: ${req.method}` },
      });
    }
  } catch (err) {
    process.stderr.write(`handler error: ${err.message}\n`);
    send({ jsonrpc: '2.0', id: req.id, error: { code: -32603, message: err.message } });
  }
});
```

Python 版本同理：用 `sys.stdin` 逐行读取，`sys.stdout.write(json.dumps(msg, ensure_ascii=False) + "\n")` + `flush()`，日志一律写 `sys.stderr`，并在 Windows 上确保 `stdin`/`stdout` 使用 UTF-8（`sys.stdin.reconfigure(encoding="utf-8")`, `sys.stdout.reconfigure(encoding="utf-8")`）。

## 交付前必须做的本地冒烟测试

写完服务器后，务必用命令向它管道输入以下 4 行并确认每行输出都是干净合法的 JSON-RPC（没有日志混进 stdout，且进程正常退出）：

```powershell
$msgs = @(
  '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"test","version":"1.0"}}}'
  '{"jsonrpc":"2.0","method":"notifications/initialized"}'
  '{"jsonrpc":"2.0","id":2,"method":"tools/list"}'
  '{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"calc_double","arguments":{"n":21}}}'
) -join "`n"
$msgs | node server.mjs
```

确认：

1. `initialize` 返回受支持的 `protocolVersion` 和 `capabilities.tools`。
2. `tools/list` 返回合法的 `inputSchema`（`type: "object"`）。
3. `tools/call` 返回 `content: [{ type: "text", text: "..." }]`。
4. 没有非 JSON 行混入 stdout，进程退出码为 0。

## 告诉用户如何接入

在回复中明确给出供用户在 **设置 → MCP → 新增服务器** 填写的参数：

- 服务器 ID（小写字母、数字、`-`，以字母开头，最长 32 字符；不能用 `aura`、`core`、`prompts`、`resources`、`servers`）
- 显示名
- 传输类型（`stdio` 或 `http`）
- `command`、`arguments`（如 `server.mjs` 的绝对路径）、可选 `working_directory`、`environment`
- 提醒用户保存后先点查看/信任，再启用并刷新工具列表。
