//! PSMate 计划② Task 3 的探测程序（spike，不进工作区，不发布）。
//!
//! 子命令：
//! - `time`          各采集对象跑 5 次，打印中位数和 p95（nearest-rank：排序后取第 ceil(0.95*n) 个），
//!                   并报告本进程自身的 RSS 增量。
//! - `probe`         打印祖先链（pid、可执行文件名、完整路径）和名字命中关键字的
//!                   环境变量名。**只打印变量名，绝不打印值。**
//! - `save <目录>`   把外部命令的原始输出写成夹具，并把 `$HOME`（含用户名）替换成 `/Users/xxx`。
//!
//! 安全：全部只读探测，不 kill 任何系统进程；唯一例外是本程序自己启动、且超时的
//! 外部命令子进程（kill 只作用于自己刚 spawn 的那个 pid）。

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use sysinfo::{Pid, ProcessesToUpdate, System};

/// 超时口径：docker/brew 卡死时一轮采样要留在 G-04 的 2 秒内（并行采样时
/// 总耗时 = max(各来源) + sysinfo），所以各留 1.5 秒；lsof 不在 G-04 约束里，3 秒。
const TIMEOUT_LSOF: Duration = Duration::from_secs(3);
const TIMEOUT_DOCKER: Duration = Duration::from_millis(1500);
const TIMEOUT_BREW: Duration = Duration::from_millis(1500);
const RUNS: usize = 5;
/// probe 祖先链的最深层级（与 psmate-core 的 `ancestors` 上限一致）。
const MAX_DEPTH: usize = 20;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(|s| s.as_str()) {
        Some("time") => cmd_time(),
        Some("probe") => cmd_probe(),
        Some("save") => {
            let dir = args
                .get(1)
                .cloned()
                .unwrap_or_else(|| "crates/psmate-daemon/tests/fixtures".into());
            cmd_save(&PathBuf::from(dir));
        }
        _ => {
            eprintln!("用法: collect time | collect probe | collect save <夹具目录>");
            std::process::exit(2);
        }
    }
}

// ---------------------------------------------------------------- time ----

struct CmdOutcome {
    program: String,
    ok: bool,
    timed_out: bool,
    stdout: String,
    stderr: String,
    elapsed: Duration,
}

impl CmdOutcome {
    fn failed(&self) -> String {
        if self.timed_out {
            "超时".into()
        } else {
            let first = self.stderr.lines().next().unwrap_or("").to_string();
            if first.is_empty() {
                format!("退出码 {:?}", self.stderr)
            } else {
                first
            }
        }
    }
}

/// 带超时地跑一条外部命令。超时或结束时才 kill 自己 spawn 的子进程（含其子进程，
/// 独立进程组，防止 sleep 这类孙进程继承管道导致 EOF 迟迟不来）。
fn run_cmd<I, S>(program: &str, args: I, timeout: Duration) -> CmdOutcome
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    use std::os::unix::process::CommandExt;
    let args: Vec<S> = args.into_iter().collect();
    let start = Instant::now();
    let spawned = Command::new(program)
        .args(&args)
        .process_group(0)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = match spawned {
        Ok(c) => c,
        Err(e) => {
            return CmdOutcome {
                program: program.into(),
                ok: false,
                timed_out: false,
                stdout: String::new(),
                stderr: format!("spawn 失败: {e}"),
                elapsed: start.elapsed(),
            }
        }
    };
    let mut out_pipe = child.stdout.take().expect("stdout 已接管");
    let mut err_pipe = child.stderr.take().expect("stderr 已接管");
    let t_out = std::thread::spawn(move || {
        let mut v = Vec::new();
        let _ = out_pipe.read_to_end(&mut v);
        v
    });
    let t_err = std::thread::spawn(move || {
        let mut v = Vec::new();
        let _ = err_pipe.read_to_end(&mut v);
        v
    });
    let deadline = Instant::now() + timeout;
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) => {
                if Instant::now() >= deadline {
                    // 只杀自己刚 spawn 的这个子进程所在的进程组（负 pid）。
                    unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
                    let _ = child.wait();
                    timed_out = true;
                    break None;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(_) => break None,
        }
    };
    let elapsed = start.elapsed();
    let stdout = String::from_utf8_lossy(&t_out.join().unwrap_or_default()).into_owned();
    let stderr = String::from_utf8_lossy(&t_err.join().unwrap_or_default()).into_owned();
    CmdOutcome {
        program: program.into(),
        ok: !timed_out && status.is_some_and(|s| s.success()),
        timed_out,
        stdout,
        stderr,
        elapsed,
    }
}

