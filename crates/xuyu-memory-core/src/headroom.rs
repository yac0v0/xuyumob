//! headroom 思路落絮记（2026-12-29 学习轮）：
//! 1. CCR 可逆压缩：注入是压缩版（标题卡），原文按 entry_id 回取
//!    （[`crate::api::Xuji::retrieve_original`]），证据可溯源。
//! 2. cache/token 双模式：cache 模式只注稳定前缀（核心锚点确定性
//!    排序、无 query 易变段），字节级稳定保 KV-cache；token 模式
//!    走既有按需召回。见 [`RecallMode`]。
//! 3. SmartCrusher 冲突保留：同槽多值保当前值/异常值/历史标记，
//!    折叠低方差重复，确定性算法不靠关键词表。见 [`crush_entries`]。
//! 4. 失败挖规则：答错样本分类生成规则候选，状态恒 pending_review，
//!    永不自动生效（人工审核入库）。见 [`mine_failure_rules`]。
//! 5. 计量 holdout：确定性分流对照组，样本不足只标 estimated，
//!    够量才标 measured 并给置信区间。见 [`metering_report`]。
//!
//! 边界：不引入小模型压缩（零 Token/轻量路线不变）；不做遥测；
//! 双模式不改既有 recall() 默认口径，评测基线不受影响。

use serde::{Deserialize, Serialize};

use crate::api::EntryView;

/// recall 双模式（headroom CacheAligner 思路）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecallMode {
    /// 只注稳定前缀：核心锚点标题卡按 (类别, 内容) 确定性排序，
    /// 不含 query 相关易变段与摘要。同一记忆状态下任意 query
    /// 注入字节一致，保宿主 KV-cache 前缀命中。
    Cache,
    /// 既有按需召回：锚点 + 命中展开 + 标题卡填充 + 摘要，
    /// 省 Token 优先，前缀随 query 变。
    Token,
}

/// FNV-1a 64 位哈希（变更检测用，非签名）。cache 模式前缀稳定性
/// 与 holdout 确定性分流共用。
pub fn fnv1a64(text: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in text.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

// ---------- SmartCrusher 冲突保留 ----------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CrushDecision {
    pub entry_id: String,
    pub content: String,
    pub kept: bool,
    /// current=同槽当前值 / anomaly=异常值（否定/数字与同槽多数不同）
    /// / history=历史层标记保留 / boundary=首尾边界
    /// / folded_duplicate=低方差重复折叠 / over_limit=超行数上限
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CrushReport {
    pub decisions: Vec<CrushDecision>,
    pub kept: usize,
    pub folded: usize,
}

fn slot_label(content: &str) -> String {
    content
        .split('：')
        .next()
        .unwrap_or(content)
        .trim()
        .to_string()
}

fn value_part(content: &str) -> &str {
    content.split('：').nth(1).unwrap_or(content).trim()
}

fn has_negation(s: &str) -> bool {
    ["不", "没", "无", "忌", "讨厌", "过敏"]
        .iter()
        .any(|n| s.contains(n))
}

fn digits_of(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_digit()).collect()
}

