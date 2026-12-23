//! socket 服务：accept 循环、每连接两线程（读请求 / 写出口）、按行协议处理。
//!
//! 写侧统一走一个**有界**通道加专门的写泵线程：应答和 Backend 期间的主动
//! 推送（EventSink）、Task 14 的 Watch/日志跟随订阅全部经通道 FIFO 排队，
//! 由泵按序编码写出，不会交错。日志洪水 + 慢客户端的内存保护（Task 15
//! 台账 Deferred ③）：
//! - 通道封顶 [`OUT_QUEUE_CAP`] 条。跨连接广播（采样线程、Supervisor 读
//!   任务）用 [`OutPump::push_broadcast`]，绝不阻塞广播方：满了丢弃
//!   Output/Log 事件并计数，快照丢了下一轮（≤2 秒）补上；同一客户端连续
//!   丢弃到 [`DISCONNECT_DROP_STREAK`] 就主动断开它（写泵退出、连接线程
//!   收摊、socket 关闭，客户端读到 EOF），丢弃累计数落进诊断日志。
//! - 连接线程自己的推送（应答、Watch 首推快照）走 [`OutPump::push_required`]，
//!   不丢：队列满就等写泵腾地方（客户端读多快，腾多快）。
//!
//! 客户端断开由「泵写失败退出 → 通道收端 drop → 订阅广播剔除」闭环，连接
//! 侧不需要反向注销。单条连接出错只结束它自己的线程，不影响 accept。

use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc as std_mpsc;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use psmate_proto::types::{ApiError, ErrorCode};
use psmate_proto::wire::{encode, Event, Response, TaggedRequest, MAX_LINE_BYTES};

use crate::{Backend, ConnCtx, EventSink};

/// accept 出错后的初始重试间隔：常见是句柄临时耗尽，缓一下再收。
const ACCEPT_RETRY: Duration = Duration::from_millis(10);
/// accept 持续失败时的退避上限。
const ACCEPT_BACKOFF_MAX: Duration = Duration::from_secs(1);

/// 一条连接的出口通道里传的是编码好的 JSON 行（带换行）：应答和主动推送的
/// 事件都从连接线程/Backend 这边编码入队，写泵只管按序写出。
pub(crate) type OutLine = String;

/// 写泵通道的容量（条数）：超了就丢可丢事件，别让守护进程的内存跟着慢
/// 客户端涨。4096 条 × 单行上限 1 MiB 的理论峰值虽然不小，实际事件都是
/// 短行，正常几 MB 以内；重要的是上界确定。
const OUT_QUEUE_CAP: usize = 4096;

/// 连续丢弃事件到这个数就主动断开该客户端：队列容量 4096，正常慢客户端
/// （读得慢但没死）腾挪之间总会有 send 成功、连击清零；连续 8192 次都
/// 满说明它根本不读了。
const DISCONNECT_DROP_STREAK: u64 = 8192;

/// 写泵和连接线程轮询关闭标记的间隔。
const OUT_POLL: Duration = Duration::from_millis(200);

/// 一条连接的写出口状态：有界队列 + 丢弃计数 + 关闭标记。Arc 共享给
/// 写泵线程、连接线程和所有订阅方。
pub struct OutPump {
    tx: std_mpsc::SyncSender<OutLine>,
    /// 累计丢弃的事件条数（诊断日志可查）。
    dropped_total: AtomicU64,
    /// 连续丢弃计数：成功入队一次就清零；到阈值断开。
    dropped_streak: AtomicU64,
    /// 主动断开标记：置位后写泵退出、连接线程收摊、socket 关闭。
    closed: AtomicBool,
    /// 队列收端已消失（写泵线程退出了）：send 失败时置位，订阅方据此剔除。
    rx_gone: AtomicBool,
}

impl std::fmt::Debug for OutPump {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OutPump")
            .field("closed", &self.closed.load(Ordering::Relaxed))
            .field("dropped_total", &self.dropped_total.load(Ordering::Relaxed))
            .finish()
    }
}

impl OutPump {
    pub(crate) fn new(tx: std_mpsc::SyncSender<OutLine>) -> Arc<OutPump> {
        Arc::new(OutPump {
            tx,
            dropped_total: AtomicU64::new(0),
            dropped_streak: AtomicU64::new(0),
            closed: AtomicBool::new(false),
            rx_gone: AtomicBool::new(false),
        })
    }

    /// 连接线程自己的推送（应答、Watch 首推快照）：**不丢**。队列满就等
    /// 写泵腾地方；已断开（或队列已断）返回 false。
    fn push_required(&self, line: OutLine) -> bool {
        if self.closed.load(Ordering::Relaxed) {
            return false;
        }
        if self.tx.send(line).is_ok() {
            self.dropped_streak.store(0, Ordering::Relaxed);
            true
        } else {
            self.rx_gone.store(true, Ordering::Relaxed);
            false
        }
    }