/// brew 不一定在非交互 shell 的 PATH 里，按 daemon 未来会用的顺序找。
const BREW_CANDIDATES: &[&str] = &["brew", "/opt/homebrew/bin/brew", "/usr/local/bin/brew"];

fn run_brew(args: &[&str], timeout: Duration) -> CmdOutcome {
    for program in BREW_CANDIDATES {
        let r = run_cmd(program, args, timeout);
        if !r.stderr.starts_with("spawn 失败") {
            return r;
        }
    }
    // 全都 spawn 失败：返回最后一次的结果供报告。
    run_cmd(BREW_CANDIDATES[0], args, timeout)
}

fn self_pid() -> Pid {
    Pid::from_u32(std::process::id())
}

fn self_rss() -> u64 {
    let mut sys = System::new();
    sys.refresh_processes(ProcessesToUpdate::Some(&[self_pid()]), true);
    sys.process(self_pid()).map(|p| p.memory()).unwrap_or(0)
}

fn mb(bytes: u64) -> String {
    format!("{:.1} MiB", bytes as f64 / 1024.0 / 1024.0)
}

fn ms(d: Duration) -> String {
    format!("{:.1}", d.as_secs_f64() * 1000.0)
}

/// 中位数和 p95。p95 用 nearest-rank：排序后取第 ceil(0.95*n) 个（n=5 时即最大值）。
fn median_p95(mut v: Vec<f64>) -> (f64, f64) {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let n = v.len();
    let med = v[n / 2];
    let idx = ((0.95 * n as f64).ceil() as usize).clamp(1, n) - 1;
    (med, v[idx])
}

/// 一次 sysinfo 全量进程表刷新（新建 System，模拟 daemon 每轮采样的用法）。
fn sample_table() -> (Duration, usize) {
    let start = Instant::now();
    let mut sys = System::new();
    sys.refresh_processes(ProcessesToUpdate::All, true);
    let n = sys.processes().len();
    (start.elapsed(), n)
}

