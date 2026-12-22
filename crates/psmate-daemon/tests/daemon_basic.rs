//! Task 10 守护进程骨架的 5 个测试：单实例、socket 权限、协议全链路、detach。
//!
//! 起的都是真的 psmate-daemon（`CARGO_BIN_EXE_psmate-daemon`），PSMATE_HOME
//! 指向一次性临时目录；结束核对没有残留进程（common::assert_no_leftovers）。

mod common;

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::time::Duration;

use common::{HomeEnvGuard, TestEnv};
use psmate_daemon::{Backend, ConnCtx, DaemonOpts, EventSink};
use psmate_proto::client::UdsClient;
use psmate_proto::paths::PsmateHome;
use psmate_proto::types::{ApiError, ErrorCode, Level, LogLine};
use psmate_proto::wire::{
    decode_line, encode, Event, FromServer, Request, Response, ResponseData, TaggedRequest,
};
use psmate_proto::PROTO_VERSION;

/// 读一行应答。给 socket 设 5 秒读超时，守护进程卡住时测试报错而不是挂死。
fn read_line(reader: &mut BufReader<UnixStream>) -> String {
    let mut buf = Vec::new();
    reader
        .read_until(b'\n', &mut buf)
        .expect("读应答失败（可能守护进程卡住或提前断开）");
    assert!(buf.ends_with(b"\n"), "应答应以换行结束，实际：{buf:?}");
    String::from_utf8(buf).expect("应答不是 UTF-8")
}

#[test]
fn second_instance_exits_quickly() {
    let mut env = TestEnv::new("second-instance");
    env.spawn_foreground();

    let (status, stderr, elapsed) = env.spawn_second_and_wait();
    assert!(
        elapsed < Duration::from_secs(1),
        "第二个实例应在 1 秒内退出，实际耗时 {elapsed:?}"
    );
    assert!(
        !status.success(),
        "第二个实例应以非 0 退出，实际 {status:?}"
    );
    assert!(
        stderr.contains("已有守护进程在跑"),
        "stderr 应说明已有实例在跑，实际：{stderr:?}"
    );

    env.assert_no_leftovers();
}

#[test]
fn socket_is_0600_and_dir_is_0700() {
    let mut env = TestEnv::new("socket-perms");
    env.spawn_foreground();

    let run_mode = std::fs::metadata(env.run_dir())
        .expect("run 目录应存在")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(run_mode, 0o700, "run 目录权限应是 0700");

    let sock_mode = std::fs::metadata(env.socket_path())
        .expect("socket 文件应存在")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(sock_mode, 0o600, "socket 文件权限应是 0600");

    env.assert_no_leftovers();
}

#[test]
fn unknown_command_returns_invalid_argument() {
    let mut env = TestEnv::new("unknown-command");
    env.spawn_foreground();

    let stream = UnixStream::connect(env.socket_path()).expect("socket 应能连");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("设读超时失败");
    let mut writer = stream.try_clone().expect("克隆写端失败");
    let mut reader = BufReader::new(stream);

    // 1. 结构像请求但 cmd 不认识 ⇒ 回 Err，且请求里的 id 被抄进应答。
    writer
        .write_all(b"{\"id\":7,\"cmd\":\"definitely_not_a_command\"}\n")
        .expect("发送失败");
    match decode_line(&read_line(&mut reader)).expect("应答应是合法协议消息") {
        FromServer::Response(Response::Err { id, error }) => {
            assert_eq!(id, 7, "解码失败时 id 应从请求行里取");
            assert_eq!(error.code, ErrorCode::InvalidArgument);
        }
        other => panic!("应回 Err，实际：{other:?}"),
    }

    // 2. 纯垃圾行 ⇒ 回 Err 且 id 回 0；坏行不毁连接。
    writer
        .write_all("这不是 JSON\n".as_bytes())
        .expect("发送失败");
    match decode_line(&read_line(&mut reader)).expect("应答应是合法协议消息") {
        FromServer::Response(Response::Err { id, error }) => {
            assert_eq!(id, 0, "取不到 id 时应回 0");
            assert_eq!(error.code, ErrorCode::InvalidArgument);
        }
        other => panic!("应回 Err，实际：{other:?}"),
    }

    // 3. 同一条连接上再发合法请求，仍然正常应答（stub 回 Done）。
    let tagged = TaggedRequest {
        id: 9,
        request: Request::List,
    };
    writer
        .write_all(encode(&tagged).expect("编码失败").as_bytes())
        .expect("发送失败");
    match decode_line(&read_line(&mut reader)).expect("应答应是合法协议消息") {
        FromServer::Response(Response::Ok { id, .. }) => assert_eq!(id, 9),
        other => panic!("应回 Ok，实际：{other:?}"),
    }

    env.assert_no_leftovers();
}

