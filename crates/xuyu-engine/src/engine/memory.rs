//! 记忆引擎（NMAFC）再导出垫片。
//!
//! 2026-12-27 起絮语移动端记忆核改依赖絮记 xuji-core（git 依赖锁 tag
//! v0.3.1，见 crates/xuyu-engine/Cargo.toml），原 6120 行本地实现已移除，
//! 避免与絮记核再分叉。调用方路径 `crate::engine::memory::*` 不变。
//! 絮记侧修复（第三方事实冒充锚点、长地址/江城截断、口语形态抽取）
//! 随核一并获得；升级核 = 改 Cargo.toml 的 tag。
pub use xuji_core::memory::*;
