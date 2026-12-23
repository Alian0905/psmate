//! 谁拉起的服务（定稿 R-6，规则表 = ADR-0002 决策五的 `LAUNCHER_RULES`）。
//!
//! 判定只读内存里的进程表，不做系统调用。每个启动者一条规则、祖先可执行
//! 文件路径优先于环境变量名、规则按表顺序短路：命中即停，锚点记判定用的
//! 那个祖先进程。环境变量只看名字（前缀）和个别变量的值（TERM_PROGRAM、
//! __CFBundleIdentifier），完整环境只在守护进程内存里用，不落盘。

use std::collections::BTreeMap;

use psmate_proto::Launcher;

use crate::model::{ProcInfo, ProcTable};

/// 判定结果：谁起的，以及判定用的那个祖先进程 (pid, start_secs)。
pub struct Attribution {
    pub launcher: Launcher,
    /// 用来判定的祖先进程；System 收尾和拿不到父进程时是 None。
    pub anchor: Option<(i32, u64)>,
}

/// 会话类启动者（定稿 R-7）：这类启动者的锚点进程没了，服务就是孤儿。
pub const SESSION_LAUNCHERS: &[Launcher] = &[
    Launcher::Codex,
    Launcher::ZCode,
    Launcher::ClaudeCode,
    Launcher::Idea,
    Launcher::VsCode,
    Launcher::Terminal,
];

/// 一条启动者规则，对应 ADR-0002 决策五规则表的一行（每条规则一个启动者）。
struct LauncherRule {
    launcher: Launcher,
    /// 祖先完整可执行路径（小写比较）里要包含的路径段。
    path_contains: &'static [&'static str],
    /// 祖先 exe 名（不带路径，小写比较）要精确等于的项。
    exe_exact: &'static [&'static str],
    /// 环境变量名要命中其中任一前缀，命中个数要求见 min_env_hits。
    env_prefixes: &'static [&'static str],
    /// 环境变量名前缀要求命中几个（IDEA 规则要 ≥ 2，防单个继承变量误判）。
    min_env_hits: usize,
    /// 环境变量的值（小写比较）要包含的片段：(变量名, 片段列表)。
    env_values: &'static [(&'static str, &'static [&'static str])],
}

/// LAUNCHER_RULES：顺序就是判定顺序，第一条命中的规则生效，逐条短路。
/// 规则内部先查祖先可执行文件路径（由近及远逐级），再查环境变量。
/// 表的第 8、9 行（ppid=1 记 System、兜底 Unknown）不是祖先扫描规则，
/// 由 attribute 的收尾逻辑实现。
const LAUNCHER_RULES: &[LauncherRule] = &[
    // 1. ZCode：祖先 exe 路径含 ZCode.app，或环境变量名有 ZCODE_ 前缀。已验证。
    //    必须排在 Claude 之前：ZCode 会话的环境里有 CLAUDE_* 兼容变量，
    //    还有 IDEA_VM_OPTIONS 这类继承变量，单看环境变量名会误判。
    LauncherRule {
        launcher: Launcher::ZCode,
        path_contains: &["zcode.app"],
        exe_exact: &[],
        env_prefixes: &["ZCODE_"],
        min_env_hits: 1,
        env_values: &[],
    },
    // 2. Codex：祖先 exe 名为 codex，或环境变量名有 CODEX_ 前缀。（未验证）
    LauncherRule {
        launcher: Launcher::Codex,
        path_contains: &[],
        exe_exact: &["codex"],
        env_prefixes: &["CODEX_"],
        min_env_hits: 1,
        env_values: &[],
    },
    // 3. Claude Code：祖先 exe 名为 claude 或路径含 Claude，或环境变量名有
    //    CLAUDE_ 前缀。（未验证）
    LauncherRule {
        launcher: Launcher::ClaudeCode,
        path_contains: &["claude"],
        exe_exact: &["claude"],
        env_prefixes: &["CLAUDE_"],
        min_env_hits: 1,
        env_values: &[],
    },
    // 4. IDEA：祖先 exe 路径含 IntelliJ IDEA.app，或 __CFBundleIdentifier 的值
    //    含 jetbrains，或环境变量名同时命中 IDEA_* ≥ 2 个。（未验证）
    LauncherRule {
        launcher: Launcher::Idea,
        path_contains: &["intellij idea.app"],
        exe_exact: &[],
        env_prefixes: &["IDEA_"],
        min_env_hits: 2,
        env_values: &[("__CFBundleIdentifier", &["jetbrains"])],
    },
    // 5. VS Code：祖先 exe 路径含 Visual Studio Code 或 exe 名为 Code Helper，
    //    或 TERM_PROGRAM 的值为 vscode。（未验证）
    LauncherRule {
        launcher: Launcher::VsCode,
        path_contains: &["visual studio code"],
        exe_exact: &["code helper"],
        env_prefixes: &[],
        min_env_hits: 1,
        env_values: &[("TERM_PROGRAM", &["vscode"])],
    },
    // 6. 终端：TERM_PROGRAM 的值为常见终端之一，或祖先 exe 路径含对应的
    //    终端应用。（未验证）
    LauncherRule {
        launcher: Launcher::Terminal,
        path_contains: &[
            "terminal.app",
            "iterm.app",
            "warp.app",
            "kitty.app",
            "wezterm.app",
            "ghostty.app",
        ],
        exe_exact: &[],
        env_prefixes: &[],
        min_env_hits: 1,
        env_values: &[(
            "TERM_PROGRAM",
            &[
                "Apple_Terminal",
                "iTerm.app",
                "WarpTerminal",
                "kitty",
                "WezTerm",
                "ghostty",
            ],
        )],
    },
    // 7. Docker：祖先 exe 路径含 Docker.app / com.docker.docker，或环境变量名
    //    有 DOCKER_ 前缀。（未验证）
    LauncherRule {
        launcher: Launcher::Docker,
        path_contains: &["docker.app", "com.docker.docker"],
        exe_exact: &[],
        env_prefixes: &["DOCKER_"],
        min_env_hits: 1,
        env_values: &[],
    },
];

