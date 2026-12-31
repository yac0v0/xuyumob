use xuyu_memory_core::memory::fact_conflict_key;
use xuyu_memory_core::Xuji;

#[test]
fn conflict_slots_isolated_by_owner() {
    let user = fact_conflict_key("喜好", "喜好：颜色是粉色", 8);
    let sister = fact_conflict_key("关系", "关系：妹妹·喜好：颜色是苹果色", 6);
    let sister2 = fact_conflict_key("关系", "关系：妹妹·喜好：颜色是香蕉色", 6);
    assert!(user.is_some() && sister.is_some());
    assert_ne!(user, sister, "different owner must not share slot");
    assert_eq!(sister, sister2, "same owner same predicate same slot");
}

#[test]
fn sister_preference_never_overwrites_user() {
    let x = Xuji::in_memory();
    x.record("s", "user", "我最喜欢的颜色是粉色");
    x.record("s", "user", "我妹妹最喜欢的颜色是蓝色");
    x.record("s", "user", "我妹妹最喜欢的颜色是绿色");
    let insp = x.inspect("s");
    let active: Vec<&str> = insp.entries.iter().filter(|e| e.state == "active").map(|e| e.content.as_str()).collect();
    assert!(active.iter().any(|c| c.contains("粉色")), "user kept: {active:?}");
    assert!(!active.iter().any(|c| c.contains("蓝色")), "sister old superseded: {active:?}");
}
