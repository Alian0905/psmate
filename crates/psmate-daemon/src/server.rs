//! socket 服务：accept 循环、每连接一线程、按行协议处理请求。
//!
//! 骨架是同步实现（不引 tokio，等 Task 13 的 Supervisor 再加）：accept 循环
//! 起线程，每条连接独立处理——对端身份核对 → 有界读行 → 解码 → 交给
//! Backend → 写应答行；Backend 期间的主动推送经 [`EventSink`] 写到同一条
//! socket。单条连接出错只结束它自己的线程，不影响 accept。

use std::io::{self, BufRead, BufReader, BufWriter, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use psmate_proto::types::{ApiError, ErrorCode};
use psmate_proto::wire::{encode, Event, Response, TaggedRequest, MAX_LINE_BYTES};

use crate::{Backend, EventSink};

/// accept 出错后的重试间隔：常见是句柄临时耗尽，缓一下再收。
const ACCEPT_RETRY: Duration = Duration::from_millis(10);

/// accept 循环。骨架阶段不会返回（没有停机逻辑，Task 14 加）；
/// 返回类型留给将来。
pub fn serve(listener: UnixListener, backend: Arc<dyn Backend>) -> Result<(), ServerError> {
    loop {
        match listener.accept() {
            Ok((stream, _addr)) => {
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
                tracing::warn!("accept 失败，{ACCEPT_RETRY:?} 后重试：{err}");
                thread::sleep(ACCEPT_RETRY);
            }
        }
    }
}

/// serve 循环的意外终止。当前实现里不会发生。
#[derive(Debug, thiserror::Error)]
#[error("socket 服务循环意外结束")]
pub struct ServerError;

/// 一条连接的完整生命周期：身份核对 → 按行读 → 解码 → 处理 → 应答。
fn handle_connection(stream: UnixStream, backend: Arc<dyn Backend>) {
    let ctx = match crate::peer::authorize(&stream) {
        Ok(ctx) => ctx,
        Err(err) => {
            // 不同 uid（或拿不到凭据）：直接关，不回话。
            tracing::warn!("连接被拒绝（{}），已直接关闭", err);
            return;
        }
    };
    tracing::debug!(peer_pid = ?ctx.peer_pid, "客户端已连接");

    let write_half = match stream.try_clone() {
        Ok(s) => s,
        Err(err) => {
            tracing::warn!("克隆连接写端失败，连接结束：{err}");
            return;
        }
    };
    let mut reader = BufReader::new(stream);
    let mut writer = BufWriter::new(write_half);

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
                let _ = write_response(
                    &mut writer,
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
                if write_response(
                    &mut writer,
                    &Response::Err {
                        id,
                        error: invalid_argument(format!("请求行解码失败：{err}")),
                    },
                )
                .is_err()
                {
                    return;
                }
                continue;
            }
        };

        // sink 借着 writer，块结束时归还，之后才能写应答行。
        let response = {
            let mut sink = ConnSink {
                writer: &mut writer,
            };
            match backend.handle(tagged.request, ctx, &mut sink) {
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
        if write_response(&mut writer, &response).is_err() {
            tracing::debug!("写应答失败，连接结束");
            return;
        }
    }
}

/// 连接层的 [`EventSink`]：把 Event 编码成一行写到同一条 socket。
struct ConnSink<'a> {
    writer: &'a mut BufWriter<UnixStream>,
}

impl EventSink for ConnSink<'_> {
    fn emit(&mut self, ev: Event) -> io::Result<()> {
        let line = encode(&ev).map_err(|err| {
            io::Error::new(io::ErrorKind::InvalidData, format!("事件编码失败：{err}"))
        })?;
        self.writer.write_all(line.as_bytes())?;
        self.writer.flush()
    }
}

/// 写一行应答并立刻冲刷（客户端按行等应答）。
fn write_response(writer: &mut BufWriter<UnixStream>, response: &Response) -> io::Result<()> {
    let line = encode(response).map_err(|err| {
        io::Error::new(io::ErrorKind::InvalidData, format!("应答编码失败：{err}"))
    })?;
    writer.write_all(line.as_bytes())?;
    writer.flush()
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
