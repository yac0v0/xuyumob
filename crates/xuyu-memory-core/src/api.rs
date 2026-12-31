//! 六动词 API：絮记对外的稳定接口面。
//!
//! record / recall / remember / forget / inspect / export+import。
//! 一切以 subject 为隔离根：每个动词必须显式传主体，API 层不存在
//! 跨主体读取入口（底层引擎的全局 current 指针路径不在此暴露）。

use std::path::Path;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::memory::{
    current_turn, decay, est_tokens, layer_name, rebuild_index, store_memory_layered, Entry,
    InMemoryStore, Memory, MemoryStore, TAU_ACTIVE, TAU_CORE, TAU_EPHEMERAL, TOKEN_BUDGET,
};
use crate::store_json::JsonFileMemoryStore;

pub struct Xuji {
    mem: Memory,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecordReport {
    pub subject: String,
    /// 本轮新抽取入库的记忆条数（本地规则，零 Token）。
    pub extracted: usize,
    pub total_entries: usize,
    pub raw_messages: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecallLine {
    pub text: String,
    /// 本地估算 Token（仅预算裁剪口径，非 API 真实 usage）。
    pub est_tokens: usize,
    /// anchor=核心锚点标题卡 / relevant=命中展开或标题卡填充。
    pub kind: String,
}

fn default_match_status() -> String {
    "unknown".into()
}

/// 无明确命中时注入首行的诚实边界声明。常驻锚点/标题卡是人格
/// 背景层，每轮都注入，与「查到了答案」是两回事：无答案查询
/// 此前与有答案查询返回逐字相同的注入，宿主/模型无从区分，
/// 返回条数冒充了命中。声明明说未找到、背景不构成答案。
pub const NO_MATCH_NOTICE: &str = "[记忆检索] 未找到与该问题明确相关的内容。以下条目是常驻背景，不构成对该问题的答案；若其中无明确答案，应明说没找到，不要推断。";

/// 未解决清单层的一项（Latent 四层的 open-loops 层，絮记此前整层缺失）：
/// 约定/承诺/计划/待办/提醒等尚未闭环事项，以及本次查询未命中的
/// 子问题。清单项不是已确认事实——计划/待办按「未解决」呈现，
/// 不得当作已发生/已生效事实引用。由活跃条目与原始对话确定性
/// 派生（不新增存储 schema，export/import 随 raw/条目自然携带），
/// 后续明确完成/取消的事项会被移出清单（见 collect_unresolved）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnresolvedItem {
    pub text: String,
    /// commitment（约定/承诺）/ plan（计划/打算）/ pending（待办/还没）
    /// / reminder（提醒）/ unanswered_query（本次查询未命中子问题）。
    pub kind: String,
    /// entry（活跃条目派生）/ raw（原始对话派生）/ query（本次查询）。
    pub source: String,
    /// 来源条目 id（source=entry 时），可 forget/retrieve_original。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecallReport {
    pub subject: String,
    /// 可直接拼进 system prompt 的注入文本。`match_status` 为
    /// `no_match` 时首行是未找到声明（见 [`NO_MATCH_NOTICE`]）。
    pub injection: String,
    pub lines: Vec<RecallLine>,
    pub est_tokens: usize,
    pub budget: usize,
    pub summaries: Vec<String>,
    /// 查询与注入的明确相关性判定（确定性规则，非语义保证）：
    /// - `matched`：至少一条注入行/摘要与问题明确同话题；
    /// - `partial`：多子问题查询部分命中、部分未命中，未命中
    ///   子问题列入 `unresolved`（kind=unanswered_query）且
    ///   `notice` 明示，不得用背景推断未命中部分；
    /// - `no_match`：记忆类问题，但注入中无明确相关内容，
    ///   常驻背景不构成答案，`notice` 非空且已注入首行；
    /// - `unknown`：指代含糊（如「还记得吗」「那个呢」），
    ///   无法判定，不冒充命中也不冒充没找到；
    /// - `not_applicable`：非记忆类输入（寒暄/通用问题），
    ///   或 Cache 模式常驻前缀（不做查询声明）。
    /// 判定宁可漏判为 unknown/no_match 软声明，不把无关条目
    /// 说成命中；`lines.len()` 是注入条数，永远不是命中证据。
    #[serde(default = "default_match_status")]
    pub match_status: String,
    /// 被判定与问题明确相关的注入行+摘要条数（不是注入总条数，
    /// 也不是答案正确性的证明）。
    #[serde(default)]
    pub matched_lines: usize,
    /// `no_match`/`partial` 时的未找到声明文本，其余状态为 None。
    #[serde(default)]
    pub notice: Option<String>,
    /// 未解决清单层：未闭环的约定/计划/待办/提醒 +
    /// 本次未命中子问题。`no_match`/`partial`/`unknown` 时清单
    /// 以 `[未解决] …` 行注入（kind=unresolved，预算内优先于
    /// 常驻背景）；`matched` 时只在报告字段呈现、不重复注入，
    /// 避免已命中的约定在注入里出现两次。清单项不是已确认事实。
    #[serde(default)]
    pub unresolved: Vec<UnresolvedItem>,
    /// 标题/摘要命中路由回取的原文块（与絮语「相关原文」同口径）：
    /// 问题与某条摘要/标题卡共享 ≥2 个关键词时，按共享词回查该主体
    /// 历史原文（上限 6 条/约 1200 字），细节以原文为准。单独成字段、
    /// 不并入 `injection`（不占三层预算，宿主作为易变段自行注入）；
    /// 未命中/原文已清理为 None，不捏造。经 owner 硬过滤与删除墓碑。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recalled_originals: Option<RoutedOriginals>,
}

/// 标题/摘要命中路由回取结果：命中的标题/摘要、共享关键词与原文行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoutedOriginals {
    /// 命中的摘要文本或记忆标题卡。
    pub matched: String,
    /// summary（摘要命中）/ title（标题卡命中）。
    pub kind: String,
    pub keywords: Vec<String>,
    /// 原文行（角色+原文，单条截 300 字）。
    pub sources: Vec<SourceView>,
    /// 可直接注入的原文块（「- 用户：…」逐行）。
    pub text: String,
}

/// 记忆分层统计（与絮语 memory_stats 同口径）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryStats {
    pub subject: String,
    pub core_anchors: usize,
    pub active: usize,
    pub ephemeral: usize,
    pub summaries: usize,
    pub raw_messages: usize,
}

/// 清空记忆结果（与絮语 clear_memory_layers 同口径，保留 persona）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClearMemoryReport {
    pub entries: usize,
    pub summaries: usize,
    pub raw_messages: usize,
}

/// 摘要重生成结果（与絮语 regenerate_summary 同口径，本地零 Token）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegenerateSummaryReport {
    /// 本次新生成的摘要条数（0 = 无可摘要对话，旧摘要保留不动）。
    pub created: usize,
    /// 参与抽取的消息条数。
    pub messages: usize,
}

/// recall 可调项：三层预算 / 摘要 Token 上限 / 摘要条数上限，
/// 与絮语 settings 三键同口径（600/200/50 默认）。
#[derive(Debug, Clone, Copy)]
pub struct RecallOptions {
    pub budget: Option<usize>,
    pub summary_token_budget: usize,
    pub summary_max_count: usize,
}

