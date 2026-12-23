//! 集成测试的公共辅助：临时 PSMATE_HOME、前台/后台起守护进程、真 psmate
//! 二进制的驱动（Task 16 起 CLI/socket 全链路用）、结束必杀。
//!
//! 安全线（AGENTS.md）：每个测试用独立的临时目录，起的所有进程都带
//! `PSMATE_TEST_ID=psmate-test-<用例>` 标记；`assert_no_leftovers` 先
//! SIGKILL 全部跟踪到的进程，再逐个核对 pid 已不存在，不按端口或程序名
//! 批量杀。detach 场景的守护进程是孙进程（fork 后 setsid），pid 靠
//! `LOCAL_PEERPID` 从 socket 连接上取回来一并跟踪。
//!
//! 每个测试二进制各自把本模块编译进去，某个二进制用不到的辅助函数允许
//! 留在这里不删，所以关闭 dead_code 告警。

#![allow(dead_code)]

use std::io::Read;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use psmate_proto::client::UdsClient;
use psmate_proto::wire::Request;

/// 长跑命令的等待上限（真守护进程 + 2 秒采样，留足余量）。
pub const WAIT_LIMIT: Duration = Duration::from_secs(20);
/// 轮询 ls 的间隔。
const POLL_STEP_MS: u64 = 300;

/// 单个进程的跟踪记录：pid 加上（有的话）可直接回收的 Child 句柄。
struct TrackedProc {
    label: String,
    pid: i32,
    /// 起进程时拿到的句柄；detach 的孙进程拿不到，为 None。
    child: Option<Child>,
}

/// 一个测试的隔离环境：临时根目录 + 跟踪到的全部子进程。
pub struct TestEnv {
    case: String,
    root: PathBuf,
    tracked: Vec<TrackedProc>,
}

/// 同进程内并行的测试共用 pid，目录名加自增计数保证唯一。
static ENV_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// psmate 二进制的路径：优先 CARGO_BIN_EXE_psmate（cli 包自己的测试才有），
/// 否则取 psmate-daemon 同目录的 psmate（两个二进制都在 target/debug）。
pub fn psmate_bin() -> PathBuf {
    if let Some(path) = std::env::var_os("CARGO_BIN_EXE_psmate") {
        return PathBuf::from(path);
    }
    let sibling = PathBuf::from(env!("CARGO_BIN_EXE_psmate-daemon")).with_file_name("psmate");
    assert!(
        sibling.is_file(),
        "找不到 psmate 二进制（{}）。先跑 cargo build -p psmate-cli。",
        sibling.display()
    );
    sibling
}

/// daemon 二进制的路径（编译期由 cargo 注入，一定存在）。
pub fn daemon_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_psmate-daemon"))
}

