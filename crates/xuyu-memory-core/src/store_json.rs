//! 桌面 JSON 存储适配（移植第 1 批 stage，A 分步：先共用 engine，SQLite 放后）。
//!
//! 桌面保留现有 JSON 文件树，只把记忆算法换成 xuyu-core（B 标题卡/
//! 标题优先注入/supersede/AI 自述分级随 core 一并到位），存储经
//! memory::MemoryStore 接口接入，与手机 SqliteMemoryStore 对称。
//!
//! 落盘布局（与桌面现行数据目录一致，见手机 desktop.rs 头注释的只读核查）：
//!   <data_dir>/memory/<friend_id>/persona.json        {"persona": "..."}
//!   <data_dir>/memory/<friend_id>/text/raw.json       RawMessage[]
//!   <data_dir>/memory/<friend_id>/text/compressed.json {"sum": Entry[], "mem": Entry[]}
//! 读取兼容旧名 core.json / session.json 与裸数组/{entries} 包装（按内容识别，
//! 同手机 collect_entries 口径）；写入只写现行布局，不再写 session.json
//! （审计 P0-2：桌面不读 session.json，写它等于记忆丢失）。
//!
//! B 字段兼容：Entry.title/method/tokens 为增量字段（serde default 双向兼容），
//! state="superseded" 复用桌面已有 state 字段。旧桌面读新文件时未知字段
//! 按 serde 默认忽略——合并前须在桌面仓核 Entry 无 deny_unknown_fields
//! （审计 §8 未知项，见 DESIGN §4 验收清单第 1 条）。
//!
//! 安全口径与手机一致：friend_id 进路径前校验（拒分隔符/..）；
//! 已有文件解析失败 → load_session_checked 返回 false，调用方不得回写
//! （防一次读失败清库）；写入 tmp+rename 原子替换，崩溃不留半截 JSON。

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use crate::memory::{rebuild_index, Entry, MemoryStore, RawMessage, SessionMemory};

/// 桌面 JSON 文件树记忆存储。
/// 两种根口径：new(data_dir) = 数据根（下挂 memory/<id>，stage/测试）；
/// with_memory_root(root, encoder) = 桌面现行口径，root 已是 memory 根目录
/// （paths::memory_dir()），目录名由桌面 safe_id 单射编码（P0-1），
/// 编码函数由壳层注入，本 crate 不复制一份编码表防漂移。
pub struct JsonFileMemoryStore {
    memory_root: PathBuf,
    encode_id: fn(&str) -> String,
    /// new() 口径：编码目录不存在时回退读旧版原样目录（迁移兼容）。
    /// 桌面 with_memory_root 口径目录名本就是 safe_id 编码，不回退。
    legacy_fallback: bool,
}

/// 默认目录名编码（单射）：`[a-z0-9_-]` 原样，其余字符（含大写、
/// 中文、空格、点、`~` 本身）编为 `~u<hex>`。原样 id 当目录名在
/// 大小写不敏感文件系统（Windows/macOS 默认）上 `lin`/`Lin` 撞目录
/// 串主体，尾随空格/点在 Windows 被剥同样撞；编码后目录名全小写
/// ASCII 且不以空格/点结尾，跨文件系统两两不同。纯 `[a-z0-9_-]`
/// 的 id 编码不变，旧数据目录直接沿用。
fn encode_subject_dir(id: &str) -> String {
    // Windows 保留设备名（大小写不敏感，带扩展名也保留）：首字符编码破之
    let stem = id.split('.').next().unwrap_or(id).to_ascii_lowercase();
    let reserved = matches!(
        stem.as_str(),
        "con" | "prn" | "aux" | "nul"
            | "com1" | "com2" | "com3" | "com4" | "com5" | "com6" | "com7" | "com8" | "com9"
            | "lpt1" | "lpt2" | "lpt3" | "lpt4" | "lpt5" | "lpt6" | "lpt7" | "lpt8" | "lpt9"
    );
    let mut out = String::with_capacity(id.len());
    for (i, c) in id.chars().enumerate() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_' {
            if reserved && i == 0 {
                out.push_str(&format!("~u{:x}", c as u32));
            } else {
                out.push(c);
            }
        } else {
            out.push_str(&format!("~u{:x}", c as u32));
        }
    }
    out
}

impl JsonFileMemoryStore {
    pub fn new(data_dir: impl Into<PathBuf>) -> Self {
        Self {
            memory_root: data_dir.into().join("memory"),
            encode_id: encode_subject_dir,
            legacy_fallback: true,
        }
    }

