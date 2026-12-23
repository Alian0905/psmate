//! Task 11 采集器的集成测试：解析器吃 tests/fixtures 里的真实夹具；
//! 关键故障（来源缺失、卡死）不拖垮一轮采样；候选进程才做贵的逐个探测。
//!
//! 安全线：外部命令只读（docker ps / brew services list / lsof）；
//! 假 CmdRunner 不 spawn 真进程，慢来源用假 runner 的睡眠模拟。

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use psmate_core::model::OutputTarget;
use psmate_proto::SourceStatus;

use psmate_daemon::collect::{
    parse_brew_services, parse_docker_ps, parse_lsof_fd, parse_lsof_ports, CmdError, CmdRunner,
    Collector, RealCmdRunner, SysCollector,
};

/// 读 tests/fixtures 下的夹具。
fn fixture(name: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("读夹具失败 {}: {err}", path.display()))
}

/// 测试用的预筛词表（与采集器实现保持同一份判断口径，逐条核对）。
const CANDIDATE_WORDS: &[&str] = &[
    "java",
    "node",
    "npm",
    "python",
    "pipenv",
    "uvicorn",
    "gunicorn",
    "docker",
    "vite",
    "frpc",
    "ngrok",
    "cloudflared",
    "postgres",
    "mysql",
    "redis",
    "mongod",
    "nginx",
    "ollama",
    "brew",
];

/// 词表预筛：exe 或 args（小写包含）命中任一词。
fn hits_candidate_words(exe: &str, args: &[String]) -> bool {
    let hay = format!("{} {}", exe, args.join(" ")).to_lowercase();
    CANDIDATE_WORDS.iter().any(|w| hay.contains(w))
}

/// 可编程的假 CmdRunner：记录全部调用，行为按程序名分发。
struct FakeRunner {
    calls: Mutex<Vec<String>>,
    /// lsof 端口查询返回的文本；空串 = 无端口来源。
    ports_text: String,
    /// brew 查询是否模拟卡死（睡过 1.5 秒上限后回超时）。
    brew_slow: bool,
}

impl FakeRunner {
    fn ports_empty() -> Arc<FakeRunner> {
        Arc::new(FakeRunner {
            calls: Mutex::new(Vec::new()),
            ports_text: String::new(),
            brew_slow: false,
        })
    }

    fn missing_docker_slow_brew() -> Arc<FakeRunner> {
        Arc::new(FakeRunner {
            calls: Mutex::new(Vec::new()),
            ports_text: fixture("lsof_ports.txt"),
            brew_slow: true,
        })
    }

    /// lsof 输出目标查询里带 "-p <pid>" 的调用，取回被探测的 pid 列表。
    fn probed_pids(&self) -> Vec<i32> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|c| c.starts_with("lsof ") && c.contains(" -p "))
            .filter_map(|c| {
                let parts: Vec<&str> = c.split_whitespace().collect();
                let idx = parts.iter().position(|a| *a == "-p")?;
                parts.get(idx + 1)?.parse().ok()
            })
            .collect()
    }
}

impl CmdRunner for FakeRunner {
    fn run(&self, program: &str, args: &[&str], _timeout: Duration) -> Result<String, CmdError> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("{program} {}", args.join(" ")));
        // brew 按路径调用（$PSMATE_BREW → /opt/homebrew/bin/brew → …），按末段匹配。
        let kind = program.rsplit('/').next().unwrap_or(program);
        match kind {
            "docker" => Err(CmdError::NotFound),
            "brew" => {
                if self.brew_slow {
                    // 模拟卡死：睡过 1.5 秒的采集上限，返回取整后的超时。
                    std::thread::sleep(Duration::from_millis(1600));
                    Err(CmdError::Timeout { secs: 2 })
                } else {
                    Err(CmdError::NotFound)
                }
            }
            "lsof" => {
                if args.contains(&"-iTCP") {
                    Ok(self.ports_text.clone())
                } else {
                    // output fd 等查询给空输出 ⇒ Unknown
                    Ok(String::new())
                }
            }
            _ => Ok(String::new()),
        }
    }
}