    /// 跨连接广播的事件（采样线程、Supervisor 读任务调用）：绝不能阻塞
    /// 广播方。`counts_toward_disconnect` 为 true 的（Output/Log）满了丢弃
    /// 并计数，连续丢到阈值主动断开；为 false 的（快照）满了只丢弃——
    /// 下一轮快照 ≤2 秒内补上，不该因为队列暂满就断开订阅方。
    pub(crate) fn push_broadcast(&self, line: OutLine, counts_toward_disconnect: bool) {
        if self.closed.load(Ordering::Relaxed) || self.rx_gone.load(Ordering::Relaxed) {
            return;
        }
        match self.tx.try_send(line) {
            Ok(()) => {
                self.dropped_streak.store(0, Ordering::Relaxed);
            }
            Err(std_mpsc::TrySendError::Full(_)) => {
                let total = self.dropped_total.fetch_add(1, Ordering::Relaxed) + 1;
                if counts_toward_disconnect {
                    let streak = self.dropped_streak.fetch_add(1, Ordering::Relaxed) + 1;
                    if streak >= DISCONNECT_DROP_STREAK {
                        self.close("连续丢弃事件超过阈值");
                    }
                }
                // 总丢弃数每 OUT_QUEUE_CAP 条记一行，洪水下不至于刷爆诊断日志。
                if total.is_multiple_of(OUT_QUEUE_CAP as u64) {
                    tracing::debug!(total, "写泵队列已满，事件丢弃累计");
                }
            }
            Err(std_mpsc::TrySendError::Disconnected(_)) => {
                self.rx_gone.store(true, Ordering::Relaxed);
            }
        }
    }

    /// 主动断开：写泵退出、连接线程收摊、socket 关闭（客户端读到 EOF）。
    fn close(&self, reason: &str) {
        if self.closed.swap(true, Ordering::Relaxed) {
            return;
        }
        tracing::warn!(
            dropped = self.dropped_total.load(Ordering::Relaxed),
            "客户端消费太慢（{reason}），已主动断开它的订阅"
        );
    }

    /// 是否已断开（主动断开或写泵线程已退出）。订阅方用它把自己从表里剔除。
    pub(crate) fn is_disconnected(&self) -> bool {
        self.closed.load(Ordering::Relaxed) || self.rx_gone.load(Ordering::Relaxed)
    }
}

/// accept 循环的意外终止：只有致命错误（EBADF 这类，重试没有意义）才会
/// 走到这里。
#[derive(Debug, thiserror::Error)]
#[error("socket 服务循环终止（{source}）")]
pub struct ServerError {
    #[source]
    pub source: io::Error,
}

/// accept 循环。正常情况下不返回（停机在 backend 里：Shutdown / 空闲退出
/// 直接结束进程）；致命错误才返回 `Err`。
pub fn serve(listener: UnixListener, backend: Arc<dyn Backend>) -> Result<(), ServerError> {
    let mut backoff = ACCEPT_RETRY;
    loop {
        match listener.accept() {
            Ok((stream, _addr)) => {
                backoff = ACCEPT_RETRY;
                let backend = Arc::clone(&backend);
                let spawned = thread::Builder::new()
                    .name("psmate-conn".to_string())
                    .spawn(move || handle_connection(stream, backend));
                if let Err(err) = spawned {
                    // 线程创建失败（资源紧张）：这条连接处理不了，丢弃并记录。
                    tracing::warn!("连接线程创建失败，连接被丢弃：{err}");
                }
            }
            Err(err) => {
                // EINTR 直接重试；句柄耗尽类是暂态，退避后再收；其余是致命
                // 的（EBADF、EINVAL 等），重试也不会好，终止服务循环。
                if err.raw_os_error() == Some(libc::EINTR) {
                    continue;
                }
                if is_transient_accept_error(&err) {
                    tracing::warn!("accept 暂时失败（{}），{backoff:?} 后重试", err);
                    thread::sleep(backoff);
                    backoff = (backoff * 2).min(ACCEPT_BACKOFF_MAX);
                } else {
                    tracing::error!("accept 致命错误，服务循环终止：{err}");
                    return Err(ServerError { source: err });
                }
            }
        }
    }
}

/// accept 的暂态错误：文件描述符/内存临时耗尽，缓一缓就能恢复。
fn is_transient_accept_error(err: &io::Error) -> bool {
    matches!(
        err.raw_os_error(),
        Some(libc::EMFILE) | Some(libc::ENFILE) | Some(libc::ENOBUFS) | Some(libc::ENOMEM)
    )
}