impl Default for RecallOptions {
    fn default() -> Self {
        Self {
            budget: None,
            summary_token_budget: crate::memory::SUMMARY_TOKEN_BUDGET,
            summary_max_count: crate::memory::SUMMARY_MAX_COUNT_DEFAULT,
        }
    }
}

/// 条目来源原文（溯源）：来源消息 id + 角色 + 原文。
/// 原文已被轮转清理时 text 为空串，id 仍保留可查。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceView {
    pub id: i64,
    pub role: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EntryView {
    pub id: String,
    pub title: String,
    pub content: String,
    pub category: String,
    pub layer: String,
    pub importance: i32,
    /// active / superseded（被新值替代进历史层）/ expired（临时
    /// 状态到期进历史层）。历史层不作当前事实注入，过去式问题
    /// 带 [已过期] 标记注入。
    pub state: String,
    /// 临时状态有效期截止轮次（0=无期限）。
    #[serde(default)]
    pub valid_until: i64,
    /// 进入历史层轮次（0=仍为当前事实）。
    #[serde(default)]
    pub expired_at: i64,
    pub src_ids: Vec<i64>,
    /// 存储权重 w（LTP 强化时重置为 1）。
    #[serde(default = "one_f64")]
    pub weight: f64,
    /// 当前衰减权重 decay(tau,k,last,cur)，注入评分口径，0–1。
    #[serde(default = "one_f64")]
    pub decay_weight: f64,
    /// 强化次数 k（被重复提及/命中晋升的计数）。
    #[serde(default)]
    pub reinforcements: u32,
    /// 创建时间戳（秒）。
    #[serde(default)]
    pub created_at: i64,
    /// 最近强化轮次（消息 id 时钟）。
    #[serde(default)]
    pub last_turn: i64,
    /// 来源原文列表（与 src_ids 对应）。
    #[serde(default)]
    pub sources: Vec<SourceView>,
    /// PR-002 owner 归属：user/assistant/person:<称谓>/unknown。
    #[serde(default)]
    pub owner: String,
    /// P1 落盘 Provenance（extractor/区间/confidence/event_id）。
    #[serde(default)]
    pub provenance: Vec<crate::domain::Provenance>,
}

/// 删除范围（P1 明确化）：事实遗忘 ≠ 原始数据擦除。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ForgetScope {
    /// 事实级遗忘：删条目/派生引用 + 墓碑，raw 原文保留可溯源。
    FactOnly,
    /// 原始擦除：另删来源 raw 消息，导出不含原文。
    EraseSource,
}

fn one_f64() -> f64 {
    1.0
}

/// CCR 原文回取结果：注入的标题卡是压缩版，这里给条目全文 +
/// 来源原文。raw 已轮转清理时 sources.text 为空并置 raw_available=false，
/// 不捏造原文。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OriginalView {
    pub entry_id: String,
    pub content: String,
    pub title: String,
    pub state: String,
    pub owner: String,
    pub sources: Vec<SourceView>,
    pub raw_available: bool,
    pub provenance: Vec<crate::domain::Provenance>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InspectReport {
    pub subject: String,
    pub entries: Vec<EntryView>,
    pub summaries: usize,
    pub raw_messages: usize,
}

fn entry_id(e: &Entry) -> String {
    // 内容寻址 id：类别+内容+来源。forget/inspect 共用，跨重启稳定。
    let mut h: u64 = 0xcbf29ce484222325;
    for b in format!("{}|{}|{:?}", e.cat, e.c, e.src_ids).bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

fn parse_layer(layer: &str) -> u8 {
    match layer.trim().to_ascii_lowercase().as_str() {
        "core" | "anchor" | "coreanchor" | "核心" | "锚点" | "核心锚点" => TAU_CORE,
        "ephemeral" | "temporary" | "临时" | "临时状态" => TAU_EPHEMERAL,
        _ => TAU_ACTIVE,
    }
}

// ---------------------------------------------------------------------------
// 诚实边界判定（Latent 四层思路落絮记）：人格/锚点是常驻层，
// 检索命中是另一回事。判定只回答「注入里有没有与问题明确同
// 话题的内容」，确定性规则、宁可 unknown 不冒充。
// ---------------------------------------------------------------------------

/// 查询槽位词 → 注入行中的同槽标记。槽位命中还须无未覆盖的
/// 具体话题（如「喜欢什么水果」只有颜色喜好不算命中）。
const SLOT_MARKERS: &[(&[&str], &[&str])] = &[
    (&["名字", "姓名", "叫什么"], &["设定", "叫"]),
    (&["生日", "出生"], &["生日", "出生"]),
    (&["年龄", "几岁"], &["年龄", "生日", "岁"]),
    (
        &["地址", "住址", "老家", "家乡", "住在", "住哪"],
        &["现状", "地点", "住在"],
    ),
    (
        &["工作", "职业", "做什么", "干什么"],
        &["工作", "职业", "做"],
    ),
    (
        &["喜欢", "喜好", "爱吃", "爱喝", "讨厌", "忌口", "过敏"],
        &["喜好", "喜欢", "不喜欢", "忌口", "过敏"],
    ),
    (&["约定", "约好", "计划"], &["约定", "计划"]),
    (&["电话", "手机", "联系方式"], &["电话", "手机", "联系"]),
    (&["邮箱", "邮件"], &["邮箱", "邮件"]),
    (
        &["学校", "大学", "专业"],
        &["学校", "大学", "专业", "教育", "读书"],
    ),
    (&["宠物"], &["宠物"]),
    (&["血型"], &["血型"]),
];

/// 泛槽位话题：单独共享不算明确命中（须无其他未覆盖具体话题）。
const GENERIC_TOPICS: &[&str] = &["喜欢", "讨厌", "工作", "学习", "生活", "东西", "事情"];

fn topic_bigrams(query: &str) -> Vec<String> {
    const STOP: &str = "的了吗呢吧啊我你他她它我们你们么哪是还就也都很时什";
    const EXCLUDE: &[&str] = &[
        "什么", "哪里", "多少", "怎么", "为什", "时候", "记得", "说过", "以前", "原来", "曾经",
        "之前", "上次", "当时", "从前", "知道", "告诉", "回答", "问题", "请问", "一下", "现在",
        "今天", "明天", "昨天", "那个", "这个", "真的", "帮忙", "还记", "后来", "然后", "继续",
        "平时", "通常", "一般", "经常", "总是", "偶尔", "比较", "特别", "非常",
    ];
    let chars: Vec<char> = query.chars().collect();
    let mut out: Vec<String> = Vec::new();
    for w in chars.windows(2) {
        if !w.iter().all(|c| ('\u{4e00}'..='\u{9fff}').contains(c)) {
            continue;
        }
        let bg: String = w.iter().collect();
        if bg.chars().any(|c| STOP.contains(c)) || EXCLUDE.contains(&bg.as_str()) {
            continue;
        }
        if !out.contains(&bg) {
            out.push(bg);
        }
    }
    out
}

/// 查询明确指向的第三方称谓（「我妈妈…」「妹妹的…」），
/// 陪同提及（「和朋友约定」）不算指向。
fn queried_relations(query: &str) -> Vec<&'static str> {
    crate::owner::RELATION_NOUNS
        .iter()
        .copied()
        .filter(|noun| *noun != "公司" && *noun != "听说")
        .filter(|noun| {
            query.contains(&format!("我{noun}"))
                || query.contains(&format!("我的{noun}"))
                || query.contains(&format!("{noun}的"))
                || ["喜欢", "工作", "生日", "叫", "住", "是", "过敏", "讨厌"]
                    .iter()
                    .any(|p| query.contains(&format!("{noun}{p}")))
        })
        .collect()
}

