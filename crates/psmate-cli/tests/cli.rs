//! Task 15 的命令行集成测试：起真守护进程 + 真 `psmate` 二进制。
//!
//! 安全线（全局约束）：每个测试独立临时 `PSMATE_HOME`，全部进程带
//! `PSMATE_TEST_ID=psmate-test-<用例>` 标记，`PSMATE_DAEMON_PATH` 指到
//! daemon 二进制（测试没法把两个二进制放进同一目录）；结束时优雅停
//! （daemon stop --services）再核对无残留。不按端口或程序名批量杀。

use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

use psmate_core::key::service_key;
use psmate_proto::client::UdsClient;
use psmate_proto::wire::Request;

/// psmate 二进制的路径：cargo 运行测试时通过 CARGO_BIN_EXE_psmate 提供。
fn psmate_bin() -> PathBuf {
    let Some(path) = std::env::var_os("CARGO_BIN_EXE_psmate") else {
        panic!("CARGO_BIN_EXE_psmate 没设：本测试只能由 cargo test 运行");
    };
    PathBuf::from(path)
}

/// daemon 二进制的路径：优先 CARGO_BIN_EXE_psmate-daemon；拿不到就取
/// psmate 同目录的 psmate-daemon（两个二进制都在 target/debug，同目录一定有）。
fn daemon_bin() -> PathBuf {
    if let Some(path) = std::env::var_os("CARGO_BIN_EXE_psmate-daemon") {
        return PathBuf::from(path);
    }
    let sibling = psmate_bin().with_file_name("psmate-daemon");
    assert!(
        sibling.is_file(),
        "找不到 psmate-daemon 二进制（{}）。先 cargo build -p psmate-daemon。",
        sibling.display()
    );
    sibling
}

/// 长跑命令的等待上限。
const WAIT_LIMIT: Duration = Duration::from_secs(20);
/// 轮询间隔。
const POLL_STEP: Duration = Duration::from_millis(300);

/// 一个测试的隔离环境：临时根目录 + 真 psmate 子进程封装 + 结束清理。
struct CliEnv {
    case: String,
    root: PathBuf,
    /// 守护进程 pid（从 socket 连接的 LOCAL_PEERPID 取回），结束时必杀。
    daemon_pid: Option<i32>,
    /// 长跑的 psmate 子进程（run 一个长命令那种）。
    children: Vec<Child>,
    /// 托管服务的子进程 pid（快照里看到的），结束核对用。
    service_pids: Vec<i32>,
}

impl CliEnv {
    fn new(case: &str) -> CliEnv {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        // 名字故意短：macOS 的 socket 路径受 SUN_LEN（104 字节）限制。
        let root = std::env::temp_dir().join(format!("psmate-cli-t-{}-{seq}", std::process::id()));
        std::fs::create_dir_all(&root).expect("创建临时目录失败");
        CliEnv {
            case: case.to_string(),
            root,
            daemon_pid: None,
            children: Vec::new(),
            service_pids: Vec::new(),
        }
    }

    fn sock(&self) -> PathBuf {
        self.root.join("run").join("ps.sock")
    }

    /// 跑一次 psmate 子命令并收集输出。环境覆盖：(名, Some(值)) 设上、
    /// (名, None) 移除。
    fn run(&self, args: &[&str], env_overrides: &[(&str, Option<&str>)]) -> Output {
        let mut cmd = self.psmate_command(args);
        for (key, value) in env_overrides {
            match value {
                Some(v) => {
                    cmd.env(key, v);
                }
                None => {
                    cmd.env_remove(key);
                }
            }
        }
        cmd.output().expect("psmate 子进程启动失败")
    }

