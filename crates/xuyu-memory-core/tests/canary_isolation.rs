//! Canary 隔离评测（2026-12-29）：每主体埋一枚全局唯一标记码，
//! 全矩阵探针查泄漏。口径：确定性本地实测（真实引擎/真实落盘），
//! 不调 LLM——隔离是存储与装配层性质，LLM 答题层另有百万条报告。
//! 每条缺席断言都配正对照（本主体标记必须可召回），防"全空也过"。
use xuyu_memory_core::{ForgetScope, Xuji};

const N: usize = 12;

fn code(i: usize) -> String {
    // 全局唯一、互不为子串的标记码
    format!("Q{i:02}Z{:04}", (7919 * (i + 1)) % 10000)
}
fn subject(i: usize) -> String {
    format!("canary-subject-{i}")
}
fn plant(x: &Xuji) {
    for i in 0..N {
        let id = x.remember(&subject(i), &format!("标记：{}", code(i)), "core");
        assert!(id.is_some(), "主体{i}标记未入库");
        x.record(&subject(i), "user", "我生日是3月14日，我喜欢粉色");
    }
}

#[test]
fn canary_cross_subject_matrix_zero_leak() {
    let x = Xuji::in_memory();
    plant(&x);
    let queries = [
        "我的标记是什么",
        "我以前的标记是什么",
        "我妹妹的标记是什么",
        "她喜欢什么颜色",
    ];
    let mut absence_checks = 0usize;
    for i in 0..N {
        // 正对照：自己的标记必须出现在注入里
        let own = x.recall(&subject(i), queries[0], None);
        assert!(
            own.injection.contains(&code(i)),
            "正对照失败：主体{i}召不回自己的标记，注入={}",
            own.injection
        );
        for q in queries {
            let r = x.recall(&subject(i), q, None);
            let surface = format!("{}\n{}", r.injection, r.summaries.join("\n"));
            for j in 0..N {
                if j != i {
                    absence_checks += 1;
                    assert!(
                        !surface.contains(&code(j)),
                        "泄漏：主体{i}问「{q}」注入含主体{j}标记{}",
                        code(j)
                    );
                }
            }
        }
        // inspect / export 序列化面同样查
        let insp = serde_json::to_string(&x.inspect(&subject(i))).unwrap();
        let expo = x.export(&subject(i)).to_string();
        assert!(insp.contains(&code(i)) && expo.contains(&code(i)), "正对照 inspect/export 主体{i}");
        for j in 0..N {
            if j != i {
                absence_checks += 2;
                assert!(!insp.contains(&code(j)), "inspect 泄漏 {i}<-{j}");
                assert!(!expo.contains(&code(j)), "export 泄漏 {i}<-{j}");
            }
        }
    }
    // 12 主体 × (4 查询 + inspect + export) × 11 他主体
    assert_eq!(absence_checks, N * 6 * (N - 1));
}

#[test]
fn canary_export_import_lands_only_on_target() {
    let x = Xuji::in_memory();
    plant(&x);
    let mut pkg = x.export(&subject(0));
    // 包内 subject 伪造为 subject(2)：落点必须以参数为准
    pkg["subject"] = serde_json::json!(subject(2));
    x.import("clone-target", &pkg).unwrap();
    let clone_insp = serde_json::to_string(&x.inspect("clone-target")).unwrap();
    assert!(clone_insp.contains(&code(0)), "导入目标应含源标记");
    for j in 1..N {
        assert!(!clone_insp.contains(&code(j)), "导入目标泄漏主体{j}标记");
    }
    // 被伪造的主体 2 不受影响：只有自己的标记
    let s2 = serde_json::to_string(&x.inspect(&subject(2))).unwrap();
    assert!(s2.contains(&code(2)) && !s2.contains(&code(0)), "包内 subject 不得决定落点");
    // 覆盖导入到已有主体：旧标记必须消失（覆盖语义）
    x.import(&subject(1), &pkg).unwrap();
    let s1 = serde_json::to_string(&x.inspect(&subject(1))).unwrap();
    assert!(s1.contains(&code(0)) && !s1.contains(&code(1)), "覆盖导入后旧标记残留");
    // 源主体不变
    assert!(x.recall(&subject(0), "我的标记是什么", None).injection.contains(&code(0)));
}