fn cmd_time() {
    println!("== G-01/G-04 采集耗时测量（每个对象 {RUNS} 次）==");
    println!("机器: macOS {} arm64，时间 {}\n", macOS_version(), local_now());
    let base_rss = self_rss();
    println!("spike 自身 RSS 起点: {}", mb(base_rss));

    // 1. sysinfo 全量进程表
    let mut table_times = Vec::new();
    let mut table_size = 0usize;
    for _ in 0..RUNS {
        let (d, n) = sample_table();
        table_times.push(d.as_secs_f64() * 1000.0);
        table_size = n;
    }
    let rss_after_sysinfo = self_rss();

    // 2. 外部命令
    let lsof_ports_args = ["-nP", "-iTCP", "-sTCP:LISTEN", "-Fpn"];
    let netstat_args = ["-anv", "-p", "tcp"];
    let docker_args = ["ps", "--format", "{{json .}}"];
    let brew_args = ["services", "list", "--json"];

    let mut report: Vec<(String, Vec<f64>, String)> = Vec::new();
    let mut failures: Vec<String> = Vec::new();

    let targets: [(&str, &str, &[&str], Duration); 4] = [
        ("lsof -nP -iTCP -sTCP:LISTEN -Fpn", "lsof", &lsof_ports_args, TIMEOUT_LSOF),
        ("netstat -anv -p tcp", "netstat", &netstat_args, TIMEOUT_LSOF),
        ("docker ps --format '{{json .}}'", "docker", &docker_args, TIMEOUT_DOCKER),
        ("brew services list --json", "brew", &brew_args, TIMEOUT_BREW),
    ];
    for (label, program, args, timeout) in targets {
        let mut times = Vec::new();
        let mut notes = Vec::new();
        for _ in 0..RUNS {
            let r = if program == "brew" {
                run_brew(args, timeout)
            } else {
                run_cmd(program, args, timeout)
            };
            times.push(r.elapsed.as_secs_f64() * 1000.0);
            if !r.ok {
                notes.push(format!("失败({}): {}", ms(r.elapsed), r.failed()));
            }
        }
        if !notes.is_empty() {
            failures.push(format!("{label}: {}", notes[0]));
        }
        report.push((label.into(), times, String::new()));
    }
    let rss_after_cmds = self_rss();

    // 3. 五个候选进程各跑一次 lsof -a -p <pid> -d 1,2 -Fn
    let (_, n_last) = sample_table();
    table_size = n_last;
    let mut sys = System::new();
    sys.refresh_processes(ProcessesToUpdate::All, true);
    let cands = pick_candidates(&sys);
    println!("候选进程（java/node/python 优先，其余用当前用户的在跑进程补足）:");
    let mut fd_times: Vec<(String, f64, bool)> = Vec::new();
    for c in &cands {
        println!("  pid={} kind={} exe={}", c.pid, c.kind, c.exe);
        let r = run_cmd(
            "lsof",
            &["-a", "-p", &c.pid.to_string(), "-d", "1,2", "-Fn"],
            TIMEOUT_LSOF,
        );
        fd_times.push((format!("lsof_fd pid={} ({})", c.pid, c.kind), r.elapsed.as_secs_f64() * 1000.0, r.ok));
    }
    let rss_end = self_rss();

    // 打印表格
    println!("\n{:<38}{:>10}{:>10}{:>8}", "对象", "中位数", "p95", "单位");
    println!("{}", "-".repeat(66));
    let (med, p95) = median_p95(table_times.clone());
    println!(
        "{:<38}{:>10}{:>10}{:>8}",
        format!("sysinfo 全量进程表 ({}个进程)", table_size),
        format!("{med:.1}"),
        format!("{p95:.1}"),
        "ms"
    );
    for (label, times, _) in &report {
        let (med, p95) = median_p95(times.clone());
        println!("{:<38}{:>10}{:>10}{:>8}", label, format!("{med:.1}"), format!("{p95:.1}"), "ms");
    }
    for (label, t_ms, ok) in &fd_times {
        println!("{:<38}{:>10.1}{:>10}{:>8}", label, t_ms, "-", if *ok { "" } else { "(失败)" });
    }

    // 一轮采集合计 = 各对象同口径相加（lsof_fd 按 5 个候选求和）
    let sum_med: f64 = {
        let (m, _) = median_p95(table_times.clone());
        let mut s = m;
        for (_, times, _) in &report {
            let (m, _) = median_p95(times.clone());
            s += m;
        }
        for (_, t_ms, _) in &fd_times {
            s += *t_ms;
        }
        s
    };
    let sum_p95: f64 = {
        let (_, p) = median_p95(table_times.clone());
        let mut s = p;
        for (_, times, _) in &report {
            let (_, p) = median_p95(times.clone());
            s += p;
        }
        for (_, t_ms, _) in &fd_times {
            s += *t_ms;
        }
        s
    };
    println!(
        "{:<38}{:>10.1}{:>10.1}{:>8}",
        "一轮采样合计（串行口径）", sum_med, sum_p95, "ms"
    );

    // 并行一轮：sysinfo + 4 路外部命令 + 5 个候选的 lsof_fd 同时跑。
    // 这是 ADR-0002 建议的 daemon 实际形态，G-04 按 this 口径核对 2 秒约束。
    let mut par_times: Vec<f64> = Vec::new();
    for _ in 0..RUNS {
        par_times.push(one_round_parallel(&cands).as_secs_f64() * 1000.0);
    }
    let (par_med, par_p95) = median_p95(par_times);
    println!(
        "{:<38}{:>10.1}{:>10.1}{:>8}",
        "一轮采样合计（并行口径）", par_med, par_p95, "ms"
    );

    println!("\n失败/超时明细（首次）:");
    if failures.is_empty() {
        println!("  无");
    } else {
        for f in &failures {
            println!("  {f}");
        }
    }

    println!("\nRSS 增量:");
    println!("  起点 {} → sysinfo 后 {} → 外部命令后 {} → 结束 {}",
        mb(base_rss), mb(rss_after_sysinfo), mb(rss_after_cmds), mb(rss_end));
    println!("  全程增量 {}，其中 sysinfo 阶段 {}",
        mb(rss_end - base_rss), mb(rss_after_sysinfo - base_rss));
    println!("\n口径: 每次测量都新建 System / 重新 spawn 外部命令；p95 为 nearest-rank（5 次中的最大值）。");
}

