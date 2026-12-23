//! ProcTable 的祖先、子孙和身份判断测试。全部用假数据，不碰真实进程。

mod common;

use common::{make_proc, pids, table};
use psmate_core::model::{same_process, ProcTable};

#[test]
fn ancestors_stops_at_pid1() {
    let t = table![(1, 0), (10, 1), (20, 10), (30, 20)];
    // 由近及远：30 ← 20 ← 10 ← 1，到 pid 1 为止
    assert_eq!(pids(&t.ancestors(30)), vec![20, 10, 1]);
}

#[test]
fn ancestors_caps_at_20() {
    // 25 层链：1 ← 2 ← … ← 26，祖先最多收 20 级
    let pairs: Vec<(i32, i32)> = {
        let mut pairs = vec![(1, 0)];
        for pid in 2..=26 {
            pairs.push((pid, pid - 1));
        }
        pairs
    };
    let t = ProcTable {
        procs: pairs
            .iter()
            .map(|(pid, ppid)| make_proc(*pid, *ppid))
            .collect(),
        sampled_at_ms: 0,
    };
    let chain = t.ancestors(26);
    assert_eq!(chain.len(), 20);
    // 由近及远：最近的祖先是 25，最远收到 6
    assert_eq!(chain[0].pid, 25);
    assert_eq!(chain[19].pid, 6);
}

#[test]
fn descendants_are_transitive() {
    // 10 → 20 → 30，10 → 40：直接子进程和隔代子孙都算
    let t = table![(10, 1), (20, 10), (30, 20), (40, 10)];
    let mut got = t.descendants(10);
    got.sort();
    assert_eq!(got, vec![20, 30, 40]);
    // 叶子节点没有子孙
    assert!(t.descendants(30).is_empty());
}

#[test]
fn identity_needs_start_time_too() {
    let p = make_proc(42, 1);
    assert!(same_process(&p, 42, 42));
    // pid 相同、start_secs 不同：pid 被系统复用后不能当成同一个进程
    assert!(!same_process(&p, 42, 43));
    // pid 不同直接不是同一个
    assert!(!same_process(&p, 43, 42));
}
