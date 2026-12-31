//! DeepSeek 官方导出 zip 原生导入（export_format_version=3）。
//!
//! 分工：前端 `src/lib/deepseek-import.ts` 本地解析 zip（user.json 绝不解压）、
//! 预览勾选会话与目标角色、媒体压缩/封面；本命令只收结构化行，单事务落
//! 朋友 + 会话 + 消息，任一步失败整体回滚，不留半成品。
//!
//! 语义：
//! - 目标三式：合并到新建朋友 / 合并到已有朋友 / 每会话一位新朋友（前端组装 groups）。
//! - 多会话合并同一角色：行按 created_at 合并排序后插入（前端已排，Rust 再稳排兜底）。
//! - 去重：同时间 + 同角色 + 同内容哈希。键 = sha256(createdAt|role|contentHash)，
//!   落 meta.importKey；与存量行比对时同时认存量 importKey 与存量正文现算哈希
//!   （文本行与前端 contentHash 同口径），重复导入同一包不重复落库。
//! - 记忆隔离不爆炸：落库后按 friend_id 显式 record_for（不读全局 current 指针，
//!   多朋友互不沾染），每位朋友只喂最近 200 条已插入文本、分批 25 条，
//!   不灌全文；去重跳过的行不重复喂。
//! - usage：accumulated_token_usage 映射 usage_total，usage_source 落 NULL
//!   （非本应用 API 消耗，不进用量汇总、不冒充接口 usage）。
//! - 日志只记计数，不记标题/正文/文件名。

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use tauri::State;
use xuyu_engine::backup::sha256_hex;
use xuyu_engine::db::chat_ops::{ensure_conversation, insert_chat_message, NewChatMessage};
use xuyu_engine::db::ops::{find_friend_by_name, get_friend_full, insert_friend_full, FriendFull};
use xuyu_engine::db::social_ops::conversation_touch;
use xuyu_engine::time::{new_id, now_ms};

use crate::state::AppState;