#[derive(Clone)]
struct Cand {
    pid: u32,
    kind: String,
    name: String,
    exe: String,
}

/// 并行跑一轮采样：sysinfo（主线程）+ lsof/netstat/docker/brew + 每个候选一个
/// lsof_fd，全部并发。返回整轮耗时。对应 daemon 采样循环的真实形态。
fn one_round_parallel(cands: &[Cand]) -> Duration {
    let start = Instant::now();
    let mut handles = Vec::new();
    let targets: [(&str, &[&str], Duration); 3] = [
        ("lsof", &["-nP", "-iTCP", "-sTCP:LISTEN", "-Fpn"], TIMEOUT_LSOF),
        ("netstat", &["-anv", "-p", "tcp"], TIMEOUT_LSOF),
        ("docker", &["ps", "--format", "{{json .}}"], TIMEOUT_DOCKER),
    ];
    for (program, args, timeout) in targets {
        let program = program.to_string();
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        handles.push(std::thread::spawn(move || {
            run_cmd(&program, args.iter().map(|s| s.as_str()), timeout)
        }));
    }
    handles.push(std::thread::spawn(|| {
        for program in BREW_CANDIDATES {
            let r = run_cmd(program, ["services", "list", "--json"], TIMEOUT_BREW);
            if !r.stderr.starts_with("spawn 失败") {
                return r;
            }
        }
        run_cmd(BREW_CANDIDATES[0], ["services", "list", "--json"], TIMEOUT_BREW)
    }));
    for c in cands {
        let pid = c.pid.to_string();
        handles.push(std::thread::spawn(move || {
            run_cmd("lsof", ["-a", "-p", pid.as_str(), "-d", "1,2", "-Fn"], TIMEOUT_LSOF)
        }));
    }
    // sysinfo 与外部命令并发。
    let (_, _) = sample_table();
    for h in handles {
        let _ = h.join();
    }
    start.elapsed()
}

/// 挑 5 个候选进程：java、node、python 各一个（当前用户的），不足的用当前用户的
/// 其他进程按名字字母序补足。
fn pick_candidates(sys: &System) -> Vec<Cand> {
    let me = sys
        .process(self_pid())
        .and_then(|p| p.user_id().cloned());
    let mut rows: Vec<Cand> = sys
        .processes()
        .iter()
        .filter(|(_, p)| {
            p.user_id()
                .zip(me.as_ref())
                .is_some_and(|(u, m)| u == m)
        })
        .map(|(pid, p)| Cand {
            pid: pid.as_u32(),
            kind: String::new(),
            name: p.name().to_string_lossy().into_owned(),
            exe: p.exe().map(|e| e.display().to_string()).unwrap_or_default(),
        })
        .filter(|c| c.pid != std::process::id())
        .collect();
    rows.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));

    let mut picked: Vec<Cand> = Vec::new();
    for (kind, needle) in [("java", "java"), ("node", "node"), ("python", "python")] {
        if let Some(c) = rows
            .iter()
            .find(|c| {
                let hay = format!("{} {}", c.name, c.exe).to_lowercase();
                hay.contains(needle)
            })
            .cloned()
        {
            let mut c = c;
            c.kind = kind.into();
            picked.push(c);
        }
    }
    for c in &rows {
        if picked.len() >= 5 {
            break;
        }
        if picked.iter().any(|p| p.pid == c.pid) {
            continue;
        }
        let mut c = c.clone();
        c.kind = "other".into();
        picked.push(c);
    }
    picked
}

