//! 絮语记忆改动同步絮记核的 parity 实测（真实引擎，无 mock）：
//! 标题/摘要命中路由回取原文、摘要条数上限、条目编辑、锚点清空、
//! 分层统计、清空记忆、摘要重生成。此前这些只在絮语壳层实现。

use serde_json::json;
use xuyu_memory_core::{RecallOptions, Xuji};

fn seeded_with_summary() -> Xuji {
    let x = Xuji::in_memory();
    // 旧原文含细节（价格），摘要只有梗概；35 条日常把原文挤出最近 30 条。
    let mut raw = vec![json!({"id":1,"r":"user","c":"那块麒麟玉佩花了三百二十块","ts":1})];
    for i in 0..35 {
        raw.push(json!({"id":2+i,"r":"user","c":"今天天气不错","ts":2+i}));
    }
    let pkg = json!({
        "format":"xuji-export","version":1,"subject":"f1","persona":"",
        "raw": raw,
        "sum": [json!({"c":"用户买了麒麟玉佩","from":1,"to":1,"src_ids":[1],"state":"done"})],
        "mem": []
    });
    x.import("f1", &pkg).expect("import seed");
    x
}

#[test]
fn routed_originals_by_summary_keywords() {
    let x = seeded_with_summary();
    let hit = x
        .recall_originals_for_query("f1", "那块麒麟玉佩多少钱来着")
        .expect("摘要命中应回取原文");
    assert_eq!(hit.kind, "summary");
    assert!(hit.text.contains("三百二十块"), "{}", hit.text);
    // recall 报告同带（宿主易变段注入），不占注入预算
    let r = x.recall("f1", "那块麒麟玉佩多少钱来着", None);
    assert!(r
        .recalled_originals
        .as_ref()
        .is_some_and(|o| o.text.contains("三百二十块")));
    assert!(r.est_tokens <= r.budget);
    // 不相关不回取；跨主体隔离；同义改述字面不命中（诚实边界）
    assert!(x
        .recall_originals_for_query("f1", "明天吃什么好呢")
        .is_none());
    assert!(x
        .recall_originals_for_query("f2", "那块麒麟玉佩多少钱")
        .is_none());
    assert!(x
        .recall_originals_for_query("f1", "那块石头多少钱")
        .is_none());
}

#[test]
fn summary_max_count_caps_recent_summaries() {
    let x = Xuji::in_memory();
    let sum: Vec<_> = (0..5)
        .map(|i| {
            json!({"c":format!("第{i}段摘要讲了主题{i}的事情"),"from":i,"to":i,"src_ids":[],"state":"done","ts":i})
        })
        .collect();
    let pkg = json!({"format":"xuji-export","version":1,"subject":"u","persona":"","raw":[],"sum":sum,"mem":[]});
    x.import("u", &pkg).expect("import");
    let r = x.recall_with_options(
        "u",
        "主题",
        RecallOptions {
            summary_max_count: 2,
            summary_token_budget: 1000,
            ..RecallOptions::default()
        },
    );
    assert_eq!(r.summaries.len(), 2, "{:?}", r.summaries);
    // 留最近两条（第3/4段），不是最旧两条
    assert!(
        r.summaries
            .iter()
            .all(|s| s.contains("第3") || s.contains("第4")),
        "{:?}",
        r.summaries
    );
}

#[test]
fn entry_update_anchors_stats_clear_parity() {
    let x = Xuji::in_memory();
    let id = x.remember("u", "用户的猫叫团团", "core").expect("remember");
    x.remember("u", "用户喜欢喝茶", "active");
    let stats = x.memory_stats("u");
    assert_eq!(stats.core_anchors, 1);
    assert!(stats.active >= 1);

    // 编辑：改内容返回新 id，旧 id 查不到，新内容可查
    let new_id = x.update_entry("u", &id, "用户的猫叫糯米").expect("update");
    assert_ne!(new_id, id);
    assert!(x
        .inspect("u")
        .entries
        .iter()
        .any(|e| e.content.contains("糯米")));
    assert!(x.update_entry("u", "deadbeefdeadbeef", "x").is_none());
    assert!(x.update_entry("u", &new_id, "  ").is_none());

    // 清锚点只清核心层
    assert_eq!(x.clear_anchors("u"), 1);
    assert_eq!(x.memory_stats("u").core_anchors, 0);
    assert!(x.memory_stats("u").active >= 1);

    // 清空记忆：三层+摘要+raw 全清，主体隔离不伤他人
    x.record("v", "user", "我生日是3月14日");
    let cleared = x.clear_memory("u");
    assert!(cleared.entries >= 1);
    assert_eq!(x.memory_stats("u").raw_messages, 0);
    assert!(x.inspect("u").entries.is_empty());
    assert!(!x.inspect("v").entries.is_empty());
}

#[test]
fn regenerate_summaries_local_replace() {
    let x = Xuji::in_memory();
    for i in 0..60 {
        x.record("u", "user", &format!("第{i}天我去公园跑步，跑了五公里"));
    }
    let report = x.regenerate_summaries("u");
    assert!(report.created >= 1, "{report:?}");
    assert_eq!(report.messages, 60);
    assert_eq!(x.memory_stats("u").summaries, report.created);
    // 无对话主体：不生成、不报错
    let empty = x.regenerate_summaries("nobody");
    assert_eq!(empty.created, 0);
}