    fn psmate_command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(psmate_bin());
        cmd.args(args)
            .env("PSMATE_HOME", &self.root)
            .env("PSMATE_DAEMON_PATH", daemon_bin())
            .env("PSMATE_TEST_ID", format!("psmate-test-{}", self.case))
            .stdin(Stdio::null());
        cmd
    }

    /// 起一个长跑的 psmate 子进程（独立进程组，结束必杀），返回 pid。
    /// 独立进程组是必须的：daemon 由 ensure_daemon 在 psmate 的进程组里
    /// 拉起，杀组就能连 daemon 一起带走，且不会误伤测试进程自己。
    fn spawn(&mut self, args: &[&str]) -> i32 {
        let mut cmd = self.psmate_command(args);
        cmd.stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0);
        let child = cmd.spawn().expect("psmate 长跑子进程启动失败");
        let pid = child.id() as i32;
        self.children.push(child);
        pid
    }

    /// 等一个长跑子进程退出（按 pid 找），返回退出码；超时杀掉并 panic。
    fn wait_child(&mut self, pid: i32, limit: Duration) -> i32 {
        let deadline = Instant::now() + limit;
        loop {
            let child = self
                .children
                .iter_mut()
                .find(|c| c.id() as i32 == pid)
                .expect("要等的子进程不在跟踪表");
            match child.try_wait() {
                Ok(Some(status)) => {
                    return status
                        .code()
                        .unwrap_or_else(|| panic!("子进程被信号终止而不是自己退出：{status:?}"))
                }
                Ok(None) => {
                    if Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        panic!("{limit:?} 内子进程（pid {pid}）没有退出");
                    }
                    thread::sleep(Duration::from_millis(50));
                }
                Err(err) => panic!("查询子进程状态失败：{err}"),
            }
        }
    }

    /// 拉一次 ls --json（默认只放在跑的；all = 含已停止）。
    fn ls_json(&self, all: bool) -> Value {
        let mut args = vec!["ls", "--json"];
        if all {
            args.push("--all");
        }
        let out = self.run(&args, &[]);
        assert_eq!(
            out.status.code(),
            Some(0),
            "ls --json 应当成功，stderr：{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_str(&String::from_utf8_lossy(&out.stdout))
            .expect("ls --json 输出应是合法 JSON")
    }

    fn rows(value: &Value) -> &[Value] {
        value["services"].as_array().expect("services 应是数组")
    }

    /// 打开一条 Watch 连接把采样间隔压到 2 秒（快照推得勤，轮询等行更快）。
    fn hold_watch(&self) -> Option<UdsClient> {
        let mut client = UdsClient::connect(&self.sock()).ok()?;
        client.call(Request::Watch).ok()?;
        Some(client)
    }

    /// 等一个键的行出现在（含已停止的）列表里，返回那一行。
    fn wait_row_by_key(&mut self, key: &str) -> Value {
        let _watch = self.hold_watch();
        let deadline = Instant::now() + WAIT_LIMIT;
        loop {
            let value = self.ls_json(true);
            let found = Self::rows(&value)
                .iter()
                .find(|row| row["id"] == *key)
                .cloned();
            if let Some(row) = found {
                if let Some(pid) = row["pid"].as_i64() {
                    self.service_pids.push(pid as i32);
                }
                return row;
            }
            assert!(
                Instant::now() < deadline,
                "{WAIT_LIMIT:?} 内没等到键 {key} 的行出现在列表里"
            );
            thread::sleep(POLL_STEP);
        }
    }

    /// 等一个名字的在跑行出现，返回那一行；pid 记入跟踪表。
    fn wait_service(&mut self, name: &str) -> Value {
        let _watch = self.hold_watch();
        let deadline = Instant::now() + WAIT_LIMIT;
        loop {
            let value = self.ls_json(false);
            let found = Self::rows(&value)
                .iter()
                .find(|row| row["name"] == *name)
                .cloned();
            if let Some(row) = found {
                if let Some(pid) = row["pid"].as_i64() {
                    self.service_pids.push(pid as i32);
                }
                return row;
            }
            assert!(
                Instant::now() < deadline,
                "{WAIT_LIMIT:?} 内没等到服务 {name} 出现在在跑列表里"
            );
            thread::sleep(POLL_STEP);
        }
    }

    /// 等一行从「在跑」的列表里消失（停止完成）。
    fn wait_service_gone(&mut self, key: &str) {
        let _watch = self.hold_watch();
        let deadline = Instant::now() + WAIT_LIMIT;
        loop {
            let value = self.ls_json(false);
            let still = Self::rows(&value).iter().any(|row| row["id"] == *key);
            if !still {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "{WAIT_LIMIT:?} 内没等到服务 {key} 从在跑列表消失"
            );
            thread::sleep(POLL_STEP);
        }
    }

    /// 从 socket 连接上取回守护进程 pid 记入跟踪表（结束时必杀用）。
    fn refresh_daemon_pid(&mut self) {
        if let Ok(stream) = UnixStream::connect(self.sock()) {
            if let Some(pid) = local_peer_pid(&stream) {
                self.daemon_pid = Some(pid);
            }
        }
    }

    /// 结束清理：优雅停（daemon stop --services），必杀兜底，核对无残留，
    /// 删临时目录。
    fn finish(mut self) {
        let out = self.run(&["daemon", "stop", "--services"], &[]);
        assert_eq!(
            out.status.code(),
            Some(0),
            "daemon stop --services 应当成功，stderr：{}",
            String::from_utf8_lossy(&out.stderr)
        );
        self.refresh_daemon_pid();
        self.kill_all_and_verify();
        let _ = std::fs::remove_dir_all(&self.root);
    }

    /// 兜底必杀 + 核对：杀跟踪到的全部进程（进程组），确认都不在了。
    fn kill_all_and_verify(&mut self) {
        let mut leftovers = Vec::new();
        for mut child in self.children.drain(..) {
            let pid = child.id() as i32;
            unsafe {
                let _ = libc::kill(-pid, libc::SIGKILL);
                let _ = libc::kill(pid, libc::SIGKILL);
            }
            let _ = child.wait();
        }
        let mut pids: Vec<i32> = std::mem::take(&mut self.service_pids);
        if let Some(pid) = self.daemon_pid.take() {
            pids.push(pid);
        }
        for pid in pids {
            unsafe {
                let _ = libc::kill(-pid, libc::SIGKILL);
                let _ = libc::kill(pid, libc::SIGKILL);
            }
            // SIGKILL 之后要给内核收尸时间：刚杀完的僵尸 kill(pid,0) 仍返回
            // 0，立刻核对会误报（daemon 测试的 wait_pid_gone 同款处理）。
            if !wait_pid_gone(pid, Duration::from_secs(5)) {
                leftovers.push(pid);
            }
        }
        assert!(leftovers.is_empty(), "测试结束仍有残留进程：{leftovers:?}");
    }
}

