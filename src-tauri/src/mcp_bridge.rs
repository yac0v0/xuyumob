//! MCP 只读口子（2027-01-01 用户拍板：留 MCP 接口、核心红线）。
//!
//! 边界（写死，不可由调用方扩大）：
//! - 默认关闭，用户在设置页手动开启才监听；关闭即停、令牌作废。
//! - 只绑 127.0.0.1 回环，不对外网开放；每次开启生成新令牌，
//!   请求必须带 `Authorization: Bearer <令牌>`。
//! - 工具全部只读（annotations.readOnlyHint=true）：只查版本/计数/朋友名录/
//!   用量汇总/脱敏日志尾。没有写工具、没有人设/聊天正文/记忆内容/Key 出口。
//! - 本文件在壳层，只对现有库做 SELECT，不改引擎/记忆核/聊天核心任何代码。
//! - 每次 tools/call 落审计日志（只记工具名，不记参数正文）。
//!
//! 协议：MCP Streamable HTTP 的最小子集——POST /mcp 收 JSON-RPC 2.0，
//! 支持 initialize / ping / tools/list / tools/call，通知回 202。
//! 后续 AI 工具使用在此口子上加只读工具即可，写能力不在本口子范围。

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde::Serialize;
use serde_json::{json, Value};
use tauri::State;

use crate::state::{lock_recover, read_log_export, AppState};

pub const MCP_PORT: u16 = 17831;
const KEY_ENABLED: &str = "mcp.enabled";
const KEY_TOKEN: &str = "mcp.token";
const MAX_BODY: usize = 64 * 1024;

struct ServerHandle {
    shutdown: Arc<AtomicBool>,
    token: String,
}

static SERVER: OnceLock<Mutex<Option<ServerHandle>>> = OnceLock::new();

fn server_slot() -> &'static Mutex<Option<ServerHandle>> {
    SERVER.get_or_init(|| Mutex::new(None))
}

/// 工具执行上下文：只带只读查询所需句柄，不带引擎/聊天核心。
#[derive(Clone)]
struct McpCtx {
    db: Arc<Mutex<xuyu_engine::db::Database>>,
    log_dir: PathBuf,
    db_path: PathBuf,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpStatus {
    pub enabled: bool,
    pub running: bool,
    pub endpoint: String,
    /// 仅开启时回给设置页展示（用户自己复制给 AI 客户端）；关闭为 None。
    pub token: Option<String>,
}

fn endpoint() -> String {
    format!("http://127.0.0.1:{MCP_PORT}/mcp")
}

fn gen_token() -> String {
    let mut buf = [0u8; 24];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        if f.read_exact(&mut buf).is_ok() {
            return buf.iter().map(|b| format!("{b:02x}")).collect();
        }
    }
    // 兜底：时间+进程号混合（正常路径走 urandom）。
    let seed = format!("{}-{}", xuyu_engine::time::now_ms(), std::process::id());
    let mut h: u64 = 0xcbf29ce484222325;
    for b in seed.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}{h:016x}{h:016x}")
}

fn status_of(state: &AppState) -> McpStatus {
    let enabled = {
        let db = lock_recover(&state.db);
        xuyu_engine::db::ops::get_setting(db.conn(), KEY_ENABLED)
            .ok()
            .flatten()
            .as_deref()
            == Some("1")
    };
    let slot = lock_recover(server_slot());
    match slot.as_ref() {
        Some(h) if enabled => McpStatus {
            enabled,
            running: true,
            endpoint: endpoint(),
            token: Some(h.token.clone()),
        },
        _ => McpStatus {
            enabled,
            running: false,
            endpoint: endpoint(),
            token: None,
        },
    }
}

#[tauri::command]
pub fn mcp_status(state: State<'_, AppState>) -> Result<McpStatus, String> {
    Ok(status_of(&state))
}