#[test]
fn lsof_ports_fixture_parses() {
    let map = parse_lsof_ports(&fixture("lsof_ports.txt"));
    // 夹具里 23 个 pid 有监听端口。
    assert_eq!(map.len(), 23);
    // p586：*:7000 和 *:5000（各两个 fd，端口去重后排序）。
    assert_eq!(
        map.get(&586).map(Vec::as_slice),
        Some(&[5000u16, 7000u16][..])
    );
    // p718：[::1]:5432 与 127.0.0.1:5432 同端口，去重只留一个。
    assert_eq!(map.get(&718).map(Vec::as_slice), Some(&[5432u16][..]));
    // p722：8080、8001、5173 三个端口。
    assert_eq!(
        map.get(&722).map(Vec::as_slice),
        Some(&[5173u16, 8001u16, 8080u16][..])
    );
    // p1710：五个端口全收。
    assert_eq!(
        map.get(&1710).map(Vec::as_slice),
        Some(&[14013u16, 14016u16, 14019u16, 14022u16, 14023u16][..])
    );
    assert_eq!(
        map.get(&68029).map(Vec::as_slice),
        Some(&[7874u16, 7890u16][..])
    );
    assert_eq!(
        map.get(&85061).map(Vec::as_slice),
        Some(&[8440u16, 8451u16][..])
    );
    // 夹具首行是 # 注释，不能影响解析。
    assert!(map.contains_key(&1984));
}

#[test]
fn docker_ps_fixture_parses() {
    let containers = parse_docker_ps(&fixture("docker_ps.jsonl"));
    assert_eq!(containers.len(), 3);

    let web = &containers[0];
    assert_eq!(web.id, "a1b2c3d4e5f6");
    assert_eq!(web.name, "demo-web");
    assert_eq!(web.image, "nginx:1.27-alpine");
    // IPv4 和 IPv6 两条映射同端口，去重只留一个宿主机端口。
    assert_eq!(web.ports, vec![8080]);
    assert_eq!(web.status, "Up 2 days");

    assert_eq!(containers[1].name, "demo-redis");
    assert_eq!(containers[1].ports, vec![16379]);

    // 宿主机端口 10095，不是容器侧的 1005。
    assert_eq!(containers[2].name, "demo-api");
    assert_eq!(containers[2].ports, vec![10095]);
}

#[test]
fn brew_services_fixture_parses() {
    let services = parse_brew_services(&fixture("brew_services.json"));
    assert_eq!(services.len(), 6);
    let names: Vec<&str> = services.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "mysql@5.7",
            "nginx",
            "php@7.4",
            "php@8.1",
            "postgresql@19",
            "redis"
        ]
    );
    let running = |name: &str| {
        services
            .iter()
            .find(|s| s.name == name)
            .map(|s| s.running)
            .unwrap()
    };
    assert!(running("mysql@5.7"));
    assert!(running("nginx"));
    assert!(running("redis"));
    assert!(!running("php@7.4"));
    assert!(!running("postgresql@19"));
    // 夹具的 JSON 里没有 pid 字段。
    assert!(services.iter().all(|s| s.pid.is_none()));
}

#[test]
fn lsof_fd_fixture_tells_tty_pipe_file() {
    let text = fixture("lsof_fd.txt");
    // 夹具是多段合并输出（# 行为段头），按 p 行拆成单次查询的输出逐段解析。
    let mut chunks: Vec<String> = Vec::new();
    for line in text.lines() {
        if line.starts_with('p') && line[1..].chars().all(|c| c.is_ascii_digit()) {
            chunks.push(String::new());
        }
        if let Some(cur) = chunks.last_mut() {
            cur.push_str(line);
            cur.push('\n');
        }
    }
    let target = |pid: i32| -> OutputTarget {
        let chunk = chunks
            .iter()
            .find(|c| c.contains(&format!("p{pid}\n")))
            .unwrap_or_else(|| panic!("夹具里没有 pid={pid} 的段"));
        parse_lsof_fd(chunk)
    };
    // node 的 fd1/2 是 ->0x… 指针 ⇒ 管道。
    assert!(matches!(target(42640), OutputTarget::Pipe));
    // python 的 fd1/2 重定向到 .log 文件 ⇒ 文件。
    assert!(match target(56835) {
        OutputTarget::File(path) => path.ends_with("call_050a4168383c46a9bfb1d4e8-stdout.log"),
        _ => false,
    });
    // accountsd 等系统进程的 /dev/null 按「其他路径」归文件。
    assert!(matches!(target(653), OutputTarget::File(_)));
    // ttys：夹具里没有，内联一段补上。
    let tty = parse_lsof_fd("p100\nf1\nn/dev/ttys005\nf2\nn/dev/ttys005\n");
    assert!(matches!(tty, OutputTarget::Tty));
    // 只有 f 行没有 n 行 ⇒ Unknown。
    assert!(matches!(
        parse_lsof_fd("p200\nf1\nf2\n"),
        OutputTarget::Unknown
    ));
}