    /// 桌面接线构造：memory_root = paths::memory_dir()，encode_id = paths::safe_id。
    pub fn with_memory_root(
        memory_root: impl Into<PathBuf>,
        encode_id: fn(&str) -> String,
    ) -> Self {
        Self {
            memory_root: memory_root.into(),
            encode_id,
            legacy_fallback: false,
        }
    }

    fn friend_dir(&self, friend_id: &str) -> Option<PathBuf> {
        if !valid_id(friend_id) {
            return None;
        }
        let encoded = (self.encode_id)(friend_id);
        // 编码产物必须是单段目录名（防注入编码器带分隔符逃逸）；
        // 长度封顶防超文件系统单段上限（255 字节）时写一半失败。
        if encoded.is_empty()
            || encoded.len() > 200
            || encoded == "."
            || encoded == ".."
            || encoded.chars().any(|c| matches!(c, '/' | '\\' | ':') || c.is_control())
        {
            return None;
        }
        Some(self.memory_root.join(encoded))
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id != "."
        && id != ".."
        && !id.chars().any(|c| c.is_control() || matches!(c, '/' | '\\' | ':'))
}

fn looks_like_entry(v: &Value) -> bool {
    v.get("c").is_some()
        && (v.get("imp").is_some()
            || v.get("tau").is_some()
            || v.get("cat").is_some()
            || v.get("w").is_some())
}

/// 从一个记忆 JSON 值收集 sum/mem 两桶。裸数组按 method 分桶
/// （摘要条目 method=local/llm，记忆条目为空）；对象按 sum/mem/entries/core/session 键。
fn collect_buckets(value: &Value, sum: &mut Vec<Entry>, mem: &mut Vec<Entry>) {
    match value {
        Value::Array(items) => {
            for item in items {
                if looks_like_entry(item) {
                    if let Ok(e) = serde_json::from_value::<Entry>(item.clone()) {
                        if e.method.is_empty() {
                            mem.push(e);
                        } else {
                            sum.push(e);
                        }
                    }
                }
            }
        }
        Value::Object(map) => {
            for (key, bucket) in [("sum", &mut *sum), ("mem", &mut *mem)] {
                if let Some(Value::Array(items)) = map.get(key) {
                    for item in items {
                        if let Ok(e) = serde_json::from_value::<Entry>(item.clone()) {
                            bucket.push(e);
                        }
                    }
                }
            }
            for key in ["entries", "core", "session"] {
                if let Some(v) = map.get(key) {
                    collect_buckets(v, sum, mem);
                }
            }
        }
        _ => {}
    }
}

/// 递归收集目录下全部 .json（相对路径, 内容）。目录不存在 = 空（新朋友）。
fn read_json_tree(dir: &Path) -> Result<Vec<(String, Value)>, ()> {
    let mut out = Vec::new();
    fn walk(base: &Path, dir: &Path, out: &mut Vec<(String, Value)>) -> Result<(), ()> {
        let entries = match fs::read_dir(dir) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(_) => return Err(()),
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(base, &path, out)?;
            } else if path.extension().is_some_and(|x| x == "json")
                && path.file_name().is_some_and(|n| n != "index.json")
            {
                // index.json 是桌面旧版派生索引（core 加载时重建、不落盘）；
                // 排除它：损坏的旧索引不得让 checked=false 冻结全部记忆。
                let text = fs::read_to_string(&path).map_err(|_| ())?;
                // 空文件按无数据处理（桌面旧版可能留 0 字节占位），非空解析失败 = 损坏
                if text.trim().is_empty() {
                    continue;
                }
                let value: Value = serde_json::from_str(&text).map_err(|_| ())?;
                let rel = path
                    .strip_prefix(base)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push((rel, value));
            }
        }
        Ok(())
    }
    walk(dir, dir, &mut out)?;
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

