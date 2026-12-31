//! headroom 五项落絮记的真实引擎实测：真 record/recall/inspect，
//! 不 mock。CCR 回取、cache/token 双模式、SmartCrusher 冲突保留、
//! 失败挖规则、计量 holdout。
use xuyu_memory_core::{
    metering_report, mine_failure_rules, FailureCase, MeterSample, RecallMode, Xuji,
};

fn seeded() -> Xuji {
    let x = Xuji::in_memory();
    x.record("alice", "user", "我叫小明，今年29岁，住在江城市解放路12号");
    x.record("alice", "user", "我最喜欢的颜色是红色");
    x.record("alice", "user", "我对花生过敏，千万别放花生");
    x.record("alice", "user", "其实我现在最喜欢的颜色是蓝色，红色看腻了");
    x.record("bob", "user", "我最喜欢的颜色是绿色");
    x
}

#[test]
fn ccr_retrieve_original_and_isolation() {
    let x = seeded();
    let report = x.inspect("alice");
    assert!(!report.entries.is_empty(), "真抽取应有条目");
    let e = &report.entries[0];
    let orig = x
        .retrieve_original("alice", &e.id)
        .expect("本主体可回取原文");
    assert_eq!(orig.content, e.content);
    assert!(orig.raw_available, "来源原文应可回取");
    assert!(orig.sources.iter().any(|s| !s.text.is_empty()));
    // 跨主体回取查不到：CCR 不开隔离洞
    assert!(x.retrieve_original("bob", &e.id).is_none());
    assert!(x.retrieve_original("alice", "deadbeefdeadbeef").is_none());
}

#[test]
fn cache_mode_prefix_stable_across_queries() {
    let x = seeded();
    x.remember("alice", "核心约定：回答要简短", "core");
    let (r1, h1) = x.recall_with_mode("alice", "我喜欢什么颜色", None, RecallMode::Cache);
    let (r2, h2) = x.recall_with_mode("alice", "今天天气怎么样", None, RecallMode::Cache);
    assert_eq!(r1.injection, r2.injection, "cache 模式任意 query 字节一致");
    assert_eq!(h1, h2);
    assert!(r1.summaries.is_empty(), "cache 模式不注易变摘要段");
    // token 模式走既有召回，含 query 相关内容
    let (rt, _) = x.recall_with_mode("alice", "我喜欢什么颜色", None, RecallMode::Token);
    assert!(!rt.injection.is_empty());
    assert!(rt.est_tokens <= rt.budget);
}

#[test]
fn smartcrusher_keeps_current_and_history() {
    let x = seeded();
    let entries = x.inspect("alice").entries;
    let report = x.crush_subject("alice", 50);
    assert_eq!(report.decisions.len(), entries.len());
    // 当前值必保、历史层（若有）带标记保、被折叠可回取原文
    for d in &report.decisions {
        if d.reason == "current" || d.reason == "history" || d.reason == "anomaly" {
            assert!(d.kept, "{} 应保留", d.reason);
        }
        if !d.kept {
            assert!(
                x.retrieve_original("alice", &d.entry_id).is_some(),
                "折叠不丢证据：原文可回取"
            );
        }
    }
    // 上限裁剪
    let capped = x.crush_subject("alice", 1);
    assert_eq!(capped.kept, 1);
    // 同槽多普通值折叠：当前保、旧普通值折叠、异常（否定）保
    let y = Xuji::in_memory();
    y.remember("u", "饮品：茶", "active");
    y.remember("u", "饮品：水", "active");
    y.remember("u", "饮品：不喝咖啡", "active");
    y.remember("u", "饮品：果汁", "active");
    let r = y.crush_subject("u", 50);
    assert!(r.folded >= 1, "同槽低方差旧值应折叠: {:?}", r.decisions);
    assert!(r
        .decisions
        .iter()
        .any(|d| d.kept && d.content.contains("果汁")));
    assert!(r
        .decisions
        .iter()
        .any(|d| d.kept && d.reason == "anomaly"));
}

#[test]
fn failure_mining_candidates_pending_review() {
    let cases = vec![
        FailureCase {
            question: "以前喜欢什么颜色".into(),
            expected: "红色".into(),
            got: "蓝色".into(),
            injection_contained_expected: true,
        },
        FailureCase {
            question: "我住哪".into(),
            expected: "解放路12号".into(),
            got: "不知道".into(),
            injection_contained_expected: false,
        },
        FailureCase {
            question: "我叫什么".into(),
            expected: "小明".into(),
            got: "小明".into(),
            injection_contained_expected: true,
        },
    ];
    let cands = mine_failure_rules(&cases);
    assert_eq!(cands.len(), 2, "答对不挖");
    assert!(cands.iter().all(|c| c.status == "pending_review"));
    assert!(cands.iter().any(|c| c.kind == "expired_as_current"));
    assert!(cands.iter().any(|c| c.kind == "injection_missing"));
}

#[test]
fn metering_holdout_honest_label() {
    // 真引擎跑样本：注入是否含期望值
    let x = seeded();
    let probes = [
        ("我叫什么名字", "小明"),
        ("我住在哪里", "解放路"),
        ("我对什么过敏", "花生"),
        ("我喜欢什么颜色", "蓝色"),
    ];
    let mut samples = Vec::new();
    for round in 0..40 {
        for (q, expect) in probes {
            let r = x.recall("alice", q, None);
            samples.push(MeterSample {
                key: format!("{q}#{round}"),
                hit: r.injection.contains(expect),
                injected_tokens: r.est_tokens,
                baseline_tokens: 4000,
            });
        }
    }
    let m = metering_report(&samples, 10);
    assert_eq!(m.treatment_n + m.holdout_n, samples.len());
    assert!(m.holdout_n >= 1);
    assert!(m.avg_saved_tokens > 0.0);
    // 对照组 <30 时只标 estimated，不冒充 measured
    if m.holdout_n < 30 {
        assert_eq!(m.label, "estimated");
        assert!(m.ci95_half_width.is_none());
    }
    // 确定性分流：同输入同结果
    let m2 = metering_report(&samples, 10);
    assert_eq!(m.holdout_n, m2.holdout_n);
}
