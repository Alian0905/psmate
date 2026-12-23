//! 谁起的与孤儿判定的测试：全部用假进程和 launcher_probe.json 夹具，不碰真实进程。
//!
//! 夹具只断言 `verified: true` 的条目（当前只有 zcode 是真实 probe 数据）；
//! codex/claude/idea/terminal/iterm 五条还没补验、没有祖先链数据，构造不出
//! 锚点，跳过不构造，等补验回填 `verified: true` 后自然纳入断言。

mod common;

use std::collections::BTreeMap;

use common::make_proc;
use psmate_core::launcher::{attribute, SESSION_LAUNCHERS};
use psmate_core::model::{OutputTarget, ProcInfo, ProcTable};
use psmate_core::orphan::is_orphan;
use psmate_proto::Launcher;
use serde::Deserialize;

// ---------- launcher_probe.json 夹具 ----------

#[derive(Deserialize)]
struct ProbeFixture {
    entries: Vec<ProbeEntry>,
}

/// 夹具的一条：探测来源、是否已验证、期望判定、祖先进程链（由近及远）、环境变量名。
/// 未验证条目只有 expected 和 note，没有祖先链。
#[derive(Deserialize)]
struct ProbeEntry {
    source: String,
    verified: bool,
    expected: String,
    #[serde(default)]
    ancestors: Vec<ProbeProc>,
    #[serde(default)]
    env_var_names: Vec<String>,
}

#[derive(Deserialize)]
struct ProbeProc {
    pid: i32,
    exe: String,
}

/// 读夹具：include_str! 在编译期嵌进来，测试运行时不碰文件系统。
fn probe_entries() -> Vec<ProbeEntry> {
    let raw = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/launcher_probe.json"
    ));
    serde_json::from_str::<ProbeFixture>(raw)
        .expect("launcher_probe.json 应能解析")
        .entries
}

/// 夹具的 expected 代号换枚举。
fn expected_launcher(code: &str) -> Launcher {
    match code {
        "codex" => Launcher::Codex,
        "zcode" => Launcher::ZCode,
        "claude_code" => Launcher::ClaudeCode,
        "idea" => Launcher::Idea,
        "terminal" => Launcher::Terminal,
        other => panic!("夹具 expected 代号认不出：{other}"),
    }
}

/// 按夹具祖先链造表：列表由近及远，第 i 项的父是第 i+1 项，末位（launchd）父是自己。
/// 探测进程自己就是链条第一项，扮演服务进程，环境变量挂在它身上。
fn table_from_entry(entry: &ProbeEntry, service_env: BTreeMap<String, String>) -> ProcTable {
    let mut procs: Vec<ProcInfo> = entry
        .ancestors
        .iter()
        .enumerate()
        .map(|(i, a)| ProcInfo {
            pid: a.pid,
            ppid: entry
                .ancestors
                .get(i + 1)
                .map(|next| next.pid)
                .unwrap_or(a.pid),
            pgid: a.pid,
            start_secs: a.pid as u64,
            rss_bytes: 0,
            exe: a.exe.rsplit('/').next().unwrap_or(&a.exe).to_string(),
            args: vec![a.exe.clone()],
            cwd: None,
            env: BTreeMap::new(),
            ports: Vec::new(),
            output: OutputTarget::Tty,
        })
        .collect();
    if let Some(first) = procs.first_mut() {
        first.env = service_env;
    }
    ProcTable {
        procs,
        sampled_at_ms: 0,
    }
}

#[test]
fn probe_cases_match_expected_launcher() {
    let entries = probe_entries();
    assert!(
        entries.iter().any(|e| e.verified),
        "夹具里至少要有一条 verified=true 的真实数据"
    );
    for entry in entries.iter().filter(|e| e.verified) {
        // 夹具只落盘变量名不落盘值，给占位值；值类信号（TERM_PROGRAM、
        // __CFBundleIdentifier）在已验证条目里用不到，占位值不会误触发。
        let env: BTreeMap<String, String> = entry
            .env_var_names
            .iter()
            .map(|name| (name.clone(), "1".to_string()))
            .collect();
        let table = table_from_entry(entry, env);
        let service = table.procs.first().expect("已验证条目必有祖先链");
        let attr = attribute(&table, service);
        let want = expected_launcher(&entry.expected);
        assert_eq!(attr.launcher, want, "source={} 判定不对", entry.source);
        if entry.source == "zcode" {
            // 锚点应是链上由近及远第一个 exe 路径含 ZCode.app 的祖先（最近的 ZCode Helper）。
            let want_anchor = entry
                .ancestors
                .iter()
                .find(|a| a.exe.to_lowercase().contains("zcode.app"))
                .map(|a| (a.pid, a.pid as u64));
            assert_eq!(
                attr.anchor, want_anchor,
                "zcode 锚点应是最近的 ZCode.app 祖先"
            );
        }
    }
}

