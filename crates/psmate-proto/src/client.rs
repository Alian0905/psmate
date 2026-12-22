//! 同步的 Unix socket 客户端：一行请求一行应答，事件先进队列。
//!
//! 守护进程侧也是同步实现（Task 10），这里不用异步运行时。

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::types::{ApiError, ErrorCode};
use crate::wire::{
    decode_line, encode, DecodeError, FromServer, Request, Response, ResponseData, MAX_LINE_BYTES,
};

/// 连接失败：socket 文件不存在，或连不上。都是"守护进程不可用"的语义，
/// 调用方转成 [`ErrorCode::DaemonUnavailable`] 或按它处理。
#[derive(Debug, Error)]
pub enum ConnectError {
    #[error("socket 文件不存在（{path}）：守护进程没在跑。先跑 psmate daemon start，或直接用 psmate 命令会自动拉起。")]
    NoSocket { path: PathBuf },
    #[error(
        "连不上 socket {path}（{source}）。守护进程可能刚退出，用 psmate daemon status 看状态。"
    )]
    Connect {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

/// 到守护进程的一条连接。请求按发送顺序拿到同 id 的应答；
/// 期间收到的事件先排队，用 [`UdsClient::next`] 取。
#[derive(Debug)]
pub struct UdsClient {
    reader: BufReader<UnixStream>,
    writer: UnixStream,
    next_id: u64,
    events: VecDeque<FromServer>,
    /// send 时的写出错先记下来，下次 call/next 报出，避免 send 签名带 Result。
    write_failed: Option<std::io::Error>,
}

impl UdsClient {
    /// 连接到守护进程的 socket。文件不存在或连不上都返回 [`ConnectError`]。
    pub fn connect(sock: &Path) -> Result<UdsClient, ConnectError> {
        if !sock.exists() {
            return Err(ConnectError::NoSocket {
                path: sock.to_path_buf(),
            });
        }
        let stream = UnixStream::connect(sock).map_err(|source| ConnectError::Connect {
            path: sock.to_path_buf(),
            source,
        })?;
        let writer = stream.try_clone().map_err(|source| ConnectError::Connect {
            path: sock.to_path_buf(),
            source,
        })?;
        Ok(UdsClient {
            reader: BufReader::new(stream),
            writer,
            next_id: 1,
            events: VecDeque::new(),
            write_failed: None,
        })
    }

    /// 发请求并等待同 id 的应答。应答 Err 原样转发；等待期间收到的
    /// 事件先排队（[`UdsClient::next`] 再取），早先 send 的应答被跳过。
    pub fn call(&mut self, req: Request) -> Result<ResponseData, ApiError> {
        if let Some(err) = self.write_failed.take() {
            return Err(connection_error(err));
        }
        let id = self.take_id();
        if let Err(err) = self.send_id(id, req) {
            return Err(connection_error(err));
        }
        loop {
            match self.read_msg().map_err(read_error)? {
                FromServer::Response(Response::Ok { id: rid, data }) if rid == id => {
                    return Ok(data);
                }
                FromServer::Response(Response::Err { id: rid, error }) if rid == id => {
                    return Err(error);
                }
                // 不是这个 id 的应答（早先 send 的迟回执），跳过。
                FromServer::Response(_) => continue,
                other => self.events.push_back(other),
            }
        }
    }

    /// 只发不收（如 Watch 订阅后接着进读循环）。写出错时记下来，
    /// 由下一次 call 或 next 报出。
    pub fn send(&mut self, req: Request) {
        let id = self.take_id();
        if let Err(err) = self.send_id(id, req) {
            self.write_failed = Some(err);
        }
    }

    /// 取一条服务端消息：先取排队的事件，空了再读一行。
    // 方法名是任务书定的接口，不是 Iterator，不要改成标准 trait。
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> Result<FromServer, DecodeError> {
        if let Some(event) = self.events.pop_front() {
            return Ok(event);
        }
        if let Some(err) = self.write_failed.take() {
            return Err(DecodeError::Io(err));
        }
        self.read_msg()
    }

    fn take_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    /// 发一行带 id 的请求。
    fn send_id(&mut self, id: u64, req: Request) -> std::io::Result<()> {
        let tagged = crate::wire::TaggedRequest { id, request: req };
        let line = encode(&tagged)
            .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err.to_string()))?;
        self.writer.write_all(line.as_bytes())?;
        self.writer.flush()
    }

    /// 读一行消息，单行超过 [`MAX_LINE_BYTES`] 直接报错，不等读完整行。
    fn read_msg(&mut self) -> Result<FromServer, DecodeError> {
        let limit = (MAX_LINE_BYTES + 1) as u64;
        let mut buf = Vec::new();
        let read = self
            .reader
            .by_ref()
            .take(limit)
            .read_until(b'\n', &mut buf)?;
        if read == 0 {
            return Err(DecodeError::Io(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "连接已关闭",
            )));
        }
        if buf.last() != Some(&b'\n') && read as u64 == limit {
            return Err(DecodeError::TooLong {
                bytes: buf.len(),
                limit: MAX_LINE_BYTES,
            });
        }
        decode_line(&String::from_utf8_lossy(&buf))
    }
}

/// 连接断了：对使用方就是守护进程不可用。
fn connection_error(err: std::io::Error) -> ApiError {
    ApiError {
        code: ErrorCode::DaemonUnavailable,
        message: format!(
            "与守护进程的连接出错（{}）。先跑 psmate daemon start，或直接用 psmate 命令会自动拉起。",
            err
        ),
    }
}

/// 读应答失败。对端正常关闭按守护进程不可用算，其余按内部错误算。
fn read_error(err: DecodeError) -> ApiError {
    match &err {
        DecodeError::Io(io) if io.kind() == std::io::ErrorKind::UnexpectedEof => ApiError {
            code: ErrorCode::DaemonUnavailable,
            message: "守护进程断开了连接，它可能已退出。直接用 psmate 命令会自动拉起新的守护进程。"
                .to_string(),
        },
        _ => ApiError {
            code: ErrorCode::Internal,
            message: format!(
                "读应答失败：{}。重试一次；还出现就 psmate daemon stop 后再跑一次命令。",
                err
            ),
        },
    }
}
