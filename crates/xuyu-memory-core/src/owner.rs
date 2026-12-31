//! PR-002：owner 归属推断 + 召回硬过滤。
//!
//! 归属是硬约束不是加权分：默认只注入 user / assistant 事实；
//! 第三方事实仅当查询明确指向该第三方（称谓或他/她指代）才展开；
//! unknown 永不注入。宁可少记/少注，不要把别人的事实当用户的。

use crate::domain::EntityId;
use crate::memory::{fact_is_ai_subject, Entry};

pub const RELATION_NOUNS: &[&str] = &[
    "女朋友","男朋友","未婚妻","未婚夫","老婆","老公","妻子","丈夫","妈妈","爸爸",
    "母亲","父亲","哥哥","姐姐","弟弟","妹妹","爷爷","奶奶","外公","外婆","姥爷",
    "姥姥","儿子","女儿","闺蜜","室友","同事","老板","上司","朋友","同学","邻居",
    "对象","媳妇","嫂子","姐夫","弟妹","妹夫","堂哥","堂姐","表哥","表姐","表弟",
    "表妹","叔叔","阿姨","舅舅","姑姑","公司","听说",
];

/// 从条目形态推断 owner（旧数据无 owner 字段时的确定性推断）：
/// - AI自述/AI· 前缀 → assistant
/// - 「关系：<称谓>·…」→ person:<称谓>（高干扰守卫改标形态）
/// - 「关系：<称谓>叫<名>」是用户的人际事实 → user
/// - 内容以第三方称谓主语开头 → person:<称谓>
/// - 其余 → user（规则抽取的无前缀事实本就是用户事实）
pub fn infer_owner(category: &str, content: &str) -> EntityId {
    let text = content.trim();
    if fact_is_ai_subject(category, text) {
        return EntityId::assistant();
    }
    if let Some(rest) = text.strip_prefix("关系：") {
        if let Some((who, _)) = rest.split_once('·') {
            let who = who.trim();
            if !who.is_empty() {
                return EntityId(format!("person:{who}"));
            }
        }
        // 关系：妹妹喜欢苹果（无 · 分隔的改标形态）→ 第三方
        for noun in RELATION_NOUNS {
            if let Some(after) = rest.strip_prefix(noun) {
                if !after.starts_with('叫') && !after.is_empty() {
                    return EntityId(format!("person:{noun}"));
                }
            }
        }
        // 关系：妈妈叫王芳 —— 用户的人际事实
        return EntityId::user();
    }
    for noun in RELATION_NOUNS {
        if text.starts_with(noun) && text[noun.len()..].starts_with(['：', '·']) {
            return EntityId(format!("person:{noun}"));
        }
    }
    EntityId::user()
}

pub fn entry_owner(e: &Entry) -> EntityId {
    if !e.owner.trim().is_empty() {
        return EntityId(e.owner.trim().to_string());
    }
    infer_owner(&e.cat, &e.c)
}

/// 查询是否明确指向该第三方：含称谓本身，或含他/她/他们/她们指代，
/// 或泛指家人/朋友/同事等群体词。user/assistant 恒允许；unknown 恒拒绝。
pub fn query_allows_owner(query: &str, owner: &EntityId) -> bool {
    if owner.is_unknown() {
        return false;
    }
    if owner.0 == "user" || owner.0 == "assistant" {
        return true;
    }
    let who = owner.0.strip_prefix("person:").unwrap_or(&owner.0);
    if !who.is_empty() && query.contains(who) {
        return true;
    }
    // 指代明确指向第三方（多轮指代场景）
    if ["她", "他", "他们", "她们"].iter().any(|p| query.contains(p)) {
        return true;
    }
    // 群体泛指
    const GROUPS: &[&str] = &["家人", "家里人", "亲戚", "朋友们", "同事们"];
    if GROUPS.iter().any(|g| query.contains(g)) {
        return true;
    }
    false
}

pub fn entry_allowed_for_query(e: &Entry, query: &str) -> bool {
    query_allows_owner(query, &entry_owner(e))
}

pub fn content_allowed_for_query(category: &str, content: &str, query: &str) -> bool {
    query_allows_owner(query, &infer_owner(category, content))
}

/// 第三方事实谓词：称谓作主语 + 这些谓词 = 该第三方的事实。
/// 「妈妈叫王芳」是用户的人际事实（叫不在表内），不算第三方事实。
const FACT_PREDICATES: &[&str] = &[
    "喜欢", "爱吃", "爱喝", "讨厌", "过敏", "住在", "居住", "工作", "学习",
    "生日", "职业", "怕", "想要", "觉得", "认为", "吃", "喝", "是", "在",
    "·", "：", "的",
];