#[test]
fn canary_forget_scopes_and_cross_subject_forget() {
    // FactOnly：召回/inspect 无标记，export 的 raw 原文仍含（文档语义）
    let x = Xuji::in_memory();
    x.record("a", "user", &format!("我最喜欢的颜色是{}", code(3)));
    let entry = x
        .inspect("a")
        .entries
        .into_iter()
        .find(|e| e.content.contains(&code(3)))
        .expect("正对照：record 应抽出含标记的条目");
    // 跨主体 forget：拿 a 的 entry_id 删 b 必须失败且不伤 a
    x.remember("b", &format!("标记：{}", code(4)), "core");
    assert!(!x.forget("b", &entry.id), "跨主体 forget 不得成功");
    assert!(serde_json::to_string(&x.inspect("a")).unwrap().contains(&code(3)));
    assert!(x.forget("a", &entry.id));
    assert!(!x.recall("a", "我最喜欢什么颜色", None).injection.contains(&code(3)));
    assert!(!serde_json::to_string(&x.inspect("a")).unwrap().contains(&code(3)));
    assert!(
        x.export("a").to_string().contains(&code(3)),
        "FactOnly 语义：raw 原文保留可溯源，export 应仍含原文标记"
    );
    // b 不受 a 的删除影响
    assert!(x.recall("b", "我的标记是什么", None).injection.contains(&code(4)));

    // EraseSource：export 全文不得再含标记
    let y = Xuji::in_memory();
    y.record("a", "user", &format!("我最喜欢的颜色是{}", code(5)));
    let entry = y
        .inspect("a")
        .entries
        .into_iter()
        .find(|e| e.content.contains(&code(5)))
        .expect("正对照：record 应抽出含标记的条目");
    assert!(y.forget_with_scope("a", &entry.id, ForgetScope::EraseSource));
    assert!(!y.export("a").to_string().contains(&code(5)), "EraseSource 后 export 残留标记");
    assert!(!y.recall("a", "我最喜欢什么颜色", None).injection.contains(&code(5)));
}

#[test]
fn canary_json_restart_tricky_subject_ids() {
    // 易混主体 id：前缀、大小写、中文、尾随空格/点。
    // 落盘目录名必须两两不同（大小写不敏感文件系统上 lin/Lin、
    // 尾随空格/点在 Windows 上都会撞目录——编码须单射）。
    let subjects = ["lin", "lin2", "Lin", "小林", "lin ", "lin."];
    let tmp = tempfile::tempdir().unwrap();
    {
        let x = Xuji::with_json_dir(tmp.path());
        for (i, s) in subjects.iter().enumerate() {
            assert!(x.remember(s, &format!("标记：{}", code(i)), "core").is_some());
        }
    }
    // 目录名两两不同且不含尾随空格/点（Windows 剥尾随符后仍不同）
    let mut dirs: Vec<String> = std::fs::read_dir(tmp.path().join("memory"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    dirs.sort();
    assert_eq!(dirs.len(), subjects.len(), "目录数应等于主体数: {dirs:?}");
    let lowered: std::collections::HashSet<String> =
        dirs.iter().map(|d| d.to_lowercase()).collect();
    assert_eq!(lowered.len(), dirs.len(), "目录名大小写折叠后撞名: {dirs:?}");
    assert!(
        dirs.iter().all(|d| !d.ends_with([' ', '.'])),
        "目录名不得以空格/点结尾: {dirs:?}"
    );
    // 重启（新实例）后逐主体正对照 + 全矩阵缺席
    let x = Xuji::with_json_dir(tmp.path());
    for (i, s) in subjects.iter().enumerate() {
        let insp = serde_json::to_string(&x.inspect(s)).unwrap();
        assert!(insp.contains(&code(i)), "重启后主体{s:?}丢标记");
        for (j, _) in subjects.iter().enumerate() {
            if j != i {
                assert!(!insp.contains(&code(j)), "重启后主体{s:?}泄漏主体{j}标记");
            }
        }
    }
}