/// 一条连接的完整生命周期：身份核对 → 写泵就位 → 按行读请求 → 处理 →
/// 应答（经写泵）。Watch/日志跟随的订阅在 Backend 里注册，事件同样经写泵。
fn handle_connection(stream: UnixStream, backend: Arc<dyn Backend>) {
    let peer = match crate::peer::authorize(&stream) {
        Ok(ctx) => ctx,
        Err(err) => {
            // 不同 uid（或拿不到凭据）：直接关，不回话。
            tracing::warn!("连接被拒绝（{}），已直接关闭", err);
            return;
        }
    };
    tracing::debug!(peer_pid = ?peer.peer_pid, "客户端已连接");

    // 写泵：应答和事件统一从有界通道取，按序写出。泵写失败（客户端断开）
    // 或被标记断开（慢客户端保护）就退出，socket 关闭。订阅**不**靠队列
    // 断掉自动剔除——空闲服务的日志跟随永远等不到推送，必须在连接结束
    // 时显式注销（下面的 connection_closed，Task 17 实测教训）。
    let (tx, rx) = std_mpsc::sync_channel::<OutLine>(OUT_QUEUE_CAP);
    let out = OutPump::new(tx);
    let write_half = match stream.try_clone() {
        Ok(s) => s,
        Err(err) => {
            tracing::warn!("克隆连接写端失败，连接结束：{err}");
            return;
        }
    };
    let pump = thread::Builder::new()
        .name("psmate-out".to_string())
        .spawn({
            let out = Arc::clone(&out);
            move || pump_writes(write_half, rx, out)
        });
    if let Err(err) = pump {
        tracing::warn!("写泵线程创建失败，连接结束：{err}");
        return;
    }

    let mut ctx = ConnCtx {
        peer_pid: peer.peer_pid,
        events: Some(Arc::clone(&out)),
    };
    // 读请求设个短超时：读到请求就处理，没读到就醒过来查一次断开标记
    //（慢客户端被主动断开后，这条线程要能自己收摊、放掉 socket）。
    // 超时打断的是「等下一批字节」；半行请求留在 buf 里接着拼，不影响
    // 完整性。
    if let Err(err) = stream.set_read_timeout(Some(OUT_POLL)) {
        tracing::warn!("设读超时失败，连接结束：{err}");
        return;
    }
    let reader_stream = match stream.try_clone() {
        Ok(s) => s,
        Err(err) => {
            tracing::warn!("克隆连接读端失败，连接结束：{err}");
            return;
        }
    };
    let mut reader = BufReader::new(reader_stream);

    request_loop(
        &mut reader,
        Arc::clone(&backend),
        &mut ctx,
        Arc::clone(&out),
    );
    // 连接结束（EOF、读错误、断开标记或写出口关闭）：把这条连接名下的
    // 订阅全部注销。空闲服务的日志跟随没有推送可依赖，不显式清就一直
    // 挂着（Task 17 重连场景 RSS 爬升的根因）。
    backend.connection_closed(ctx);
    // 标记写泵退出：泵在下一个 OUT_POLL 周期自行收尾、放掉它攥着的写端
    // fd，FIN 出去，客户端立刻读到 EOF。空闲服务的日志跟随没有推送可
    // 依赖，不显式标记的话泵和 fd 就一直挂着（Task 17 重连场景 RSS 爬升
    // 的根因）。不要在这里 shutdown(Both)——对塞满了对端接收缓冲的连接
    // 会发 RST，把客户端后续的 setsockopt/read 毒成 EINVAL（实测）。
    out.close("连接结束");
}