#[tauri::command]
pub fn mcp_set_enabled(state: State<'_, AppState>, enabled: bool) -> Result<McpStatus, String> {
    if enabled {
        start_server(&state)?;
    } else {
        stop_server();
        let db = lock_recover(&state.db);
        let now = xuyu_engine::time::now_ms();
        xuyu_engine::db::ops::set_setting(db.conn(), KEY_ENABLED, "0", now)
            .map_err(|e| e.to_string())?;
        // 关闭即作废令牌，旧令牌不能再连。
        xuyu_engine::db::ops::set_setting(db.conn(), KEY_TOKEN, "", now)
            .map_err(|e| e.to_string())?;
        state.log_event("INFO", "mcp", "disabled", "");
    }
    Ok(status_of(&state))
}

/// 应用启动时若设置里开着，恢复监听（令牌沿用上次开启生成的那枚）。
pub fn autostart_if_enabled(state: &AppState) {
    let (enabled, token) = {
        let db = lock_recover(&state.db);
        let get = |k: &str| {
            xuyu_engine::db::ops::get_setting(db.conn(), k)
                .ok()
                .flatten()
                .unwrap_or_default()
        };
        (get(KEY_ENABLED) == "1", get(KEY_TOKEN))
    };
    if enabled && !token.is_empty() {
        if let Err(e) = spawn_listener(state, token) {
            state.log_event("WARN", "mcp", "autostart_failed", &e);
        }
    }
}

fn start_server(state: &AppState) -> Result<(), String> {
    if lock_recover(server_slot()).is_some() {
        return Ok(());
    }
    let token = gen_token();
    spawn_listener(state, token.clone())?;
    let db = lock_recover(&state.db);
    let now = xuyu_engine::time::now_ms();
    xuyu_engine::db::ops::set_setting(db.conn(), KEY_TOKEN, &token, now)
        .map_err(|e| e.to_string())?;
    xuyu_engine::db::ops::set_setting(db.conn(), KEY_ENABLED, "1", now)
        .map_err(|e| e.to_string())?;
    state.log_event("INFO", "mcp", "enabled", &format!("port={MCP_PORT}"));
    Ok(())
}

fn stop_server() {
    if let Some(h) = lock_recover(server_slot()).take() {
        h.shutdown.store(true, Ordering::SeqCst);
    }
}

fn spawn_listener(state: &AppState, token: String) -> Result<(), String> {
    let listener = TcpListener::bind(("127.0.0.1", MCP_PORT))
        .map_err(|e| format!("MCP 端口 {MCP_PORT} 监听失败: {e}"))?;
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("MCP 监听设置失败: {e}"))?;
    let shutdown = Arc::new(AtomicBool::new(false));
    let ctx = McpCtx {
        db: state.db.clone(),
        log_dir: state.log_dir.clone(),
        db_path: state.db_path.clone(),
    };
    {
        let mut slot = lock_recover(server_slot());
        *slot = Some(ServerHandle {
            shutdown: shutdown.clone(),
            token: token.clone(),
        });
    }
    let log_dir = state.log_dir.clone();
    std::thread::spawn(move || {
        while !shutdown.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((stream, _)) => {
                    let _ = handle_conn(stream, &ctx, &token, &log_dir);
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(80));
                }
                Err(_) => std::thread::sleep(Duration::from_millis(80)),
            }
        }
    });
    Ok(())
}

/// 常量时间-ish 比较，避免令牌逐字节计时泄露（本机回环仍按规矩来）。
fn token_ok(given: &str, expected: &str) -> bool {
    if given.len() != expected.len() || expected.is_empty() {
        return false;
    }
    given
        .bytes()
        .zip(expected.bytes())
        .fold(0u8, |acc, (a, b)| acc | (a ^ b))
        == 0
}