fn line_matches(query: &str, topics: &[String], line: &str) -> bool {
    // 方向门：问 AI 自己的事，用户事实不算命中，反之亦然。
    let ai_line = line.contains("AI·") || line.contains("AI自述");
    let asks_ai = query.contains('你') && !query.contains('我');
    let asks_user = query.contains('我') && !query.contains('你');
    if (asks_ai && !ai_line) || (asks_user && ai_line) {
        return false;
    }
    // 归属门：问妈妈的工作，用户的「工作：…」不算命中。
    for noun in queried_relations(query) {
        if !line.contains(noun) {
            return false;
        }
    }
    let shared: Vec<&String> = topics
        .iter()
        .filter(|t| line.contains(t.as_str()))
        .collect();
    let uncovered: Vec<&String> = topics
        .iter()
        .filter(|t| !line.contains(t.as_str()))
        .collect();
    // 槽位门：问题问了某槽位，行里须有同槽标记
    //（「妈妈喜欢什么」对「关系：妈妈叫王芳」不算命中）。
    let mut slot_covered: Vec<&str> = Vec::new();
    for (words, markers) in SLOT_MARKERS {
        if let Some(w) = words.iter().find(|w| query.contains(**w)) {
            if !markers.iter().any(|m| line.contains(m)) {
                return false;
            }
            slot_covered.push(w);
        }
    }
    // 具体话题直接共享 = 明确命中。
    if shared.iter().any(|t| !GENERIC_TOPICS.contains(&t.as_str())) {
        return true;
    }
    // 仅泛话题共享或仅槽位同槽：其余话题必须全被覆盖，
    // 否则是近失（如喜欢颜色 ≠ 喜欢水果）。
    let extra = uncovered.iter().any(|t| {
        !slot_covered.iter().any(|w| {
            t.as_str() == *w
                || t.contains(w)
                || w.contains(t.as_str())
                || t.chars().any(|c| w.contains(c))
        })
    });
    !extra && (!shared.is_empty() || !slot_covered.is_empty())
}

/// 单子问题判定：None=非记忆类/指代含糊（不参与 partial 统计），
/// Some(命中行下标集, 命中摘要数)。
fn clause_match(
    clause: &str,
    lines: &[RecallLine],
    summaries: &[String],
) -> Option<(Vec<usize>, usize)> {
    let topics = topic_bigrams(clause);
    let slot_cue = SLOT_MARKERS
        .iter()
        .any(|(words, _)| words.iter().any(|w| clause.contains(w)));
    let memory_cue = clause.contains('我')
        || clause.contains("记得")
        || clause.contains("说过")
        || clause.contains("约定")
        || !queried_relations(clause).is_empty()
        || slot_cue;
    if !memory_cue || topics.is_empty() {
        return None;
    }
    let idx: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| line_matches(clause, &topics, &l.text))
        .map(|(i, _)| i)
        .collect();
    let sum = summaries
        .iter()
        .filter(|s| line_matches(clause, &topics, s))
        .count();
    Some((idx, sum))
}

/// 多子问题切分（「生日是哪天，我的血型是什么」）。单子问题返回
/// 原查询一项，判定口径与此前逐字一致。
fn split_clauses(query: &str) -> Vec<String> {
    let mut parts: Vec<String> = Vec::new();
    for seg in query.split(['，', ',', '、', '；', ';', '？', '?']) {
        let mut rest = seg.trim();
        loop {
            let cut = ["还有", "以及", "另外"]
                .iter()
                .filter_map(|w| rest.find(w).map(|i| (i, w.len())))
                .filter(|(i, _)| *i > 0)
                .min();
            match cut {
                Some((i, len)) => {
                    let (head, tail) = rest.split_at(i);
                    if !head.trim().is_empty() {
                        parts.push(head.trim().to_string());
                    }
                    rest = tail[len..].trim();
                }
                None => break,
            }
        }
        if !rest.is_empty() {
            parts.push(rest.to_string());
        }
    }
    if parts.is_empty() {
        vec![query.to_string()]
    } else {
        parts
    }
}

/// 返回 (match_status, matched_lines, 未命中子问题)。
/// 此前多子问题整句判定：槽位门任一子问题不满足即整句 no_match，
/// 已命中的子问题也被报未找到（partial 整层缺失）。现逐子问题
/// 判定：全命中 matched、全未命中 no_match、混合 partial。
fn assess_match(
    query: &str,
    lines: &[RecallLine],
    summaries: &[String],
) -> (String, usize, Vec<String>) {
    let clauses = split_clauses(query);
    let judged: Vec<(String, Vec<usize>, usize)> = clauses
        .into_iter()
        .filter_map(|c| clause_match(&c, lines, summaries).map(|(i, s)| (c, i, s)))
        .collect();
    if judged.is_empty() {
        // 与此前口径一致：无记忆线索 not_applicable，指代含糊 unknown。
        let slot_cue = SLOT_MARKERS
            .iter()
            .any(|(words, _)| words.iter().any(|w| query.contains(w)));
        let memory_cue = query.contains('我')
            || query.contains("记得")
            || query.contains("说过")
            || query.contains("约定")
            || !queried_relations(query).is_empty()
            || slot_cue;
        return if memory_cue {
            ("unknown".into(), 0, Vec::new())
        } else {
            ("not_applicable".into(), 0, Vec::new())
        };
    }
    let mut matched_idx: Vec<usize> = Vec::new();
    let mut matched_sum = 0usize;
    let mut unanswered: Vec<String> = Vec::new();
    for (clause, idx, sum) in &judged {
        if idx.is_empty() && *sum == 0 {
            unanswered.push(clause.clone());
        } else {
            for i in idx {
                if !matched_idx.contains(i) {
                    matched_idx.push(*i);
                }
            }
            matched_sum += sum;
        }
    }
    let matched_lines = matched_idx.len() + matched_sum;
    if unanswered.is_empty() {
        ("matched".into(), matched_lines, unanswered)
    } else if matched_lines == 0 {
        ("no_match".into(), 0, unanswered)
    } else {
        ("partial".into(), matched_lines, unanswered)
    }
}

// ---------------------------------------------------------------------------
// 未解决清单层派生：活跃条目（约定/承诺/计划/待办标记）+ 原始对话
// 中的显式 open-loop（计划/打算/还没/提醒我…）。计划类此前被
// 「不确定不确认为事实」整段丢弃——作为事实丢弃是对的，但作为
// 未解决事项整层消失是缺口：清单层以未解决身份呈现，不冒充事实。
// ---------------------------------------------------------------------------

const OPEN_LOOP_MARKERS: &[(&str, &str)] = &[
    ("提醒我", "reminder"),
    ("记得提醒", "reminder"),
    ("待办", "pending"),
    ("还没", "pending"),
    ("尚未", "pending"),
    ("没来得及", "pending"),
    ("计划", "plan"),
    ("打算", "plan"),
    ("下次要", "plan"),
    ("回头要", "plan"),
];

const COMPLETION_MARKERS: &[&str] = &[
    "已经",
    "搞定了",
    "完成了",
    "取消了",
    "不用了",
    "解决了",
    "去过了",
    "买好了",
    "交好了",
];

fn shared_bigrams(a: &str, b: &str) -> usize {
    topic_bigrams(a)
        .iter()
        .filter(|t| b.contains(t.as_str()))
        .count()
}

