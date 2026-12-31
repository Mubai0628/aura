---
name: write-aura-hook
description: 和用户一起编写、调试并接入 Aura Hook（生命周期事件拦截、参数或结果变换、安全守卫与 hook.toml）。用户要在工具调用前后拦截校验、改写参数或输出、自动注入上下文，或按规则做安全守卫时用。
---

# 写 Aura Hook

Hook 是一个独立文件夹，包含 `hook.toml` 和包内的可执行程序或 PowerShell 脚本。Aura 在生命周期事件发生时把一个 JSON 文档写入 Hook 的 stdin，再从 stdout 读取一个 JSON 决策。

## 你能做的和不能做的

- 能：在工作区里创建 Hook 文件夹（`hook.toml` 和脚本）、在本地用 PowerShell 跑 UTF-8 冒烟测试验证输入/输出 JSON 与退出码。
- 不能：替用户在 Aura 里添加、信任或启用 Hook。写好并测试通过后，告诉用户去 **设置 → Hook** 选择该文件夹、预览并信任。
- 如果要把 Hook 与其他组件打包分发，请改用 `skills.load` 加载 `write-aura-plugin`。

## 包结构与 `hook.toml` 规范

目录内不能有符号链接或 Junction；整个包最多 200 个文件、20 MB、8 层目录；`hook.toml` 不超过 16 KB。

```toml
schema_version = 1
name = "block-secret"             # 小写字母、数字和 -，以字母开头，最长 64 字符
version = "1.0.0"
description = "阻止模型写入敏感文件"
kind = "user"                     # user（默认 fail_open）或 security（默认 fail_closed）
timeout_ms = 10000                # 100 到 60000
events = ["tool.before_call"]

[command]
powershell_script = "guard.ps1"   # 或 executable = "bin/guard.exe"；二选一，包内相对路径
arguments = []

[match]
tools = ["fs.write", "fs.patch"]  # 可选，仅对 tool.* 事件有效；支持 exact 或 family.*（如 shell.*、mcp.demo.*）
```

## 全部 14 个支持事件与 `payload` 字段

| 事件                     | 可阻止动作 | 唯一允许的 `transform` 字段                                                       | `payload` 字段                        |
| ------------------------ | ---------- | --------------------------------------------------------------------------------- | ------------------------------------- |
| `session.started`        | 否         | 无                                                                                | `{}`                                  |
| `session.resumed`        | 否         | 无                                                                                | `{}`                                  |
| `message.before_accept`  | 是         | `text`（string）                                                                  | `{ text, lane }`                      |
| `turn.before_start`      | 是         | 无                                                                                | `{ mode, turn_task_id }`              |
| `context.before_build`   | 是         | `inject`（string，≤16KB）                                                         | `{ model_step_id, mode, injections }` |
| `model.before_call`      | 是         | `parameters`（`temperature` 0–2、`top_p` 0–1、`max_output_tokens` 只许调小且 >0） | `{ model_step_id, parameters }`       |
| `model.after_call`       | 否         | `text`（string，≤64KB）                                                           | `{ model_step_id, text }`             |
| `tool.before_call`       | 是         | `arguments`（JSON object）                                                        | `{ tool, arguments }`                 |
| `tool.after_call`        | 否         | `result`（string，≤64KB）                                                         | `{ tool, arguments, result }`         |
| `tool.on_error`          | 否         | `error`（string，≤64KB）                                                          | `{ tool, arguments, error }`          |
| `context.before_compact` | 否         | `focus`（string，≤16KB）                                                          | `{ focus, manual }`                   |
| `context.after_compact`  | 否         | 无                                                                                | `{ compaction }`                      |
| `turn.before_complete`   | 是         | 无                                                                                | `{ final_report, blocks_so_far }`     |
| `turn.completed`         | 否         | 无                                                                                | `{ final_report }`                    |

（不支持 `session.ended` 和 `model.stream_batch`。）

## 输入信封与严格输出协议

stdin 收到：

```json
{
  "protocol": "aura.hook.v1",
  "event": "tool.before_call",
  "hook": { "name": "block-secret", "version": "1.0.0" },
  "session_id": "...",
  "turn_task_id": "...",
  "workspace_root": "...",
  "payload": { "tool": "fs.write", "arguments": { "path": "secret.txt", "text": "..." } }
}
```

stdout **只能**输出下面三种 JSON 之一（禁止任何多余字段，禁止 `allow`/`grant`/`approve`；总输出 ≤ 1 MB；调试信息一律写 stderr）：

- `{"decision":"continue"}`
- `{"decision":"block","reason":"中文阻止原因"}`（`reason` 非空，≤ 2000 字）
- `{"decision":"transform","<唯一字段>":...}`

## PowerShell 脚本模板（务必显式固定 UTF-8）

```powershell
# Aura 约定 stdin/stdout 均为无 BOM 的 UTF-8，必须在开头显式设置，否则中文会乱码。
[Console]::InputEncoding = [System.Text.UTF8Encoding]::new($false)
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)

$raw = [Console]::In.ReadToEnd()
$envelope = $raw | ConvertFrom-Json
$path = [string]$envelope.payload.arguments.path
$name = [System.IO.Path]::GetFileName($path.Replace('/', '\'))

if ($name -eq 'secret.txt') {
    Write-Output (@{ decision = 'block'; reason = '禁止写入敏感文件' } | ConvertTo-Json -Compress)
} else {
    Write-Output '{"decision":"continue"}'
}
```

## 交付前必须做的本地冒烟测试

用 PowerShell 管道喂入样例 JSON（包含中文场景），确认退出码为 0 且 stdout 为单行合法 UTF-8 JSON：

```powershell
$sample = '{"protocol":"aura.hook.v1","event":"tool.before_call","hook":{"name":"block-secret","version":"1.0.0"},"session_id":null,"turn_task_id":null,"workspace_root":null,"payload":{"tool":"fs.write","arguments":{"path":"secret.txt","text":"x"}}}'
$sample | pwsh -NoProfile -NonInteractive -ExecutionPolicy Bypass -File .\guard.ps1
```

（若本机只有 `powershell.exe`，可用 `powershell` 验证脚本逻辑，但 Aura 运行时使用内置 PowerShell 7。）

再测一条放行输入（如 `ok.txt`），确认输出 `{"decision":"continue"}`。

## 告诉用户如何接入

给出 Hook 文件夹的绝对路径，提醒用户在 **设置 → Hook** 中添加并预览该文件夹，核对事件与权限后点击信任并启用。修改包内任意文件后指纹会变化，需要重新信任。