const MAX_GROUPS: usize = 500;
const MAX_ROWS: usize = 100_000;
const MAX_TEXT_CHARS: usize = 1_000_000;
const MAX_MEDIA_CHARS: usize = 24 * 1024 * 1024;
const MAX_TOTAL_CHARS: usize = 96 * 1024 * 1024;
const MAX_META_CHARS: usize = 1_000_000;
/// 记忆抽取限量：每位朋友最近 N 条文本（与前端 DEEPSEEK_LIMITS 同口径）。
const MEMORY_ROWS_PER_FRIEND: usize = 200;
const MEMORY_BATCH: usize = 25;
/// 单条喂记忆的正文截断（抽取不需要整篇长文，防单条爆炸）。
const MEMORY_TEXT_CHARS: usize = 4_000;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeepSeekRowInput {
    pub role: String,
    pub content: String,
    pub content_type: String,
    pub meta: Option<String>,
    pub usage_total: Option<i64>,
    pub created_at: i64,
    pub content_hash: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeepSeekGroupInput {
    pub existing_friend_id: Option<String>,
    pub new_friend_name: Option<String>,
    pub rows: Vec<DeepSeekRowInput>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeepSeekImportInput {
    pub groups: Vec<DeepSeekGroupInput>,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct DeepSeekImportResult {
    pub friend_ids: Vec<String>,
    pub created_friends: usize,
    pub inserted_rows: usize,
    pub deduped_rows: usize,
    pub memory_fed_rows: usize,
}

struct ImportOutcome {
    result: DeepSeekImportResult,
    /// (friend_id, [(role, text)]) 待喂记忆（已限量、已去重、按时间正序）
    memory_feed: Vec<(String, Vec<(String, String)>)>,
}

fn validate(input: &DeepSeekImportInput, now: i64) -> Result<(), String> {
    if input.groups.is_empty() || input.groups.len() > MAX_GROUPS {
        return Err("导入分组数异常".into());
    }
    let mut total_rows = 0usize;
    let mut total_chars = 0usize;
    for group in &input.groups {
        let has_existing = group
            .existing_friend_id
            .as_deref()
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false);
        let has_new = group
            .new_friend_name
            .as_deref()
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false);
        if has_existing == has_new {
            return Err("导入目标必须且只能是已有朋友或新建朋友之一".into());
        }
        if let Some(name) = &group.new_friend_name {
            if name.chars().count() > 40 {
                return Err("朋友名最多 40 字".into());
            }
        }
        total_rows += group.rows.len();
        if total_rows > MAX_ROWS {
            return Err(format!("导入消息过多（上限 {MAX_ROWS} 条）"));
        }
        for row in &group.rows {
            if row.role != "user" && row.role != "assistant" {
                return Err("导入消息角色不合法".into());
            }
            match row.content_type.as_str() {
                "text" => {
                    if row.content.chars().count() > MAX_TEXT_CHARS
                        && !row.content.starts_with("data:")
                    {
                        return Err("导入文本消息过长".into());
                    }
                    if row.content.starts_with("data:") && row.content.len() > MAX_MEDIA_CHARS {
                        return Err("导入媒体过大".into());
                    }
                }
                "image" | "voice" => {
                    if !row.content.starts_with("data:") || row.content.len() > MAX_MEDIA_CHARS {
                        return Err("导入媒体消息不合法或过大".into());
                    }
                }
                _ => return Err("导入消息类型不合法".into()),
            }
            if row.meta.as_deref().map(|m| m.len()).unwrap_or(0) > MAX_META_CHARS {
                return Err("导入消息 meta 过大".into());
            }
            if let Some(meta) = &row.meta {
                let v: serde_json::Value =
                    serde_json::from_str(meta).map_err(|_| "导入消息 meta 不是有效 JSON")?;
                if !v.is_object() {
                    return Err("导入消息 meta 必须是对象".into());
                }
            }
            if row.content_hash.len() < 16
                || row.content_hash.len() > 128
                || !row.content_hash.chars().all(|c| c.is_ascii_hexdigit())
            {
                return Err("导入消息内容哈希不合法".into());
            }
            // 2000-01-01 .. 明日：防坏时间戳把排序/分页打穿
            if row.created_at < 946_684_800_000 || row.created_at > now + 86_400_000 {
                return Err("导入消息时间不合法".into());
            }
            if let Some(u) = row.usage_total {
                if !(0..=100_000_000).contains(&u) {
                    return Err("导入消息 usage 不合法".into());
                }
            }
            total_chars += row.content.len();
            if total_chars > MAX_TOTAL_CHARS {
                return Err("导入内容总大小超限".into());
            }
        }
    }
    Ok(())
}

fn dedupe_key(created_at: i64, role: &str, content_hash: &str) -> String {
    sha256_hex(format!("{created_at}|{role}|{content_hash}").as_bytes())
}

/// 重名加后缀：（2）（3）…，基名截断保证总长 ≤40 字。
fn allocate_name(
    conn: &rusqlite::Connection,
    base: &str,
    allocated: &mut HashSet<String>,
) -> Result<String, String> {
    let base = base.trim();
    let base = if base.is_empty() {
        "DeepSeek 导入"
    } else {
        base
    };
    for n in 1..=10_000usize {
        let suffix = if n == 1 {
            String::new()
        } else {
            format!("（{n}）")
        };
        let keep = 40usize.saturating_sub(suffix.chars().count());
        let name: String = base.chars().take(keep).collect::<String>() + &suffix;
        if allocated.contains(&name) {
            continue;
        }
        if find_friend_by_name(conn, &name, None)
            .map_err(|e| e.to_string())?
            .is_none()
        {
            allocated.insert(name.clone());
            return Ok(name);
        }
    }
    Err("同名朋友过多，无法分配名字".into())
}

fn new_friend_full(id: String, name: String, now: i64) -> FriendFull {
    FriendFull {
        id,
        name,
        remark: None,
        avatar_path: None,
        cover_path: None,
        signature: Some("从 DeepSeek 导入的对话".into()),
        gender: None,
        age: None,
        birthday: None,
        region: None,
        tags: serde_json::json!(["DeepSeek导入"]).to_string(),
        group_name: None,
        persona: serde_json::json!({
            "mode": "structured",
            "fields": {"personality": "", "background": "", "speaking": "", "relation": "", "bottomLine": ""},
            "text": "", "greeting": "", "examples": "", "systemPromptOverride": "",
            "sampling": null, "promptPacks": []
        })
        .to_string(),
        schedule: serde_json::json!({
            "start": "08:00", "end": "22:00", "enabled": true,
            "restReply": "normal", "patSuffix": ""
        })
        .to_string(),
        model_binding: None,
        is_pinned: false,
        is_muted: false,
        sort_order: 0,
        created_at: now,
        updated_at: now,
    }
}

/// 存量去重键：时间窗内该朋友全部未删行，认 meta.importKey 与正文现算哈希两路。
fn existing_keys(
    conn: &rusqlite::Connection,
    friend_id: &str,
    min_at: i64,
    max_at: i64,
) -> Result<HashSet<String>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT created_at, role, content, meta FROM messages
             WHERE friend_id = ?1 AND deleted_at IS NULL
               AND created_at BETWEEN ?2 AND ?3",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(rusqlite::params![friend_id, min_at, max_at], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    let mut keys = HashSet::new();
    for row in rows {
        let (at, role, content, meta) = row.map_err(|e| e.to_string())?;
        if let Some(meta) = &meta {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(meta) {
                if let Some(k) = v.get("importKey").and_then(|x| x.as_str()) {
                    keys.insert(k.to_string());
                }
            }
        }
        // 文本行现算：与前端 contentHash=sha256(正文) 同口径，导入前手聊的同条也去重
        if !content.starts_with("data:") {
            keys.insert(dedupe_key(at, &role, &sha256_hex(content.as_bytes())));
        }
    }
    Ok(keys)
}