/// SmartCrusher 式保留：同槽（冒号前标签）多条时——
/// 当前值（active 中最新）必保；历史层带标记保（过去式问题要用）；
/// 异常值（否定极性或数字与同槽当前值不同）保；其余同值/近重复
/// 折叠。max_lines 为保留上限，超限按 当前>异常>历史>边界 优先级裁。
/// 确定性：同输入同输出，不调模型。
pub fn crush_entries(entries: &[EntryView], max_lines: usize) -> CrushReport {
    // 同槽当前值：active 中 last_turn 最大（并列取 importance 大）
    let mut current_id: std::collections::HashMap<String, String> = Default::default();
    for e in entries.iter().filter(|e| e.state == "active") {
        let slot = slot_label(&e.content);
        let better = match current_id.get(&slot) {
            None => true,
            Some(id) => entries
                .iter()
                .find(|x| &x.id == id)
                .is_some_and(|cur| (e.last_turn, e.importance) > (cur.last_turn, cur.importance)),
        };
        if better {
            current_id.insert(slot, e.id.clone());
        }
    }
    let current_value: std::collections::HashMap<String, String> = entries
        .iter()
        .filter(|e| current_id.values().any(|id| id == &e.id))
        .map(|e| (slot_label(&e.content), value_part(&e.content).to_string()))
        .collect();

    let mut scored: Vec<(u8, CrushDecision)> = Vec::new();
    let mut seen_values: std::collections::HashSet<String> = Default::default();
    for (i, e) in entries.iter().enumerate() {
        let slot = slot_label(&e.content);
        let val = value_part(&e.content);
        let is_current = current_id.get(&slot) == Some(&e.id);
        let cur_val = current_value.get(&slot).map(String::as_str).unwrap_or("");
        let anomaly = !is_current
            && e.state == "active"
            && (has_negation(val) != has_negation(cur_val)
                || (!digits_of(val).is_empty() && digits_of(val) != digits_of(cur_val)));
        let dup_key = format!("{slot}|{val}");
        let (prio, kept, reason) = if is_current {
            (0, true, "current")
        } else if anomaly {
            (1, true, "anomaly")
        } else if e.state != "active" {
            (2, true, "history")
        } else if i == 0 || i + 1 == entries.len() {
            (3, true, "boundary")
        } else if !seen_values.insert(dup_key) {
            (4, false, "folded_duplicate")
        } else {
            // 同槽非当前、非异常、非重复的普通旧值：低方差折叠，
            // 当前值已代表该槽（原文可经 CCR 回取，不丢证据）。
            (4, false, "folded_duplicate")
        };
        if kept {
            seen_values.insert(format!("{slot}|{val}"));
        }
        scored.push((
            prio,
            CrushDecision {
                entry_id: e.id.clone(),
                content: e.content.clone(),
                kept,
                reason: reason.into(),
            },
        ));
    }
    // 超限裁剪：优先级高（数字小）先保
    let mut kept_idx: Vec<usize> = scored
        .iter()
        .enumerate()
        .filter(|(_, (_, d))| d.kept)
        .map(|(i, _)| i)
        .collect();
    kept_idx.sort_by_key(|&i| scored[i].0);
    for &i in kept_idx.iter().skip(max_lines) {
        scored[i].1.kept = false;
        scored[i].1.reason = "over_limit".into();
    }
    let decisions: Vec<CrushDecision> = scored.into_iter().map(|(_, d)| d).collect();
    let kept = decisions.iter().filter(|d| d.kept).count();
    CrushReport {
        folded: decisions.len() - kept,
        kept,
        decisions,
    }
}

// ---------- 失败挖规则候选 ----------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FailureCase {
    pub question: String,
    pub expected: String,
    pub got: String,
    /// 答题时注入文本是否含期望值（区分注入缺失 vs 模型选错）。
    pub injection_contained_expected: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuleCandidate {
    /// expired_as_current / conflict_middle / owner_leak /
    /// ironic_reversal / injection_missing / answer_selection
    pub kind: String,
    pub suggestion: String,
    pub evidence_question: String,
    /// 恒 pending_review：候选永不自动生效，人工审核后才入库。
    pub status: String,
}

fn is_past_question(q: &str) -> bool {
    ["以前", "原来", "曾经", "之前", "过去"]
        .iter()
        .any(|w| q.contains(w))
}

