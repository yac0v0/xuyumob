//! 絮记接入冒烟（2026-12-27）：口语抽取/隔离/SQLite落库/导出导入互通/旧JSON兼容。
use std::sync::{Arc, Mutex};
use xuyu_engine::db::memory_store::SqliteMemoryStore;
use xuyu_engine::db::Database;
use xuyu_engine::engine::memory::{Entry, InMemoryStore, Memory, MemoryStore, SessionMemory};

fn main() {
    let mut db = Database::open_in_memory().unwrap();
    db.migrate(std::path::Path::new("/tmp")).unwrap();
    for id in ["friend-a", "friend-b"] {
        db.conn()
            .execute(
                "INSERT INTO friends (id, name, created_at, updated_at) VALUES (?1, ?1, 1, 1)",
                [id],
            )
            .unwrap();
    }
    let store = Arc::new(SqliteMemoryStore::new(Arc::new(Mutex::new(db))));
    let mem = Memory::with_store(store.clone());
    for t in [
        "对了我生曰是1月3日别忘了啊",
        "我搬家了，现在住在江城市解放路12号",
        "我自己是吃不了香菜，千万别给我放",
        "我朋友对芒果过敏",
    ] {
        mem.record_for("friend-a", "user", t);
    }
    mem.record_for("friend-b", "user", "我的生日是6月6日");
    let ctx = mem.context_with_budgets_for("friend-a", "我的生日和住址，还有忌口", 600, 200);
    let inj_a = format!("{:?} {:?}", ctx.core_anchors, ctx.relevant_memories);
    let ctxb = mem.context_with_budgets_for("friend-b", "我的生日", 600, 200);
    let inj_b = format!("{:?} {:?}", ctxb.core_anchors, ctxb.relevant_memories);
    for e in &store.load_session("friend-a").mem { println!("条目 cat={} c={} title={}", e.cat, e.c, e.title); }
    println!("A条目 {} raw {}", store.load_session("friend-a").mem.len(), store.load_session("friend-a").raw.len());
    println!("--- A注入 ---\n{inj_a}\n--- B注入 ---\n{inj_b}");
    assert!(inj_a.contains("1月3日"), "生曰错别字应抽出生日");
    assert!(inj_a.contains("江城市解放路12号"), "江城完整地址");
    assert!(store.load_session("friend-a").mem.iter().any(|e| e.c.contains("香菜")), "反讽忌口条目");
    assert!(!inj_a.contains("6月6日"), "隔离：A不见B生日");
    assert!(!inj_b.contains("1月3日"), "隔离：B不见A生日");

    // 互通：移动 SQLite 存储层导出会话包 → 独立存储（桌面侧同核）导入 → 注入逐字一致
    let sess = store.load_session("friend-a");
    let pack = serde_json::to_string(&(&sess.mem, &sess.sum, &sess.raw)).unwrap();
    println!("导出包 {} 字节，条目 {}", pack.len(), sess.mem.len());
    let (mem_e, sum_e, raw_e): (Vec<Entry>, Vec<Entry>, Vec<_>) =
        serde_json::from_str(&pack).unwrap();
    let mut sess2 = SessionMemory::default();
    sess2.mem = mem_e;
    sess2.sum = sum_e;
    sess2.raw = raw_e;
    xuyu_engine::engine::memory::rebuild_index(&mut sess2, "friend-a");
    let store2 = InMemoryStore::new();
    store2.save_session("friend-a", &sess2);
    let mem2 = Memory::with_store(store2);
    let ctx2 = mem2.context_with_budgets_for("friend-a", "我的生日和住址，还有忌口", 600, 200);
    let inj2 = format!("{:?} {:?}", ctx2.core_anchors, ctx2.relevant_memories);
    // 内容集合一致；锚点顺序可不同（SQLite 按 created_at/id 加载 vs 插入序）
    let mut a: Vec<&str> = inj_a.split(", ").collect();
    let mut b: Vec<&str> = inj2.split(", ").collect();
    a.sort();
    b.sort();
    assert_eq!(a, b, "互通注入内容一致");
    println!("互通：注入内容一致 OK（顺序可不同）");

    // 旧JSON兼容：无缓存字段的旧 Entry JSON 可反序列化
    let old = r#"{"c":"用户生日是1月3日","cat":"birthday","from":0,"to":0,"src_ids":[],"seq":0,"ts":1,"w":1.0,"k":1,"tau":0,"layer":"core","lr":1,"imp":10,"lu":1,"state":"","method":"","tokens":null,"title":""}"#;
    let e: Entry = serde_json::from_str(old).unwrap();
    assert_eq!(e.c, "用户生日是1月3日");
    println!("旧JSON兼容 OK");
    println!("SMOKE PASS");
}