fn import_inner(
    db: &mut xuyu_engine::db::Database,
    input: &DeepSeekImportInput,
    now: i64,
) -> Result<ImportOutcome, String> {
    validate(input, now)?;
    let mut outcome = ImportOutcome {
        result: DeepSeekImportResult::default(),
        memory_feed: Vec::new(),
    };
    // 事务内闭包借用 outcome：先把结果攒进局部，提交后组装
    let mut friend_ids: Vec<String> = Vec::new();
    let mut created = 0usize;
    let mut inserted = 0usize;
    let mut deduped = 0usize;
    let mut memory_feed: Vec<(String, Vec<(String, String)>)> = Vec::new();
    let mut allocated_names: HashSet<String> = HashSet::new();

    db.with_transaction(|tx| {
        for group in &input.groups {
            let friend_id = if let Some(existing) = group
                .existing_friend_id
                .as_deref()
                .filter(|s| !s.trim().is_empty())
            {
                if get_friend_full(tx, existing)?.is_none() {
                    return Err(xuyu_engine::error::EngineError::InvalidInput(
                        "目标朋友不存在或已删除，导入未生效".into(),
                    ));
                }
                existing.to_string()
            } else {
                let name = allocate_name(
                    tx,
                    group.new_friend_name.as_deref().unwrap_or("DeepSeek 导入"),
                    &mut allocated_names,
                )
                .map_err(xuyu_engine::error::EngineError::InvalidInput)?;
                let id = new_id();
                insert_friend_full(tx, &new_friend_full(id.clone(), name, now))?;
                created += 1;
                id
            };
            let conversation_id = ensure_conversation(tx, &friend_id)?;

            // 合并排序兜底：按时间稳排（同毫秒保持前端组内顺序）
            let mut rows: Vec<&DeepSeekRowInput> = group.rows.iter().collect();
            rows.sort_by_key(|r| r.created_at);

            let mut seen: HashSet<String> = if rows.is_empty() {
                HashSet::new()
            } else {
                let min_at = rows.first().unwrap().created_at;
                let max_at = rows.last().unwrap().created_at;
                existing_keys(tx, &friend_id, min_at, max_at)
                    .map_err(xuyu_engine::error::EngineError::InvalidInput)?
            };

            let mut inserted_text: Vec<(String, String)> = Vec::new();
            let mut last_inserted: Option<&DeepSeekRowInput> = None;
            for row in rows {
                let key = dedupe_key(row.created_at, &row.role, &row.content_hash);
                if !seen.insert(key.clone()) {
                    deduped += 1;
                    continue;
                }
                let mut meta_obj: serde_json::Map<String, serde_json::Value> = row
                    .meta
                    .as_deref()
                    .and_then(|m| serde_json::from_str(m).ok())
                    .unwrap_or_default();
                meta_obj.insert("importKey".into(), serde_json::Value::String(key));
                let meta = serde_json::Value::Object(meta_obj).to_string();
                let id = new_id();
                insert_chat_message(
                    tx,
                    &NewChatMessage {
                        id: &id,
                        friend_id: &friend_id,
                        conversation_id: &conversation_id,
                        role: &row.role,
                        content: &row.content,
                        content_type: &row.content_type,
                        status: "done",
                        reply_group_id: None,
                        usage_input: None,
                        usage_output: None,
                        usage_total: row.usage_total,
                        // 非本应用 API 消耗：source 落 NULL，不进用量汇总
                        usage_source: None,
                        model: None,
                        meta: Some(&meta),
                        created_at: row.created_at,
                    },
                )?;
                inserted += 1;
                last_inserted = Some(row);
                if row.content_type == "text"
                    && !row.content.starts_with("data:")
                    && !row.content.trim().is_empty()
                {
                    inserted_text.push((row.role.clone(), row.content.clone()));
                }
            }

            // 会话摘要只在导入末条不旧于现有摘要时更新，导入旧记录不回退预览
            if let Some(last) = last_inserted {
                let existing_last: Option<i64> = tx
                    .query_row(
                        "SELECT last_message_at FROM conversations
                         WHERE friend_id = ?1 AND deleted_at IS NULL",
                        rusqlite::params![friend_id],
                        |r| r.get(0),
                    )
                    .unwrap_or(None);
                if existing_last.map(|t| last.created_at >= t).unwrap_or(true) {
                    conversation_touch(
                        tx,
                        &friend_id,
                        &last.role,
                        &last.content,
                        "done",
                        last.created_at,
                        false,
                    )?;
                }
            }

            // 记忆限量：只取最近 N 条已插入文本（正序喂，抽取口径同日常聊天）
            let feed: Vec<(String, String)> = inserted_text
                .into_iter()
                .rev()
                .take(MEMORY_ROWS_PER_FRIEND)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            if !feed.is_empty() {
                memory_feed.push((friend_id.clone(), feed));
            }
            friend_ids.push(friend_id);
        }
        Ok(())
    })
    .map_err(|e| e.to_string())?;

    outcome.result.friend_ids = friend_ids;
    outcome.result.created_friends = created;
    outcome.result.inserted_rows = inserted;
    outcome.result.deduped_rows = deduped;
    outcome.memory_feed = memory_feed;
    Ok(outcome)
}

