//! JSON 行协议的编解码：一行一条消息，行尾换行。
//!
//! 形状约定（wire.rs 的快照测试钉住）：
//! - 客户端请求行 `{"id":1,"cmd":"list"}`，id 由客户端分配，守护进程照抄回应答；
//! - 应答 `{"id":1,"ok":true,"data":…}` / `{"id":1,"ok":false,"error":{…}}`，
//!   ok 是布尔值，serde 标签表达不了，Response 的序列化是手工实现；
//! - 事件 `{"event":"…",…}`；
//! - 单行上限 [`MAX_LINE_BYTES`]。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::types::{ApiError, Category, CleanupReport, Group, LogLine, Settings, Snapshot, Stream};

/// 单行消息的字节上限，含 JSON 内容本身（行尾换行不计）。
pub const MAX_LINE_BYTES: usize = 1 << 20;

/// 编码失败。协议类型都是普通 JSON 类型，触发多半是实现层的 bug。
#[derive(Debug, Error)]
pub enum EncodeError {
    #[error("消息序列化失败（{0}）。这通常是协议类型的 bug，请带上触发消息反馈给维护者。")]
    Json(#[from] serde_json::Error),
}

/// 解码失败：不是合法消息、超长、空行，或连接读取出错。
#[derive(Debug, Error)]
pub enum DecodeError {
    #[error("这行不是合法的协议消息（{0}）。确认 psmate 和守护进程版本一致；还不行就 psmate daemon stop 后重跑一次命令。")]
    Json(#[from] serde_json::Error),
    #[error("这行超过单行上限（{bytes} 字节，上限 {limit} 字节）。协议不允许超长行，多半是有输出被误接进了 socket。")]
    TooLong { bytes: usize, limit: usize },
    #[error("收到空行，连接可能被中断。重试一次；还出现就重启守护进程。")]
    Empty,
    #[error("连接读取出错（{0}）。守护进程可能已退出，重新跑一次命令会自动拉起。")]
    Io(#[from] std::io::Error),
}

/// 编码成一行 JSON，末尾带换行。
pub fn encode<T: Serialize>(msg: &T) -> Result<String, EncodeError> {
    let mut line = serde_json::to_string(msg)?;
    line.push('\n');
    Ok(line)
}

/// 解码一行服务端发来的消息。行尾的换行和回车会被忽略。
pub fn decode_line(line: &str) -> Result<FromServer, DecodeError> {
    let line = line.trim_end_matches(['\n', '\r']);
    if line.is_empty() {
        return Err(DecodeError::Empty);
    }
    if line.len() > MAX_LINE_BYTES {
        return Err(DecodeError::TooLong {
            bytes: line.len(),
            limit: MAX_LINE_BYTES,
        });
    }
    serde_json::from_str(line).map_err(DecodeError::Json)
}

/// 客户端发出的请求。线上在请求体外再套一层 id，见 [`TaggedRequest`]。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cmd", content = "args", rename_all = "snake_case")]
pub enum Request {
    /// 取当前快照。
    List,
    /// 订阅快照推送，连接断开自动取消。
    Watch,
    /// 停止。守护进程发信号前会重新核对身份（定稿 R-10）。
    Stop { id: String },
    /// 启动以前托管过的。
    Start { id: String },
    /// 重启托管的。
    Restart { id: String },
    /// 托管启动。argv[0] 是程序名；env 是当前完整环境（落盘只存白名单里的键）。
    Run {
        argv: Vec<String>,
        cwd: std::path::PathBuf,
        env: BTreeMap<String, String>,
        name: Option<String>,
    },
    /// 看日志。tail 是行数，follow 为 true 时后续以 Log 事件推送。
    Logs { id: String, tail: u32, follow: bool },
    /// 取托管服务的退出码（Task 15 的 CLI run 在 Done 之后用）。id 是 Run
    /// 返回的服务键；守护进程读 Supervisor 的退出记录，还没有记录时回 -1
    ///（wait_exit 的「从来没见过」语义，CLI 映射成操作失败）。
    ExitStatus { id: String },
    /// 回收全部孤儿（定稿 R-7）。
    CleanupOrphans,
    /// 改元数据。None 的字段保持不变。
    SetMeta {
        id: String,
        name: Option<String>,
        category: Option<Category>,
        group_id: Option<String>,
    },
    /// 忽略或恢复。忽略的按身份键隐藏。
    Ignore { id: String, ignored: bool },
    /// 分组的增删改。
    Groups { action: GroupAction },
    /// 取设置。
    GetSettings,
    /// 落设置。
    SetSettings { settings: Settings },
    /// 守护进程自己退出。stop_services 为 true 时先停全部托管服务。
    Shutdown { stop_services: bool },
}

/// 分组操作。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum GroupAction {
    Create { name: String },
    Rename { id: String, name: String },
    Delete { id: String },
}

/// 应答里的数据，按 data.type 区分。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ResponseData {
    /// List：完整快照。
    Snapshot(Box<Snapshot>),
    /// Logs（不跟随）：按时间正序的最后若干行。
    LogLines { lines: Vec<LogLine> },
    /// ExitStatus：托管服务的归一化退出码；-1 表示还没有退出记录。
    /// 用结构体变体而不是 newtype：ResponseData 是 internally-tagged 枚举，
    /// 标签化的标量 newtype 变体 serde 序列化不了。
    ExitCode { code: i32 },
    /// Run：新托管服务的稳定键。
    ManagedId { id: String },
    /// Groups：全部分组。
    Groups { groups: Vec<Group> },
    /// GetSettings：设置内容。
    Settings(Settings),
    /// CleanupOrphans：回收结果。
    Cleanup(CleanupReport),
    /// 其余成功操作，没有数据。
    Done,
}

/// 服务端主动推送的事件，按 event 标签区分。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    /// 新一轮快照（Watch 订阅）。
    Snapshot(Box<Snapshot>),
    /// 托管子进程的实时输出。
    Output {
        id: String,
        stream: Stream,
        text: String,
    },
    /// 跟随日志的批量到达。
    Log { id: String, lines: Vec<LogLine> },
    /// 某个 id 关联的流程结束，如跟随日志停止、托管进程退出。
    Done { id: String },
}