/// 缺失（docker 没装）与卡死（brew 超时）都不拖垮采样：两个来源 Unavailable
/// 带原因，进程表照常有数据，整轮不超过预算。
#[test]
fn missing_and_slow_sources_do_not_break_sample() {
    let collector = SysCollector::with_runner(FakeRunner::missing_docker_slow_brew());
    let sample = collector.sample();

    // docker：NotFound ⇒ Unavailable 且原因提到命令找不到。
    let docker = sample.sources.get("docker").expect("sources 里应有 docker");
    assert!(
        matches!(docker, SourceStatus::Unavailable(reason) if reason.contains("找不到")),
        "docker 的状态应为 Unavailable(命令找不到)，实际 {docker:?}"
    );
    // brew：超时 ⇒ Unavailable 且原因提到超时。
    let brew = sample.sources.get("brew").expect("sources 里应有 brew");
    assert!(
        matches!(brew, SourceStatus::Unavailable(reason) if reason.contains("超时")),
        "brew 的状态应为 Unavailable(超时)，实际 {brew:?}"
    );
    // lsof 正常输出 ⇒ Ok，端口落进进程表。
    assert!(matches!(sample.sources.get("lsof"), Some(SourceStatus::Ok)));
    assert!(
        sample.table.procs.iter().any(|p| !p.ports.is_empty()),
        "端口应已按 lsof 输出填进进程表"
    );
    // 进程表来自真实 sysinfo，不应为空。
    assert!(!sample.table.procs.is_empty());
    // 慢来源在并行口径下被 1.5 秒上限兜住（假 runner 睡 1.6 秒）。
    assert!(
        sample.took_ms < 2500,
        "整轮采样 {} ms，超过了 2.5 秒预算",
        sample.took_ms
    );
}

/// 只有候选进程才做贵的逐个探测：无端口且不命中预筛词的进程（如 launchd）
/// 不会被查过输出目标。
#[test]
fn output_target_is_looked_up_only_for_candidates() {
    let fake = FakeRunner::ports_empty();
    let collector = SysCollector::with_runner(Arc::clone(&fake) as Arc<dyn CmdRunner>);
    let sample = collector.sample();

    let probed = fake.probed_pids();
    assert!(
        !probed.contains(&1),
        "launchd（pid 1，无端口不命中词表）不应该被逐个探测，实际探测了 {probed:?}"
    );
    // 其余被探测的 pid 都要满足候选条件（有端口，或词表命中）。
    for pid in probed {
        let Some(p) = sample.table.get(pid) else {
            continue; // 采样间隙退出的进程，无从核对
        };
        assert!(
            !p.ports.is_empty() || hits_candidate_words(&p.exe, &p.args),
            "pid {pid}（exe={}）既无端口也不命中预筛词，却被探测了 output",
            p.exe
        );
    }
}

/// 子进程正常退出、但留下继承管道写端的活孙进程（`sleep 88 &` 后台化）时，
/// 兜底杀整组要能把命令带回来：在超时内返回 Ok 且不留残留。
/// 没有兜底的话，读线程会等不到 EOF，卡满 sleep 的 88 秒。
#[test]
fn command_returns_when_grandchild_holds_pipe() {
    const MARK: &str = "sleep 88";
    // /usr/bin/env 用来给 sh 注入 PSMATE_TEST_ID（run() 的签名没有环境参数）。
    // sleep 放后台（&）：sh 立即退出，sleep 成为孤儿但还在同一进程组里，
    // 继续握着 stdout 管道的写端——正是 Task 3 实测过的那个坑。
    let started = Instant::now();
    let result = RealCmdRunner.run(
        "/usr/bin/env",
        &[
            "PSMATE_TEST_ID=psmate-test-cmd-group",
            "/bin/sh",
            "-c",
            "echo ok; sleep 88 &",
        ],
        Duration::from_secs(2),
    );
    let elapsed = started.elapsed();

    assert_eq!(result, Ok("ok\n".to_string()));
    assert!(
        elapsed < Duration::from_millis(2000),
        "命令被持管道的孙进程拖住了：耗时 {elapsed:?}（兜底杀没生效）"
    );

    // 结束核对：sleep 孙进程应已被兜底杀整组带走，没有残留。
    std::thread::sleep(Duration::from_millis(200));
    let leftover = std::process::Command::new("pgrep")
        .args(["-f", MARK])
        .output()
        .expect("pgrep 执行失败");
    assert!(
        leftover.stdout.is_empty(),
        "sleep 孙进程残留（{}），兜底杀没生效",
        String::from_utf8_lossy(&leftover.stdout).trim()
    );
}