/// 后续原始消息是否明确闭环了该事项（完成标记 + 话题重叠）。
/// 保守口径：无话题重叠的「已经好了」不误杀清单项。
fn is_resolved_after(sess: &crate::memory::SessionMemory, after_id: i64, text: &str) -> bool {
    sess.raw.iter().any(|m| {
        m.id > after_id
            && m.r == "user"
            && COMPLETION_MARKERS.iter().any(|w| m.c.contains(w))
            && shared_bigrams(text, &m.c) >= 1
    })
}

fn collect_unresolved(xuji: &Xuji, subject: &str) -> Vec<UnresolvedItem> {
    xuji.mem.mutate_session(subject, |sess| {
        let cur = current_turn(sess);
        let mut items: Vec<UnresolvedItem> = Vec::new();
        // (a) 活跃条目：约定/承诺/计划类别或待办标记。历史层
        // （superseded/expired）是已闭环/已替代，不进清单。
        for e in &sess.mem {
            if e.is_history() || (e.valid_until > 0 && cur > e.valid_until) {
                continue;
            }
            let kind = if ["承诺", "约定"].contains(&e.cat.as_str())
                || e.c.starts_with("约定：")
                || e.c.starts_with("承诺：")
            {
                Some("commitment")
            } else if e.cat == "计划" || e.c.starts_with("计划：") {
                Some("plan")
            } else if e.cat == "待办"
                || e.c.starts_with("待办：")
                || ["还没", "尚未", "未完成"].iter().any(|w| e.c.contains(w))
            {
                Some("pending")
            } else {
                None
            };
            let Some(kind) = kind else { continue };
            if items.iter().any(|i: &UnresolvedItem| i.text == e.c) {
                continue;
            }
            let after = e.src_ids.iter().max().copied().unwrap_or(0);
            if after > 0 && is_resolved_after(sess, after, &e.c) {
                continue;
            }
            items.push(UnresolvedItem {
                text: e.c.clone(),
                kind: kind.into(),
                source: "entry".into(),
                entry_id: Some(entry_id(e)),
            });
        }
        // (b) 原始对话 open-loop：仅 user 角色、显式标记、非假设/
        // 非疑问/非第三方主语；删除墓碑命中的不复活。
        for m in &sess.raw {
            if m.r != "user" {
                continue;
            }
            for seg in m.c.split(['，', ',', '。', '；', ';', '！', '!']) {
                let seg = seg.trim();
                if seg.chars().count() < 4 || seg.ends_with('吗') || seg.contains('？') {
                    continue;
                }
                if ["如果", "要是", "假如", "梦到", "梦见"]
                    .iter()
                    .any(|w| seg.starts_with(w))
                {
                    continue;
                }
                // 闭环句本身不是 open-loop（「大理旅行计划取消了」
                // 含计划标记，但它是完成事件）。
                if COMPLETION_MARKERS.iter().any(|w| seg.contains(w)) && !seg.contains("还没") {
                    continue;
                }
                // 第三方主语的计划不冒充用户清单（「我妹妹计划…」）。
                let third_party = crate::owner::RELATION_NOUNS.iter().any(|noun| {
                    *noun != "公司"
                        && (seg.starts_with(&format!("我{noun}"))
                            || seg.starts_with(&format!("我的{noun}"))
                            || seg.starts_with(noun))
                });
                if third_party {
                    continue;
                }
                let Some((_, kind)) = OPEN_LOOP_MARKERS.iter().find(|(w, _)| seg.contains(w))
                else {
                    continue;
                };
                if sess
                    .deleted
                    .iter()
                    .any(|d| d.chars().count() >= 2 && seg.contains(d.as_str()))
                {
                    continue;
                }
                // 与已有清单项话题高度重叠 = 同一事项，不重复列。
                if items.iter().any(|i| shared_bigrams(&i.text, seg) >= 2) {
                    continue;
                }
                if is_resolved_after(sess, m.id, seg) {
                    continue;
                }
                let text: String = seg.chars().take(60).collect();
                items.push(UnresolvedItem {
                    text,
                    kind: (*kind).into(),
                    source: "raw".into(),
                    entry_id: None,
                });
            }
        }
        items.truncate(8);
        items
    })
}

impl Default for Xuji {
    fn default() -> Self {
        Self::in_memory()
    }
}

impl Xuji {
    pub fn in_memory() -> Self {
        Self {
            mem: Memory::with_store(InMemoryStore::new()),
        }
    }

    /// JSON 文件存储：<data_dir>/memory/<subject>/…（原子写，主体目录隔离）。
    pub fn with_json_dir(data_dir: impl AsRef<Path>) -> Self {
        let store: Arc<dyn MemoryStore> =
            Arc::new(JsonFileMemoryStore::new(data_dir.as_ref().to_path_buf()));
        Self {
            mem: Memory::with_store(store),
        }
    }

    pub fn with_store(store: Arc<dyn MemoryStore>) -> Self {
        Self {
            mem: Memory::with_store(store),
        }
    }

    /// 记录一轮对话文本，本地抽取事实入库（零 Token，不调 LLM）。
    pub fn record(&self, subject: &str, role: &str, text: &str) -> RecordReport {
        let (before, total, raw_messages) = self.mem.record_for_count(subject, role, text);
        RecordReport {
            subject: subject.to_string(),
            extracted: total.saturating_sub(before),
            total_entries: total,
            raw_messages,
        }
    }

    /// 按用户配置记录：默认 `RuleOnly`（零 Token）永不调用
    /// provider，哪怕宿主误传了 provider；`LlmAssisted` 还须
    /// 配置了用户自备模型（[`ExtractionConfig::llm`]）且注入
    /// provider，三者齐备才真调 LLM。跳过时 stats.skipped=true、
    /// llm_calls=0。宿主把开关/模型选择存自己的设置里，每轮
    /// 传配置进来——核不内置供应商、不保存 Key。
    ///
    /// [`ExtractionConfig::llm`]: crate::extraction::ExtractionConfig
    pub fn record_configured<P: crate::extraction::LlmProvider>(
        &self,
        subject: &str,
        role: &str,
        text: &str,
        config: &crate::extraction::ExtractionConfig,
        provider: Option<P>,
    ) -> (RecordReport, crate::extraction_llm::LlmStats) {
        use crate::extraction::ExtractionMode;
        match (config.effective_mode(), provider) {
            (ExtractionMode::LlmAssisted, Some(p)) => {
                self.record_llm_assisted(subject, role, text, p)
            }
            _ => {
                let report = self.record(subject, role, text);
                let stats = crate::extraction_llm::LlmStats {
                    skipped: true,
                    ..Default::default()
                };
                (report, stats)
            }
        }
    }