// ---------- 手工造的链与规则行为 ----------

/// ZCode 链五条进程（pid 沿用真实 probe 数据的量级，start_secs 取 pid 值）：
/// node 服务 ← zsh ← ZCode Helper ← ZCode 主进程 ← launchd。
/// 服务环境里带 CLAUDE_* 兼容变量，判定不能被它带偏（ADR-0002 决策五的教训）。
fn zcode_table() -> ProcTable {
    let mut launchd = make_proc(1, 1);
    launchd.exe = "launchd".to_string();
    launchd.args = vec!["/sbin/launchd".to_string()];
    let mut app = make_proc(1984, 1);
    app.exe = "ZCode".to_string();
    app.args = vec!["/Applications/ZCode.app/Contents/MacOS/ZCode".to_string()];
    let mut helper = make_proc(48710, 1984);
    helper.exe = "ZCode Helper".to_string();
    helper.args = vec![
        "/Applications/ZCode.app/Contents/Frameworks/ZCode Helper.app/Contents/MacOS/ZCode Helper"
            .to_string(),
    ];
    let mut zsh = make_proc(75422, 48710);
    zsh.exe = "zsh".to_string();
    zsh.args = vec!["/bin/zsh".to_string()];
    let mut node = make_proc(75424, 75422);
    node.exe = "node".to_string();
    node.args = vec!["/usr/local/bin/node".to_string(), "server.js".to_string()];
    node.env
        .insert("CLAUDE_CODE_SESSION_ID".to_string(), "1".to_string());
    node.env
        .insert("ZCODE_SESSION_ID".to_string(), "1".to_string());
    ProcTable {
        procs: vec![launchd, app, helper, zsh, node],
        sampled_at_ms: 0,
    }
}

#[test]
fn unmatched_process_is_unknown_with_parent_as_anchor() {
    let mut parent = make_proc(20, 1);
    parent.exe = "zsh".to_string();
    parent.args = vec!["/bin/zsh".to_string()];
    let mut child = make_proc(21, 20);
    child.exe = "node".to_string();
    child.args = vec!["/usr/local/bin/node".to_string(), "server.js".to_string()];
    let table = ProcTable {
        procs: vec![parent, child],
        sampled_at_ms: 0,
    };
    let attr = attribute(&table, table.get(21).expect("子进程在表里"));
    assert_eq!(attr.launcher, Launcher::Unknown, "没命中任何规则记 Unknown");
    assert_eq!(attr.anchor, Some((20, 20)), "锚点是直接父进程");
}

#[test]
fn pid1_parent_is_system() {
    let p = make_proc(30, 1);
    let table = ProcTable {
        procs: vec![p],
        sampled_at_ms: 0,
    };
    let attr = attribute(&table, table.get(30).expect("进程在表里"));
    assert_eq!(
        attr.launcher,
        Launcher::System,
        "父进程是 launchd 记 System"
    );
    assert_eq!(attr.anchor, None, "pid 1 自己就是锚点语境，anchor 记 None");
}

#[test]
fn docker_ancestor_is_docker() {
    let mut docker = make_proc(40, 1);
    docker.exe = "Docker".to_string();
    docker.args = vec!["/Applications/Docker.app/Contents/MacOS/Docker".to_string()];
    let mut zsh = make_proc(41, 40);
    zsh.exe = "zsh".to_string();
    zsh.args = vec!["/bin/zsh".to_string()];
    let mut node = make_proc(42, 41);
    node.exe = "node".to_string();
    node.args = vec!["/usr/local/bin/node".to_string(), "server.js".to_string()];
    let table = ProcTable {
        procs: vec![docker, zsh, node],
        sampled_at_ms: 0,
    };
    let attr = attribute(&table, table.get(42).expect("服务进程在表里"));
    assert_eq!(
        attr.launcher,
        Launcher::Docker,
        "祖先是 Docker.app 记 Docker"
    );
    assert_eq!(attr.anchor, Some((40, 40)), "锚点是那条 Docker 祖先");
}

