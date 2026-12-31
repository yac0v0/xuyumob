//! 冲突三档 + AI 自述反转修复（2026-12-28）：
//! 1. 三档冲突（粉→灰顺眼→紫定版）：过去式问题当前值置顶标 当前值·，
//!    旧值只以 [已过期] 历史层出现，同源情绪标题卡（灰色顺眼多了）
//!    不得再以活跃标题重复注入；非过去式问题旧值完全不注入。
//! 2. AI 自述反转句（最讨厌…才怪 其实最喜欢…逗你的）：抽成
//!    AI·喜好，不得抽成 AI·不喜欢 造假记忆。
use xuyu_memory_core::Xuji;

#[test]
fn three_tier_conflict_pins_current_and_suppresses_old_title_duplicate() {
    let x = Xuji::in_memory();
    x.record("s", "user", "粉色吧 我一直都挺喜欢粉色的 看着舒服");
    x.record("s", "user", "粉色看腻了 现在觉得灰色顺眼多了");
    x.record("s", "user", "想了想还是紫色最耐看 就它了 不换了");

    let past = x.recall("s", "我以前喜欢的颜色现在还喜欢吗", None).injection;
    let first = past.lines().next().unwrap_or("");
    assert!(
        first.contains("当前值·") && first.contains("紫色"),
        "当前值须置顶标 当前值·: {past}"
    );
    assert!(past.contains("[已过期]") && past.contains("灰色"), "{past}");
    assert!(
        !past.contains("顺眼多了"),
        "同源旧值情绪标题卡不得重复注入: {past}"
    );

    let cur = x.recall("s", "我最喜欢的颜色是什么", None).injection;
    assert!(cur.contains("紫色"), "{cur}");
    assert!(
        !cur.contains("灰色") && !cur.contains("顺眼"),
        "非过去式旧值不注入: {cur}"
    );
}

#[test]
fn ai_ironic_reversal_extracts_like_not_dislike() {
    let x = Xuji::in_memory();
    x.record("s", "user", "紫色吧 我一直都挺喜欢紫色的 看着舒服");
    x.record(
        "s",
        "assistant",
        "黑色啊 我最讨厌了……才怪 其实我最喜欢黑色了 逗你的",
    );
    let inj = x.recall("s", "你最喜欢什么颜色", None).injection;
    assert!(inj.contains("AI·喜好") && inj.contains("黑色"), "{inj}");
    assert!(!inj.contains("AI·不喜欢"), "反转句不得抽成不喜欢: {inj}");
    // owner 归属：AI 喜好不得冒充用户喜好，用户紫色仍在
    assert!(inj.contains("紫色"), "{inj}");
}