    /// LLM 混合抽取（调用本函数即显式开启；默认 record() 零 Token，
    /// 带开关的宿主应走 [`Self::record_configured`]）。
    /// 规则先行入库，LLM 只提候选，经确定性裁决后走既有冲突槽位提交；
    /// LLM 失败回退规则结果，不阻塞、不丢已入库事实。候选类型上
    /// 没有 id/subject/status/删除字段，模型输出里塞这些字段会被
    /// 解析层忽略，归属/覆盖/删除/生效全由核内确定性规则决定。
    pub fn record_llm_assisted<P: crate::extraction::LlmProvider>(
        &self,
        subject: &str,
        role: &str,
        text: &str,
        provider: P,
    ) -> (RecordReport, crate::extraction_llm::LlmStats) {
        let report = self.record(subject, role, text);
        let mut stats = crate::extraction_llm::LlmStats::default();
        // P1：绑定刚落盘的原始事件 id，Provenance 不再丢失来源。
        let event_id = self.mem.mutate_session(subject, |sess| {
            sess.raw.iter().rev().find(|m| m.c == text).map(|m| m.id)
        });
        let input = crate::extraction::ExtractionInput {
            text: text.to_string(),
            event_id,
            speaker_hint: role.to_string(),
        };
        let extractor = crate::extraction_llm::LlmExtractor { provider };
        stats.llm_calls = 1;
        let (result, latency) = crate::extraction_llm::timed_extract(&extractor, &input);
        stats.llm_latency_ms = latency;
        match result {
            Ok(cands) => {
                stats.candidates = cands.len();
                let (accepted, rejected) = crate::extraction_llm::adjudicate(cands, &input);
                stats.rejected = rejected;
                stats.accepted = accepted.len();
                if !accepted.is_empty() {
                    self.mem.mutate_session(subject, |sess| {
                        let cur = current_turn(sess);
                        for c in &accepted {
                            let (cat, content) = candidate_to_entry(c);
                            store_memory_layered(
                                sess,
                                subject,
                                &cat,
                                &content,
                                c.importance,
                                crate::memory::TAU_ACTIVE,
                                cur,
                                event_id,
                            );
                            // P1：Provenance 落盘到条目（去重命中已有
                            // 规则条目时合并来源），owner 以交叉验证
                            // 通过的 hint 为准，inspect 显示 LLM 来源。
                            if let Some(e) = sess
                                .mem
                                .iter_mut()
                                .rev()
                                .find(|e| !e.is_superseded() && e.cat == cat && e.c == content)
                            {
                                e.owner = c.owner_hint.0.clone();
                                for p in &c.provenance {
                                    if !e.prov.contains(p) {
                                        e.prov.push(p.clone());
                                    }
                                }
                                if let Some(id) = event_id {
                                    if !e.src_ids.contains(&id) {
                                        e.src_ids.push(id);
                                    }
                                }
                            }
                        }
                    });
                }
            }
            Err(_) => {
                stats.llm_failures = 1;
                stats.fell_back_to_rule = true;
            }
        }
        (report, stats)
    }

    /// 按预算装配注入文本 + 溯源账。budget 默认 600，钳制 200–2000。
    /// 返回的 injection/summaries 均经 owner 硬过滤；本接口不暴露
    /// recent_messages（原始历史未经 owner 过滤，见 MemoryContext）。
    pub fn recall(&self, subject: &str, query: &str, budget: Option<usize>) -> RecallReport {
        self.recall_with_options(
            subject,
            query,
            RecallOptions {
                budget,
                ..RecallOptions::default()
            },
        )
    }

    /// 带摘要 Token/条数上限的 recall（絮语 settings
    /// `memory.summary_token_budget` / `memory.summary_max_count`
    /// 同口径，钳制 0–1000 / 1–200）。
    pub fn recall_with_options(
        &self,
        subject: &str,
        query: &str,
        options: RecallOptions,
    ) -> RecallReport {
        let budget = options.budget.unwrap_or(TOKEN_BUDGET);
        let ctx = self.mem.context_with_budgets_and_count_for(
            subject,
            query,
            budget,
            options.summary_token_budget,
            options.summary_max_count,
        );
        let mut lines = Vec::new();
        for t in &ctx.core_anchors {
            lines.push(RecallLine {
                est_tokens: est_tokens(t),
                text: t.clone(),
                kind: "anchor".into(),
            });
        }
        for t in &ctx.relevant_memories {
            lines.push(RecallLine {
                est_tokens: est_tokens(t),
                text: t.clone(),
                kind: "relevant".into(),
            });
        }
        // 诚实边界：常驻锚点/标题卡每轮都注入，不等于查到了。
        // 无明确命中时把未找到声明放注入首行（模型看得见），
        // 预算内从尾部裁背景行给声明让位，总量仍 ≤ budget。
        let budget = crate::memory::clamp_token_budget(budget);
        let (match_status, matched_lines, unanswered) = assess_match(query, &lines, &ctx.summaries);
        // 未解决清单层：未闭环事项 + 本次未命中子问题。
        let mut unresolved = collect_unresolved(self, subject);
        if match_status == "no_match" || match_status == "partial" {
            for clause in &unanswered {
                unresolved.push(UnresolvedItem {
                    text: clause.clone(),
                    kind: "unanswered_query".into(),
                    source: "query".into(),
                    entry_id: None,
                });
            }
        }
        let notice = match match_status.as_str() {
            "no_match" => Some(NO_MATCH_NOTICE.to_string()),
            "partial" => Some(format!(
                "[记忆检索] 部分命中：以下子问题未找到明确相关内容：{}。常驻背景不构成对未命中部分的答案，应明说该部分没找到，不要推断。",
                unanswered.join("；")
            )),
            _ => None,
        };
        // 注入组装：声明首行，未解决清单紧随（无/部分命中与
        // unknown 时），常驻背景最后且预算内先裁背景。matched
        // 时清单只进报告字段，不与已注入的约定行重复。
        let mut head: Vec<RecallLine> = Vec::new();
        if let Some(n) = &notice {
            head.push(RecallLine {
                est_tokens: est_tokens(n),
                text: n.clone(),
                kind: "notice".into(),
            });
        }
        if match_status != "matched" && match_status != "not_applicable" {
            for item in unresolved
                .iter()
                .filter(|i| i.kind != "unanswered_query")
                .take(3)
            {
                let text = format!("[未解决] {}", item.text);
                // 同文背景行由清单行替代，不重复注入同一事项。
                lines.retain(|l| l.text != item.text);
                head.push(RecallLine {
                    est_tokens: est_tokens(&text),
                    text,
                    kind: "unresolved".into(),
                });
            }
        }
        let protected = head.len();
        head.append(&mut lines);
        lines = head;
        while lines.len() > protected.max(1)
            && lines.iter().map(|l| l.est_tokens).sum::<usize>() > budget
        {
            lines.pop();
        }
        let est: usize = lines.iter().map(|l| l.est_tokens).sum();
        let injection = lines
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        RecallReport {
            subject: subject.to_string(),
            injection,
            lines,
            est_tokens: est,
            budget,
            summaries: ctx.summaries,
            match_status,
            matched_lines,
            notice,
            unresolved,
            recalled_originals: self.recall_originals_for_query(subject, query),
        }
    }