fn load_inner(dir: &Path) -> Result<SessionMemory, ()> {
    let files = read_json_tree(dir)?;
    let mut sess = SessionMemory::default();
    // 现行布局优先：text/compressed.json + text/raw.json + persona.json；
    // 旧名文件仅在现行布局缺失时作兜底，避免双份数据重复收集。
    let has_current = files.iter().any(|(n, _)| n == "text/compressed.json");
    for (name, value) in &files {
        if name.contains("persona") {
            if let Some(p) = value.get("persona").and_then(|x| x.as_str()) {
                sess.persona = p.to_string();
            }
            if let Some(d) = value.get("deleted") {
                if let Ok(v) = serde_json::from_value::<Vec<String>>(d.clone()) {
                    sess.deleted = v;
                }
            }
            if let Some(p) = value.as_str() {
                sess.persona = p.to_string();
            }
            continue;
        }
        if name.ends_with("raw.json") || (name == "session.json" && !has_current) {
            let raw_val = if name == "session.json" {
                value.get("raw").cloned()
            } else {
                Some(value.clone())
            };
            if let Some(rv) = raw_val {
                if let Ok(raw) = serde_json::from_value::<Vec<RawMessage>>(rv) {
                    sess.raw = raw;
                }
            }
            if name == "session.json" {
                if let Some(p) = value.get("persona").and_then(|x| x.as_str()) {
                    if sess.persona.is_empty() {
                        sess.persona = p.to_string();
                    }
                }
                collect_buckets(value, &mut sess.sum, &mut sess.mem);
            }
            continue;
        }
        if has_current && name != "text/compressed.json" {
            continue; // 旧名 core.json 等与现行布局并存时不重复收集
        }
        collect_buckets(value, &mut sess.sum, &mut sess.mem);
    }
    Ok(sess)
}

fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, text)?;
    // Windows 上 rename 无法覆盖已存在文件（桌面旧 write_json 同口径）：
    // 先移除目标再 rename；调用方在 Memory RwLock 内串行，无并发窗口。
    if path.exists() {
        fs::remove_file(path)?;
    }
    fs::rename(&tmp, path)
}

impl MemoryStore for JsonFileMemoryStore {
    fn load_session(&self, friend_id: &str) -> SessionMemory {
        self.load_session_checked(friend_id).0
    }

    fn load_session_checked(&self, friend_id: &str) -> (SessionMemory, bool) {
        let Some(dir) = self.friend_dir(friend_id) else {
            return (SessionMemory::default(), false);
        };
        // 迁移兼容：编码目录尚不存在、旧版原样目录存在时读旧目录；
        // 下次保存写编码目录即完成迁移（旧目录留作陈旧副本，不再读）。
        // 编码目录已存在（含损坏）时绝不回退，防陈旧副本复活。
        let dir = if self.legacy_fallback
            && !dir.exists()
            && dir.file_name().is_some_and(|n| n != friend_id)
        {
            let legacy = self.memory_root.join(friend_id);
            if legacy.is_dir() {
                legacy
            } else {
                dir
            }
        } else {
            dir
        };
        match load_inner(&dir) {
            Ok(mut sess) => {
                rebuild_index(&mut sess, friend_id);
                (sess, true)
            }
            Err(()) => (SessionMemory::default(), false),
        }
    }