/// 判定一条进程是谁起的。沿祖先链由近及远（祖先链本身到 pid 1 或 20 级为止），
/// 按 LAUNCHER_RULES 逐条短路；第一条命中的规则生效。全都不命中时收尾：
/// ppid 是 1 记 System，否则记 Unknown 锚到直接父进程。
pub fn attribute(procs: &ProcTable, p: &ProcInfo) -> Attribution {
    let ancestors = procs.ancestors(p.pid);
    for rule in LAUNCHER_RULES {
        // 祖先可执行文件路径优先：由近及远逐级找，第一个命中的祖先就是锚点。
        if let Some(ancestor) = ancestors.iter().find(|a| exe_rule_hit(rule, a)) {
            return Attribution {
                launcher: rule.launcher,
                anchor: Some((ancestor.pid, ancestor.start_secs)),
            };
        }
        // 再看环境变量：环境随进程继承下来，看服务进程自己身上的就够了。
        // 环境信号认不出具体哪级祖先是启动者，锚到直接父进程。
        if env_rule_hit(rule, &p.env) {
            return Attribution {
                launcher: rule.launcher,
                anchor: parent_anchor(procs, p),
            };
        }
    }
    if p.ppid == 1 {
        Attribution {
            launcher: Launcher::System,
            anchor: None,
        }
    } else {
        Attribution {
            launcher: Launcher::Unknown,
            anchor: parent_anchor(procs, p),
        }
    }
}

/// 直接父进程的锚点；父进程不在采样表里（ppid 悬空）时给 None。
fn parent_anchor(procs: &ProcTable, p: &ProcInfo) -> Option<(i32, u64)> {
    procs
        .get(p.ppid)
        .map(|parent| (parent.pid, parent.start_secs))
}

/// 规则的祖先可执行文件信号是否命中：exe 名精确等于，或完整路径包含路径段。
fn exe_rule_hit(rule: &LauncherRule, a: &ProcInfo) -> bool {
    let exe_low = a.exe.to_lowercase();
    if rule.exe_exact.iter().any(|name| exe_low == *name) {
        return true;
    }
    // 完整路径取 args[0]；只有 exe 名的数据（如夹具造数）退回 exe。
    let path_low = a.args.first().unwrap_or(&a.exe).to_lowercase();
    rule.path_contains.iter().any(|seg| path_low.contains(seg))
}

/// 规则的环境变量信号是否命中：变量名前缀命中数够，或个别变量的值含片段。
/// 值比较统一用包含（TERM_PROGRAM 的取值就是那些字面量，包含与相等等价）。
fn env_rule_hit(rule: &LauncherRule, env: &BTreeMap<String, String>) -> bool {
    let prefix_hit = !rule.env_prefixes.is_empty()
        && env
            .keys()
            .filter(|name| rule.env_prefixes.iter().any(|pre| name.starts_with(pre)))
            .count()
            >= rule.min_env_hits;
    if prefix_hit {
        return true;
    }
    rule.env_values.iter().any(|(name, parts)| {
        env.get(*name).is_some_and(|value| {
            let value_low = value.to_lowercase();
            parts
                .iter()
                .any(|part| value_low.contains(&part.to_lowercase()))
        })
    })
}
