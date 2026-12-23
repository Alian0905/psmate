//! 进程表的数据结构：一条进程快照、一张采样表，以及身份判断。
//!
//! 这里只是数据结构和纯计算，不做任何系统调用；采集在 psmate-daemon。

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::PathBuf;

/// 祖先链的最大深度：到 pid 1 或 20 级为止，也防 ppid 成环拖死计算。
const MAX_ANCESTORS: usize = 20;

/// 一条进程快照。pid 会被系统复用，pid 加 start_secs 才是身份。
/// Clone 是给 daemon 的采样循环存「最近一轮进程表」槽用的（Task 14）。
#[derive(Clone)]
pub struct ProcInfo {
    pub pid: i32,
    pub ppid: i32,
    pub pgid: i32,
    /// 进程启动时刻，秒。和 pid 一起才是身份。
    pub start_secs: u64,
    /// 常驻内存字节数。
    pub rss_bytes: u64,
    /// 可执行文件名，不带路径。
    pub exe: String,
    /// 完整命令行，args[0] 是路径。
    pub args: Vec<String>,
    /// 工作目录。
    pub cwd: Option<PathBuf>,
    /// 只留规则用得到的键，白名单见开发计划全局约束的隐私一节。
    pub env: BTreeMap<String, String>,
    /// 在监听的 TCP 端口。
    pub ports: Vec<u16>,
    /// 标准输出的去处。
    pub output: OutputTarget,
}

/// 标准输出的去处：区分是否重定向到文件，供日志采集参考。
#[derive(Debug, Clone)]
pub enum OutputTarget {
    /// 直接连着终端。
    Tty,
    /// 管道（交给别的进程，如界面）。
    Pipe,
    /// 重定向到文件。
    File(PathBuf),
    /// 拿不到信息。
    Unknown,
}

/// 一次采样得到的进程表。
#[derive(Clone)]
pub struct ProcTable {
    pub procs: Vec<ProcInfo>,
    /// 采样时刻，Unix 毫秒。
    pub sampled_at_ms: i64,
}

impl ProcTable {
    /// 按 pid 查进程。
    pub fn get(&self, pid: i32) -> Option<&ProcInfo> {
        self.procs.iter().find(|p| p.pid == pid)
    }

    /// 从 pid 出发由近及远收祖先进程，到 pid 1 或 20 级为止；不含自己。
    pub fn ancestors(&self, pid: i32) -> Vec<&ProcInfo> {
        let mut chain = Vec::new();
        let Some(mut cur) = self.get(pid) else {
            return chain;
        };
        while chain.len() < MAX_ANCESTORS {
            // 自指防环；父进程不在表里（如 klogd 之类）就到此为止
            if cur.ppid == cur.pid {
                break;
            }
            let Some(parent) = self.get(cur.ppid) else {
                break;
            };
            chain.push(parent);
            if parent.pid == 1 {
                break;
            }
            cur = parent;
        }
        chain
    }

    /// 收 pid 的全部子孙（不含自己），传递闭包。
    pub fn descendants(&self, pid: i32) -> Vec<i32> {
        let mut children_of: HashMap<i32, Vec<i32>> = HashMap::new();
        for p in &self.procs {
            children_of.entry(p.ppid).or_default().push(p.pid);
        }
        let mut out = Vec::new();
        let mut seen: HashSet<i32> = HashSet::new();
        let mut queue = VecDeque::new();
        seen.insert(pid);
        queue.push_back(pid);
        while let Some(cur) = queue.pop_front() {
            for child in children_of.get(&cur).into_iter().flatten() {
                // seen 同时防重复和防假数据成环
                if seen.insert(*child) {
                    out.push(*child);
                    queue.push_back(*child);
                }
            }
        }
        out
    }
}

/// 判断快照 p 是否还是 pid 对应的那个进程：pid 和启动时刻都要对上。
pub fn same_process(p: &ProcInfo, pid: i32, start_secs: u64) -> bool {
    p.pid == pid && p.start_secs == start_secs
}
