//! 候选进程的标准输出目标：逐个 `lsof -a -p <pid> -d 1,2 -Fn`，按
//! (pid, start_secs) 缓存跨轮复用，并发上限 4。

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex};

use psmate_core::model::{OutputTarget, ProcTable};

use crate::collect::cmd::CmdRunner;
use crate::collect::ports;

/// 并发上限：同时最多 4 个 lsof 在跑。
const CONCURRENCY: usize = 4;

/// 手写信号量：acquire 满了等，release 唤醒一个。
struct Semaphore {
    max: usize,
    used: Mutex<usize>,
    cv: Condvar,
}

impl Semaphore {
    fn new(max: usize) -> Semaphore {
        Semaphore {
            max,
            used: Mutex::new(0),
            cv: Condvar::new(),
        }
    }

    fn acquire(&self) {
        let mut used = self.used.lock().expect("信号量锁不可用");
        while *used >= self.max {
            used = self.cv.wait(used).expect("信号量锁不可用");
        }
        *used += 1;
    }

    fn release(&self) {
        *self.used.lock().expect("信号量锁不可用") -= 1;
        self.cv.notify_one();
    }
}

/// 给候选进程填 output：查过的走缓存，没查过的 lsof 一次，写回缓存和表。
pub(crate) fn fill_outputs(
    runner: &Arc<dyn CmdRunner>,
    table: &mut ProcTable,
    candidates: &[(i32, u64)],
    cache: &Mutex<HashMap<(i32, u64), OutputTarget>>,
) {
    // 先取缓存命中的，剩下的按并发上限探测。
    let mut pending: Vec<(i32, u64)> = Vec::new();
    let mut results: HashMap<i32, OutputTarget> = HashMap::new();
    {
        let cache = cache.lock().expect("输出缓存锁不可用");
        for &(pid, start_secs) in candidates {
            match cache.get(&(pid, start_secs)) {
                Some(target) => {
                    results.insert(pid, target.clone());
                }
                None => pending.push((pid, start_secs)),
            }
        }
    }

    if !pending.is_empty() {
        let sem = Semaphore::new(CONCURRENCY);
        let looked_up: Mutex<HashMap<(i32, u64), OutputTarget>> =
            Mutex::new(HashMap::with_capacity(pending.len()));
        let sink = &looked_up;
        let gate = &sem;
        std::thread::scope(|scope| {
            for &(pid, start_secs) in &pending {
                gate.acquire();
                scope.spawn(move || {
                    let target = lookup(runner.as_ref(), pid);
                    sink.lock()
                        .expect("探测结果锁不可用")
                        .insert((pid, start_secs), target);
                    gate.release();
                });
            }
        });
        let looked_up = looked_up.into_inner().expect("探测结果锁不可用");
        // 写回跨轮缓存和本轮结果。
        let cache = &mut *cache.lock().expect("输出缓存锁不可用");
        for (key, target) in looked_up {
            cache.insert(key, target.clone());
            results.insert(key.0, target);
        }
    }

    for proc_ in &mut table.procs {
        if let Some(target) = results.get(&proc_.pid) {
            proc_.output = target.clone();
        }
    }
}

/// 查一个进程的输出目标；lsof 失败（进程刚退出、超时）给 Unknown，不报错。
fn lookup(runner: &dyn CmdRunner, pid: i32) -> OutputTarget {
    let args: Vec<String> = ports::lsof_fd_args(pid);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match runner.run("lsof", &args, ports::LSOF_TIMEOUT) {
        Ok(text) => ports::parse_lsof_fd(&text),
        Err(_) => OutputTarget::Unknown,
    }
}