#[test]
fn orphan_when_anchor_gone() {
    let table = zcode_table();
    let attr = attribute(&table, table.get(75424).expect("服务进程在表里"));
    assert_eq!(attr.launcher, Launcher::ZCode);
    assert_eq!(
        attr.anchor,
        Some((48710, 48710)),
        "锚点是最近的 ZCode.app 祖先"
    );
    // 下一轮采样：整条启动链没了（服务被收养到 launchd 名下），锚点进程不在表里。
    let mut next = make_proc(75424, 1);
    next.exe = "node".to_string();
    let next_table = ProcTable {
        procs: vec![next],
        sampled_at_ms: 0,
    };
    assert!(is_orphan(&next_table, &attr), "锚点进程不在表里就是孤儿");
}

#[test]
fn orphan_when_anchor_pid_reused() {
    let table = zcode_table();
    let attr = attribute(&table, table.get(75424).expect("服务进程在表里"));
    // pid 48710 被别的进程复用：pid 还在，启动时间对不上。
    let mut reused = make_proc(48710, 1);
    reused.start_secs = 999;
    let next_table = ProcTable {
        procs: vec![reused],
        sampled_at_ms: 0,
    };
    assert!(
        is_orphan(&next_table, &attr),
        "锚点 pid 被复用（start_secs 对不上）就是孤儿"
    );
}

#[test]
fn not_orphan_while_anchor_alive() {
    let table = zcode_table();
    let attr = attribute(&table, table.get(75424).expect("服务进程在表里"));
    assert!(!is_orphan(&table, &attr), "锚点进程还在就不算孤儿");
}

#[test]
fn system_docker_unknown_are_never_orphans() {
    // 会话类清单按定稿 R-7 只含六个会话启动者。
    for l in [
        Launcher::Codex,
        Launcher::ZCode,
        Launcher::ClaudeCode,
        Launcher::Idea,
        Launcher::VsCode,
        Launcher::Terminal,
    ] {
        assert!(SESSION_LAUNCHERS.contains(&l), "{l:?} 应在会话类清单里");
    }
    for l in [Launcher::Docker, Launcher::System, Launcher::Unknown] {
        assert!(!SESSION_LAUNCHERS.contains(&l), "{l:?} 不该在会话类清单里");
    }

    // System：anchor 是 None，永不算孤儿。
    let sys = make_proc(60, 1);
    let t_sys = ProcTable {
        procs: vec![sys],
        sampled_at_ms: 0,
    };
    let a_sys = attribute(&t_sys, t_sys.get(60).expect("进程在表里"));
    assert_eq!(a_sys.launcher, Launcher::System);
    let empty = ProcTable {
        procs: Vec::new(),
        sampled_at_ms: 0,
    };
    assert!(!is_orphan(&empty, &a_sys), "System 不算孤儿");

    // Docker：锚点进程没了也不算孤儿。
    let mut docker = make_proc(50, 1);
    docker.exe = "Docker".to_string();
    docker.args = vec!["/Applications/Docker.app/Contents/MacOS/Docker".to_string()];
    let mut zsh = make_proc(51, 50);
    zsh.exe = "zsh".to_string();
    zsh.args = vec!["/bin/zsh".to_string()];
    let mut node = make_proc(52, 51);
    node.exe = "node".to_string();
    node.args = vec!["/usr/local/bin/node".to_string(), "server.js".to_string()];
    let t_docker = ProcTable {
        procs: vec![docker, zsh, node],
        sampled_at_ms: 0,
    };
    let a_docker = attribute(&t_docker, t_docker.get(52).expect("服务进程在表里"));
    assert_eq!(a_docker.launcher, Launcher::Docker);
    assert!(!is_orphan(&empty, &a_docker), "Docker 不算孤儿");

    // Unknown：锚点是直接父进程，父进程没了也不算孤儿。
    let parent = make_proc(70, 1);
    let child = make_proc(71, 70);
    let t_unknown = ProcTable {
        procs: vec![parent, child],
        sampled_at_ms: 0,
    };
    let a_unknown = attribute(&t_unknown, t_unknown.get(71).expect("进程在表里"));
    assert_eq!(a_unknown.launcher, Launcher::Unknown);
    assert!(!is_orphan(&empty, &a_unknown), "Unknown 不算孤儿");
}
