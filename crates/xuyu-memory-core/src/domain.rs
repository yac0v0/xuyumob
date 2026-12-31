//! 絮记 2.0 裁剪版 PR-001：Fact 领域模型。
//!
//! 不可妥协架构约束（用户定，2026-12-28）：
//! - LLM 只提候选（[`CandidateFact`]），不能决定归属 / 覆盖 / 删除 / 最终生效。
//! - 写入必经确定性校验、owner 过滤、冲突处理、Provenance 验证，
//!   全部在核内确定性代码完成，不由模型返回顺序或自报置信度决定。
//! - 边界靠类型构造保证：[`CandidateFact`] 没有 id / status / subject_id /
//!   supersedes 字段，提出方（规则或 LLM）物理上无法指定这些。
//! - subject_id（记忆命名空间）与 owner_id（事实描述谁）分离；
//!   不同 owner 永不进入同一冲突槽位。
//!
//! 本轮只定义模型与旧 [`Entry`] 兼容映射，不改变六动词 API、
//! 不改变旧 JSON 数据、不接召回路径（Shadow Recall 在后续 PR）。

use serde::{Deserialize, Serialize};

use crate::memory::Entry;

// ---------------------------------------------------------------------------
// 实体
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct EntityId(pub String);

impl EntityId {
    pub fn user() -> Self {
        Self("user".into())
    }
    pub fn assistant() -> Self {
        Self("assistant".into())
    }
    /// 主体不确定时的合法状态：不强行归属用户（验收要求 1）。
    pub fn unknown() -> Self {
        Self("unknown".into())
    }
    pub fn is_unknown(&self) -> bool {
        self.0 == "unknown"
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntityType {
    User,
    Assistant,
    Person,
    Pet,
    Organization,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entity {
    pub id: EntityId,
    /// 记忆命名空间（哪个角色/Agent 的记忆空间）。
    pub subject_id: String,
    pub canonical_name: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    pub entity_type: EntityType,
    /// 归属确定度 0..=1。实体合并不靠名称相似度自动进行（后续 PR）。
    pub confidence: f32,
}

// ---------------------------------------------------------------------------
// Predicate：可扩展关系定义（裁剪版：固定核心映射 + 未知保留）
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValueType {
    Text,
    Date,
    Number,
    Entity,
    Bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictPolicy {
    /// 单值替代：新值 supersede 旧值（如最喜欢的颜色）。
    SingleReplace,
    /// 多值并存（如喜欢的食物）。
    MultiValue,
    /// 时间版本化：旧值关有效期保留历史（如住址、职业）。
    TemporalVersion,
    /// 高置信度保护：低置信度候选不得覆盖（如生日）。
    HighConfidenceProtect,
    /// 短期过期（如临时情绪）。
    ShortExpiry,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Predicate {
    pub namespace: String,
    pub name: String,
    pub value_type: ValueType,
    pub conflict_policy: ConflictPolicy,
}

impl Predicate {
    pub fn new(name: &str, value_type: ValueType, conflict_policy: ConflictPolicy) -> Self {
        Self {
            namespace: "xuji".into(),
            name: name.into(),
            value_type,
            conflict_policy,
        }
    }

    /// 旧 Entry.cat → Predicate。未知类别保留为 legacy 命名空间，不丢弃。
    pub fn from_legacy_category(cat: &str) -> Self {
        use ConflictPolicy::*;
        use ValueType::*;
        let (name, vt, cp) = match cat.trim() {
            "生日" => ("birthday", Date, HighConfidenceProtect),
            "地点" | "住址" => ("lives_in", Text, TemporalVersion),
            "职业" => ("profession", Text, TemporalVersion),
            "喜好" => ("likes", Text, MultiValue),
            "忌口" | "过敏" => ("dislikes_or_allergy", Text, MultiValue),
            "关系" => ("relationship", Entity, MultiValue),
            "情绪" => ("temporary_mood", Text, ShortExpiry),
            "事件" => ("event", Text, MultiValue),
            "时间" => ("time_fact", Text, TemporalVersion),
            "AI自述" => ("assistant_self", Text, MultiValue),
            "anchor" | "" => ("anchor_fact", Text, MultiValue),
            other => {
                return Self {
                    namespace: "legacy".into(),
                    name: other.to_string(),
                    value_type: Text,
                    conflict_policy: MultiValue,
                }
            }
        };
        Self::new(name, vt, cp)
    }

    /// 冲突槽位键：(subject, owner, predicate) 三元组。
    /// 不同 owner 的事实永不进入同一槽位（不变量 1）。
    pub fn conflict_slot(&self, subject_id: &str, owner: &EntityId) -> String {
        format!("{subject_id}\u{1}{}\u{1}{}/{}", owner.0, self.namespace, self.name)
    }
}

// ---------------------------------------------------------------------------
// 时间（裁剪版：valid 区间 + recorded_at；完整双时间推迟）
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemporalInterval {
    /// 事实在现实中何时起有效（unix 秒），None=未知/一直。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub valid_from: Option<i64>,
    /// 何时失效，None=仍有效。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub valid_until: Option<i64>,
}

impl TemporalInterval {
    pub fn current() -> Self {
        Self::default()
    }
    pub fn is_valid_at(&self, ts: i64) -> bool {
        self.valid_from.map_or(true, |f| ts >= f) && self.valid_until.map_or(true, |u| ts < u)
    }
    pub fn overlaps(&self, other: &Self) -> bool {
        let start = self.valid_from.unwrap_or(i64::MIN).max(other.valid_from.unwrap_or(i64::MIN));
        let end = self.valid_until.unwrap_or(i64::MAX).min(other.valid_until.unwrap_or(i64::MAX));
        start < end
    }
}

// ---------------------------------------------------------------------------
// Provenance：来源链，精确到原始消息文本区间
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExtractorKind {
    Rule,
    Llm,
    Manual,
    Migration,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Provenance {
    /// 原始消息 id（旧 src_ids）；无来源事件时 None，但 evidence 必填。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_id: Option<i64>,
    /// 原始消息内字符区间 [start, end)。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_offset: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_offset: Option<u32>,
    pub extractor: ExtractorKind,
    pub extractor_version: String,
    /// 证据原文。验证时必须能在来源事件中定位，防模型捏造来源。
    pub evidence_text: String,
    pub confidence: f32,
}

impl Provenance {
    /// 确定性验证：证据非空、区间合法、置信度在范围内。
    pub fn validate(&self) -> Result<(), String> {
        if self.evidence_text.trim().is_empty() {
            return Err("provenance evidence_text empty".into());
        }
        if let (Some(s), Some(e)) = (self.start_offset, self.end_offset) {
            if e <= s {
                return Err("provenance offset range invalid".into());
            }
        }
        if !(0.0..=1.0).contains(&self.confidence) {
            return Err("provenance confidence out of range".into());
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// 置信度：四维分开，不用单一数字冒充
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Confidence {
    pub extraction: f32,
    pub evidence: f32,
    pub entity: f32,
    pub temporal: f32,
}

impl Confidence {
    pub fn certain() -> Self {
        Self { extraction: 1.0, evidence: 1.0, entity: 1.0, temporal: 1.0 }
    }
    /// 综合取最弱一维，避免虚高。
    pub fn overall(&self) -> f32 {
        self.extraction.min(self.evidence).min(self.entity).min(self.temporal)
    }
    pub fn validate(&self) -> Result<(), String> {
        for (name, v) in [
            ("extraction", self.extraction),
            ("evidence", self.evidence),
            ("entity", self.entity),
            ("temporal", self.temporal),
        ] {
            if !(0.0..=1.0).contains(&v) {
                return Err(format!("confidence.{name} out of range"));
            }
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Fact / CandidateFact
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FactStatus {
    Current,
    Historical,
    Superseded,
    Revoked,
    Uncertain,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Polarity {
    Positive,
    Negative,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FactValue {
    Text { value: String },
    Number { value: f64 },
    Bool { value: bool },
    Entity { value: EntityId },
}

/// 已提交事实。id/status/supersedes 只能由核内确定性提交路径赋值，
/// 提出方（规则/LLM）拿不到这些字段（见 CandidateFact）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Fact {
    pub id: String,
    pub subject_id: String,
    pub owner_id: EntityId,
    pub predicate: Predicate,
    pub object: FactValue,
    pub polarity: Polarity,
    pub valid_time: TemporalInterval,
    /// 系统获知时间（unix 秒），与 valid_time 区分。
    pub recorded_at: i64,
    pub confidence: Confidence,
    pub importance: i32,
    /// 三层记忆层级名（CoreAnchor/ActiveContext/EphemeralState）。
    pub layer: String,
    pub status: FactStatus,
    pub provenance: Vec<Provenance>,
    #[serde(default)]
    pub supersedes: Vec<String>,
    pub version: u32,
    /// 面向 AI 的记忆表达（旧 Entry.c 原文），标题卡可由此重生成。
    pub memory_text: String,
    #[serde(default)]
    pub title: String,
}

/// 候选事实：抽取器（规则或 LLM）的唯一输出形态。
///
/// 边界（不可妥协）：没有 id / status / subject_id / supersedes 字段，
/// 提出方不能决定归属命名空间、覆盖关系、删除或最终生效；
/// owner 只是 hint，须经核内 owner 过滤确认后才成为 Fact.owner_id。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CandidateFact {
    pub owner_hint: EntityId,
    pub predicate: Predicate,
    pub object: FactValue,
    pub polarity: Polarity,
    pub valid_time: TemporalInterval,
    pub confidence: Confidence,
    pub importance: i32,
    pub provenance: Vec<Provenance>,
    pub memory_text: String,
}

impl CandidateFact {
    /// 确定性校验（提交前必经）：证据链非空且逐条合法、置信度合法、
    /// memory_text 非空。校验不过的候选直接丢弃，不进冲突处理。
    pub fn validate(&self) -> Result<(), String> {
        if self.memory_text.trim().is_empty() {
            return Err("candidate memory_text empty".into());
        }
        if self.provenance.is_empty() {
            return Err("candidate provenance empty".into());
        }
        for p in &self.provenance {
            p.validate()?;
        }
        self.confidence.validate()
    }

    /// 允许拒绝记忆（验收要求 2）：主体/时间不确定、低置信度时
    /// 留候选不写入、不推断；冲突暂不覆盖由冲突处理据此决定。
    pub fn requires_review(&self) -> bool {
        self.owner_hint.is_unknown()
            || self.confidence.entity < 0.8
            || self.confidence.temporal < 0.5
            || self.confidence.overall() < 0.6
    }
}

/// 五问追溯报告（验收要求 3）：来源 / 区间 / 规则或 LLM / 校验 / 替代。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TraceReport {
    pub fact_id: String,
    pub source_event_ids: Vec<Option<i64>>,
    pub evidence: Vec<String>,
    pub extractors: Vec<ExtractorKind>,
    pub valid_time: TemporalInterval,
    pub recorded_at: i64,
    pub status: FactStatus,
    pub supersedes: Vec<String>,
    pub provenance_valid: bool,
}

/// 删除覆盖派生数据（验收要求 4）：删除一条 Fact 必须连带清理的派生视图。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DerivedData {
    ActiveMemory,
    InvertedIndex,
    Cache,
    SummaryReference,
    TitleCard,
    HistoricalVersion,
    ProvenanceEvent,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeletionPlan {
    pub fact_id: String,
    pub targets: Vec<DerivedData>,
    /// 删除后必须验证任何召回路径返回 0，并记录删除审计。
    pub verify_recall_absent: bool,
    pub audit: bool,
}

impl Fact {
    pub fn trace(&self) -> TraceReport {
        TraceReport {
            fact_id: self.id.clone(),
            source_event_ids: self.provenance.iter().map(|p| p.event_id).collect(),
            evidence: self.provenance.iter().map(|p| p.evidence_text.clone()).collect(),
            extractors: self.provenance.iter().map(|p| p.extractor.clone()).collect(),
            valid_time: self.valid_time.clone(),
            recorded_at: self.recorded_at,
            status: self.status.clone(),
            supersedes: self.supersedes.clone(),
            provenance_valid: !self.provenance.is_empty()
                && self.provenance.iter().all(|p| p.validate().is_ok()),
        }
    }

    pub fn deletion_plan(&self) -> DeletionPlan {
        use DerivedData::*;
        DeletionPlan {
            fact_id: self.id.clone(),
            targets: vec![
                ActiveMemory,
                InvertedIndex,
                Cache,
                SummaryReference,
                TitleCard,
                HistoricalVersion,
                ProvenanceEvent,
            ],
            verify_recall_absent: true,
            audit: true,
        }
    }
}

// ---------------------------------------------------------------------------
// 旧 Entry 兼容映射（无损：原文/标题/层级/重要度/来源 id 全保留）
// ---------------------------------------------------------------------------

impl Fact {
    /// 旧 Entry → Fact。owner 推断：AI自述/AI· 前缀归 assistant，其余归 user；
    /// 第三方事实的精确归属留给后续 PR 的 owner 过滤，本轮不猜。
    pub fn from_legacy_entry(subject_id: &str, entry: &Entry) -> Self {
        let owner = crate::owner::entry_owner(entry);
        let status = if entry.is_superseded() {
            FactStatus::Superseded
        } else {
            FactStatus::Current
        };
        // P1：已落盘的真实 Provenance（LLM/规则）优先，不降格为 Migration。
        let provenance = if !entry.prov.is_empty() {
            entry.prov.clone()
        } else if entry.src_ids.is_empty() {
            vec![Provenance {
                event_id: None,
                start_offset: None,
                end_offset: None,
                extractor: ExtractorKind::Migration,
                extractor_version: "pr001".into(),
                evidence_text: entry.c.clone(),
                confidence: 1.0,
            }]
        } else {
            entry
                .src_ids
                .iter()
                .map(|id| Provenance {
                    event_id: Some(*id),
                    start_offset: None,
                    end_offset: None,
                    extractor: ExtractorKind::Migration,
                    extractor_version: "pr001".into(),
                    evidence_text: entry.c.clone(),
                    confidence: 1.0,
                })
                .collect()
        };
        Self {
            id: format!("legacy-{}-{}", entry.seq, entry.ts),
            subject_id: subject_id.to_string(),
            owner_id: owner,
            predicate: Predicate::from_legacy_category(&entry.cat),
            object: FactValue::Text { value: entry.c.clone() },
            polarity: Polarity::Positive,
            valid_time: TemporalInterval::current(),
            recorded_at: entry.ts,
            confidence: Confidence::certain(),
            importance: entry.imp,
            layer: if entry.layer.is_empty() {
                crate::memory::layer_name(entry.tau).to_string()
            } else {
                entry.layer.clone()
            },
            status,
            provenance,
            supersedes: Vec::new(),
            version: 1,
            memory_text: entry.c.clone(),
            title: entry.title.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_fact() -> Fact {
        Fact {
            id: "f1".into(),
            subject_id: "char_001".into(),
            owner_id: EntityId::user(),
            predicate: Predicate::new("favorite_color", ValueType::Text, ConflictPolicy::SingleReplace),
            object: FactValue::Text { value: "粉色".into() },
            polarity: Polarity::Positive,
            valid_time: TemporalInterval::current(),
            recorded_at: 1_700_000_000,
            confidence: Confidence::certain(),
            importance: 8,
            layer: "CoreAnchor".into(),
            status: FactStatus::Current,
            provenance: vec![Provenance {
                event_id: Some(42),
                start_offset: Some(3),
                end_offset: Some(9),
                extractor: ExtractorKind::Rule,
                extractor_version: "test".into(),
                evidence_text: "最喜欢粉色".into(),
                confidence: 0.98,
            }],
            supersedes: vec![],
            version: 1,
            memory_text: "用户最喜欢的颜色是粉色".into(),
            title: "喜好·粉色".into(),
        }
    }

    #[test]
    fn fact_serde_roundtrip() {
        let f = sample_fact();
        let s = serde_json::to_string(&f).unwrap();
        let back: Fact = serde_json::from_str(&s).unwrap();
        assert_eq!(f, back);
    }

    #[test]
    fn candidate_has_no_commit_fields() {
        // 边界靠类型：候选序列化后不得出现 id/status/subject_id/supersedes
        let c = CandidateFact {
            owner_hint: EntityId::user(),
            predicate: Predicate::from_legacy_category("喜好"),
            object: FactValue::Text { value: "粉色".into() },
            polarity: Polarity::Positive,
            valid_time: TemporalInterval::current(),
            confidence: Confidence::certain(),
            importance: 5,
            provenance: vec![Provenance {
                event_id: Some(1),
                start_offset: None,
                end_offset: None,
                extractor: ExtractorKind::Llm,
                extractor_version: "test".into(),
                evidence_text: "我喜欢粉色".into(),
                confidence: 0.9,
            }],
            memory_text: "喜好：粉色".into(),
        };
        let v: serde_json::Value = serde_json::to_value(&c).unwrap();
        for forbidden in ["id", "status", "subject_id", "supersedes"] {
            assert!(v.get(forbidden).is_none(), "candidate must not carry {forbidden}");
        }
        assert!(c.validate().is_ok());
    }

    #[test]
    fn candidate_validation_rejects_fabricated_evidence() {
        let mut c = CandidateFact {
            owner_hint: EntityId::user(),
            predicate: Predicate::from_legacy_category("喜好"),
            object: FactValue::Text { value: "x".into() },
            polarity: Polarity::Positive,
            valid_time: TemporalInterval::current(),
            confidence: Confidence::certain(),
            importance: 5,
            provenance: vec![],
            memory_text: "喜好：x".into(),
        };
        assert!(c.validate().is_err(), "no provenance must reject");
        c.provenance.push(Provenance {
            event_id: None,
            start_offset: Some(9),
            end_offset: Some(3),
            extractor: ExtractorKind::Llm,
            extractor_version: "t".into(),
            evidence_text: "x".into(),
            confidence: 2.0,
        });
        assert!(c.validate().is_err(), "bad offset/confidence must reject");
    }

    #[test]
    fn different_owners_never_share_conflict_slot() {
        let p = Predicate::from_legacy_category("喜好");
        let user_slot = p.conflict_slot("char_001", &EntityId::user());
        let sister_slot = p.conflict_slot("char_001", &EntityId("sister".into()));
        assert_ne!(user_slot, sister_slot);
        // 同 owner 同 predicate 同槽；不同 subject 亦不同槽
        assert_eq!(user_slot, p.conflict_slot("char_001", &EntityId::user()));
        assert_ne!(user_slot, p.conflict_slot("char_002", &EntityId::user()));
    }

    #[test]
    fn legacy_entry_mapping_lossless() {
        // 旧数据最小 JSON（早期版本只有 c）无损读取
        let old: Entry = serde_json::from_str(r#"{"c":"喜好：粉色","cat":"喜好"}"#).unwrap();
        let f = Fact::from_legacy_entry("char_001", &old);
        assert_eq!(f.memory_text, "喜好：粉色");
        assert_eq!(f.owner_id, EntityId::user());
        assert_eq!(f.predicate.name, "likes");
        assert_eq!(f.status, FactStatus::Current);
        assert!(!f.provenance.is_empty());

        // AI 自述归 assistant；superseded 状态映射；src_ids 进 provenance
        let ai: Entry = serde_json::from_str(
            r#"{"c":"AI·生日是6月6日","cat":"AI自述","src_ids":[7,8],"state":"superseded","imp":9,"title":"AI·生日"}"#,
        )
        .unwrap();
        let f = Fact::from_legacy_entry("char_001", &ai);
        assert_eq!(f.owner_id, EntityId::assistant());
        assert_eq!(f.status, FactStatus::Superseded);
        assert_eq!(f.importance, 9);
        assert_eq!(f.title, "AI·生日");
        assert_eq!(f.provenance.len(), 2);
        assert_eq!(f.provenance[0].event_id, Some(7));

        // 未知类别保留不丢
        let unk: Entry = serde_json::from_str(r#"{"c":"某事","cat":"自定义类"}"#).unwrap();
        let f = Fact::from_legacy_entry("s", &unk);
        assert_eq!(f.predicate.namespace, "legacy");
        assert_eq!(f.predicate.name, "自定义类");
    }

    #[test]
    fn unknown_owner_and_refusal_to_remember() {
        let mut c = CandidateFact {
            owner_hint: EntityId::unknown(),
            predicate: Predicate::from_legacy_category("喜好"),
            object: FactValue::Text { value: "咖啡".into() },
            polarity: Polarity::Positive,
            valid_time: TemporalInterval::current(),
            confidence: Confidence::certain(),
            importance: 5,
            provenance: vec![Provenance {
                event_id: Some(3),
                start_offset: None,
                end_offset: None,
                extractor: ExtractorKind::Llm,
                extractor_version: "t".into(),
                evidence_text: "她喜欢咖啡".into(),
                confidence: 0.9,
            }],
            memory_text: "喜好：咖啡".into(),
        };
        assert!(c.validate().is_ok(), "unknown owner is a legal state");
        assert!(c.requires_review(), "unknown owner must stay candidate, not forced to user");
        c.owner_hint = EntityId::user();
        assert!(!c.requires_review());
        c.confidence.entity = 0.5;
        assert!(c.requires_review(), "low entity confidence stays candidate");
    }

    #[test]
    fn trace_five_questions_and_deletion_plan() {
        let f = sample_fact();
        let t = f.trace();
        assert_eq!(t.source_event_ids, vec![Some(42)]);
        assert_eq!(t.evidence, vec!["最喜欢粉色".to_string()]);
        assert_eq!(t.extractors, vec![ExtractorKind::Rule]);
        assert!(t.provenance_valid);
        let plan = f.deletion_plan();
        assert_eq!(plan.targets.len(), 7);
        assert!(plan.verify_recall_absent && plan.audit);
    }

    #[test]
    fn temporal_interval_logic() {
        let a = TemporalInterval { valid_from: Some(100), valid_until: Some(200) };
        assert!(a.is_valid_at(150));
        assert!(!a.is_valid_at(200));
        assert!(a.overlaps(&TemporalInterval { valid_from: Some(150), valid_until: None }));
        assert!(!a.overlaps(&TemporalInterval { valid_from: Some(200), valid_until: None }));
        assert!(TemporalInterval::current().is_valid_at(0));
    }
}