/// 应答：成功带数据，失败带错误。线上的 ok 是布尔值（{"id":1,"ok":true,…}），
/// serde 的枚举标签表达不出来，序列化和反序列化都是手工实现。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Response {
    Ok { id: u64, data: ResponseData },
    Err { id: u64, error: ApiError },
}

// Response 线上形状的内部表示：Serialize 用借用版避免拷贝，Deserialize 用持有版。
#[derive(Serialize)]
struct RawResponseRef<'a> {
    id: u64,
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    data: Option<&'a ResponseData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<&'a ApiError>,
}

#[derive(Deserialize)]
struct RawResponseOwned {
    id: u64,
    ok: bool,
    data: Option<ResponseData>,
    error: Option<ApiError>,
}

impl Serialize for Response {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (id, ok, data, error) = match self {
            Response::Ok { id, data } => (*id, true, Some(data), None),
            Response::Err { id, error } => (*id, false, None, Some(error)),
        };
        RawResponseRef {
            id,
            ok,
            data,
            error,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Response {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = RawResponseOwned::deserialize(deserializer)?;
        match raw.ok {
            true => Ok(Response::Ok {
                id: raw.id,
                data: raw.data.ok_or_else(|| {
                    <D::Error as serde::de::Error>::custom("ok=true 但缺少 data 字段")
                })?,
            }),
            false => Ok(Response::Err {
                id: raw.id,
                error: raw.error.ok_or_else(|| {
                    <D::Error as serde::de::Error>::custom("ok=false 但缺少 error 字段")
                })?,
            }),
        }
    }
}

/// 客户端请求行：请求本体外面套一层 id，flatten 后和 cmd/args 平铺在同一层，
/// 即 {"id":1,"cmd":"stop","args":{…}}。守护进程按 id 回应答。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaggedRequest {
    /// 客户端分配的递增序号，守护进程原样抄进应答。
    pub id: u64,
    /// 请求本体。
    #[serde(flatten)]
    pub request: Request,
}

/// 服务端发来的一行消息：要么是应答，要么是事件。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum FromServer {
    Response(Response),
    Event(Event),
}