/// pid 是否还活着。kill(pid, 0) 探测：rc 为 0 或 EPERM 都算活着。
pub fn pid_alive(pid: i32) -> bool {
    let rc = unsafe { libc::kill(pid, 0) };
    rc == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

/// 轮询等一个进程从进程表里消失（SIGKILL 之后要等内核收尸，立刻探测会把
/// 僵尸当活进程）。超时返回 false。
pub fn wait_pid_gone(pid: i32, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while pid_alive(pid) {
        if Instant::now() >= deadline {
            return !pid_alive(pid);
        }
        thread::sleep(Duration::from_millis(20));
    }
    true
}

/// 一个 pid 所在的进程组 id（`ps -o pgid=`）；进程没了返回 None。
pub fn pgid_of(pid: i32) -> Option<i32> {
    let output = Command::new("ps")
        .args(["-o", "pgid=", "-p", &pid.to_string()])
        .env("PSMATE_TEST_ID", "psmate-test-pgid-scan")
        .output()
        .ok()?;
    String::from_utf8_lossy(&output.stdout).trim().parse().ok()
}

impl TestEnv {
    /// 造一个一次性目录当 PSMATE_HOME。名字故意短：socket 路径受 macOS
    /// `SUN_LEN`（104 字节）限制，时间戳那种长后缀会把路径顶爆。
    pub fn new(case: &str) -> TestEnv {
        let seq = ENV_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("psmate-t-{case}-{}-{seq}", std::process::id()));
        std::fs::create_dir_all(&root).expect("创建临时目录失败");
        TestEnv {
            case: case.to_string(),
            root,
            tracked: Vec::new(),
        }
    }

    /// 临时根目录。
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// 用例名（测试标记 `PSMATE_TEST_ID` 的后缀）。
    pub fn case_name(&self) -> &str {
        &self.case
    }

    /// run 目录。
    pub fn run_dir(&self) -> PathBuf {
        self.root.join("run")
    }

    /// 守护进程的 socket 路径。
    pub fn socket_path(&self) -> PathBuf {
        self.run_dir().join("ps.sock")
    }

    /// 组装启动 psmate-daemon 的命令：带 PSMATE_HOME 和测试标记，独立进程组，
    /// 标准输入接空，标准输出和错误接管道（失败时能取到诊断信息）。
    fn daemon_command(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_psmate-daemon"));
        cmd.env("PSMATE_HOME", &self.root)
            .env("PSMATE_TEST_ID", format!("psmate-test-{}", self.case))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0);
        cmd
    }

    /// 前台起一个守护进程并等它就绪（socket 能连）。5 秒没就绪就算失败，
    /// 带上它的 stderr 报错。
    pub fn spawn_foreground(&mut self) {
        let child = self.daemon_command().spawn().expect("前台守护进程启动失败");
        let pid = child.id() as i32;
        self.tracked.push(TrackedProc {
            label: "前台守护进程".to_string(),
            pid,
            child: Some(child),
        });
        if self
            .wait_socket_connectable(Duration::from_secs(5))
            .is_err()
        {
            self.fail_with_diag("前台守护进程 5 秒内没能就绪");
        }
    }

    /// 再起一个前台守护进程，等它退出，返回（退出状态、stderr、耗时）。
    /// 只在 second_instance_exits_quickly 里用：预期它锁不上、很快非 0 退出。
    pub fn spawn_second_and_wait(&mut self) -> (std::process::ExitStatus, String, Duration) {
        let started = Instant::now();
        let mut child = self.daemon_command().spawn().expect("第二个实例启动失败");
        let pid = child.id() as i32;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => {
                    if started.elapsed() > Duration::from_secs(5) {
                        let _ = child.kill();
                        let _ = child.wait();
                        panic!("第二个实例 5 秒内没有退出");
                    }
                    thread::sleep(Duration::from_millis(10));
                }
                Err(err) => panic!("查询第二个实例状态失败：{err}"),
            }
        };
        let elapsed = started.elapsed();
        let mut stderr = String::new();
        if let Some(mut pipe) = child.stderr.take() {
            let _ = pipe.read_to_string(&mut stderr);
        }
        // 记进跟踪表，让结束核对顺带确认它不在进程表里。
        self.track_pid("第二个实例", pid);
        (status, stderr, elapsed)
    }

    /// 后台起守护进程（`--detach`），等父进程退出，返回（退出状态、stderr、耗时）。
    /// 子进程 fork 出的守护进程是孙进程，pid 在 socket 就绪后用 LOCAL_PEERPID
    /// 取回来跟踪，保证结束时杀得掉。
    pub fn spawn_detached(&mut self) -> (std::process::ExitStatus, String, Duration) {
        let started = Instant::now();
        let mut child = self
            .daemon_command()
            .arg("--detach")
            .spawn()
            .expect("--detach 启动失败");
        let pid = child.id() as i32;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => {
                    if started.elapsed() > Duration::from_secs(5) {
                        let _ = child.kill();
                        let _ = child.wait();
                        panic!("--detach 父进程 5 秒内没有退出");
                    }
                    thread::sleep(Duration::from_millis(10));
                }
                Err(err) => panic!("查询 --detach 父进程状态失败：{err}"),
            }
        };
        let elapsed = started.elapsed();
        let mut stderr = String::new();
        if let Some(mut pipe) = child.stderr.take() {
            let _ = pipe.read_to_string(&mut stderr);
        }
        self.track_pid("--detach 父进程", pid);
        if !status.success() {
            return (status, stderr, elapsed);
        }
        // 父进程退 0 说明子进程已 bind。连一下 socket，从连接上取回守护进程
        // （孙进程）的 pid 记入跟踪表；探针连接立刻关掉，不影响服务。
        let probe = UnixStream::connect(self.socket_path()).expect("detach 后 socket 应能连");
        match local_peer_pid(&probe) {
            Ok(daemon_pid) => self.track_pid("detach 守护进程", daemon_pid),
            Err(err) => panic!("从 socket 连接上取不到守护进程 pid：{err}"),
        }
        drop(probe);
        (status, stderr, elapsed)
    }

    /// 等待 socket 能连上。连不上返回 Err（调用方决定怎么报错）。
    pub fn wait_socket_connectable(&self, timeout: Duration) -> Result<(), Duration> {
        let deadline = Instant::now() + timeout;
        loop {
            if UnixStream::connect(self.socket_path()).is_ok() {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(timeout);
            }
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// 记入一个没有 Child 句柄的 pid（detach 孙进程、第二个实例的退出核对）。
    fn track_pid(&mut self, label: &str, pid: i32) {
        self.tracked.push(TrackedProc {
            label: label.to_string(),
            pid,
            child: None,
        });
    }

    /// 把别的组件托管的进程记入跟踪表（Supervisor 的子进程：句柄在
    /// Supervisor 内部，这里只记 pid，结束时必杀并核对无残留）。
    pub fn track(&mut self, label: &str, pid: i32) {
        self.track_pid(label, pid);
    }

    // ---- 真 psmate 二进制的驱动（Task 16 的 CLI/socket 全链路用）----

    /// 组装 psmate 命令：PSMATE_HOME 指向临时目录、PSMATE_DAEMON_PATH 指到
    /// 陪跑的 daemon 二进制（测试没法把两个二进制放进同一目录）、带测试标记。
    pub fn psmate_command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(psmate_bin());
        cmd.args(args)
            .env("PSMATE_HOME", &self.root)
            .env("PSMATE_DAEMON_PATH", daemon_bin())
            .env("PSMATE_TEST_ID", format!("psmate-test-{}", self.case))
            .stdin(Stdio::null());
        cmd
    }

    /// 跑一次 psmate 子命令并收集输出。env_overrides：(名, Some(值)) 设上、
    /// (名, None) 移除。
    pub fn run_psmate_env(&self, args: &[&str], env_overrides: &[(&str, Option<&str>)]) -> Output {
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

    /// 跑一次 psmate 子命令（继承进程环境）。
    pub fn run_psmate(&self, args: &[&str]) -> Output {
        self.run_psmate_env(args, &[])
    }

    /// 起一个长跑的 psmate 子进程：独立进程组（结束时杀整组，不会误伤
    /// 测试进程；daemon 由它拉起后也会 setsid 自立门户），标准流接空，
    /// 记入跟踪表。返回 pid。
    pub fn spawn_psmate(&mut self, args: &[&str]) -> i32 {
        let mut cmd = self.psmate_command(args);
        cmd.stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0);
        let child = cmd.spawn().expect("psmate 长跑子进程启动失败");
        let pid = child.id() as i32;
        self.tracked.push(TrackedProc {
            label: format!("psmate {}", args.join(" ")),
            pid,
            child: Some(child),
        });
        pid
    }

    /// 等一个长跑子进程退出（按 pid 找），返回退出码；超时杀掉并 panic。
    pub fn wait_child_exit(&mut self, pid: i32, limit: Duration) -> i32 {
        let deadline = Instant::now() + limit;
        loop {
            let child = self
                .tracked
                .iter_mut()
                .find(|t| t.pid == pid)
                .and_then(|t| t.child.as_mut())
                .unwrap_or_else(|| panic!("要等的子进程（pid {pid}）不在跟踪表"));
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

    /// 等一个**直接子进程**退出并收尸（被信号停掉的也算成功）。测试进程
    /// 自己的孩子死后不收尸就是僵尸，kill(pid,0) 会把它当活进程，所以
    /// 对直接子进程的退出核对必须走 Child 句柄。超时返回 false。
    pub fn wait_child_gone(&mut self, pid: i32, limit: Duration) -> bool {
        let deadline = Instant::now() + limit;
        loop {
            match self
                .tracked
                .iter_mut()
                .find(|t| t.pid == pid)
                .and_then(|t| t.child.as_mut())
            {
                Some(child) => match child.try_wait() {
                    Ok(Some(_)) => return true,
                    Ok(None) => {}
                    Err(_) => return !pid_alive(pid),
                },
                None => return !pid_alive(pid),
            }
            if Instant::now() >= deadline {
                return false;
            }
            thread::sleep(Duration::from_millis(50));
        }
    }

    /// 从 socket 连接上取回守护进程 pid 记入跟踪表（结束时必杀用）；
    /// 连不上返回 None。
    pub fn track_daemon_pid(&mut self) -> Option<i32> {
        let stream = match UnixStream::connect(self.socket_path()) {
            Ok(stream) => stream,
            Err(_) => return None,
        };
        match local_peer_pid(&stream) {
            Ok(pid) => {
                self.track_pid("守护进程", pid);
                Some(pid)
            }
            Err(_) => None,
        }
    }

    /// 打开一条 Watch 连接把采样间隔压到 2 秒（行出现得快）；连接保持
    /// 不关就一直算订阅者。
    pub fn hold_watch(&self) -> Option<UdsClient> {
        let mut client = UdsClient::connect(&self.socket_path()).ok()?;
        client.call(Request::Watch).ok()?;
        Some(client)
    }

    /// 拉一次 ls --json（默认只放在跑的；all = 含已停止），断言退出码 0。
    pub fn ls_json(&self, all: bool) -> serde_json::Value {
        let mut args = vec!["ls", "--json"];
        if all {
            args.push("--all");
        }
        let out = self.run_psmate(&args);
        assert_eq!(
            out.status.code(),
            Some(0),
            "ls --json 应当成功，stderr：{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_str(&String::from_utf8_lossy(&out.stdout))
            .expect("ls --json 输出应是合法 JSON")
    }

    /// ls --json 输出里的 services 数组。
    pub fn rows(value: &serde_json::Value) -> &[serde_json::Value] {
        value["services"].as_array().expect("services 应是数组")
    }

    /// 持有 Watch 反复拉 ls --json，直到 rows 里能凑出 Some(t) 为止。
    /// `all` 选含不含已停止的行。超时 panic 并带上 desc。
    pub fn wait_ls_until<T>(
        &mut self,
        desc: &str,
        limit: Duration,
        all: bool,
        mut pred: impl FnMut(&[serde_json::Value]) -> Option<T>,
    ) -> T {
        let _watch = self.hold_watch();
        let deadline = Instant::now() + limit;
        loop {
            let value = self.ls_json(all);
            if let Some(t) = pred(Self::rows(&value)) {
                return t;
            }
            assert!(Instant::now() < deadline, "{limit:?} 内没等到：{desc}");
            thread::sleep(Duration::from_millis(POLL_STEP_MS));
        }
    }

    /// 等一个名字的在跑行出现，返回那一行（pid 调用方自行 track）。
    pub fn wait_service(&mut self, name: &str) -> serde_json::Value {
        let name = name.to_string();
        self.wait_ls_until(
            &format!("服务 {name} 出现在在跑列表"),
            WAIT_LIMIT,
            false,
            |rows| {
                rows.iter()
                    .find(|row| row["name"] == name.as_str())
                    .cloned()
            },
        )
    }

    /// 等一行从「在跑」的列表里消失（停止完成）。查的是不含已停止行的
    /// 列表——停止成功的行还挂在 --all 里，不能拿它判「消失」。
    pub fn wait_service_gone(&mut self, key: &str) {
        let key = key.to_string();
        self.wait_ls_until(
            &format!("服务 {key} 从在跑列表消失"),
            WAIT_LIMIT,
            false,
            |rows| {
                if rows.iter().any(|row| row["id"] == key.as_str()) {
                    None
                } else {
                    Some(())
                }
            },
        );
    }

    /// 守护进程没起来时的诊断：杀掉、回收、读出 stderr，然后 panic。
    fn fail_with_diag(&mut self, msg: &str) -> ! {
        if let Some(tracked) = self.tracked.pop() {
            if let Some(mut child) = tracked.child {
                let _ = child.kill();
                let _ = child.wait();
                let mut stderr = String::new();
                if let Some(mut pipe) = child.stderr.take() {
                    let _ = pipe.read_to_string(&mut stderr);
                }
                panic!("{msg}，stderr：{stderr}");
            }
        }
        panic!("{msg}")
    }

    /// 结束必杀 + 核对：SIGKILL 全部跟踪到的进程，逐个确认 pid 已从进程表
    /// 消失；有残留就 panic 列出来。测试结尾必须调用一次。
    pub fn assert_no_leftovers(&mut self) {
        let mut leftovers = Vec::new();
        for tracked in &mut self.tracked {
            unsafe {
                // 独立进程组：负数 pid 杀整组；组不存在就忽略。
                let _ = libc::kill(-tracked.pid, libc::SIGKILL);
                let _ = libc::kill(tracked.pid, libc::SIGKILL);
            }
            if let Some(mut child) = tracked.child.take() {
                let _ = child.kill();
                let _ = child.wait(); // 直接子进程：wait 掉，不留僵尸
            } else {
                wait_pid_gone(tracked.pid, Duration::from_secs(5));
            }
            if pid_alive(tracked.pid) {
                leftovers.push(format!("{}(pid {})", tracked.label, tracked.pid));
            }
        }
        self.tracked.clear();
        assert!(
            leftovers.is_empty(),
            "测试结束仍有残留进程：{}",
            leftovers.join("、")
        );
    }
}

impl Drop for TestEnv {
    fn drop(&mut self) {
        // 兜底：测试中途 panic 时也要把进程杀干净。严格的"一个都不能剩"
        // 核对在 assert_no_leftovers 里；这里尽力杀，然后删临时目录。
        for tracked in &mut self.tracked {
            unsafe {
                let _ = libc::kill(-tracked.pid, libc::SIGKILL);
                let _ = libc::kill(tracked.pid, libc::SIGKILL);
            }
            if let Some(mut child) = tracked.child.take() {
                let _ = child.kill();
                let _ = child.wait();
            } else {
                wait_pid_gone(tracked.pid, Duration::from_secs(5));
            }
        }
        self.tracked.clear();
        // 进程都杀干净了再删目录；删不掉说明有东西没死，别的断言会兜住。
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// 从 socket 连接上取对端进程的 pid（macOS 的 LOCAL_PEERPID）。
/// detach 测试靠它找回 fork 出来的守护进程 pid。
pub fn local_peer_pid(stream: &UnixStream) -> std::io::Result<i32> {
    use std::os::unix::io::AsRawFd;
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
    if rc != 0 {
        return Err(std::io::Error::last_os_error());
    }
    if pid <= 0 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("LOCAL_PEERPID 返回了无效 pid：{pid}"),
        ));
    }
    Ok(pid)
}

/// 把进程环境的 PSMATE_HOME 指到临时目录，Drop 时恢复。
/// 只有在测试进程内直接跑 `run()` 的测试需要：PsmateHome::from_env 和
/// logs_dir 都读进程环境。起子进程的测试一律用 Command::env 显式传值，
/// 不读不写进程环境，所以不会和这个 guard 打架。
pub struct HomeEnvGuard {
    previous: Option<std::ffi::OsString>,
}

impl HomeEnvGuard {
    pub fn set(root: &Path) -> HomeEnvGuard {
        let previous = std::env::var_os("PSMATE_HOME");
        std::env::set_var("PSMATE_HOME", root);
        HomeEnvGuard { previous }
    }
}

impl Drop for HomeEnvGuard {
    fn drop(&mut self) {
        match self.previous.take() {
            Some(value) => std::env::set_var("PSMATE_HOME", value),
            None => std::env::remove_var("PSMATE_HOME"),
        }
    }
}
