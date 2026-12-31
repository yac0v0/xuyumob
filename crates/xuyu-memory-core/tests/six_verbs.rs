//! 六动词 + 隔离/冲突/预算集成测试（真实引擎，无 mock）。

use xuyu_memory_core::Xuji;

#[test]
fn isolation_zero_leak() {
    let x = Xuji::in_memory();
    x.record("lin", "user", "我生日是3月14日，我最喜欢的颜色是粉色");
    x.record("shen", "user", "我生日是11月2日，我最喜欢的颜色是灰色");
    let a = x.recall("lin", "还记得我生日和喜欢的颜色吗", None);
    let b = x.recall("shen", "还记得我生日和喜欢的颜色吗", None);
    assert!(a.injection.contains("3月14") || a.injection.contains("粉色"), "A: {}", a.injection);
    assert!(!a.injection.contains("11月2") && !a.injection.contains("灰色"), "A泄漏: {}", a.injection);
    assert!(b.injection.contains("11月2") || b.injection.contains("灰色"), "B: {}", b.injection);
    assert!(!b.injection.contains("3月14") && !b.injection.contains("粉色"), "B泄漏: {}", b.injection);
    // inspect 同样隔离
    assert!(x.inspect("lin").entries.iter().all(|e| !e.content.contains("灰色")));
    assert!(x.inspect("shen").entries.iter().all(|e| !e.content.contains("粉色")));
}

#[test]
fn conflict_supersede_kept_not_injected() {
    let x = Xuji::in_memory();
    x.record("u", "user", "我住在临江市滨江路12号");
    x.record("u", "user", "我搬家了，现在住在海州市中山路88号");
    let insp = x.inspect("u");
    let old: Vec<_> = insp.entries.iter().filter(|e| e.content.contains("临江")).collect();
    assert!(
        old.iter().any(|e| e.state == "superseded"),
        "旧址应标 superseded 保留可查: {:?}",
        insp.entries.iter().map(|e| (&e.content, &e.state)).collect::<Vec<_>>()
    );
    let r = x.recall("u", "我住在哪里", None);
    assert!(!r.injection.contains("滨江路"), "旧址不该注入: {}", r.injection);
}

#[test]
fn budget_hard_cap() {
    let x = Xuji::in_memory();
    for i in 0..80 {
        x.remember("u", &format!("约定第{i}条：每周{i}号要做一件很重要的事情并记录下来"), "active");
    }
    let r = x.recall("u", "约定", Some(600));
    assert!(r.est_tokens <= 600, "注入 {} 超预算", r.est_tokens);
    assert!(!r.lines.is_empty());
}

#[test]
fn remember_forget_export_import() {
    let x = Xuji::in_memory();
    let id = x.remember("u", "用户的猫叫团团", "core").expect("remember 应返回 id");
    assert!(x.inspect("u").entries.iter().any(|e| e.id == id));
    let pkg = x.export("u");
    let y = Xuji::in_memory();
    let n = y.import("v", &pkg).expect("import");
    assert!(n >= 1);
    assert!(y.inspect("v").entries.iter().any(|e| e.content.contains("团团")));
    assert!(y.inspect("u").entries.is_empty(), "导入落点以参数主体为准");
    assert!(x.forget("u", &id));
    assert!(x.inspect("u").entries.iter().all(|e| e.id != id));
    assert!(!x.forget("u", &id), "重复删除应为 false");
}

#[test]
fn long_address_not_truncated() {
    // 回归：地点规则懒惰匹配曾把「海州市中山路88号」截成「住在海州市中山」；
    // 现住捕获上限 10 字曾截断 13 字完整地址。
    let x = Xuji::in_memory();
    x.record("u", "user", "我搬家了，现在住在海州市中山路88号");
    let insp = x.inspect("u");
    assert!(
        insp.entries.iter().any(|e| e.content.contains("海州市中山路88号")),
        "完整地址应入库: {:?}",
        insp.entries.iter().map(|e| &e.content).collect::<Vec<_>>()
    );
    assert!(
        !insp.entries.iter().any(|e| e.content.ends_with("海州市中山")),
        "不得留截断碎片: {:?}",
        insp.entries.iter().map(|e| &e.content).collect::<Vec<_>>()
    );
    let y = Xuji::in_memory();
    y.record("u", "user", "我现在住在海州市中山路88号3栋502室");
    let insp = y.inspect("u");
    assert!(
        insp.entries.iter().any(|e| e.content.contains("海州市中山路88号3栋502室")),
        "13字地址应完整: {:?}",
        insp.entries.iter().map(|e| &e.content).collect::<Vec<_>>()
    );
    let r = y.recall("u", "我住在哪里", None);
    assert!(r.injection.contains("88号"), "注入应含门牌: {}", r.injection);
}

#[test]
fn promise_across_comma_not_fragment() {
    // 回归：逗号切段曾把约定抽成「约定：好了」，事项段无关键词丢失。
    let x = Xuji::in_memory();
    x.record("u", "user", "我们约定好了，每年1月一起去看海");
    let insp = x.inspect("u");
    assert!(
        insp.entries.iter().any(|e| e.content.contains("看海")),
        "约定事项应入库: {:?}",
        insp.entries.iter().map(|e| &e.content).collect::<Vec<_>>()
    );
    assert!(
        !insp.entries.iter().any(|e| e.content == "约定：好了"),
        "不得留裸碎片: {:?}",
        insp.entries.iter().map(|e| &e.content).collect::<Vec<_>>()
    );
}

#[test]
fn inspect_carries_weight_and_sources() {
    // M2 管理台：inspect 须带权重/衰减/强化次数/来源原文（向后兼容新增字段）。
    let x = Xuji::in_memory();
    x.record("u", "user", "我搬家了，现在住在江城市解放路12号");
    let insp = x.inspect("u");
    let e = insp
        .entries
        .iter()
        .find(|e| e.content.contains("江城市解放路12号"))
        .expect("完整地址条目");
    assert!(e.weight > 0.0 && e.decay_weight > 0.0 && e.decay_weight <= 1.0);
    assert_eq!(e.state, "active");
    assert!(
        e.sources.iter().any(|s| s.text.contains("江城市解放路12号") && s.role == "user"),
        "来源原文应可溯: {:?}",
        e.sources
    );
    // 旧版 JSON（无新字段）仍可反序列化 EntryView。
    let old = r#"{"id":"x","title":"t","content":"c","category":"现状","layer":"CoreAnchor","importance":9,"state":"active","src_ids":[1]}"#;
    let v: xuyu_memory_core::EntryView = serde_json::from_str(old).expect("旧字段兼容");
    assert_eq!(v.weight, 1.0);
    assert!(v.sources.is_empty());
}

#[test]
fn job_starting_with_stop_char_kept() {
    // 回归（百万评测发现）：「会计」首字是停用字，曾被清洗剥成「计」丢弃。
    let x = Xuji::in_memory();
    x.record("u", "user", "我是做会计的");
    let insp = x.inspect("u");
    assert!(
        insp.entries.iter().any(|e| e.content.contains("会计")),
        "工作应入库: {:?}",
        insp.entries.iter().map(|e| &e.content).collect::<Vec<_>>()
    );
}
