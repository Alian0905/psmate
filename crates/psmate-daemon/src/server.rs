//! socket 服务：accept 循环、每连接两线程（读请求 / 写出口）、按行协议处理。
//!
//! 写侧统一走一个通道加专门的写泵线程：应答和 Backend 期间的主动推送
//! （EventSink）、Task 14 的 Watch/日志跟随订阅（连接线程空闲等请求时也要
//! 能推事件）全部经通道 FIFO 排队，由泵按序编码写出，不会交错。客户端断开
//! 由「泵写失败退出 → 通道收端 drop → 订阅广播 send 失败剔除」闭环，连接
//! 侧不需要反向注销。单条连接出错只结束它自己的线程，不影响 accept。

use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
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

/// 连接出口的通道里传的是编码好的 JSON 行（带换行）：应答和主动推送的
/// 事件都从连接线程/Backend 这边编码入队，写泵只管按序写出。
type OutLine = String;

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

    // 写泵：应答和事件统一从通道取，按序写出。泵写失败（客户端断开）
    // 就退出，通道收端随线程一起消失，订阅靠 send 失败自动剔除。
    let (tx, rx) = std_mpsc::channel::<OutLine>();
    let write_half = match stream.try_clone() {
        Ok(s) => s,
        Err(err) => {
            tracing::warn!("克隆连接写端失败，连接结束：{err}");
            return;
        }
    };
    let pump = thread::Builder::new()
        .name("psmate-out".to_string())
        .spawn(move || pump_writes(write_half, rx));
    if let Err(err) = pump {
        tracing::warn!("写泵线程创建失败，连接结束：{err}");
        return;
    }

    let ctx = ConnCtx {
        peer_pid: peer.peer_pid,
        events: Some(tx.clone()),
    };
    let mut reader = BufReader::new(stream);

    loop {
        let mut buf = Vec::new();
        // 有界读：最多读 MAX_LINE_BYTES + 1 字节（多出的 1 字节用来识别超长），
        // 超长行直接回 InvalidArgument 并关连接，不让恶意输入撑爆内存。
        let limit = (MAX_LINE_BYTES + 1) as u64;
        let n = match reader.by_ref().take(limit).read_until(b'\n', &mut buf) {
            Ok(n) => n,
            Err(err) => {
                tracing::debug!("读取请求失败，连接结束：{err}");
                return;
            }
        };
        if n == 0 {
            return; // 对端正常关闭
        }
        if buf.last() != Some(&b'\n') {
            // 行没读完就停了：要么超长，要么对端断开。超长的回一句再关。
            if buf.len() as u64 >= limit {
                let id = request_id_from(&String::from_utf8_lossy(&buf));
                tracing::warn!(id, "请求行超过单行上限，回错误并断开");
                send_response(
                    &tx,
                    &Response::Err {
                        id,
                        error: invalid_argument(format!(
                            "请求行超过单行上限（{MAX_LINE_BYTES} 字节），连接已断开。"
                        )),
                    },
                );
            }
            return;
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
                    &tx,
                    &Response::Err {
                        id,
                        error: invalid_argument(format!("请求行解码失败：{err}")),
                    },
                );
                if !ok {
                    return;
                }
                continue;
            }
        };

        // sink 借着通道，块结束时归还，之后才能发应答（通道 FIFO 保序：
        // Backend 期间推的事件永远排在应答前面）。
        let response = {
            let mut sink = ConnSink { tx: tx.clone() };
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
        let sent = send_response(&tx, &response);
        if !sent {
            tracing::debug!("写出口已关闭，连接结束");
            return;
        }
    }
}

/// 把一条应答编码成行放进写泵通道；编码失败记日志（协议类型的 bug），
/// 通道关闭返回 false（连接已死）。
fn send_response(tx: &std_mpsc::Sender<OutLine>, response: &Response) -> bool {
    match encode(response) {
        Ok(line) => tx.send(line).is_ok(),
        Err(err) => {
            tracing::error!("应答编码失败（协议类型 bug）：{err}");
            false
        }
    }
}

/// 写泵主体：逐行写出并冲刷。任何写错误都结束泵（客户端断开或 socket
/// 坏了，再写没有意义）。
fn pump_writes(mut writer: UnixStream, rx: std_mpsc::Receiver<OutLine>) {
    for line in rx {
        if let Err(err) = writer
            .write_all(line.as_bytes())
            .and_then(|_| writer.flush())
        {
            tracing::debug!("写出失败，写泵退出：{err}");
            return;
        }
    }
}

/// 连接层的 [`EventSink`]：事件编码成行进写泵通道。
struct ConnSink {
    tx: std_mpsc::Sender<OutLine>,
}

impl EventSink for ConnSink {
    fn emit(&mut self, ev: Event) -> io::Result<()> {
        let line = encode(&ev).map_err(|err| {
            io::Error::new(io::ErrorKind::InvalidData, format!("事件编码失败：{err}"))
        })?;
        self.tx
            .send(line)
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "写出口已关闭"))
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