fn handle_conn(
    mut stream: TcpStream,
    ctx: &McpCtx,
    token: &str,
    log_dir: &PathBuf,
) -> std::io::Result<()> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut raw = Vec::with_capacity(4096);
    let mut buf = [0u8; 4096];
    // 读到 header 结束，再按 Content-Length 补齐 body（上限 MAX_BODY）。
    let header_end;
    loop {
        let n = stream.read(&mut buf)?;
        if n == 0 {
            return Ok(());
        }
        raw.extend_from_slice(&buf[..n]);
        if let Some(pos) = find_subslice(&raw, b"\r\n\r\n") {
            header_end = pos + 4;
            break;
        }
        if raw.len() > MAX_BODY {
            return respond(&mut stream, 413, &json!({"error": "too large"}).to_string());
        }
    }
    let head = String::from_utf8_lossy(&raw[..header_end]).to_string();
    let mut lines = head.lines();
    let request_line = lines.next().unwrap_or("");
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("");
    let mut content_length = 0usize;
    let mut auth = String::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            match k.trim().to_ascii_lowercase().as_str() {
                "content-length" => content_length = v.trim().parse().unwrap_or(0),
                "authorization" => auth = v.trim().to_string(),
                _ => {}
            }
        }
    }
    if method != "POST" || path != "/mcp" {
        return respond(&mut stream, 404, &json!({"error": "not found"}).to_string());
    }
    let given = auth.strip_prefix("Bearer ").unwrap_or("");
    if !token_ok(given, token) {
        let _ = crate::state::append_log(log_dir, "WARN", "[mcp] auth_rejected");
        return respond(
            &mut stream,
            401,
            &json!({"error": "unauthorized"}).to_string(),
        );
    }
    if content_length > MAX_BODY {
        return respond(&mut stream, 413, &json!({"error": "too large"}).to_string());
    }
    let mut body = raw[header_end..].to_vec();
    while body.len() < content_length {
        let n = stream.read(&mut buf)?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&buf[..n]);
    }
    body.truncate(content_length);
    let req: Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(_) => {
            return respond(
                &mut stream,
                400,
                &rpc_error(Value::Null, -32700, "parse error").to_string(),
            )
        }
    };
    match handle_rpc(ctx, &req, log_dir) {
        Some(resp) => respond(&mut stream, 200, &resp.to_string()),
        None => respond(&mut stream, 202, ""),
    }
}

