use xuyu_memory_core::Xuji;

#[test]
fn third_party_not_injected_by_default_but_expands_on_explicit_query() {
    let x = Xuji::in_memory();
    x.record("s1", "user", "我喜欢粉色，我妹妹喜欢苹果，我朋友对花生过敏");
    let def = x.recall("s1", "我喜欢什么颜色", None);
    assert!(def.injection.contains("粉色"), "user fact: {}", def.injection);
    assert!(!def.injection.contains("苹果"), "sister leaked: {}", def.injection);
    assert!(!def.injection.contains("花生"), "friend leaked: {}", def.injection);
    let exp = x.recall("s1", "我妹妹喜欢什么", None);
    assert!(exp.injection.contains("苹果"), "explicit sister: {}", exp.injection);
    // inspect owner 标注 + provenance 区间
    let facts = x.inspect_facts("s1");
    assert!(facts.iter().any(|f| f.owner_id.0 == "person:妹妹"));
    assert!(facts.iter().all(|f| !f.provenance.is_empty()));
    assert!(facts.iter().any(|f| f.provenance.iter().any(|p| p.start_offset.is_some())));
}

#[test]
fn third_party_not_leaked_via_raw_or_summary() {
    // P0 对抗：第三方事实经 raw 原文命中 / summary 摘要注入不得绕过
    let x = Xuji::in_memory();
    x.record("s1", "user", "我喜欢粉色");
    x.record("s1", "user", "我妹妹喜欢芒果");
    x.record("s1", "user", "我朋友对花生过敏");
    for q in ["我喜欢什么水果", "芒果", "我对什么过敏", "花生"] {
        let r = x.recall("s1", q, None);
        assert!(!r.injection.contains("芒果"), "raw leak q={q}: {}", r.injection);
        assert!(!r.injection.contains("花生"), "raw leak q={q}: {}", r.injection);
        assert!(
            r.summaries.iter().all(|s| !s.contains("芒果") && !s.contains("花生")),
            "summary leak q={q}: {:?}",
            r.summaries
        );
    }
    // 查询明确指向第三方时可展开
    let exp = x.recall("s1", "我妹妹喜欢什么水果", None);
    assert!(exp.injection.contains("芒果"), "explicit: {}", exp.injection);

    // 摘要桶直注：导入含第三方事实的 summary，用户查询不得注入
    let y = Xuji::in_memory();
    let pkg = serde_json::json!({
        "format": "xuji-export", "version": 1, "subject": "s2", "persona": "",
        "raw": [{"id": 1, "r": "user", "c": "我妹妹喜欢芒果，我朋友对花生过敏", "ts": 1}],
        "sum": [{"c": "妹妹喜欢芒果，朋友对花生过敏", "cat": "", "tau": 1, "imp": 9, "state": "done"}],
        "mem": []
    });
    y.import("s2", &pkg).unwrap();
    let r = y.recall("s2", "我喜欢什么水果", None);
    assert!(!r.injection.contains("芒果"), "imported raw/sum leak: {}", r.injection);
    assert!(
        r.summaries.iter().all(|s| !s.contains("芒果") && !s.contains("花生")),
        "imported summary leak: {:?}",
        r.summaries
    );
}

