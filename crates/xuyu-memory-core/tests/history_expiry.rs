//! 过期类修复（2026-12-28）：历史层标记注入 + 临时状态有效期。
use xuyu_memory_core::Xuji;

fn filler(x: &Xuji, n: usize) {
    for i in 0..n {
        x.record("s", "user", &format!("今天天气不错 随便聊聊第{i}句"));
    }
}

#[test]
fn ended_trip_survives_long_chat_and_answers_current_status() {
    let x = Xuji::in_memory();
    x.record("s", "user", "这周出差呢 在临江市这边 酒店网差死了");
    x.record("s", "user", "出差总算结束了 回来了 回家真好");
    filler(&x, 5000);
    let inj = x.recall("s", "我现在还在出差吗", None).injection;
    assert!(inj.contains("出差已结束"), "{inj}");
    assert!(!inj.contains("出差中"), "旧状态不得作当前注入: {inj}");
    // 已结束是耐久当前事实，inspect 仍 active
    assert!(x
        .inspect("s")
        .entries
        .iter()
        .any(|e| e.content.contains("出差已结束") && e.state == "active"));
    // 被覆盖的进行中状态进历史层保留可查
    assert!(x
        .inspect("s")
        .entries
        .iter()
        .any(|e| e.content.contains("出差中") && e.state == "superseded"));
}

#[test]
fn ongoing_trip_has_ttl_then_demotes_to_history_not_deleted() {
    let x = Xuji::in_memory();
    x.record("s", "user", "这周出差呢 在临江市这边 酒店网差死了");
    // 有效期内是当前事实
    let inj = x.recall("s", "我现在还在出差吗", None).injection;
    assert!(inj.contains("出差中"), "{inj}");
    filler(&x, 2600);
    // 到期降历史层：当前问题不再注入，条目保留标 expired
    let inj = x.recall("s", "我现在还在出差吗", None).injection;
    assert!(!inj.contains("出差中"), "{inj}");
    assert!(x
        .inspect("s")
        .entries
        .iter()
        .any(|e| e.content.contains("出差中") && e.state == "expired"));
    // 过去式问题带 [已过期] 标记注入
    let inj = x.recall("s", "我以前出差去过哪里", None).injection;
    assert!(inj.contains("[已过期]") && inj.contains("出差"), "{inj}");
}

#[test]
fn past_query_injects_marked_old_value_current_query_does_not() {
    let x = Xuji::in_memory();
    x.record("s", "user", "我最喜欢的颜色是蓝色");
    x.record("s", "user", "我最喜欢的颜色是粉色");
    let cur = x.recall("s", "我最喜欢什么颜色", None).injection;
    assert!(cur.contains("粉色") && !cur.contains("蓝色"), "{cur}");
    let past = x.recall("s", "我以前喜欢的颜色是什么", None).injection;
    assert!(past.contains("[已过期]") && past.contains("蓝色"), "{past}");
    assert!(past.contains("粉色"), "当前值仍先保: {past}");
}

#[test]
fn unrelated_history_not_injected_on_past_query() {
    let x = Xuji::in_memory();
    x.record("s", "user", "我住在临江市滨江路10号");
    x.record("s", "user", "我搬家了 现在住在海州市中山路80号");
    let inj = x.recall("s", "我以前喜欢什么颜色", None).injection;
    assert!(!inj.contains("滨江路"), "无关旧值不进预算: {inj}");
}