fn find_subslice(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn respond(stream: &mut TcpStream, code: u16, body: &str) -> std::io::Result<()> {
    let reason = match code {
        200 => "OK",
        202 => "Accepted",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        413 => "Payload Too Large",
        _ => "OK",
    };
    let head = format!(
        "HTTP/1.1 {code} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(body.as_bytes())?;
    stream.flush()
}

fn rpc_result(id: Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

/// 只读工具清单：新增工具只能往这里加只读项，写能力不在本口子范围。
fn tools_list() -> Value {
    let ro = json!({"readOnlyHint": true, "destructiveHint": false, "openWorldHint": false});
    json!([
        {
            "name": "xuyu_app_info",
            "description": "絮语应用信息：版本、schema、平台与数据计数（只读，不含人设/聊天/Key）",
            "inputSchema": {"type": "object", "properties": {}},
            "annotations": ro
        },
        {
            "name": "xuyu_list_friends",
            "description": "朋友名录：id/名字/备注/分组/是否已绑定模型（只读，不含人设正文）",
            "inputSchema": {"type": "object", "properties": {}},
            "annotations": ro
        },
        {
            "name": "xuyu_usage_summary",
            "description": "用量汇总：消息/记忆/摘要条数与累计 Token 输入输出（只读汇总，不含正文）",
            "inputSchema": {"type": "object", "properties": {}},
            "annotations": ro
        },
        {
            "name": "xuyu_log_tail",
            "description": "最近脱敏日志尾（只读；已打码，不含人设/聊天/Key）",
            "inputSchema": {
                "type": "object",
                "properties": {"lines": {"type": "integer", "minimum": 1, "maximum": 200}}
            },
            "annotations": ro
        }
    ])
}

fn handle_rpc(ctx: &McpCtx, req: &Value, log_dir: &PathBuf) -> Option<Value> {
    let method = req.get("method").and_then(Value::as_str).unwrap_or("");
    let id = req.get("id").cloned().unwrap_or(Value::Null);
    // 通知（无 id）不回响应体。
    if req.get("id").is_none() {
        return None;
    }
    let resp = match method {
        "initialize" => rpc_result(
            id,
            json!({
                "protocolVersion": "2024-11-05",
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "xuyu-mcp-readonly", "version": env!("CARGO_PKG_VERSION")},
                "instructions": "絮语只读 MCP 口子：工具全部只读，不含人设/聊天正文/记忆内容/Key；核心不可经此口子修改。"
            }),
        ),
        "ping" => rpc_result(id, json!({})),
        "tools/list" => rpc_result(id, json!({"tools": tools_list()})),
        "tools/call" => {
            let name = req
                .pointer("/params/name")
                .and_then(Value::as_str)
                .unwrap_or("");
            let args = req
                .pointer("/params/arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let _ =
                crate::state::append_log(log_dir, "INFO", &format!("[mcp] tools/call name={name}"));
            match call_tool(ctx, name, &args) {
                Ok(data) => rpc_result(
                    id,
                    json!({
                        "content": [{"type": "text", "text": data.to_string()}],
                        "structuredContent": data,
                        "isError": false
                    }),
                ),
                Err(e) => rpc_result(
                    id,
                    json!({
                        "content": [{"type": "text", "text": e}],
                        "isError": true
                    }),
                ),
            }
        }
        _ => rpc_error(id, -32601, "method not found (read-only MCP port)"),
    };
    Some(resp)
}

fn count_table(conn: &rusqlite::Connection, table: &str, where_sql: &str) -> i64 {
    // table/where 均为本文件写死字面量，不接受调用方输入。
    let sql = format!("SELECT count(*) FROM {table} {where_sql}");
    conn.query_row(&sql, [], |r| r.get(0)).unwrap_or(0)
}

fn call_tool(ctx: &McpCtx, name: &str, args: &Value) -> Result<Value, String> {
    match name {
        "xuyu_app_info" => {
            let db = lock_recover(&ctx.db);
            let conn = db.conn();
            Ok(json!({
                "version": env!("CARGO_PKG_VERSION"),
                "versionCode": env!("XUYU_VERSION_CODE").parse::<u32>().unwrap_or(0),
                "schemaVersion": db.schema_version().unwrap_or(-1),
                "platform": std::env::consts::OS,
                "dbBytes": std::fs::metadata(&ctx.db_path).map(|m| m.len()).unwrap_or(0),
                "friends": count_table(conn, "friends", "WHERE deleted_at IS NULL"),
                "messages": count_table(conn, "messages", ""),
                "readOnly": true
            }))
        }
        "xuyu_list_friends" => {
            let db = lock_recover(&ctx.db);
            let conn = db.conn();
            let mut stmt = conn
                .prepare(
                    "SELECT id, name, remark, group_name, model_binding \
                     FROM friends WHERE deleted_at IS NULL ORDER BY created_at, id LIMIT 500",
                )
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([], |r| {
                    Ok(json!({
                        "id": r.get::<_, String>(0)?,
                        "name": r.get::<_, String>(1)?,
                        "remark": r.get::<_, Option<String>>(2)?,
                        "group": r.get::<_, Option<String>>(3)?,
                        "modelBound": r.get::<_, Option<String>>(4)?.map(|s| !s.trim().is_empty()).unwrap_or(false)
                    }))
                })
                .map_err(|e| e.to_string())?;
            let mut friends = Vec::new();
            for row in rows {
                friends.push(row.map_err(|e| e.to_string())?);
            }
            Ok(json!({"friends": friends, "count": friends.len()}))
        }
        "xuyu_usage_summary" => {
            let db = lock_recover(&ctx.db);
            let conn = db.conn();
            let (input, output, total): (i64, i64, i64) = conn
                .query_row(
                    "SELECT COALESCE(SUM(usage_input),0), COALESCE(SUM(usage_output),0), \
                     COALESCE(SUM(usage_total),0) FROM messages",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .unwrap_or((0, 0, 0));
            Ok(json!({
                "messages": count_table(conn, "messages", ""),
                "memories": count_table(conn, "memories", "WHERE deleted_at IS NULL"),
                "summaries": count_table(conn, "summaries", "WHERE deleted_at IS NULL"),
                "usageInputTotal": input,
                "usageOutputTotal": output,
                "usageTotal": total
            }))
        }
        "xuyu_log_tail" => {
            let lines = args
                .get("lines")
                .and_then(Value::as_u64)
                .unwrap_or(50)
                .clamp(1, 200) as usize;
            let text = read_log_export(&ctx.log_dir);
            let tail: Vec<&str> = text.lines().rev().take(lines).collect();
            let tail: Vec<&str> = tail.into_iter().rev().collect();
            Ok(json!({"lines": tail.len(), "log": tail.join("\n")}))
        }
        // 写工具/未知工具一律拒绝：本口子只读，核心红线。
        _ => Err(format!(
            "unknown or non-read-only tool: {name} (this MCP port is read-only)"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_ctx() -> (tempfile::TempDir, McpCtx) {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("xuyu.db");
        let mut db = xuyu_engine::db::Database::open(&db_path).unwrap();
        db.migrate(&dir.path().join("snapshots")).unwrap();
        db.conn()
            .execute(
                "INSERT INTO friends (id, name, remark, group_name, persona, created_at, updated_at) \
                 VALUES ('f1', '甲', NULL, NULL, 'SECRET-PERSONA', 1, 1)",
                [],
            )
            .unwrap();
        let log_dir = dir.path().join("logs");
        std::fs::create_dir_all(&log_dir).unwrap();
        (
            dir,
            McpCtx {
                db: Arc::new(Mutex::new(db)),
                log_dir,
                db_path,
            },
        )
    }

    #[test]
    fn tools_are_readonly_and_persona_never_leaks() {
        let (_dir, ctx) = test_ctx();
        let list = tools_list();
        for t in list.as_array().unwrap() {
            assert_eq!(t["annotations"]["readOnlyHint"], json!(true));
        }
        let friends = call_tool(&ctx, "xuyu_list_friends", &json!({})).unwrap();
        assert_eq!(friends["count"], json!(1));
        assert!(!friends.to_string().contains("SECRET-PERSONA"));
        // 写工具拒绝
        assert!(call_tool(&ctx, "xuyu_send_message", &json!({})).is_err());
        assert!(call_tool(&ctx, "xuyu_delete_friend", &json!({})).is_err());
    }

    #[test]
    fn rpc_initialize_list_call_and_token_gate() {
        let (dir, ctx) = test_ctx();
        let log_dir = dir.path().join("logs");
        let init = handle_rpc(
            &ctx,
            &json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}),
            &log_dir,
        )
        .unwrap();
        assert_eq!(
            init["result"]["serverInfo"]["name"],
            json!("xuyu-mcp-readonly")
        );
        let call = handle_rpc(
            &ctx,
            &json!({"jsonrpc":"2.0","id":2,"method":"tools/call",
                    "params":{"name":"xuyu_app_info","arguments":{}}}),
            &log_dir,
        )
        .unwrap();
        assert_eq!(call["result"]["isError"], json!(false));
        // 通知无响应
        assert!(handle_rpc(
            &ctx,
            &json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            &log_dir
        )
        .is_none());
        assert!(token_ok("abc123", "abc123"));
        assert!(!token_ok("abc124", "abc123"));
        assert!(!token_ok("", "abc123"));
        assert!(!token_ok("abc123", ""));
    }
}