struct FakeProvider(&'static str);
impl xuyu_memory_core::extraction::LlmProvider for FakeProvider {
    fn generate_structured(
        &self,
        _prompt: &str,
    ) -> Result<String, xuyu_memory_core::extraction::ExtractionError> {
        Ok(self.0.to_string())
    }
}

#[test]
fn llm_owner_spoof_rejected_and_provenance_persisted() {
    // P0 对抗：LLM 把妹妹事实报成 user → 拒绝，不进用户记忆
    let x = Xuji::in_memory();
    let spoof = r#"{"facts":[{"owner":"user","predicate":"likes","object":"苹果","evidence":"我妹妹喜欢苹果","confidence":0.99,"memory_text":"喜好：苹果"}]}"#;
    let (_, stats) = x.record_llm_assisted("s", "user", "我妹妹喜欢苹果", FakeProvider(spoof));
    assert_eq!(stats.accepted, 0, "spoofed owner must be rejected");
    assert_eq!(stats.rejected, 1);
    let facts = x.inspect_facts("s");
    assert!(
        facts.iter().all(|f| !(f.owner_id.0 == "user" && f.memory_text.contains("苹果"))),
        "sister fact must not become user fact: {:?}",
        facts.iter().map(|f| (&f.owner_id.0, &f.memory_text)).collect::<Vec<_>>()
    );

    // P1：正确归属的 LLM 候选落盘 Provenance，inspect 显示 LLM 来源+区间
    let good = r#"{"facts":[{"owner":"user","predicate":"likes","object":"西瓜","evidence":"我喜欢西瓜","confidence":0.93,"memory_text":"喜好：西瓜"}]}"#;
    let (_, stats) = x.record_llm_assisted("s", "user", "我喜欢西瓜", FakeProvider(good));
    assert_eq!(stats.accepted, 1);
    let facts = x.inspect_facts("s");
    let f = facts
        .iter()
        .find(|f| f.memory_text.contains("西瓜"))
        .expect("watermelon fact");
    let p = f
        .provenance
        .iter()
        .find(|p| p.extractor == xuyu_memory_core::domain::ExtractorKind::Llm)
        .expect("LLM provenance persisted, not Migration");
    assert!(p.event_id.is_some(), "event_id bound");
    assert_eq!(p.evidence_text, "我喜欢西瓜");
    assert_eq!((p.start_offset, p.end_offset), (Some(0), Some(5)));
    assert!((p.confidence - 0.93).abs() < 0.001);
    // EntryView 同步可见
    let view = x.inspect("s");
    assert!(view.entries.iter().any(|e| e
        .provenance
        .iter()
        .any(|p| p.extractor == xuyu_memory_core::domain::ExtractorKind::Llm)));
}

#[test]
fn forget_scope_fact_only_vs_erase_source() {
    // P1 删除语义：FactOnly 保留 raw；EraseSource 擦除来源原文
    let x = Xuji::in_memory();
    x.record("s", "user", "我喜欢西瓜");
    let id = x
        .inspect("s")
        .entries
        .iter()
        .find(|e| e.content.contains("西瓜"))
        .map(|e| e.id.clone())
        .expect("entry");
    assert!(x.forget("s", &id));
    let pkg = x.export("s");
    assert!(
        pkg.to_string().contains("我喜欢西瓜"),
        "FactOnly keeps raw for provenance"
    );

    let y = Xuji::in_memory();
    y.record("s", "user", "我喜欢西瓜");
    let id = y
        .inspect("s")
        .entries
        .iter()
        .find(|e| e.content.contains("西瓜"))
        .map(|e| e.id.clone())
        .expect("entry");
    assert!(y.forget_with_scope("s", &id, xuyu_memory_core::ForgetScope::EraseSource));
    let pkg = y.export("s");
    assert!(
        !pkg.to_string().contains("西瓜"),
        "EraseSource removes raw + entry: {pkg}"
    );
}

#[test]
fn recent_messages_is_unfiltered_raw_history_boundary() {
    // 边界锁定：MemoryContext 三段记忆经 owner 硬过滤，
    // recent_messages 是未经 owner 过滤的逐字原始历史（含第三方原文）。
    // 宿主不得把整个 MemoryContext 当安全记忆直拼（见 MemoryContext 文档）。
    use xuyu_memory_core::{InMemoryStore, Memory};
    let m = Memory::with_store(InMemoryStore::new());
    m.record_for("s1", "user", "我喜欢粉色");
    m.record_for("s1", "user", "我妹妹喜欢芒果");
    m.record_for("s1", "user", "我朋友对花生过敏");
    let ctx = m.context_with_budgets_for("s1", "我喜欢什么", 600, 200);
    let filtered = [
        ctx.core_anchors.join("\n"),
        ctx.relevant_memories.join("\n"),
        ctx.summaries.join("\n"),
    ]
    .join("\n");
    assert!(!filtered.contains("芒果"), "filtered leak: {filtered}");
    assert!(!filtered.contains("花生"), "filtered leak: {filtered}");
    // 原始历史逐字保留、未过滤——这是已声明的边界，不是注入泄漏
    let recent = ctx.recent_messages.join("\n");
    assert!(recent.contains("我妹妹喜欢芒果"), "recent verbatim: {recent}");
    assert!(recent.contains("我朋友对花生过敏"), "recent verbatim: {recent}");
    // 六动词 recall 不暴露 recent，只返回过滤后注入
    let x = Xuji::in_memory();
    x.record("s1", "user", "我喜欢粉色，我妹妹喜欢芒果");
    let r = x.recall("s1", "我喜欢什么", None);
    assert!(!r.injection.contains("芒果"), "recall leak: {}", r.injection);
}