    fn save_session(&self, friend_id: &str, sess: &SessionMemory) {
        let Some(dir) = self.friend_dir(friend_id) else {
            eprintln!("[diag] save_session: 非法 friend_id，已拒绝落盘");
            return;
        };
        let compressed = json!({ "sum": sess.sum, "mem": sess.mem });
        let writes = [
            (dir.join("persona.json"), json!({ "persona": sess.persona, "deleted": sess.deleted }).to_string()),
            (
                dir.join("text").join("raw.json"),
                serde_json::to_string(&sess.raw).unwrap_or_else(|_| "[]".into()),
            ),
            (
                dir.join("text").join("compressed.json"),
                compressed.to_string(),
            ),
        ];
        for (path, text) in writes {
            if let Err(e) = write_atomic(&path, &text) {
                eprintln!("[diag] save_session {} 失败: {e}", path.display());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use crate::memory::{extract_assistant_facts, Memory, TAU_CORE};

    fn entry(cat: &str, c: &str, tau: u8) -> Entry {
        let mut e = Entry::new_memory(cat, c, 9, 0);
        e.tau = tau;
        e
    }

    #[test]
    fn roundtrip_preserves_title_superseded_and_buckets() {
        let tmp = tempfile::tempdir().unwrap();
        let store = JsonFileMemoryStore::new(tmp.path());
        let mut sess = SessionMemory {
            persona: "你是小语".into(),
            ..Default::default()
        };
        sess.mem.push(entry("生日", "生日：三月五日", TAU_CORE));
        let mut old = entry("喜好", "喜好：红色", 1);
        old.state = "superseded".into();
        sess.mem.push(old);
        sess.mem.push(entry("喜好", "喜好：蓝色", 1));
        sess.sum.push(Entry::new_summary("聊了周末", 1, 9, vec![1, 2], 1, 0));
        sess.raw.push(RawMessage {
            id: 1,
            r: "user".into(),
            c: "你好".into(),
            ts: 1,
            uses: 0,
            lr: 0,
        });
        store.save_session("friend1", &sess);

        // 落盘布局 = 桌面现行布局，且不写 session.json（P0-2）
        let dir = tmp.path().join("memory/friend1");
        assert!(dir.join("text/compressed.json").exists());
        assert!(dir.join("text/raw.json").exists());
        assert!(dir.join("persona.json").exists());
        assert!(!dir.join("session.json").exists());

        let (loaded, ok) = store.load_session_checked("friend1");
        assert!(ok);
        assert_eq!(loaded.persona, "你是小语");
        assert_eq!(loaded.mem.len(), 3);
        assert_eq!(loaded.sum.len(), 1);
        assert_eq!(loaded.raw.len(), 1);
        let sup = loaded.mem.iter().find(|e| e.c.contains("红色")).unwrap();
        assert!(sup.is_superseded());
        assert!(!loaded.mem[0].title.is_empty(), "标题卡须落盘往返");
    }

    #[test]
    fn legacy_core_session_layout_loads() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("memory/old1");
        fs::create_dir_all(&dir).unwrap();
        // 旧桌面形状：无 title/method/tokens 字段
        fs::write(
            dir.join("session.json"),
            r#"{"persona":"旧人设","raw":[{"id":1,"r":"user","c":"嗨","ts":1}],
                "sum":[],"mem":[{"c":"生日：三月五日","cat":"生日","tau":0,"imp":10,"w":1.0}]}"#,
        )
        .unwrap();
        let store = JsonFileMemoryStore::new(tmp.path());
        let (loaded, ok) = store.load_session_checked("old1");
        assert!(ok);
        assert_eq!(loaded.persona, "旧人设");
        assert_eq!(loaded.mem.len(), 1);
        // 旧数据无标题卡 → 懒生成
        assert!(loaded.mem[0].title_card().contains("三月五日"));
    }

    #[test]
    fn corrupt_file_checked_false_and_bad_id_rejected() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("memory/bad1/text");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("compressed.json"), "{不是JSON").unwrap();
        let store = JsonFileMemoryStore::new(tmp.path());
        let (_, ok) = store.load_session_checked("bad1");
        assert!(!ok, "损坏文件必须报 false，防回写清库");
        let (_, ok) = store.load_session_checked("../evil");
        assert!(!ok);
        store.save_session("../evil", &SessionMemory::default());
        assert!(!tmp.path().join("evil").exists());
    }

    #[test]
    fn b_memory_end_to_end_on_json_store() {
        // 桌面方向 B 全链：AI 自述分级抽取 → 落 JSON → 重载 → 标题优先注入，
        // superseded 旧值不注入。纯本地规则零 Token（真实 LLM 召回另测）。
        let tmp = tempfile::tempdir().unwrap();
        let store = Arc::new(JsonFileMemoryStore::new(tmp.path()));
        let memory = Memory::with_store(store.clone());
        memory.set_persona("f1", "你是小语，住在海边小镇。");
        let facts = extract_assistant_facts("说说我自己吧，我的生日是三月五日，我最喜欢蓝色。", "你是小语，住在海边小镇。");
        assert!(!facts.is_empty(), "AI 自述应抽出事实: {facts:?}");
        // 走真实写入路径：record → add_text 内分级抽取+supersede+标题卡
        memory.record_for("f1", "assistant", "说说我自己吧，我的生日是三月五日，我最喜欢蓝色。");
        memory.record_for("f1", "user", "我生日是3月7日");
        memory.record_for("f1", "user", "我生日是4月1日");
        memory.flush_for("f1");

        // 新实例重载（模拟桌面重启）
        let memory2 = Memory::with_store(store);
        let ctx = memory2.context_with_budgets_for("f1", "你的生日是什么", 600, 200);
        let joined = format!(
            "{} {}",
            ctx.core_anchors.join(" "),
            ctx.relevant_memories.join(" ")
        );
        assert!(joined.contains("三月五日"), "注入应含自述生日: {joined}");
        // 冲突 supersede：用户旧生日保留可查但不注入，新值注入；
        // AI 自述生日（三月五日）与用户生日主体隔离，不被用户冲突误杀。
        let ctx2 = memory2.context_with_budgets_for("f1", "还记得我生日是什么时候吗", 600, 200);
        let joined2 = format!(
            "{} {}",
            ctx2.core_anchors.join(" "),
            ctx2.relevant_memories.join(" ")
        );
        assert!(joined2.contains("4月1日"), "注入应含新值: {joined2}");
        assert!(!joined2.contains("3月7日"), "superseded 旧值不得注入: {joined2}");
        assert!(joined2.contains("三月五日"), "AI 自述生日主体隔离应保留: {joined2}");
        let stored = memory2.memories("f1");
        assert!(
            stored.iter().any(|e| e.is_superseded() && e.c.contains("3月7日")),
            "旧值应以 superseded 保留可查: {:?}",
            stored.iter().map(|e| (&e.c, &e.state)).collect::<Vec<_>>()
        );
    }

    #[test]
    fn memory_root_with_encoded_id_matches_desktop_layout() {
        // 桌面接线口径：root=memory 根，目录名=safe_id 编码产物；
        // 旧 index.json 损坏也不得冻结加载。
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("memory");
        let store = JsonFileMemoryStore::with_memory_root(&root, |id| {
            id.replace('A', "~u41")
        });
        let mut sess = SessionMemory::default();
        sess.mem.push(entry("生日", "生日：三月五日", TAU_CORE));
        store.save_session("charA1", &sess);
        assert!(root.join("char~u411/text/compressed.json").exists());
        fs::write(root.join("char~u411/index.json"), "{损坏的旧索引").unwrap();
        let (loaded, ok) = store.load_session_checked("charA1");
        assert!(ok, "旧 index.json 损坏不得冻结记忆");
        assert_eq!(loaded.mem.len(), 1);
        // 二次保存覆盖已有文件（Windows rename 口径的本机等价验证）。
        sess.mem.push(entry("喜好", "喜好：蓝色", 1));
        store.save_session("charA1", &sess);
        let (loaded, ok) = store.load_session_checked("charA1");
        assert!(ok);
        assert_eq!(loaded.mem.len(), 2);
    }

    #[test]
    fn subject_dir_encoding_injective_and_legacy_migrates() {
        // 编码单射：易混 id 两两不同、大小写折叠后仍不同、不以空格/点结尾
        let ids = ["lin", "Lin", "LIN", "lin ", "lin.", "小林", "con", "con.txt", "~u4c", "L"];
        let enc: Vec<String> = ids.iter().map(|id| encode_subject_dir(id)).collect();
        let uniq: std::collections::HashSet<&String> = enc.iter().collect();
        assert_eq!(uniq.len(), ids.len(), "{enc:?}");
        let folded: std::collections::HashSet<String> =
            enc.iter().map(|e| e.to_lowercase()).collect();
        assert_eq!(folded.len(), ids.len(), "{enc:?}");
        assert!(enc.iter().all(|e| !e.ends_with([' ', '.'])), "{enc:?}");
        assert_eq!(encode_subject_dir("friend1"), "friend1", "纯小写 id 目录不变");

        // 旧版原样目录（大写 id）回退读 + 保存迁移到编码目录
        let tmp = tempfile::tempdir().unwrap();
        let legacy = tmp.path().join("memory/Lin/text");
        fs::create_dir_all(&legacy).unwrap();
        fs::write(
            legacy.join("compressed.json"),
            r#"{"sum":[],"mem":[{"c":"标记：Q00Z7919","cat":"手动","tau":0,"imp":9,"w":1.0}]}"#,
        )
        .unwrap();
        let store = JsonFileMemoryStore::new(tmp.path());
        let (loaded, ok) = store.load_session_checked("Lin");
        assert!(ok && loaded.mem.len() == 1, "旧目录应回退读到");
        store.save_session("Lin", &loaded);
        assert!(
            tmp.path().join("memory/~u4cin/text/compressed.json").exists(),
            "保存应迁移到编码目录"
        );
        let (loaded2, ok2) = store.load_session_checked("Lin");
        assert!(ok2 && loaded2.mem.len() == 1);
        // lin 与 Lin 是两个主体：lin 读不到 Lin 的标记
        let (other, ok3) = store.load_session_checked("lin");
        assert!(ok3 && other.mem.is_empty());
    }
}