/// 在一个分句里找第三方主语称谓：「(我)妹妹喜欢…」「朋友对花生过敏」
/// 「妹妹的生日…」「关系：妹妹·…」。称谓须在分句前部作主语，
/// 谓词紧随（允许「对/很/也/最/不」等短副词间隔）。
pub fn third_party_subject(segment: &str) -> Option<&'static str> {
    let seg = segment.trim().trim_start_matches(['[', '【']);
    // 去掉注入行标签 [原文·活跃3] / [标题·核心] 与「关系：」前缀
    let seg = match seg.find(']') {
        Some(i) if seg.starts_with('[') => seg[i + 1..].trim(),
        _ => seg,
    };
    let seg = seg.strip_prefix("关系：").unwrap_or(seg);
    let seg = seg
        .strip_prefix("我的")
        .or_else(|| seg.strip_prefix('我'))
        .unwrap_or(seg);
    for noun in RELATION_NOUNS {
        if *noun == "听说" || *noun == "公司" {
            continue;
        }
        if let Some(after) = seg.strip_prefix(noun) {
            // 「朋友对花生过敏」：对 + 对象 + 过敏/喜欢
            if after.starts_with('对')
                && ["过敏", "喜欢", "讨厌", "怕"].iter().any(|p| after.contains(p))
            {
                return Some(noun);
            }
            let after = after.trim_start_matches(['很', '也', '最', '不', '都', '还']);
            if FACT_PREDICATES.iter().any(|p| after.starts_with(p)) {
                return Some(noun);
            }
        }
    }
    None
}

/// 自由文本（raw 原文 / summary 摘要 / 标题卡行）owner 硬过滤：
/// 任一分句含第三方主语事实且查询未明确指向该第三方 → 整段不注入。
/// 宁可少注（混合分句整段丢弃），不让第三方事实经 raw/summary 绕过。
pub fn free_text_allowed_for_query(text: &str, query: &str) -> bool {
    for segment in text.split(['。', '；', ';', '，', ',', '、', '\n']) {
        if let Some(noun) = third_party_subject(segment) {
            let owner = EntityId(format!("person:{noun}"));
            if !query_allows_owner(query, &owner) {
                return false;
            }
        }
    }
    true
}

/// 规则侧独立识别证据主体（LLM owner 交叉验证用，P0）：
/// - 第三方称谓主语 → person:<称谓>
/// - 「我…」→ 说话者（user/assistant 按 speaker_hint）
/// - 无主语 / 他她指代 / 无法确定 → None（进 unknown/review，不强行归属）
pub fn rule_owner_of_evidence(evidence: &str, speaker_hint: &str) -> Option<EntityId> {
    let ev = evidence.trim();
    if ev.is_empty() {
        return None;
    }
    for segment in ev.split(['。', '；', ';', '，', ',', '、', '\n']) {
        if let Some(noun) = third_party_subject(segment) {
            return Some(EntityId(format!("person:{noun}")));
        }
    }
    if ev.starts_with("AI·") || ev.starts_with("AI自述") {
        return Some(EntityId::assistant());
    }
    if ev.starts_with('我') {
        return Some(if speaker_hint == "assistant" {
            EntityId::assistant()
        } else {
            EntityId::user()
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn infer_owners() {
        assert_eq!(infer_owner("喜好", "喜好：粉色").0, "user");
        assert_eq!(infer_owner("AI自述", "AI·生日：6月6日").0, "assistant");
        assert_eq!(infer_owner("关系", "关系：妹妹·喜好：苹果").0, "person:妹妹");
        assert_eq!(infer_owner("关系", "关系：妈妈叫王芳").0, "user");
        assert_eq!(infer_owner("关系", "关系：朋友·过敏：花生").0, "person:朋友");
    }

    #[test]
    fn free_text_third_party_blocked_unless_queried() {
        assert!(!free_text_allowed_for_query("我妹妹喜欢芒果", "我喜欢什么水果"));
        assert!(!free_text_allowed_for_query("我朋友对花生过敏", "我对什么过敏"));
        assert!(!free_text_allowed_for_query("摘要：妹妹喜欢芒果，朋友对花生过敏", "我喜欢什么"));
        assert!(free_text_allowed_for_query("我妹妹喜欢芒果", "我妹妹喜欢什么"));
        assert!(free_text_allowed_for_query("我喜欢粉色", "我喜欢什么颜色"));
        assert!(free_text_allowed_for_query("关系：妈妈叫王芳", "我妈妈叫什么"));
        assert!(free_text_allowed_for_query("我和朋友去吃火锅", "我吃过什么"));
    }

    #[test]
    fn rule_owner_of_evidence_cross_check() {
        assert_eq!(rule_owner_of_evidence("我妹妹喜欢苹果", "user").unwrap().0, "person:妹妹");
        assert_eq!(rule_owner_of_evidence("我喜欢苹果", "user").unwrap().0, "user");
        assert_eq!(rule_owner_of_evidence("我生日是6月6日", "assistant").unwrap().0, "assistant");
        assert!(rule_owner_of_evidence("喜欢苹果", "user").is_none());
        assert!(rule_owner_of_evidence("她喜欢苹果", "user").is_none());
    }

    #[test]
    fn hard_filter_default_and_explicit() {
        let sister = EntityId("person:妹妹".into());
        assert!(!query_allows_owner("我喜欢什么", &sister), "默认不注入第三方");
        assert!(query_allows_owner("我妹妹喜欢什么", &sister));
        assert!(query_allows_owner("她喜欢什么", &sister));
        assert!(!query_allows_owner("她喜欢什么", &EntityId::unknown()));
        assert!(query_allows_owner("随便问", &EntityId::user()));
        assert!(query_allows_owner("随便问", &EntityId::assistant()));
    }
}