#[allow(non_snake_case)]
fn macOS_version() -> String {
    let r = run_cmd("sw_vers", &["-productVersion"], Duration::from_secs(2));
    r.stdout.trim().into()
}

fn local_now() -> String {
    let r = run_cmd("date", &["+%Y-%m-%d %H:%M %Z"], Duration::from_secs(2));
    r.stdout.trim().into()
}

// --------------------------------------------------------------- probe ----

/// 命中的环境变量名片段（只看名字，不看值）。
const ENV_KEYS: &[&str] = &[
    "TERM_PROGRAM", "CLAUDE", "CODEX", "ZCODE", "CURSOR", "IDEA", "VSCODE",
    "ITERM", "WARP", "KITTY", "WEZTERM", "GHOSTTY", "__CFBundleIdentifier",
];

fn cmd_probe() {
    let mut sys = System::new();
    sys.refresh_processes(ProcessesToUpdate::All, true);

    println!("== 祖先链（由近及远，最多 {MAX_DEPTH} 级）==");
    let mut pid = self_pid();
    for _ in 0..MAX_DEPTH {
        let Some(p) = sys.process(pid) else {
            println!("pid={} <进程已退出，祖先链终止>", pid.as_u32());
            break;
        };
        let exe = p.exe().map(|e| e.display().to_string()).unwrap_or_default();
        let name = p.name().to_string_lossy();
        println!("pid={:<7} name={:<24} exe={}", pid.as_u32(), name, exe);
        match p.parent() {
            Some(pp) if pp.as_u32() > 0 => pid = pp,
            _ => break,
        }
    }

    println!("\n== 命中的环境变量名（只打印名字，不打印值）==");
    let mut names: Vec<String> = std::env::vars_os()
        .map(|(k, _)| k.to_string_lossy().into_owned())
        .filter(|k| ENV_KEYS.iter().any(|pat| k.contains(pat)))
        .collect();
    names.sort();
    names.dedup();
    if names.is_empty() {
        println!("(无)");
    } else {
        for n in names {
            println!("{n}");
        }
    }
}

// ---------------------------------------------------------------- save ----

fn sanitize(text: &str, home: &str, user: &str) -> String {
    let mut out = text.replace(home, "/Users/xxx");
    // 用户名独立出现的场合也替换。
    if !user.is_empty() {
        out = out.replace(&user, "xxx");
    }
    out
}

fn write_fixture(dir: &Path, name: &str, header: &str, body: &str) {
    let home = std::env::var("HOME").unwrap_or_default();
    let user = Path::new(&home)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let text = sanitize(body, &home, &user);
    let path = dir.join(name);
    fs::write(&path, format!("{header}\n{text}")).expect("写夹具失败");
    println!("写出 {}（{} 行，已脱敏）", path.display(), text.lines().count());
}

/// docker 未运行时的合成夹具：按 `docker ps --format '{{json .}}'` 的真实 schema
/// 手工构造（字段与新版 Docker 的输出一致），端口映射含 Task 11 要解析的格式。
const SYNTHETIC_DOCKER_PS: &str = r#"{"Command":"\"nginx -g 'daemon off;'\"","CreatedAt":"2026-12-21 10:00:00 +0800 CST","ID":"a1b2c3d4e5f6","Image":"nginx:1.27-alpine","Labels":"com.docker.compose.project=demo","LocalVolumes":"0","Mounts":"","Names":"demo-web","Networks":"bridge","Ports":"0.0.0.0:8080->80/tcp, [::]:8080->80/tcp","RunningFor":"2 days ago","Size":"0B","State":"running","Status":"Up 2 days"}
{"Command":"\"redis-server\"","CreatedAt":"2026-12-22 09:30:00 +0800 CST","ID":"b2c3d4e5f6a1","Image":"redis:7-alpine","Labels":"","LocalVolumes":"0","Mounts":"","Names":"demo-redis","Networks":"bridge","Ports":"0.0.0.0:16379->6379/tcp, [::]:16379->6379/tcp","RunningFor":"26 hours ago","Size":"0B","State":"running","Status":"Up 26 hours"}
{"Command":"\"java -jar app.jar\"","CreatedAt":"2026-12-23 08:15:00 +0800 CST","ID":"c3d4e5f6a1b2","Image":"openjdk:21-slim","Labels":"com.docker.compose.project=demo","LocalVolumes":"1","Mounts":"/host/path:/work","Names":"demo-api","Networks":"bridge","Ports":"0.0.0.0:10095->1005/tcp, [::]:10095->1005/tcp","RunningFor":"3 hours ago","Size":"0B","State":"running","Status":"Up 3 hours"}
"#;