/// 失败样本 → 规则候选（确定性分类）。同类合并计数写进建议，
/// 每类一条候选、附首个证据问题。宁可少记：候选不自动改抽取。
pub fn mine_failure_rules(cases: &[FailureCase]) -> Vec<RuleCandidate> {
    let mut by_kind: std::collections::BTreeMap<&str, (usize, &FailureCase)> = Default::default();
    for c in cases {
        if c.got.contains(&c.expected) {
            continue; // 答对不挖
        }
        let kind = if !c.injection_contained_expected {
            "injection_missing"
        } else if is_past_question(&c.question) {
            "expired_as_current"
        } else if c.question.contains("才怪") || c.got.contains("才怪") {
            "ironic_reversal"
        } else if c.question.contains("喜欢") || c.question.contains("颜色") {
            "conflict_middle"
        } else {
            "answer_selection"
        };
        let e = by_kind.entry(kind).or_insert((0, c));
        e.0 += 1;
    }
    by_kind
        .into_iter()
        .map(|(kind, (n, first))| RuleCandidate {
            kind: kind.into(),
            suggestion: match kind {
                "injection_missing" => {
                    format!("{n} 例注入未含期望值：查抽取覆盖/预算裁剪，勿先改答题侧")
                }
                "expired_as_current" => {
                    format!("{n} 例过去式问题答错：查历史层标记与当前值置顶")
                }
                "ironic_reversal" => {
                    format!("{n} 例反转句极性疑似抽反：查「负向+才怪+正向」抽取规则")
                }
                "conflict_middle" => {
                    format!("{n} 例冲突槽选中间档：查同源影子抑制与当前值标记")
                }
                _ => format!("{n} 例注入含期望仍答错：模型选择问题，记忆侧不改规则"),
            },
            evidence_question: first.question.clone(),
            status: "pending_review".into(),
        })
        .collect()
}

// ---------- 计量 holdout ----------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeterSample {
    /// 分流键（题 id/问题文本），hash 确定性分对照组。
    pub key: String,
    pub hit: bool,
    pub injected_tokens: usize,
    /// 不注入记忆时的基线 Token（全量历史等），算节省用。
    pub baseline_tokens: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeteringReport {
    pub treatment_n: usize,
    pub holdout_n: usize,
    pub treatment_hit_rate: f64,
    pub holdout_hit_rate: f64,
    /// 命中率差（treatment - holdout）。
    pub lift: f64,
    /// lift 的 95% 置信区间半宽（正态近似）；样本不足为 None。
    pub ci95_half_width: Option<f64>,
    /// measured=对照组够量（>=30）/ estimated=不够量只作估算，
    /// 不得当实测宣称（headroom 诚实计量）。
    pub label: String,
    pub avg_injected_tokens: f64,
    pub avg_saved_tokens: f64,
}

/// 确定性 holdout 计量：key hash % 10 < holdout_pct/10 进对照组
/// （对照组语义由调用方定义，如不注入/旧策略；本函数只分流算账）。
pub fn metering_report(samples: &[MeterSample], holdout_pct: u32) -> MeteringReport {
    let pct = holdout_pct.min(90);
    let (mut t, mut h): (Vec<&MeterSample>, Vec<&MeterSample>) = (Vec::new(), Vec::new());
    for s in samples {
        if (fnv1a64(&s.key) % 100) < pct as u64 {
            h.push(s);
        } else {
            t.push(s);
        }
    }
    let rate = |v: &[&MeterSample]| {
        if v.is_empty() {
            0.0
        } else {
            v.iter().filter(|s| s.hit).count() as f64 / v.len() as f64
        }
    };
    let (tr, hr) = (rate(&t), rate(&h));
    let ci = if t.len() >= 30 && h.len() >= 30 {
        let se = (tr * (1.0 - tr) / t.len() as f64 + hr * (1.0 - hr) / h.len() as f64).sqrt();
        Some(1.96 * se)
    } else {
        None
    };
    let avg = |f: &dyn Fn(&MeterSample) -> usize| {
        if samples.is_empty() {
            0.0
        } else {
            samples.iter().map(|s| f(s) as f64).sum::<f64>() / samples.len() as f64
        }
    };
    MeteringReport {
        treatment_n: t.len(),
        holdout_n: h.len(),
        treatment_hit_rate: tr,
        holdout_hit_rate: hr,
        lift: tr - hr,
        ci95_half_width: ci,
        label: if ci.is_some() {
            "measured".into()
        } else {
            "estimated".into()
        },
        avg_injected_tokens: avg(&|s| s.injected_tokens),
        avg_saved_tokens: avg(&|s| s.baseline_tokens.saturating_sub(s.injected_tokens)),
    }
}
