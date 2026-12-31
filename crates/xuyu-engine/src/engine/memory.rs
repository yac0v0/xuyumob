//! 记忆引擎（NMAFC）再导出垫片。
//!
//! 2027-01-01 起记忆核为本仓内嵌副本 `crates/xuyu-memory-core`，与絮记
//! 仓库完全独立、各自一份，不再 git 依赖絮记 tag。调用方路径
//! `crate::engine::memory::*` 不变。两边改动需手动对照同步。
pub use xuyu_memory_core::memory::*;
