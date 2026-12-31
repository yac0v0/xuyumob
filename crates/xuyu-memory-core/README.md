# xuyu-memory-core

絮语移动端内嵌的文本记忆核，与絮记（github.com/yac0v0/xuji）**完全独立、各自一份**：
絮语不再通过 git tag 依赖絮记仓库，絮记的改动不会自动进絮语，絮语的改动也不会自动进絮记。
需要同步时手动对照两边代码。

- 分叉点：2027-01-01，复制自絮记 `crates/xuji-core` 当时的工作区状态
  （含标题命中路由回取原文、摘要条数上限等尚未在絮记发版的改动）。
- 许可证：Apache-2.0，见本目录 `LICENSE`（与分叉来源一致，絮语其余部分为 MIT）。
- 入口：`api::Xuji` 六动词（record / recall / remember / forget / inspect / export+import），
  底层引擎 `memory`，絮语侧经 `crates/xuyu-engine/src/engine/memory.rs` 再导出。