    /// 双模式 recall（headroom CacheAligner）：
    /// - Cache：只注核心锚点标题卡，(类别,内容) 确定性排序，
    ///   无 query 易变段/摘要；同记忆状态任意 query 字节一致。
    /// - Token：既有 recall() 口径不变。
    /// 返回 (报告, 前缀哈希 hex)；cache 模式哈希跨 query 应恒等，
    /// 宿主可据此验 KV-cache 前缀未被易变段污染。
    pub fn recall_with_mode(
        &self,
        subject: &str,
        query: &str,
        budget: Option<usize>,
        mode: crate::headroom::RecallMode,
    ) -> (RecallReport, String) {
        match mode {
            crate::headroom::RecallMode::Token => {
                let r = self.recall(subject, query, budget);
                let h = format!("{:016x}", crate::headroom::fnv1a64(&r.injection));
                (r, h)
            }
            crate::headroom::RecallMode::Cache => {
                let budget = crate::memory::clamp_token_budget(budget.unwrap_or(TOKEN_BUDGET));
                let report = self.inspect(subject);
                let mut anchors: Vec<&EntryView> = report
                    .entries
                    .iter()
                    .filter(|e| e.layer == "CoreAnchor" && e.state == "active")
                    .collect();
                anchors.sort_by(|a, b| {
                    (a.category.as_str(), a.content.as_str())
                        .cmp(&(b.category.as_str(), b.content.as_str()))
                });
                let mut lines = Vec::new();
                let mut used = 0usize;
                for e in anchors {
                    let t = est_tokens(&e.title);
                    if used + t > budget {
                        continue;
                    }
                    used += t;
                    lines.push(RecallLine {
                        text: e.title.clone(),
                        est_tokens: t,
                        kind: "anchor".into(),
                    });
                }
                let injection = lines
                    .iter()
                    .map(|l| l.text.as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                let h = format!("{:016x}", crate::headroom::fnv1a64(&injection));
                (
                    RecallReport {
                        subject: subject.to_string(),
                        injection,
                        lines,
                        est_tokens: used,
                        budget,
                        summaries: Vec::new(),
                        // Cache 模式是常驻人格前缀，不做查询声明：
                        // 宿主不得把前缀条数当命中；要诚实边界
                        // 用 recall()/Token 模式的 match_status。
                        match_status: "not_applicable".into(),
                        matched_lines: 0,
                        notice: None,
                        // 清单层在报告字段呈现；注入保持常驻前缀
                        // 字节稳定，不因清单变化污染 KV-cache。
                        unresolved: collect_unresolved(self, subject),
                        // Cache 前缀不带易变原文段（字节稳定优先）。
                        recalled_originals: None,
                    },
                    h,
                )
            }
        }
    }

    /// CCR 原文回取：按 entry_id（inspect/recall 溯源给的 id）取
    /// 条目全文与来源原文。只作用于该主体，跨主体 id 查不到
    /// （隔离不因回取开洞）。
    pub fn retrieve_original(&self, subject: &str, entry_id_str: &str) -> Option<OriginalView> {
        let report = self.inspect(subject);
        report
            .entries
            .into_iter()
            .find(|e| e.id == entry_id_str)
            .map(|e| OriginalView {
                raw_available: e.sources.iter().any(|s| !s.text.is_empty()),
                entry_id: e.id,
                content: e.content,
                title: e.title,
                state: e.state,
                owner: e.owner,
                sources: e.sources,
                provenance: e.provenance,
            })
    }

    /// 标题/摘要命中路由回取原文（絮语 1.0.41 侧同名逻辑同步进核，
    /// 此前只在絮语壳层 SQL 实现、核内无此路由，宿主各写一份）。
    ///
    /// 路由：问题与某条摘要文本或记忆标题卡共享关键词（CJK 二元组/
    /// 英文词，至少 2 个命中）才触发，共享词最多者胜出，防日常寒暄
    /// 误触发。回取：先取命中条目 src_ids 指向的来源原文，再按共享词
    /// 回查历史原文（排除最近 30 条已在历史窗口内的），去重后上限
    /// 6 条/约 1200 字/单条截 300 字。零 Token 本地查询，主体隔离；
    /// 候选与原文均过 owner 硬过滤，删除墓碑命中的原文不回取。
    /// 字面匹配边界：同义改述（如摘要写「玉佩」、问题问「那块石头」）
    /// 共享词不足不触发，返回 None 明说未命中，不猜。
    pub fn recall_originals_for_query(
        &self,
        subject: &str,
        query: &str,
    ) -> Option<RoutedOriginals> {
        fn keywords(text: &str) -> Vec<String> {
            let mut out: Vec<String> = Vec::new();
            let chars: Vec<char> = text.chars().collect();
            for w in chars.windows(2) {
                if w.iter().all(|c| (*c as u32) >= 0x2e80) {
                    let k: String = w.iter().collect();
                    if !out.contains(&k) {
                        out.push(k);
                    }
                }
            }
            for word in text.split(|c: char| !c.is_ascii_alphanumeric()) {
                if word.len() >= 3 {
                    let k = word.to_lowercase();
                    if !out.contains(&k) {
                        out.push(k);
                    }
                }
            }
            out
        }
        let qk = keywords(query);
        if qk.len() < 2 {
            return None;
        }
        self.mem.mutate_session(subject, |sess| {
            // 候选：摘要文本 + 记忆标题卡（历史层不参与，旧值不路由）。
            let mut best: Option<(String, String, Vec<String>, Vec<i64>)> = None;
            let mut consider = |kind: &str, text: String, src_ids: Vec<i64>| {
                let hit: Vec<String> = qk
                    .iter()
                    .filter(|k| text.contains(k.as_str()))
                    .cloned()
                    .collect();
                if hit.len() >= 2 && best.as_ref().map(|b| hit.len() > b.2.len()).unwrap_or(true) {
                    best = Some((kind.to_string(), text, hit, src_ids));
                }
            };
            for e in sess.sum.iter().filter(|e| !e.is_history()) {
                if crate::owner::entry_allowed_for_query(e, query)
                    && crate::owner::free_text_allowed_for_query(&e.c, query)
                {
                    consider("summary", e.c.clone(), e.src_ids.clone());
                }
            }
            for e in sess.mem.iter().filter(|e| !e.is_history()) {
                if crate::owner::entry_allowed_for_query(e, query) {
                    consider("title", e.title_card(), e.src_ids.clone());
                }
            }
            let (kind, matched, mut hit, src_ids) = best?;
            hit.truncate(4);
            let recent_ids: std::collections::HashSet<i64> =
                sess.raw.iter().rev().take(30).map(|m| m.id).collect();
            let tombstoned = |text: &str| {
                sess.deleted
                    .iter()
                    .any(|d| d.chars().count() >= 2 && text.contains(d.as_str()))
            };
            let mut sources: Vec<SourceView> = Vec::new();
            let mut total = 0usize;
            let push_raw = |sources: &mut Vec<SourceView>,
                            total: &mut usize,
                            id: i64,
                            role: &str,
                            content: &str| {
                if sources.len() >= 6 || sources.iter().any(|x| x.id == id) {
                    return;
                }
                if tombstoned(content) || !crate::owner::free_text_allowed_for_query(content, query)
                {
                    return;
                }
                let text: String = content.chars().take(300).collect();
                *total += text.chars().count();
                if *total > 1200 {
                    return;
                }
                sources.push(SourceView {
                    id,
                    role: role.to_string(),
                    text: text.trim().to_string(),
                });
            };
            // 先来源原文（命中条目的确切出处），再共享词回查历史。
            for id in &src_ids {
                if let Some(m) = sess.raw.iter().find(|m| m.id == *id) {
                    let (id, role, content) = (m.id, m.r.clone(), m.c.clone());
                    push_raw(&mut sources, &mut total, id, &role, &content);
                }
            }
            for kw in &hit {
                for m in sess
                    .raw
                    .iter()
                    .filter(|m| !recent_ids.contains(&m.id) && m.c.contains(kw.as_str()))
                {
                    let (id, role, content) = (m.id, m.r.clone(), m.c.clone());
                    push_raw(&mut sources, &mut total, id, &role, &content);
                    if sources.len() >= 6 {
                        break;
                    }
                }
                if sources.len() >= 6 {
                    break;
                }
            }
            if sources.is_empty() {
                return None;
            }
            let text = sources
                .iter()
                .map(|x| {
                    format!(
                        "- {}：{}",
                        if x.role == "assistant" {
                            "对方"
                        } else if x.role == "user" {
                            "用户"
                        } else {
                            x.role.as_str()
                        },
                        x.text
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            Some(RoutedOriginals {
                matched,
                kind,
                keywords: hit,
                sources,
                text,
            })
        })
    }

    /// 记忆条目编辑（絮语 update_memory_entry 同口径，此前核内只有
    /// remember/forget、编辑只能删了重钉）：任意层原地改内容，
    /// 层/权重/来源不变，标题卡按新内容重生成。trim 后 1–2000 字；
    /// 与同主体另一条未删条目内容完全相同则拒绝（None）。
    /// id 为内容寻址，改后返回新 id；条目不存在返回 None。
    pub fn update_entry(
        &self,
        subject: &str,
        entry_id_str: &str,
        new_text: &str,
    ) -> Option<String> {
        let text = new_text.trim();
        if text.is_empty() || text.chars().count() > 2000 {
            return None;
        }
        self.mem.mutate_session(subject, |sess| {
            let pos = sess.mem.iter().position(|e| entry_id(e) == entry_id_str)?;
            if sess
                .mem
                .iter()
                .enumerate()
                .any(|(i, e)| i != pos && !e.is_history() && e.c == text)
            {
                return None;
            }
            let e = &mut sess.mem[pos];
            e.c = text.to_string();
            e.title = crate::memory::make_title_card(&e.cat.clone(), text);
            e.owner = crate::owner::infer_owner(&e.cat.clone(), text).0;
            e.vec_cache.clear();
            e.disc_cache = None;
            e.key_cache = None;
            let id = entry_id(e);
            rebuild_index(sess, subject);
            Some(id)
        })
    }

    /// 清空核心锚点（絮语 clear_anchors 同口径：仅核心层，
    /// 活跃/临时记忆与摘要不动）。返回清掉条数。
    pub fn clear_anchors(&self, subject: &str) -> usize {
        self.mem.mutate_session(subject, |sess| {
            let before = sess.mem.len();
            sess.mem.retain(|e| e.tau != TAU_CORE);
            let removed = before - sess.mem.len();
            if removed > 0 {
                rebuild_index(sess, subject);
            }
            removed
        })
    }

    /// 记忆分层统计（絮语 memory_stats 同口径）。
    pub fn memory_stats(&self, subject: &str) -> MemoryStats {
        self.mem.mutate_session(subject, |sess| MemoryStats {
            subject: subject.to_string(),
            core_anchors: sess.mem.iter().filter(|e| e.tau == TAU_CORE).count(),
            active: sess.mem.iter().filter(|e| e.tau == TAU_ACTIVE).count(),
            ephemeral: sess.mem.iter().filter(|e| e.tau == TAU_EPHEMERAL).count(),
            summaries: sess.sum.len(),
            raw_messages: sess.raw.len(),
        })
    }

    /// 清空该主体记忆三层 + 摘要 + raw 原文（絮语 clear_memory_layers
    /// 同口径），保留 persona 与删除墓碑（防旧事实经导入/摘要复活）。
    pub fn clear_memory(&self, subject: &str) -> ClearMemoryReport {
        self.mem.mutate_session(subject, |sess| {
            let report = ClearMemoryReport {
                entries: sess.mem.len(),
                summaries: sess.sum.len(),
                raw_messages: sess.raw.len(),
            };
            sess.mem.clear();
            sess.sum.clear();
            sess.raw.clear();
            rebuild_index(sess, subject);
            report
        })
    }

    /// 本地抽取重生成摘要（絮语 regenerate_summary 同口径，此前核内
    /// 只有增量 update_summaries/dream、无整批重生成入口）：取最近
    /// 400 条原文、50 条一段用 local_summary 抽取，整批替换旧摘要；
    /// 无可抽取内容时不清空旧摘要。零 Token、不联网。
    pub fn regenerate_summaries(&self, subject: &str) -> RegenerateSummaryReport {
        self.mem.mutate_session(subject, |sess| {
            let start = sess.raw.len().saturating_sub(400);
            let window: Vec<crate::memory::RawMessage> = sess.raw[start..].to_vec();
            let messages = window.len();
            let cur = current_turn(sess);
            let mut fresh: Vec<Entry> = Vec::new();
            for (seq, chunk) in window.chunks(50).enumerate() {
                let lines: Vec<String> = chunk.iter().map(|m| m.c.clone()).collect();
                let digest = crate::memory::local_summary(&lines);
                let digest = digest.trim();
                if digest.is_empty() {
                    continue;
                }
                let from = chunk.first().map(|m| m.id).unwrap_or(0);
                let to = chunk.last().map(|m| m.id).unwrap_or(cur);
                let src_ids: Vec<i64> = chunk.iter().map(|m| m.id).collect();
                fresh.push(Entry::new_summary(digest, from, to, src_ids, seq, cur));
            }
            if fresh.is_empty() {
                return RegenerateSummaryReport {
                    created: 0,
                    messages,
                };
            }
            let created = fresh.len();
            sess.sum = fresh;
            rebuild_index(sess, subject);
            RegenerateSummaryReport { created, messages }
        })
    }

    /// SmartCrusher 冲突保留（对该主体全部条目）：同槽保当前/
    /// 异常/历史，折叠低方差重复。只给决策账，不删条目——
    /// 被折叠条目原文仍可 retrieve_original 回取。
    pub fn crush_subject(&self, subject: &str, max_lines: usize) -> crate::headroom::CrushReport {
        crate::headroom::crush_entries(&self.inspect(subject).entries, max_lines)
    }

    /// 手动钉一条记忆。layer: core/active/ephemeral（或中文名）。
    /// 返回条目 id（内容寻址，forget 用）。
    pub fn remember(&self, subject: &str, text: &str, layer: &str) -> Option<String> {
        let tau = parse_layer(layer);
        let imp = if tau == TAU_CORE { 9 } else { 7 };
        self.mem.mutate_session(subject, |sess| {
            let cur = current_turn(sess);
            store_memory_layered(sess, subject, "手动", text, imp, tau, cur, None);
        });
        self.mem
            .memories(subject)
            .iter()
            .find(|e| !e.is_superseded() && (e.c == text.trim() || text.contains(&e.c)))
            .map(entry_id)
    }

    /// 删除一条记忆（按 inspect 给出的 id）。只作用于该主体。
    /// 语义 = 事实遗忘（[`ForgetScope::FactOnly`]）：条目/摘要引用/
    /// 索引/标题卡清除 + 墓碑防复活；原始消息保留可溯源，
    /// 不是原始数据物理擦除。彻底擦除用 [`Self::forget_with_scope`]
    /// 的 [`ForgetScope::EraseSource`]。
    pub fn forget(&self, subject: &str, entry_id_str: &str) -> bool {
        self.forget_with_scope(subject, entry_id_str, ForgetScope::FactOnly)
    }

    /// 带删除范围的 forget：
    /// - FactOnly：事实级遗忘 + 召回抑制，raw 原文保留（默认）；
    /// - EraseSource：另删来源原始消息（src_ids 指向的 raw 整条，
    ///   可能含同句其他事实，调用方须知情），导出不再含原文。
    pub fn forget_with_scope(&self, subject: &str, entry_id_str: &str, scope: ForgetScope) -> bool {
        self.mem.mutate_session(subject, |sess| {
            let targets: Vec<(String, Vec<i64>)> = sess
                .mem
                .iter()
                .filter(|e| entry_id(e) == entry_id_str)
                .map(|e| (e.c.clone(), e.src_ids.clone()))
                .collect();
            if targets.is_empty() {
                return false;
            }
            let deleted: Vec<String> = targets.iter().map(|(c, _)| c.clone()).collect();
            if scope == ForgetScope::EraseSource {
                let src: Vec<i64> = targets.iter().flat_map(|(_, ids)| ids.clone()).collect();
                sess.raw.retain(|m| !src.contains(&m.id));
            }
            // 删除级联：活跃条目 + 摘要引用 + 墓碑（索引重建、标题卡随条目消失）
            sess.mem.retain(|e| entry_id(e) != entry_id_str);
            for content in &deleted {
                let core = content
                    .split('：')
                    .nth(1)
                    .unwrap_or(content)
                    .trim()
                    .trim_end_matches(['。', '！', '？'])
                    .to_string();
                if core.chars().count() >= 2 {
                    sess.sum.retain(|e| !e.c.contains(&core));
                    if !sess.deleted.contains(&core) {
                        sess.deleted.push(core);
                    }
                }
            }
            rebuild_index(sess, subject);
            true
        })
    }

    /// 列该主体全部记忆条目（含 superseded/expired，标明状态，
    /// 带权重与来源原文，供管理台检查器展示）。
    pub fn inspect(&self, subject: &str) -> InspectReport {
        self.mem.mutate_session(subject, |sess| {
            let cur = current_turn(sess);
            let entries = sess
                .mem
                .iter()
                .map(|e| {
                    let decay_weight = decay(e.tau, e.k, e.lr, cur);
                    let state = if e.is_history() {
                        e.state.as_str()
                    } else if e.tau == TAU_EPHEMERAL
                        && ((e.valid_until > 0 && cur > e.valid_until)
                            || (e.valid_until == 0 && decay_weight < 0.05))
                    {
                        // 与注入侧同口径：有效期到（旧数据衰减 <0.05）
                        // 即历史层，不作当前事实注入。
                        "expired"
                    } else {
                        "active"
                    };
                    let sources = e
                        .src_ids
                        .iter()
                        .map(|id| {
                            let raw = sess.raw.iter().find(|m| m.id == *id);
                            SourceView {
                                id: *id,
                                role: raw.map(|m| m.r.clone()).unwrap_or_default(),
                                text: raw.map(|m| m.c.clone()).unwrap_or_default(),
                            }
                        })
                        .collect();
                    EntryView {
                        id: entry_id(e),
                        title: e.title_card(),
                        content: e.c.clone(),
                        category: e.cat.clone(),
                        layer: layer_name(e.tau).to_string(),
                        importance: e.imp,
                        state: state.into(),
                        valid_until: e.valid_until,
                        expired_at: e.expired_at,
                        src_ids: e.src_ids.clone(),
                        weight: e.w,
                        decay_weight,
                        reinforcements: e.k,
                        created_at: e.ts,
                        last_turn: e.lr,
                        sources,
                        owner: crate::owner::entry_owner(e).0,
                        provenance: e.prov.clone(),
                    }
                })
                .collect();
            InspectReport {
                subject: subject.to_string(),
                entries,
                summaries: sess.sum.len(),
                raw_messages: sess.raw.len(),
            }
        })
    }

    /// PR-002：该主体全部 Fact 视图（owner + Provenance 文本区间）。
    /// 区间在来源原文中定位证据子串；定位不到则区间为 None（不捏造）。
    pub fn inspect_facts(&self, subject: &str) -> Vec<crate::domain::Fact> {
        self.mem.mutate_session(subject, |sess| {
            sess.mem
                .iter()
                .map(|e| {
                    let mut f = crate::domain::Fact::from_legacy_entry(subject, e);
                    for prov in f.provenance.iter_mut() {
                        // 已落盘的真实区间/证据（LLM）不覆盖
                        if prov.start_offset.is_some() {
                            continue;
                        }
                        if let Some(id) = prov.event_id {
                            if let Some(raw) = sess.raw.iter().find(|m| m.id == id) {
                                // 证据值部分在原文中定位（取冒号后值或全文）
                                let needle = e.c.split('：').nth(1).unwrap_or(&e.c).trim();
                                if !needle.is_empty() {
                                    if let Some(pos) = raw.c.find(needle) {
                                        let start = raw.c[..pos].chars().count() as u32;
                                        prov.start_offset = Some(start);
                                        prov.end_offset =
                                            Some(start + needle.chars().count() as u32);
                                        prov.evidence_text = needle.to_string();
                                    }
                                }
                            }
                        }
                    }
                    f
                })
                .collect()
        })
    }

    /// 导出该主体全部记忆资产（JSON 包，不含任何 API Key）。
    pub fn export(&self, subject: &str) -> Value {
        self.mem.mutate_session(subject, |sess| {
            json!({
                "format": "xuji-export",
                "version": 1,
                "subject": subject,
                "persona": sess.persona,
                "raw": sess.raw,
                "sum": sess.sum,
                "mem": sess.mem,
            })
        })
    }

    /// 导入资产包到指定主体（覆盖该主体现有记忆；主体以参数为准，
    /// 包内 subject 仅作记录，不决定落点，防串话）。
    pub fn import(&self, subject: &str, package: &Value) -> Result<usize, String> {
        if package.get("format").and_then(Value::as_str) != Some("xuji-export") {
            return Err("不是 xuji-export 资产包".into());
        }
        let raw: Vec<crate::memory::RawMessage> =
            serde_json::from_value(package.get("raw").cloned().unwrap_or(json!([])))
                .map_err(|e| e.to_string())?;
        let sum: Vec<Entry> =
            serde_json::from_value(package.get("sum").cloned().unwrap_or(json!([])))
                .map_err(|e| e.to_string())?;
        let mem: Vec<Entry> =
            serde_json::from_value(package.get("mem").cloned().unwrap_or(json!([])))
                .map_err(|e| e.to_string())?;
        let n = mem.len();
        let persona = package
            .get("persona")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        self.mem.mutate_session(subject, |sess| {
            sess.persona = persona;
            sess.raw = raw;
            sess.sum = sum;
            sess.mem = mem;
            rebuild_index(sess, subject);
        });
        Ok(n)
    }
}

/// 候选 → 条目形态（确定性）：第三方加关系前缀，AI 加 AI· 前缀。
fn candidate_to_entry(c: &crate::domain::CandidateFact) -> (String, String) {
    let text = c.memory_text.trim().to_string();
    if c.owner_hint.0 == "assistant" {
        let t = if text.starts_with("AI·") {
            text
        } else {
            format!("AI·{text}")
        };
        return ("AI自述".into(), t);
    }
    if let Some(who) = c.owner_hint.0.strip_prefix("person:") {
        if text.starts_with("关系：") {
            return ("关系".into(), text);
        }
        return ("关系".into(), format!("关系：{who}·{text}"));
    }
    let cat = match c.predicate.name.as_str() {
        "likes" => "喜好",
        "dislikes_or_allergy" => "忌口",
        "birthday" => "生日",
        "lives_in" => "地点",
        "profession" => "职业",
        "relationship" => "关系",
        "event" => "事件",
        _ => "anchor",
    };
    (cat.into(), text)
}
