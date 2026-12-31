# MCP 只读口子

絮语留了一个对外 MCP 接口，供 AI 客户端以工具方式只读查询本机应用状态。
核心红线：此口子不可修改引擎、记忆核、聊天核心，也没有任何写工具。

## 开启方式

设置 → 通用 → 「MCP 只读口子」打开开关（默认关）。开启后设置页显示地址与令牌：

- 地址：`http://127.0.0.1:17831/mcp`（只绑本机回环，不对外网开放）
- 鉴权：每次请求带 `Authorization: Bearer <令牌>`；每次开启生成新令牌，关闭即作废
- 协议：MCP Streamable HTTP 最小子集（JSON-RPC 2.0：`initialize` / `ping` / `tools/list` / `tools/call`）

## 只读工具

| 工具 | 返回 |
| --- | --- |
| `xuyu_app_info` | 版本、schema、平台、库大小、朋友/消息计数 |
| `xuyu_list_friends` | 朋友 id/名字/备注/分组/是否已绑定模型（不含人设正文） |
| `xuyu_usage_summary` | 消息/记忆/摘要条数与累计 Token 输入输出汇总（不含正文） |
| `xuyu_log_tail` | 最近脱敏日志尾（参数 `lines` 1–200；已打码） |

全部工具 `annotations.readOnlyHint=true`。未知工具与任何写意图一律拒绝。
不返回人设、聊天正文、记忆内容、API Key。每次 `tools/call` 落审计日志（只记工具名）。

## 连接示例

```bash
curl -s http://127.0.0.1:17831/mcp \
  -H 'Authorization: Bearer <令牌>' \
  -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/list"}'
```

后续新增 AI 工具只往只读清单里加；写能力不在本口子范围。