/// 落库后喂记忆：显式 friend_id 隔离、分批、单条截断；失败不回滚已导入消息
/// （record_for 无 Result，内部落库失败由存储层吞错，与日常聊天同口径）。
fn feed_memory(
    memory: &xuyu_engine::engine::memory::Memory,
    feed: &[(String, Vec<(String, String)>)],
) -> usize {
    let mut fed = 0usize;
    for (friend_id, rows) in feed {
        for batch in rows.chunks(MEMORY_BATCH) {
            for (role, text) in batch {
                let clipped: String = text.chars().take(MEMORY_TEXT_CHARS).collect();
                memory.record_for(friend_id, role, &clipped);
                fed += 1;
            }
        }
    }
    fed
}

#[tauri::command]
pub fn deepseek_import(
    state: State<'_, AppState>,
    input: DeepSeekImportInput,
) -> Result<DeepSeekImportResult, String> {
    let now = now_ms();
    let group_count = input.groups.len();
    let row_count: usize = input.groups.iter().map(|g| g.rows.len()).sum();
    let mut outcome = {
        let mut db = crate::state::lock_recover(&state.db);
        import_inner(&mut db, &input, now)?
    };
    outcome.result.memory_fed_rows = feed_memory(&state.engine.memory, &outcome.memory_feed);
    state.log_event(
        "INFO",
        "import",
        "deepseek_imported",
        &format!(
            "groups={} rows={} createdFriends={} inserted={} deduped={} memoryFed={}",
            group_count,
            row_count,
            outcome.result.created_friends,
            outcome.result.inserted_rows,
            outcome.result.deduped_rows,
            outcome.result.memory_fed_rows,
        ),
    );
    Ok(outcome.result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use xuyu_engine::db::chat_ops::list_chat_messages;

    fn test_db() -> (tempfile::TempDir, xuyu_engine::db::Database) {
        let dir = tempfile::tempdir().unwrap();
        let mut db = xuyu_engine::db::Database::open_in_memory().unwrap();
        db.migrate(dir.path()).unwrap();
        (dir, db)
    }

    fn row(role: &str, content: &str, at: i64) -> DeepSeekRowInput {
        DeepSeekRowInput {
            role: role.into(),
            content: content.into(),
            content_type: "text".into(),
            meta: Some(r#"{"importSource":"deepseek"}"#.into()),
            usage_total: None,
            created_at: at,
            content_hash: sha256_hex(content.as_bytes()),
        }
    }

    const T0: i64 = 1_767_225_600_000; // 2026-01-01

    #[test]
    fn merge_two_sessions_into_new_friend_sorted_and_deduped() {
        let (_dir, mut db) = test_db();
        // 两会话合并同一新朋友：交错时间 + 一条跨会话重复（同时间同角色同内容）
        let input = DeepSeekImportInput {
            groups: vec![DeepSeekGroupInput {
                existing_friend_id: None,
                new_friend_name: Some("合并朋友".into()),
                rows: vec![
                    row("user", "会话二的问题", T0 + 3000),
                    row("user", "会话一的问题", T0 + 1000),
                    row("assistant", "会话一的回答", T0 + 2000),
                    row("user", "会话一的问题", T0 + 1000), // 重复
                    row("assistant", "会话二的回答", T0 + 4000),
                ],
            }],
        };
        let out = import_inner(&mut db, &input, T0 + 10_000).unwrap();
        assert_eq!(out.result.created_friends, 1);
        assert_eq!(out.result.inserted_rows, 4);
        assert_eq!(out.result.deduped_rows, 1);
        let fid = &out.result.friend_ids[0];
        let msgs = list_chat_messages(db.conn(), fid, 10, None, None).unwrap();
        let contents: Vec<&str> = msgs.iter().rev().map(|m| m.content.as_str()).collect();
        assert_eq!(
            contents,
            vec![
                "会话一的问题",
                "会话一的回答",
                "会话二的问题",
                "会话二的回答"
            ],
            "合并后按时间正序"
        );
        // 记忆喂入计划：4 条文本全喂（未超限）
        assert_eq!(out.memory_feed.len(), 1);
        assert_eq!(out.memory_feed[0].1.len(), 4);

        // 重复导入同一包到同一朋友：全部去重、零新增
        let again = DeepSeekImportInput {
            groups: vec![DeepSeekGroupInput {
                existing_friend_id: Some(fid.clone()),
                new_friend_name: None,
                rows: input.groups[0].rows.clone(),
            }],
        };
        let out2 = import_inner(&mut db, &again, T0 + 20_000).unwrap();
        assert_eq!(out2.result.inserted_rows, 0);
        assert_eq!(out2.result.deduped_rows, 5);
        assert!(out2.memory_feed.is_empty(), "去重行不重复喂记忆");
    }

    #[test]
    fn per_session_new_friends_name_suffix_and_media_row() {
        let (_dir, mut db) = test_db();
        let mut img = row("user", "data:image/jpeg;base64,AAAA", T0 + 1000);
        img.content_type = "image".into();
        img.content_hash = sha256_hex(b"original-image-bytes");
        let input = DeepSeekImportInput {
            groups: vec![
                DeepSeekGroupInput {
                    existing_friend_id: None,
                    new_friend_name: Some("同名会话".into()),
                    rows: vec![row("user", "甲", T0), img],
                },
                DeepSeekGroupInput {
                    existing_friend_id: None,
                    new_friend_name: Some("同名会话".into()),
                    rows: vec![row("assistant", "乙", T0 + 2000)],
                },
            ],
        };
        let out = import_inner(&mut db, &input, T0 + 10_000).unwrap();
        assert_eq!(out.result.created_friends, 2);
        let names: Vec<String> = out
            .result
            .friend_ids
            .iter()
            .map(|id| get_friend_full(db.conn(), id).unwrap().unwrap().name)
            .collect();
        assert_eq!(
            names,
            vec!["同名会话".to_string(), "同名会话（2）".to_string()]
        );
        let msgs =
            list_chat_messages(db.conn(), &out.result.friend_ids[0], 10, None, None).unwrap();
        assert!(
            msgs.iter().any(|m| m.content_type == "image"),
            "图片行 content_type=image"
        );
        // 记忆隔离：两朋友各喂各的，图片行不喂
        assert_eq!(out.memory_feed.len(), 2);
        assert_eq!(out.memory_feed[0].1.len(), 1);
        assert_eq!(out.memory_feed[1].1.len(), 1);
        assert_ne!(out.memory_feed[0].0, out.memory_feed[1].0);
    }

    #[test]
    fn memory_feed_capped_at_recent_200() {
        let (_dir, mut db) = test_db();
        let rows: Vec<DeepSeekRowInput> = (0..350)
            .map(|i| {
                row(
                    if i % 2 == 0 { "user" } else { "assistant" },
                    &format!("第{i}条"),
                    T0 + i,
                )
            })
            .collect();
        let input = DeepSeekImportInput {
            groups: vec![DeepSeekGroupInput {
                existing_friend_id: None,
                new_friend_name: Some("长会话".into()),
                rows,
            }],
        };
        let out = import_inner(&mut db, &input, T0 + 10_000).unwrap();
        assert_eq!(out.result.inserted_rows, 350);
        let feed = &out.memory_feed[0].1;
        assert_eq!(feed.len(), MEMORY_ROWS_PER_FRIEND, "记忆限量 200");
        assert_eq!(feed.first().unwrap().1, "第150条", "只喂最近 200 条");
        assert_eq!(feed.last().unwrap().1, "第349条");
    }

    #[test]
    fn feed_memory_isolated_per_friend() {
        use xuyu_engine::engine::memory::{InMemoryStore, Memory};
        let mem = Memory::with_store(InMemoryStore::new());
        let feed = vec![
            (
                "friend-a".to_string(),
                vec![("user".to_string(), "我的生日是1月3日".to_string())],
            ),
            (
                "friend-b".to_string(),
                vec![("user".to_string(), "我的生日是6月6日".to_string())],
            ),
        ];
        assert_eq!(feed_memory(&mem, &feed), 2);
        let ctx_a = mem.context_with_budgets_for("friend-a", "我的生日", 600, 200);
        let a = format!("{:?} {:?}", ctx_a.core_anchors, ctx_a.relevant_memories);
        assert!(a.contains("1月3日"), "A 应抽到自己生日");
        assert!(!a.contains("6月6日"), "隔离：A 不见 B 生日");
    }

    #[test]
    fn invalid_target_rolls_back_everything() {
        let (_dir, mut db) = test_db();
        let input = DeepSeekImportInput {
            groups: vec![
                DeepSeekGroupInput {
                    existing_friend_id: None,
                    new_friend_name: Some("不该留下".into()),
                    rows: vec![row("user", "甲", T0)],
                },
                DeepSeekGroupInput {
                    existing_friend_id: Some("no-such-friend".into()),
                    new_friend_name: None,
                    rows: vec![row("user", "乙", T0)],
                },
            ],
        };
        assert!(import_inner(&mut db, &input, T0 + 10_000).is_err());
        let friends: i64 = db
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM friends WHERE name = '不该留下'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(friends, 0, "事务回滚不留半成品朋友");
    }
}
