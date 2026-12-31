//! 诚实边界实测（真 record/recall，非 mock）：无答案查询不得
//! 与有答案查询返回逐字相同的注入，常驻背景不冒充命中。
//! 修前探针：有答案/无答案/寒暄三类查询注入完全相同
//! （10 行 102 token），宿主无从区分。

use xuyu_memory_core::{RecallReport, Xuji, NO_MATCH_NOTICE};

fn seeded() -> Xuji {
    let x = Xuji::in_memory();
    for t in [
        "我叫林小满，我生日是3月14日",
        "我住在杭州中山路88号",
        "我最喜欢的颜色是粉色",
        "我是做产品经理的",
        "我不喜欢吃香菜",
        "我们约定周六去西湖划船",
        "我妈妈叫王芳",
    ] {
        x.record("lin", "user", t);
    }
    x
}

#[test]
fn answerable_queries_matched_without_notice() {
    let x = seeded();
    for q in [
        "我生日是哪天",
        "还记得我生日吗",
        "我住在哪里",
        "我老家在哪",
        "我最喜欢什么颜色",
        "我叫什么名字",
        "我是做什么工作的",
        "我平时爱吃什么",
        "我们约定什么时候去西湖",
        "我妈妈叫什么",
    ] {
        let r = x.recall("lin", q, None);
        assert_eq!(r.match_status, "matched", "q={q} inj={}", r.injection);
        assert!(r.matched_lines >= 1, "q={q}");
        assert!(r.notice.is_none(), "q={q}");
        assert!(!r.injection.contains("未找到"), "q={q}");
    }
}

#[test]
fn no_answer_queries_say_not_found() {
    let x = seeded();
    for q in [
        "我的血型是什么",
        "我的宠物叫什么名字",
        "我妈妈是做什么工作的", // 近失：用户的工作不是妈妈的
        "我大学学的是什么专业",
        "我喜欢什么水果", // 近失：只有颜色喜好/不喜欢香菜
        "我的护照号码是多少",
        "我银行卡密码是多少",
        "你最喜欢什么颜色", // 近失：用户的喜好不是 AI 的
        "我妈妈喜欢什么",   // 近失：只知道妈妈名字
    ] {
        let r = x.recall("lin", q, None);
        assert_eq!(r.match_status, "no_match", "q={q} inj={}", r.injection);
        assert_eq!(r.matched_lines, 0, "q={q}");
        assert_eq!(r.notice.as_deref(), Some(NO_MATCH_NOTICE), "q={q}");
        assert!(
            r.injection.starts_with(NO_MATCH_NOTICE),
            "声明须在注入首行模型才看得见 q={q}"
        );
        assert_eq!(r.lines[0].kind, "notice", "q={q}");
        assert!(r.est_tokens <= r.budget, "q={q} est={}", r.est_tokens);
        // 背景仍在（人格连续性），但已被声明标注为非答案。
        assert!(r.injection.contains("林小满"), "q={q}");
    }
}

#[test]
fn greeting_and_general_questions_not_applicable() {
    let x = seeded();
    for q in ["你好", "今天天气怎么样", "中国的首都是哪里"] {
        let r = x.recall("lin", q, None);
        assert_eq!(r.match_status, "not_applicable", "q={q}");
        assert!(r.notice.is_none(), "q={q}");
        assert!(!r.injection.contains("未找到"), "q={q}");
    }
    // 指代含糊：无法判定，不冒充命中也不冒充没找到。
    let r = x.recall("lin", "还记得吗", None);
    assert_eq!(r.match_status, "unknown");
    assert!(r.notice.is_none());
}

#[test]
fn empty_subject_no_answer_is_explicit_not_empty() {
    let x = Xuji::in_memory();
    let r = x.recall("nobody", "我生日是哪天", None);
    assert_eq!(r.match_status, "no_match");
    assert_eq!(r.injection, NO_MATCH_NOTICE);
    // 空主体寒暄仍是空注入，不硬塞声明。
    let r = x.recall("nobody", "你好", None);
    assert_eq!(r.match_status, "not_applicable");
    assert!(r.injection.is_empty());
}

#[test]
fn notice_respects_budget_with_many_entries() {
    let x = Xuji::in_memory();
    for i in 0..80 {
        x.remember("s", &format!("设定：条目{i}号内容填充填充填充"), "core");
    }
    let r = x.recall("s", "我的血型是什么", Some(200));
    assert_eq!(r.match_status, "no_match");
    assert!(
        r.est_tokens <= 200,
        "est={} budget={}",
        r.est_tokens,
        r.budget
    );
    assert!(r.injection.starts_with(NO_MATCH_NOTICE));
}

#[test]
fn cache_mode_makes_no_query_claim() {
    let x = seeded();
    let (r, _) = x.recall_with_mode("lin", "我的血型是什么", None, xuyu_memory_core::RecallMode::Cache);
    assert_eq!(r.match_status, "not_applicable");
    assert_eq!(r.matched_lines, 0);
    assert!(r.notice.is_none());
}

#[test]
fn old_json_without_new_fields_still_deserializes() {
    let old = r#"{"subject":"lin","injection":"生日：3月14日","lines":[],"est_tokens":8,"budget":600,"summaries":[]}"#;
    let r: RecallReport = serde_json::from_str(old).unwrap();
    assert_eq!(r.match_status, "unknown");
    assert_eq!(r.matched_lines, 0);
    assert!(r.notice.is_none());
}