/// 单条连接的请求循环。从 `reader` 按行读请求、交给 backend 处理；EOF、
/// 读错误、断开标记或写出口关闭时返回。
fn request_loop<R: BufRead>(
    reader: &mut R,
    backend: Arc<dyn Backend>,
    ctx: &mut ConnCtx,
    out: Arc<OutPump>,
) {
    let mut buf: Vec<u8> = Vec::new();
    loop {
        if out.is_disconnected() {
            tracing::debug!("连接已被断开标记收摊");
            return;
        }
        // 有界读：最多读 MAX_LINE_BYTES + 1 字节（多出的 1 字节用来识别超长），
        // 超长行直接回 InvalidArgument 并关连接，不让恶意输入撑爆内存。
        let limit = (MAX_LINE_BYTES + 1) as u64;
        match reader.by_ref().take(limit).read_until(b'\n', &mut buf) {
            Ok(0) => {
                return; // 对端关闭（含半行中断：残行没有完整语义，丢弃）
            }
            Ok(_) => {}
            Err(err)
                if err.kind() == io::ErrorKind::WouldBlock
                    || err.kind() == io::ErrorKind::TimedOut =>
            {
                continue; // 没新字节：回头查断开标记；半行留在 buf 里接着拼
            }
            Err(err) => {
                tracing::debug!("读取请求失败，连接结束：{err}");
                return;
            }
        }
        if buf.last() != Some(&b'\n') {
            // 行没读完：超长的回一句再关；其余（take 到顶）不该发生，
            // 也按超长处理。
            if buf.len() as u64 >= limit {
                let id = request_id_from(&String::from_utf8_lossy(&buf));
                tracing::warn!(id, "请求行超过单行上限，回错误并断开");
                send_response(
                    &out,
                    &Response::Err {
                        id,
                        error: invalid_argument(format!(
                            "请求行超过单行上限（{MAX_LINE_BYTES} 字节），连接已断开。"
                        )),
                    },
                );
                return;
            }
            continue; // 读超时打断在半行中间：接着读
        }
        let line = String::from_utf8_lossy(&buf);
        let request_line = line.trim_end_matches(['\n', '\r']);
        let tagged = match serde_json::from_str::<TaggedRequest>(request_line) {
            Ok(tagged) => tagged,
            Err(err) => {
                // 解码失败：回 InvalidArgument，id 尽量从原始行里取，连接继续。
                let id = request_id_from(&line);
                tracing::debug!(id, "请求行解码失败：{err}");
                let ok = send_response(
                    &out,
                    &Response::Err {
                        id,
                        error: invalid_argument(format!("请求行解码失败：{err}")),
                    },
                );
                buf.clear();
                if !ok {
                    return;
                }
                continue;
            }
        };
        buf.clear();

        // sink 借着通道，块结束时归还，之后才能发应答（通道 FIFO 保序：
        // Backend 期间推的事件永远排在应答前面）。
        let response = {
            let mut sink = ConnSink {
                out: Arc::clone(&out),
            };
            match backend.handle(tagged.request, ctx.clone(), &mut sink) {
                Ok(data) => Response::Ok {
                    id: tagged.id,
                    data,
                },
                Err(error) => Response::Err {
                    id: tagged.id,
                    error,
                },
            }
        };
        let sent = send_response(&out, &response);
        if !sent {
            tracing::debug!("写出口已关闭，连接结束");
            return;
        }
    }
}

/// 把一条应答编码成行放进写泵通道；编码失败记日志（协议类型的 bug），
/// 出口已断返回 false（连接已死）。
fn send_response(out: &OutPump, response: &Response) -> bool {
    match encode(response) {
        Ok(line) => out.push_required(line),
        Err(err) => {
            tracing::error!("应答编码失败（协议类型 bug）：{err}");
            false
        }
    }
}

/// 写泵主体：逐行写出并冲刷。写错误（客户端断开或 socket 坏了）或断开
/// 标记置位（慢客户端保护）都结束泵——写端一关，客户端读到 EOF。
fn pump_writes(mut writer: UnixStream, rx: std_mpsc::Receiver<OutLine>, out: Arc<OutPump>) {
    loop {
        if out.is_disconnected() {
            return;
        }
        match rx.recv_timeout(OUT_POLL) {
            Ok(line) => {
                if let Err(err) = writer
                    .write_all(line.as_bytes())
                    .and_then(|_| writer.flush())
                {
                    tracing::debug!("写出失败，写泵退出：{err}");
                    return;
                }
            }
            Err(std_mpsc::RecvTimeoutError::Timeout) => {}
            Err(std_mpsc::RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// 连接层的 [`EventSink`]：事件编码成行进写泵通道（连接线程自己的推送，
/// 不丢、必要时等腾地方）。
struct ConnSink {
    out: Arc<OutPump>,
}

impl EventSink for ConnSink {
    fn emit(&mut self, ev: Event) -> io::Result<()> {
        let line = encode(&ev).map_err(|err| {
            io::Error::new(io::ErrorKind::InvalidData, format!("事件编码失败：{err}"))
        })?;
        if self.out.push_required(line) {
            Ok(())
        } else {
            Err(io::Error::new(io::ErrorKind::BrokenPipe, "写出口已关闭"))
        }
    }
}

/// 解码失败时从原始行里尽力取请求 id：行是合法 JSON 就读 "id" 字段，
/// 否则回 0。客户端按 id 配对，拿不到就只能对不上一次。
fn request_id_from(line: &str) -> u64 {
    serde_json::from_str::<serde_json::Value>(line)
        .ok()
        .and_then(|value| value.get("id").and_then(serde_json::Value::as_u64))
        .unwrap_or(0)
}

/// 构造 InvalidArgument 的 ApiError。
fn invalid_argument(message: String) -> ApiError {
    ApiError {
        code: ErrorCode::InvalidArgument,
        message,
    }
}
