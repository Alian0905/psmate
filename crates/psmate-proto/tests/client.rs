//! UdsClient 的测试：起真的 Unix socket（在临时目录里），结束必清理，不留进程和文件。

mod common;

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;

use common::TempDir;
use psmate_proto::client::{ConnectError, UdsClient};
use psmate_proto::wire::{
    encode, Event, FromServer, Request, Response, ResponseData, TaggedRequest,
};

/// 假守护进程：收三行请求，第一行先推一个事件再回应答，其余直接回应答。
fn serve_once(listener: UnixListener) {
    let (conn, _) = listener.accept().expect("接受连接失败");
    let mut reader = BufReader::new(conn.try_clone().expect("克隆连接失败"));
    let mut writer = conn;
    for _ in 0..3 {
        let mut line = String::new();
        reader.read_line(&mut line).expect("读请求失败");
        let tagged: TaggedRequest =
            serde_json::from_str(line.trim_end()).expect("请求行应是带 id 的 JSON");
        if tagged.request == Request::List && tagged.id == 1 {
            // 应答之前先推一个事件，验证客户端会把它暂存进队列。
            let event = encode(&Event::Done {
                id: "a1b2c3d4".to_string(),
            })
            .expect("编码事件失败");
            writer.write_all(event.as_bytes()).expect("写事件失败");
        }
        let reply = encode(&Response::Ok {
            id: tagged.id,
            data: ResponseData::Done,
        })
        .expect("编码应答失败");
        writer.write_all(reply.as_bytes()).expect("写应答失败");
    }
}

#[test]
fn client_matches_response_by_id_and_queues_events() {
    // socket 路径有 SUN_LEN 上限（macOS 104 字节），这里用最短的标签和文件名。
    let tmp = TempDir::new("c");
    let sock = tmp.path().join("s.sock");
    assert!(sock.as_os_str().len() < 104, "socket 路径太长：{:?}", sock);

    // socket 文件不存在 ⇒ 连接失败，报清原因。
    match UdsClient::connect(&sock) {
        Err(ConnectError::NoSocket { path }) => assert_eq!(path, sock),
        other => panic!("socket 不存在应报 NoSocket，实际是 {other:?}"),
    }

    let listener = UnixListener::bind(&sock).expect("绑定 socket 失败");
    let server = std::thread::spawn(move || serve_once(listener));

    let mut client = UdsClient::connect(&sock).expect("连接失败");

    // 第一次 call：应答前面混进一个事件，call 应跳过它拿同 id 的应答。
    let data = client.call(Request::List).expect("call 不应失败");
    assert_eq!(data, ResponseData::Done);

    // send 只发不收；随后 call 期间先到的旧应答（Watch 的确认）被跳过。
    client.send(Request::Watch);
    let data = client.call(Request::List).expect("call 不应失败");
    assert_eq!(data, ResponseData::Done);

    // 队列里是第一次 call 期间暂存的事件。
    assert_eq!(
        client.next().expect("next 不应失败"),
        FromServer::Event(Event::Done {
            id: "a1b2c3d4".to_string()
        })
    );

    server.join().expect("假守护进程线程不应 panic");
}