fn cmd_save(dir: &Path) {
    fs::create_dir_all(dir).expect("创建夹具目录失败");
    println!("夹具目录: {}", dir.display());

    // 1. lsof 监听端口
    let r = run_cmd("lsof", &["-nP", "-iTCP", "-sTCP:LISTEN", "-Fpn"], TIMEOUT_LSOF);
    write_fixture(
        dir,
        "lsof_ports.txt",
        "# 夹具来源: lsof -nP -iTCP -sTCP:LISTEN -Fpn（真实输出，$HOME 已替换为 /Users/xxx）",
        &r.stdout,
    );

    // 2. netstat
    let r = run_cmd("netstat", &["-anv", "-p", "tcp"], TIMEOUT_LSOF);
    write_fixture(
        dir,
        "netstat_anv.txt",
        "# 夹具来源: netstat -anv -p tcp（真实输出）",
        &r.stdout,
    );

    // 3. docker ps（daemon 未运行时写合成夹具）
    let r = run_cmd("docker", &["ps", "--format", "{{json .}}"], TIMEOUT_DOCKER);
    if r.ok && !r.stdout.trim().is_empty() {
        write_fixture(
            dir,
            "docker_ps.jsonl",
            "# 夹具来源: docker ps --format '{{json .}}'（真实输出）",
            &r.stdout,
        );
    } else {
        let why = if r.timed_out {
            "超时".into()
        } else if r.stderr.is_empty() {
            "spawn 失败".into()
        } else {
            r.stderr.lines().next().unwrap_or("").to_string()
        };
        write_fixture(
            dir,
            "docker_ps.jsonl",
            "# 合成夹具，docker 未运行，原生冒烟时替换。schema 与 docker ps --format '{{json .}}' 一致；解析时跳过 # 开头的行。",
            SYNTHETIC_DOCKER_PS,
        );
        println!("docker 不可用（{why}），写入合成夹具");
    }

    // 4. brew services
    let r = run_brew(&["services", "list", "--json"], TIMEOUT_BREW);
    if r.ok {
        write_fixture(
            dir,
            "brew_services.json",
            "# 夹具来源: brew services list --json（真实输出）",
            &r.stdout,
        );
    } else {
        println!("brew 不可用（{}），未写 brew_services.json", r.failed());
    }

    // 5. lsof_fd：5 个候选进程各一次，合并写入（分段注释标明 pid 与 exe）
    let mut sys = System::new();
    sys.refresh_processes(ProcessesToUpdate::All, true);
    let cands = pick_candidates(&sys);
    let mut body = String::new();
    for c in &cands {
        let r = run_cmd(
            "lsof",
            &["-a", "-p", &c.pid.to_string(), "-d", "1,2", "-Fn"],
            TIMEOUT_LSOF,
        );
        let home = std::env::var("HOME").unwrap_or_default();
        let user = Path::new(&home)
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        body.push_str(&format!(
            "# 段: pid={} kind={} exe={}（lsof -a -p {} -d 1,2 -Fn）\n",
            c.pid,
            c.kind,
            sanitize(&c.exe, &home, &user),
            c.pid
        ));
        body.push_str(&r.stdout);
        if !r.stderr.trim().is_empty() {
            body.push_str(&format!("# stderr: {}", r.stderr.trim()));
        }
        body.push('\n');
    }
    write_fixture(
        dir,
        "lsof_fd.txt",
        "# 夹具来源: lsof -a -p <pid> -d 1,2 -Fn 对 5 个候选进程各一次（真实输出，合并；# 行为段头，解析时跳过）",
        &body,
    );
}