impl Drop for CliEnv {
    fn drop(&mut self) {
        // panic 路径的兜底：尽力杀，不再断言。
        for mut child in self.children.drain(..) {
            let pid = child.id() as i32;
            unsafe {
                let _ = libc::kill(-pid, libc::SIGKILL);
                let _ = libc::kill(pid, libc::SIGKILL);
            }
            let _ = child.wait();
        }
        let mut pids = std::mem::take(&mut self.service_pids);
        if let Some(pid) = self.daemon_pid.take() {
            pids.push(pid);
        }
        for pid in pids {
            unsafe {
                let _ = libc::kill(-pid, libc::SIGKILL);
                let _ = libc::kill(pid, libc::SIGKILL);
            }
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// socket 连接对端的 pid（LOCAL_PEERPID），daemon 测试同款。
fn local_peer_pid(stream: &UnixStream) -> Option<i32> {
    let mut pid: i32 = -1;
    let mut len = std::mem::size_of::<i32>() as libc::socklen_t;
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_LOCAL,
            libc::LOCAL_PEERPID,
            &mut pid as *mut i32 as *mut libc::c_void,
            &mut len,
        )
    };
    if rc == 0 && pid > 0 {
        Some(pid)
    } else {
        None
    }
}

fn pid_alive(pid: i32) -> bool {
    unsafe { libc::kill(pid, 0) == 0 }
}

/// 等一个 pid 从进程表消失（含收尸），超时返回 false（可能 pid 复用也算在）。
fn wait_pid_gone(pid: i32, limit: Duration) -> bool {
    let deadline = Instant::now() + limit;
    loop {
        if !pid_alive(pid) {
            return true;
        }
        if Instant::now() >= deadline {
            return !pid_alive(pid);
        }
        thread::sleep(Duration::from_millis(50));
    }
}

/// 造一个「项目目录」，返回 (展示路径, 规范化路径)。键按规范化路径算
/// （daemon 侧 spawn 用 canonicalize 的 cwd 进键），测试要推键必须同口径。
fn make_dir(env: &CliEnv, name: &str) -> (String, PathBuf) {
    let path = env.root.join(name);
    std::fs::create_dir_all(&path).expect("创建项目目录失败");
    let canonical = path.canonicalize().expect("规范化路径失败");
    (path.display().to_string(), canonical)
}

#[test]
fn ls_json_lists_running() {
    let mut env = CliEnv::new("ls-json");
    let (cwd, _) = make_dir(&env, "proj-json");
    env.spawn(&[
        "run", "--name", "jsonsvc", "--cwd", &cwd, "--", "sleep", "30",
    ]);
    let row = env.wait_service("jsonsvc");
    assert_eq!(row["managed"], true, "托管行 managed 应为 true");
    assert!(
        matches!(row["state"].as_str(), Some("running") | Some("starting")),
        "在跑的过滤应含启动中/运行中，实际：{row}"
    );
    assert_eq!(
        row["id"].as_str().map(str::len),
        Some(8),
        "id 应是 8 位键：{row}"
    );
    env.finish();
}

#[test]
fn ls_table_has_one_line_per_service() {
    let mut env = CliEnv::new("ls-table");
    let (cwd, _) = make_dir(&env, "proj-table");
    env.spawn(&[
        "run", "--name", "tblone", "--cwd", &cwd, "--", "sleep", "30",
    ]);
    env.spawn(&[
        "run", "--name", "tbltwo", "--cwd", &cwd, "--", "sleep", "30",
    ]);
    env.wait_service("tblone");
    env.wait_service("tbltwo");
    let out = env.run(&["ls"], &[]);
    assert_eq!(out.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&out.stdout);
    let one_lines = stdout.lines().filter(|l| l.contains("tblone")).count();
    let two_lines = stdout.lines().filter(|l| l.contains("tbltwo")).count();
    assert_eq!(one_lines, 1, "tblone 应恰好一行：\n{stdout}");
    assert_eq!(two_lines, 1, "tbltwo 应恰好一行：\n{stdout}");
    assert!(stdout.lines().count() >= 3, "表头 + 两行数据：\n{stdout}");
    env.finish();
}

#[test]
fn run_forwards_output_and_exit_code() {
    let env = CliEnv::new("run-fwd");
    let out = env.run(&["run", "--", "sh", "-c", "echo hi; exit 3"], &[]);
    assert_eq!(
        out.status.code(),
        Some(3),
        "run 应用命令自己的退出码退出，stderr：{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("hi"), "输出应转发 hi，实际：{stdout}");
    env.finish();
}

#[test]
fn run_ctrl_c_stops_service() {
    let mut env = CliEnv::new("run-ctrlc");
    let (cwd, _) = make_dir(&env, "proj-ctrlc");
    let pid = env.spawn(&[
        "run", "--name", "ctrlcsvc", "--cwd", &cwd, "--", "sleep", "30",
    ]);
    let row = env.wait_service("ctrlcsvc");
    let key = row["id"].as_str().expect("行 id").to_string();
    unsafe {
        libc::kill(pid, libc::SIGINT);
    }
    let code = env.wait_child(pid, WAIT_LIMIT);
    assert_eq!(code, 130, "Ctrl-C 后 psmate 应按 130 退出");
    env.wait_service_gone(&key);
    env.finish();
}

#[test]
fn run_same_key_second_run_waits_for_real_exit() {
    let env = CliEnv::new("run-same-key");
    let (cwd, _) = make_dir(&env, "proj-same-key");
    let args = ["run", "--name", "again", "--cwd", &cwd, "--", "sleep", "2"];
    // 同 HOME、同 cwd、同命令 ⇒ 同一个服务键，连跑两次。
    let first = env.run(&args, &[]);
    assert_eq!(first.status.code(), Some(0), "第一次 run 应退 0");
    let started = Instant::now();
    let second = env.run(&args, &[]);
    let elapsed = started.elapsed();
    assert_eq!(
        second.status.code(),
        Some(0),
        "第二次 run 应等到本轮真实退出（0），stderr：{}",
        String::from_utf8_lossy(&second.stderr)
    );
    // 修复前：spawn 不清 exits 表，第二次 run 的轮询兜底在 200ms 第一次
    // 轮询就拿到上一轮的码秒退。sleep 2 的真实时长远长于此，断言 >1 秒
    // 既证明等的是本轮退出，也留足余量防抖。
    assert!(
        elapsed > Duration::from_secs(1),
        "第二次 run 应等本轮真实退出而不是拿旧退出码秒退，实际耗时 {elapsed:?}"
    );
    env.finish();
}

#[test]
fn spawn_failed_exit_127() {
    let env = CliEnv::new("run-spawn-fail");
    let out = env.run(&["run", "--", "/psmate-test-nonexistent-cmd-xyz"], &[]);
    assert_eq!(
        out.status.code(),
        Some(127),
        "起不来的命令应按 127 退出，stderr：{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("spawn_failed"),
        "stderr 应带错误码：{stderr}"
    );
    assert!(
        stderr.contains("检查命令是否存在"),
        "stderr 应写下一步怎么办：{stderr}"
    );
    env.finish();
}

#[test]
fn stop_by_key() {
    let mut env = CliEnv::new("stop-key");
    let (cwd, canonical) = make_dir(&env, "proj-stop");
    env.spawn(&[
        "run", "--name", "stopsvc", "--cwd", &cwd, "--", "sleep", "30",
    ]);
    let row = env.wait_service("stopsvc");
    // 行 id 应等于按 (规范化 cwd, 名字) 算出的键。
    let expected = service_key(&canonical, "stopsvc");
    assert_eq!(row["id"], expected, "行 id 应是服务键");
    let out = env.run(&["stop", &expected], &[]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "按键停止应成功，stderr：{}",
        String::from_utf8_lossy(&out.stderr)
    );
    env.wait_service_gone(&expected);
    env.finish();
}

#[test]
fn stop_ambiguous_name_requires_id() {
    let mut env = CliEnv::new("stop-amb");
    let (dir_a, _) = make_dir(&env, "projA");
    let (dir_b, _) = make_dir(&env, "projB");
    env.spawn(&["run", "--name", "dup", "--cwd", &dir_a, "--", "sleep", "30"]);
    env.spawn(&["run", "--name", "dup", "--cwd", &dir_b, "--", "sleep", "30"]);
    // 等两行都出现。
    let _watch = env.hold_watch();
    let deadline = Instant::now() + WAIT_LIMIT;
    let keys = loop {
        let value = env.ls_json(false);
        let matched: Vec<&Value> = value["services"]
            .as_array()
            .expect("services 应是数组")
            .iter()
            .filter(|row| row["name"] == "dup")
            .collect();
        if matched.len() >= 2 {
            break matched
                .iter()
                .map(|row| row["id"].as_str().expect("行 id").to_string())
                .collect::<Vec<_>>();
        }
        assert!(Instant::now() < deadline, "{WAIT_LIMIT:?} 内没等到两行 dup");
        thread::sleep(POLL_STEP);
    };
    let out = env.run(&["stop", "dup"], &[]);
    assert_eq!(
        out.status.code(),
        Some(4),
        "同名多个应拒绝并退 4，stderr：{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("ambiguous"), "stderr 应带错误码：{stderr}");
    for key in &keys {
        assert!(stderr.contains(key), "stderr 应列出键 {key}：{stderr}");
    }
    // 两个服务都还活着（一个都没被杀——绝不替用户挑）。
    let value = env.ls_json(false);
    assert_eq!(
        value["services"]
            .as_array()
            .expect("services 应是数组")
            .iter()
            .filter(|row| row["name"] == "dup")
            .count(),
        2,
        "拒绝后两行都应还在"
    );
    env.finish();
}

#[test]
fn logs_tail_returns_last_n_lines() {
    let mut env = CliEnv::new("logs-tail");
    let (cwd, canonical) = make_dir(&env, "proj-logs");
    // 键按 (规范化 cwd, 名字) 算，秒退的命令不一定赶上采样 tick，停止行的
    // 显示名可能退化成按 argv 推的 "sh"——按键解析不受影响。
    let key = service_key(&canonical, "logsvc");
    let out = env.run(
        &[
            "run",
            "--name",
            "logsvc",
            "--cwd",
            &cwd,
            "--",
            "sh",
            "-c",
            "echo l1; echo l2; echo l3; echo l4",
        ],
        &[],
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "run 应成功，stderr：{}",
        String::from_utf8_lossy(&out.stderr)
    );
    // 停止行要等下一轮采样才进快照，等它出现再取日志。
    let row = env.wait_row_by_key(&key);
    assert_eq!(row["id"], key, "停止行应挂在同一个键上");
    let out = env.run(&["logs", &key, "--tail", "2"], &[]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "logs 应成功，stderr：{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("l3"), "最后 2 行应有 l3：{stdout}");
    assert!(stdout.contains("l4"), "最后 2 行应有 l4：{stdout}");
    assert!(!stdout.contains("l1"), "不应包含更早的 l1：{stdout}");
    assert!(!stdout.contains("l2"), "不应包含更早的 l2：{stdout}");
    // 行格式：HH:MM:SS.mmm LEVEL 文本。
    assert!(stdout.contains(" INFO l4"), "行应带级别标记：{stdout}");
    env.finish();
}

#[test]
fn ls_starts_daemon_when_absent() {
    let mut env = CliEnv::new("ls-ensure");
    // 先确认没有守护进程：socket 不存在。
    assert!(!env.sock().exists(), "测试开始时不该有 socket");
    let out = env.run(&["ls"], &[]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "ls 应自动拉起守护进程并成功，stderr：{}",
        String::from_utf8_lossy(&out.stderr)
    );
    env.refresh_daemon_pid();
    assert!(env.daemon_pid.is_some(), "守护进程应已在跑");
    let out = env.run(&["daemon", "status"], &[]);
    assert_eq!(out.status.code(), Some(0), "daemon status 应确认在跑");
    env.finish();
}

#[test]
fn daemon_stop_refuses_with_running_services() {
    let mut env = CliEnv::new("daemon-stop-refuse");
    let (cwd, _) = make_dir(&env, "proj-refuse");
    env.spawn(&[
        "run",
        "--name",
        "refusesvc",
        "--cwd",
        &cwd,
        "--",
        "sleep",
        "30",
    ]);
    env.wait_service("refusesvc");
    let out = env.run(&["daemon", "stop"], &[]);
    assert_eq!(
        out.status.code(),
        Some(5),
        "有托管服务在跑时应拒绝，stderr：{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("--services") && stderr.contains("refusesvc"),
        "stderr 应列出在跑服务并给下一步：{stderr}"
    );
    // 服务还活着。
    let value = env.ls_json(false);
    assert!(
        value["services"]
            .as_array()
            .expect("services 应是数组")
            .iter()
            .any(|row| row["name"] == "refusesvc"),
        "拒绝后服务应还在"
    );
    // 连服务一起停，守护进程退出。应答先回、守护进程延迟 200 毫秒才退，
    // 轮询 status 直到它真的不在。
    let out = env.run(&["daemon", "stop", "--services"], &[]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr：{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let code = env.run(&["daemon", "status"], &[]).status.code();
        if code == Some(3) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "停掉后 5 秒内 status 应按连不上退 3，最近一次是 {code:?}"
        );
        thread::sleep(Duration::from_millis(200));
    }
    env.finish();
}

#[test]
fn messages_follow_system_language() {
    let mut env = CliEnv::new("lang");
    // 表头只在有行时渲染，先放一个服务。
    let (cwd, _) = make_dir(&env, "proj-lang");
    env.spawn(&[
        "run", "--name", "langsvc", "--cwd", &cwd, "--", "sleep", "30",
    ]);
    env.wait_service("langsvc");
    // 中文：LANG 以 zh 开头（清掉优先级更高的 LC_*）。
    let out = env.run(
        &["ls"],
        &[
            ("LC_ALL", None),
            ("LC_MESSAGES", None),
            ("LANG", Some("zh_CN.UTF-8")),
        ],
    );
    assert_eq!(out.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("名字"), "中文表头应有「名字」：{stdout}");
    // 英文：LANG 以 en 开头。
    let out = env.run(
        &["ls"],
        &[
            ("LC_ALL", None),
            ("LC_MESSAGES", None),
            ("LANG", Some("en_US.UTF-8")),
        ],
    );
    assert_eq!(out.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("NAME"), "英文表头应有 NAME：{stdout}");
    assert!(!stdout.contains("名字"), "英文表头不应有中文：{stdout}");
    env.finish();
}

#[test]
fn help_lists_every_command() {
    let env = CliEnv::new("help");
    let out = env.run(&["--help"], &[]);
    assert_eq!(out.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&out.stdout);
    for name in [
        "run", "ls", "stop", "start", "restart", "logs", "cleanup", "daemon",
    ] {
        assert!(stdout.contains(name), "--help 应包含 {name}：{stdout}");
    }
    for name in [
        "run", "ls", "stop", "start", "restart", "logs", "cleanup", "daemon",
    ] {
        let out = env.run(&[name, "--help"], &[]);
        assert_eq!(out.status.code(), Some(0), "{name} --help 应成功");
    }
    let out = env.run(&["daemon", "--help"], &[]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    for sub in ["start", "stop", "status"] {
        assert!(stdout.contains(sub), "daemon --help 应包含 {sub}：{stdout}");
    }
}

#[test]
fn exit_codes_match_spec() {
    // 2：参数不对（stop 缺目标）。
    let mut env = CliEnv::new("exit-codes");
    let out = env.run(&["stop"], &[]);
    assert_eq!(out.status.code(), Some(2), "缺参数应退 2");

    // 3：守护进程连不上（PSMATE_DAEMON_PATH 指向不存在的文件，不会误拉进程）。
    let out = env.run(
        &["ls"],
        &[("PSMATE_DAEMON_PATH", Some("/psmate-test-no-such-daemon"))],
    );
    assert_eq!(out.status.code(), Some(3), "守护进程连不上应退 3");

    // 4：找不到。
    let (cwd, _) = make_dir(&env, "proj-exit");
    env.spawn(&[
        "run", "--name", "busysvc", "--cwd", &cwd, "--", "sleep", "30",
    ]);
    env.wait_service("busysvc");
    let out = env.run(&["stop", "no-such-thing-xyz"], &[]);
    assert_eq!(out.status.code(), Some(4), "找不到应退 4");

    // 5：操作失败（已在跑的服务不能再 start）。
    let out = env.run(&["start", "busysvc"], &[]);
    assert_eq!(
        out.status.code(),
        Some(5),
        "已启动的服务再 start 应按操作失败退 5，stderr：{}",
        String::from_utf8_lossy(&out.stderr)
    );

    // 6：等待超时——假 socket（有人听但从不回话）挂在 socket 路径上，
    // CLI 连上后等 List 应答，10 秒超时退 6。用独立 HOME，不影响本测试
    // 已起的守护进程。
    let mut env2 = CliEnv::new("exit-timeout");
    std::fs::create_dir_all(env2.root.join("run")).expect("建 run 目录");
    let listener = std::os::unix::net::UnixListener::bind(env2.sock()).expect("假 socket 应能绑定");
    let out = env2.run(&["ls"], &[]);
    assert_eq!(
        out.status.code(),
        Some(6),
        "守护进程不回话应按超时退 6，stderr：{}",
        String::from_utf8_lossy(&out.stderr)
    );
    drop(listener);
    let _ = std::fs::remove_file(env2.sock());
    env2.kill_all_and_verify();
    let _ = std::fs::remove_dir_all(&env2.root);

    env.finish();
}
