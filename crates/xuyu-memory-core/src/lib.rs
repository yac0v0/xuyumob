//! 絮语内嵌记忆核 — 本地文本记忆引擎（技术名 NMAFC）。
//!
//! 2027-01-01 自絮记 xuji-core 分叉复制，与絮记仓库完全独立、各自一份，
//! 不再通过 git tag 同步；来历与许可证见本 crate 的 README.md / LICENSE。
//!
//! 对话文本进来，本地零 Token 抽取成结构化记忆条目；下一轮按预算
//! 装配注入（默认 600 Token 硬上限，标题卡先行、命中展开）；按主体
//! 严格隔离，跨主体读取在 API 层不存在入口；记忆可读、可改、可删、
//! 可溯源。只做文本记忆：不做多模态、不做文档 RAG、不做向量库。
//!
//! 六动词入口见 [`api::Xuji`]：record / recall / remember / forget /
//! inspect / export+import。底层引擎见 [`memory`]，存储 trait 见
//! [`memory::MemoryStore`]，默认内存实现与 JSON 文件实现（[`store_json`]）。

pub mod api;
pub mod domain;
pub mod extraction;
pub mod extraction_llm;
pub mod headroom;
pub mod memory;
pub mod owner;
pub mod store_json;

pub use api::{
    ClearMemoryReport, EntryView, ForgetScope, InspectReport, MemoryStats, OriginalView,
    RecallLine, RecallOptions, RecallReport, RecordReport, RegenerateSummaryReport,
    RoutedOriginals, SourceView, UnresolvedItem, Xuji, NO_MATCH_NOTICE,
};
pub use headroom::{
    crush_entries, metering_report, mine_failure_rules, CrushReport, FailureCase, MeterSample,
    MeteringReport, RecallMode, RuleCandidate,
};
pub use memory::{Entry, InMemoryStore, Memory, MemoryStore, RawMessage, SessionMemory};
pub use store_json::JsonFileMemoryStore;

use serde::{Deserialize, Serialize};

/// 一轮上下文的四段（记忆三层预算只算 core_anchors +
/// relevant_memories；summaries 独立预算，recent_messages 不占记忆预算）。
///
/// # 安全边界（宿主必读）
/// `core_anchors` / `relevant_memories` / `summaries` 是经 owner
/// 硬过滤的记忆注入内容，可拼进 prompt。`recent_messages` 不是：
/// 它是**未经 owner 过滤的逐字原始对话历史**（含第三方事实原文），
/// 仅供宿主自行决定是否作为对话历史使用。宿主不得把整个
/// `MemoryContext` 不加区分地当作"已安全过滤的记忆"直拼进 prompt，
/// 否则第三方事实会经 recent_messages 绕过 owner 硬过滤。
/// 六动词 `recall()` 不暴露 recent_messages，只返回过滤后的注入。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MemoryContext {
    /// 核心锚点标题卡（经 owner 硬过滤）。
    #[serde(default)]
    pub core_anchors: Vec<String>,
    /// 相关记忆（经 owner 硬过滤）。
    pub relevant_memories: Vec<String>,
    /// 摘要（经 owner 硬过滤）。
    pub summaries: Vec<String>,
    /// ⚠️ 未经 owner 过滤的逐字原始对话历史，含第三方事实原文。
    /// 不是安全过滤后的记忆注入；宿主自控，勿直拼当记忆用。
    pub recent_messages: Vec<String>,
}