/// 假后端：List 回一个最小快照，先推一条事件再返回，验证 Event 出口。
struct SnapshotBackend;

impl Backend for SnapshotBackend {
    fn handle(
        &self,
        req: Request,
        _ctx: ConnCtx,
        out: &mut dyn EventSink,
    ) -> Result<ResponseData, ApiError> {
        match req {
            Request::List => {
                out.emit(Event::Log {
                    id: "probe".to_string(),
                    lines: vec![LogLine {
                        t_ms: 0,
                        level: Level::Info,
                        text: "事件出口通了".to_string(),
                    }],
                })
                .map_err(|err| ApiError {
                    code: ErrorCode::Internal,
                    message: format!("事件推送失败：{err}"),
                })?;
                Ok(ResponseData::Snapshot(Box::new(
                    psmate_proto::types::Snapshot {
                        proto_version: PROTO_VERSION,
                        seq: 1,
                        sampled_at_ms: 0,
                        services: Vec::new(),
                        groups: Vec::new(),
                        sources: Default::default(),
                    },
                )))
            }
            _ => Ok(ResponseData::Done),
        }
    }
}

#[test]
fn list_round_trip() {
    let mut env = TestEnv::new("list-round-trip");
    // 进程内跑 run()：PsmateHome::from_env 和 logs_dir 读进程环境，
    // 必须把 PSMATE_HOME 指到临时目录，别写真实的 ~/Library/Logs。
    let _home_env = HomeEnvGuard::set(env.root());
    let home = PsmateHome::from_env();
    assert_eq!(home.root(), env.root(), "PSMATE_HOME 应指向临时目录");

    let backend: Arc<dyn Backend> = Arc::new(SnapshotBackend);
    // serve 循环不返回（Task 10 没有停机逻辑），线程随测试进程退出回收；
    // 临时目录里有锁和 socket，进程退出时内核一并释放。
    std::thread::spawn(move || {
        psmate_daemon::run(
            home,
            DaemonOpts {
                detach: false,
                verbose: false,
            },
            backend,
        )
    });

    env.wait_socket_connectable(Duration::from_secs(5))
        .expect("进程内守护进程 5 秒内应就绪");

    let mut client = UdsClient::connect(&env.socket_path()).expect("socket 应能连");
    let data = client.call(Request::List).expect("List 应成功");
    match data {
        ResponseData::Snapshot(snap) => {
            assert_eq!(snap.proto_version, PROTO_VERSION);
            assert!(
                snap.services.is_empty(),
                "假后端回的是空快照，实际：{:?}",
                snap.services
            );
        }
        other => panic!("List 应回快照，实际：{other:?}"),
    }
    // call 期间收到的事件进了队列，next 取出来，验证 TaggedRequest →
    // Response / Event 全链路。
    match client.next().expect("应能取到排队的事件") {
        FromServer::Event(Event::Log { id, lines }) => {
            assert_eq!(id, "probe");
            assert_eq!(lines.len(), 1);
        }
        other => panic!("应收到 Log 事件，实际：{other:?}"),
    }

    env.assert_no_leftovers();
}

#[test]
fn detach_returns_and_socket_becomes_connectable() {
    let mut env = TestEnv::new("detach");
    let (status, stderr, elapsed) = env.spawn_detached();
    assert!(
        elapsed < Duration::from_secs(1),
        "--detach 应在 1 秒内返回，实际耗时 {elapsed:?}"
    );
    assert_eq!(
        status.code(),
        Some(0),
        "--detach 父进程应退 0，stderr：{stderr:?}"
    );

    env.wait_socket_connectable(Duration::from_secs(5))
        .expect("detach 后 socket 应能连");
    let mut client = UdsClient::connect(&env.socket_path()).expect("socket 应能连");
    let data = client.call(Request::List).expect("List 应成功");
    assert!(
        matches!(data, ResponseData::Done),
        "stub 后端对 List 回 Done，实际：{data:?}"
    );

    // 这里会 SIGKILL 探针找回来的守护进程 pid；断言核对它确实没了。
    env.assert_no_leftovers();
}
