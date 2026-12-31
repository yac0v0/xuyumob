//! 未解决清单层实测（真 record/recall，非 mock）：
//! 修前缺口——(1) 多子问题部分命中被整句报 no_match，已命中
//! 子问题也说没找到；(2) 约定/计划/待办无清单层：约定埋在
//! 常驻锚点里与事实无区别，计划/还没类被「不确定不确认为
//! 事实」整段丢弃后彻底消失。

use xuyu_memory_core::{RecallReport, Xuji};

fn seeded() -> Xuji {
    let x = Xuji::in_memory();
    for t in [
        "我叫林小满，我生日是3月14日",
        "我最喜欢的颜色是粉色",
        "我们约定周六去西湖划船",
        "我计划下个月去大理旅行",
        "我还没买回家的票",
        "提醒我明天交房租",
    ] {
        x.record("lin", "user", t);
    }
    x
}

#[test]
fn partial_match_reports_hit_and_unanswered_clause() {
    let x = seeded();
    let r = x.recall("lin", "我生日是哪天，我的血型是什么", None);
    assert_eq!(r.match_status, "partial", "inj={}", r.injection);
    assert!(r.matched_lines >= 1);
    assert!(r.injection.contains("3月14日"), "已命中子问题答案须在注入");
    let notice = r.notice.as_deref().unwrap();
    assert!(
        notice.contains("部分命中") && notice.contains("血型"),
        "{notice}"
    );
    assert!(r.injection.starts_with(notice));
    assert!(r
        .unresolved
        .iter()
        .any(|i| i.kind == "unanswered_query" && i.text.contains("血型")));
    // 全命中仍 matched、全未命中仍 no_match，口径不回退。
    assert_eq!(
        x.recall("lin", "我生日是哪天，我最喜欢什么颜色", None)
            .match_status,
        "matched"
    );
    assert_eq!(
        x.recall("lin", "我的血型是什么，我的宠物叫什么名字", None)
            .match_status,
        "no_match"
    );
}

#[test]
fn open_loops_surface_as_unresolved_layer_on_no_match() {
    let x = seeded();
    let r = x.recall("lin", "我的血型是什么", None);
    assert_eq!(r.match_status, "no_match");
    let kinds: Vec<&str> = r.unresolved.iter().map(|i| i.kind.as_str()).collect();
    assert!(
        kinds.contains(&"commitment"),
        "{kinds:?} {:?}",
        r.unresolved
    );
    assert!(
        kinds.contains(&"plan"),
        "计划不得整层消失: {:?}",
        r.unresolved
    );
    assert!(
        kinds.contains(&"pending"),
        "还没买票须进清单: {:?}",
        r.unresolved
    );
    assert!(kinds.contains(&"reminder"), "{:?}", r.unresolved);
    assert!(kinds.contains(&"unanswered_query"));
    // 清单以 [未解决] 行注入，紧随未找到声明，不与背景同文重复。
    assert!(r.lines.iter().any(|l| l.kind == "unresolved"));
    assert_eq!(
        r.injection.matches("周六去西湖划船").count(),
        1,
        "{}",
        r.injection
    );
    assert!(r.est_tokens <= r.budget);
}

#[test]
fn matched_recall_lists_unresolved_in_field_without_duplicate_injection() {
    let x = seeded();
    let r = x.recall("lin", "我生日是哪天", None);
    assert_eq!(r.match_status, "matched");
    assert!(r.unresolved.iter().any(|i| i.kind == "commitment"));
    assert!(!r.injection.contains("[未解决]"), "{}", r.injection);
}

#[test]
fn completed_or_cancelled_items_leave_the_list() {
    let x = seeded();
    x.record("lin", "user", "回家的票已经买好了");
    x.record("lin", "user", "大理旅行计划取消了");
    let r = x.recall("lin", "我的血型是什么", None);
    assert!(
        !r.unresolved.iter().any(|i| i.text.contains("回家的票")),
        "{:?}",
        r.unresolved
    );
    assert!(
        !r.unresolved.iter().any(|i| i.text.contains("大理")),
        "{:?}",
        r.unresolved
    );
    // 未闭环的约定仍在。
    assert!(r.unresolved.iter().any(|i| i.text.contains("西湖划船")));
}

#[test]
fn third_party_and_hypothetical_plans_not_user_unresolved() {
    let x = Xuji::in_memory();
    x.record("s", "user", "我妹妹计划下个月去大理旅行");
    x.record("s", "user", "如果我计划去大理就好了");
    x.record("s", "user", "我生日是3月14日");
    let r = x.recall("s", "我的血型是什么", None);
    assert!(
        !r.unresolved.iter().any(|i| i.text.contains("大理")),
        "{:?}",
        r.unresolved
    );
}

#[test]
fn unresolved_respects_budget_and_subject_isolation() {
    let x = seeded();
    for i in 0..80 {
        x.remember("lin", &format!("设定：条目{i}号内容填充填充填充"), "core");
    }
    let r = x.recall("lin", "我的血型是什么", Some(200));
    assert!(r.est_tokens <= 200, "est={}", r.est_tokens);
    assert!(
        r.lines.iter().any(|l| l.kind == "unresolved"),
        "{}",
        r.injection
    );
    // 另一主体清单为空，不串话。
    let other = x.recall("other", "我的血型是什么", None);
    assert!(other
        .unresolved
        .iter()
        .all(|i| i.kind == "unanswered_query"));
}

#[test]
fn cache_mode_reports_unresolved_without_touching_prefix() {
    let x = seeded();
    let (a, ha) = x.recall_with_mode("lin", "我生日是哪天", None, xuyu_memory_core::RecallMode::Cache);
    let (b, hb) = x.recall_with_mode("lin", "我的血型是什么", None, xuyu_memory_core::RecallMode::Cache);
    assert_eq!(ha, hb);
    assert_eq!(a.injection, b.injection);
    assert!(a.unresolved.iter().any(|i| i.kind == "commitment"));
}

#[test]
fn old_json_without_unresolved_still_deserializes() {
    let old = r#"{"subject":"lin","injection":"生日：3月14日","lines":[],"est_tokens":8,"budget":600,"summaries":[],"match_status":"matched","matched_lines":1,"notice":null}"#;
    let r: RecallReport = serde_json::from_str(old).unwrap();
    assert!(r.unresolved.is_empty());
}
