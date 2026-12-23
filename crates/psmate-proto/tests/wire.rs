//! 协议编解码的测试。全部在内存里做，不碰 socket 和文件。

use std::collections::BTreeMap;

use psmate_proto::wire::{
    decode_line, encode, DecodeError, Event, FromServer, GroupAction, Request, Response,
    ResponseData, TaggedRequest, MAX_LINE_BYTES,
};
use psmate_proto::{
    ApiError, Category, CleanupReport, ErrorCode, Group, Launcher, Level, LogLine, LogSource,
    Runtime, Service, ServiceState, Settings, Snapshot, SourceStatus, Stream, Warning,
};
use serde_json::json;

/// 造一条字段齐全的服务行，字段值和 service_value() 一一对应。
fn sample_service() -> Service {
    Service {
        id: "a1b2c3d4".to_string(),
        name: "ruoyi-admin".to_string(),
        project: Some("ruoyi-admin".to_string()),
        project_dir: Some("/path/to/ruoyi-admin".to_string()),
        category: Category::Backend,
        category_manual: Some(Category::Backend),
        group_id: Some("g-dev".to_string()),
        state: ServiceState::Running,
        runtime: Runtime::Java,
        runtime_label: "Java 21, Spring Boot".to_string(),
        launcher: Launcher::ZCode,
        via: Some("Homebrew".to_string()),
        started_at_ms: 1_766_000_000_000,
        stopped_at_ms: None,
        pid: Some(4321),
        port: Some(8080),
        mem_bytes: 486_000_000,
        managed: true,
        restartable: true,
        log_source: LogSource::Managed,
        warnings: vec![
            Warning::PortInUse { port: 5173 },
            Warning::Exited { code: 137 },
        ],
        is_new: false,
        cmd: Some("java -jar app.jar".to_string()),
    }
}

/// 造一份内容齐全的快照，字段值和 snapshot_value() 一一对应。
fn sample_snapshot() -> Snapshot {
    Snapshot {
        proto_version: 1,
        seq: 7,
        sampled_at_ms: 1_766_000_000_000,
        services: vec![sample_service()],
        groups: vec![Group {
            id: "g-dev".to_string(),
            name: "开发".to_string(),
        }],
        sources: BTreeMap::from([
            ("docker".to_string(), SourceStatus::Ok),
            (
                "brew".to_string(),
                SourceStatus::Unavailable("brew 未安装".to_string()),
            ),
        ]),
    }
}

/// 钉住 Service 一行的 JSON 字段名和取值形状。
fn service_value() -> serde_json::Value {
    json!({
        "id": "a1b2c3d4",
        "name": "ruoyi-admin",
        "project": "ruoyi-admin",
        "project_dir": "/path/to/ruoyi-admin",
        "category": "backend",
        "category_manual": "backend",
        "group_id": "g-dev",
        "state": "running",
        "runtime": "java",
        "runtime_label": "Java 21, Spring Boot",
        "launcher": "zcode",
        "via": "Homebrew",
        "started_at_ms": 1_766_000_000_000i64,
        "stopped_at_ms": null,
        "pid": 4321,
        "port": 8080,
        "mem_bytes": 486_000_000u64,
        "managed": true,
        "restartable": true,
        "log_source": "managed",
        "warnings": [
            {"port_in_use": {"port": 5173}},
            {"exited": {"code": 137}}
        ],
        "is_new": false,
        "cmd": "java -jar app.jar"
    })
}

/// 钉住快照的 JSON 形状，外加指定的事件或类型标签（"event"/"type"）。
fn snapshot_value(tag_key: &str, tag_value: &str) -> serde_json::Value {
    let mut value = json!({
        "proto_version": 1,
        "seq": 7,
        "sampled_at_ms": 1_766_000_000_000i64,
        "services": [service_value()],
        "groups": [{"id": "g-dev", "name": "开发"}],
        "sources": {"docker": "ok", "brew": {"unavailable": "brew 未安装"}},
    });
    value
        .as_object_mut()
        .expect("快照应是 JSON 对象")
        .insert(tag_key.to_string(), json!(tag_value));
    value
}

/// 编码后按 JSON Value 比对形状（键序无关），并顺带确认单行以换行结尾。
fn assert_shape(msg: &impl serde::Serialize, expected: serde_json::Value) {
    let line = encode(msg).expect("编码不应失败");
    assert!(line.ends_with('\n'), "编码结果必须以换行结尾");
    let value: serde_json::Value =
        serde_json::from_str(line.trim_end()).expect("编码结果应是合法 JSON");
    assert_eq!(value, expected);
}

#[test]
fn every_request_round_trips() {
    let env = BTreeMap::from([("PATH".to_string(), "/usr/bin:/bin".to_string())]);
    let samples: Vec<Request> = vec![
        Request::List,
        Request::Watch,
        Request::Stop {
            id: "a1b2c3d4".to_string(),
        },
        Request::Start {
            id: "a1b2c3d4".to_string(),
        },
        Request::Restart {
            id: "a1b2c3d4".to_string(),
        },
        Request::Run {
            argv: vec![
                "java".to_string(),
                "-jar".to_string(),
                "app.jar".to_string(),
            ],
            cwd: "/tmp/psmate-test-demo/app".into(),
            env: env.clone(),
            name: Some("app".to_string()),
        },
        Request::Run {
            argv: vec![
                "python3".to_string(),
                "-m".to_string(),
                "http.server".to_string(),
            ],
            cwd: "/tmp/psmate-test-demo/site".into(),
            env,
            name: None,
        },
        Request::Logs {
            id: "a1b2c3d4".to_string(),
            tail: 200,
            follow: false,
        },
        Request::ExitStatus {
            id: "a1b2c3d4".to_string(),
        },
        Request::CleanupOrphans,
        Request::SetMeta {
            id: "a1b2c3d4".to_string(),
            name: Some("app".to_string()),
            category: Some(Category::Backend),
            group_id: None,
        },
        Request::Ignore {
            id: "a1b2c3d4".to_string(),
            ignored: true,
        },
        Request::Groups {
            action: GroupAction::Create {
                name: "开发".to_string(),
            },
        },
        Request::Groups {
            action: GroupAction::Rename {
                id: "g-dev".to_string(),
                name: "后台".to_string(),
            },
        },
        Request::Groups {
            action: GroupAction::Delete {
                id: "g-dev".to_string(),
            },
        },
        Request::GetSettings,
        Request::SetSettings {
            settings: Settings::default(),
        },
        Request::Shutdown {
            stop_services: true,
        },
    ];

    for req in samples {
        let line = encode(&req).expect("编码不应失败");
        assert!(line.ends_with('\n'), "编码结果必须以换行结尾");
        let back: Request = serde_json::from_str(line.trim_end()).expect("解码不应失败");
        assert_eq!(back, req, "往返后应相等：{line}");
    }

    // 带客户端 id 的请求行同样要往返相等（守护进程按这个 id 回应答）。
    let tagged = TaggedRequest {
        id: 5,
        request: Request::Stop {
            id: "a1b2c3d4".to_string(),
        },
    };
    let line = encode(&tagged).expect("编码不应失败");
    let back: TaggedRequest = serde_json::from_str(line.trim_end()).expect("解码不应失败");
    assert_eq!(back, tagged);
}

#[test]
fn response_and_event_shapes_are_stable() {
    // 应答成功：{"id":1,"ok":true,"data":…}
    assert_shape(
        &Response::Ok {
            id: 1,
            data: ResponseData::Done,
        },
        json!({"id": 1, "ok": true, "data": {"type": "done"}}),
    );
    // 应答失败：{"id":1,"ok":false,"error":{"code":"…","message":"…"}}
    assert_shape(
        &Response::Err {
            id: 1,
            error: ApiError::new(ErrorCode::NotFound),
        },
        json!({
            "id": 1,
            "ok": false,
            "error": {"code": "not_found", "message": ErrorCode::NotFound.guidance()}
        }),
    );

    // ResponseData 每个变体的形状。快照在响应和事件里共用一份内容，只换标签。
    assert_eq!(
        serde_json::to_value(ResponseData::Snapshot(Box::new(sample_snapshot()))).unwrap(),
        snapshot_value("type", "snapshot")
    );
    let lines = vec![LogLine {
        t_ms: 1_766_000_000_000,
        level: Level::Error,
        text: "Exception in thread main".to_string(),
    }];
    assert_eq!(
        serde_json::to_value(ResponseData::LogLines {
            lines: lines.clone()
        })
        .unwrap(),
        json!({
            "type": "log_lines",
            "lines": [{"t_ms": 1_766_000_000_000i64, "level": "error", "text": "Exception in thread main"}]
        })
    );
    assert_eq!(
        serde_json::to_value(ResponseData::ManagedId {
            id: "a1b2c3d4".to_string()
        })
        .unwrap(),
        json!({"type": "managed_id", "id": "a1b2c3d4"})
    );
    assert_eq!(
        serde_json::to_value(ResponseData::ExitCode { code: 137 }).unwrap(),
        json!({"type": "exit_code", "code": 137})
    );
    assert_eq!(
        serde_json::to_value(ResponseData::Groups {
            groups: vec![Group {
                id: "g-dev".to_string(),
                name: "开发".to_string()
            }]
        })
        .unwrap(),
        json!({"type": "groups", "groups": [{"id": "g-dev", "name": "开发"}]})
    );
    assert_eq!(
        serde_json::to_value(ResponseData::Settings(Settings::default())).unwrap(),
        json!({
            "type": "settings",
            "login_item": true,
            "notify_new": true,
            "menubar_mode": "both",
            "log_retention_days": 7
        })
    );
    assert_eq!(
        serde_json::to_value(ResponseData::Cleanup(CleanupReport {
            stopped: 2,
            freed_bytes: 1024
        }))
        .unwrap(),
        json!({"type": "cleanup", "stopped": 2, "freed_bytes": 1024})
    );
    assert_eq!(
        serde_json::to_value(ResponseData::Done).unwrap(),
        json!({"type": "done"})
    );

    // Event 每个变体的形状，标签键是 "event"。
    assert_eq!(
        serde_json::to_value(Event::Snapshot(Box::new(sample_snapshot()))).unwrap(),
        snapshot_value("event", "snapshot")
    );
    assert_eq!(
        serde_json::to_value(Event::Output {
            id: "a1b2c3d4".to_string(),
            stream: Stream::Stderr,
            text: "hello\n".to_string()
        })
        .unwrap(),
        json!({"event": "output", "id": "a1b2c3d4", "stream": "stderr", "text": "hello\n"})
    );
    assert_eq!(
        serde_json::to_value(Event::Log {
            id: "a1b2c3d4".to_string(),
            lines
        })
        .unwrap(),
        json!({
            "event": "log",
            "id": "a1b2c3d4",
            "lines": [{"t_ms": 1_766_000_000_000i64, "level": "error", "text": "Exception in thread main"}]
        })
    );
    assert_eq!(
        serde_json::to_value(Event::Done {
            id: "a1b2c3d4".to_string()
        })
        .unwrap(),
        json!({"event": "done", "id": "a1b2c3d4"})
    );

    // 请求行的形状：无参命令不带 args，带参命令包在 args 里。
    assert_shape(&Request::List, json!({"cmd": "list"}));
    assert_shape(&Request::CleanupOrphans, json!({"cmd": "cleanup_orphans"}));
    assert_shape(&Request::GetSettings, json!({"cmd": "get_settings"}));
    assert_shape(
        &Request::Stop {
            id: "a1b2c3d4".to_string(),
        },
        json!({"cmd": "stop", "args": {"id": "a1b2c3d4"}}),
    );
    assert_shape(
        &Request::Run {
            argv: vec!["sh".to_string(), "-c".to_string(), "echo hi".to_string()],
            cwd: "/tmp/psmate-test-demo".into(),
            env: BTreeMap::from([("PATH".to_string(), "/usr/bin:/bin".to_string())]),
            name: None,
        },
        json!({
            "cmd": "run",
            "args": {
                "argv": ["sh", "-c", "echo hi"],
                "cwd": "/tmp/psmate-test-demo",
                "env": {"PATH": "/usr/bin:/bin"},
                "name": null
            }
        }),
    );
    assert_shape(
        &Request::Logs {
            id: "a1b2c3d4".to_string(),
            tail: 200,
            follow: true,
        },
        json!({"cmd": "logs", "args": {"id": "a1b2c3d4", "tail": 200, "follow": true}}),
    );
    assert_shape(
        &Request::ExitStatus {
            id: "a1b2c3d4".to_string(),
        },
        json!({"cmd": "exit_status", "args": {"id": "a1b2c3d4"}}),
    );
    assert_shape(
        &Request::Groups {
            action: GroupAction::Create {
                name: "开发".to_string(),
            },
        },
        json!({"cmd": "groups", "args": {"action": {"op": "create", "name": "开发"}}}),
    );
    assert_shape(
        &Request::Shutdown {
            stop_services: false,
        },
        json!({"cmd": "shutdown", "args": {"stop_services": false}}),
    );
    // 客户端请求行：id 和 cmd/args 平铺在同一层。
    assert_shape(
        &TaggedRequest {
            id: 5,
            request: Request::List,
        },
        json!({"id": 5, "cmd": "list"}),
    );

    // Service 一行和分组的字段名。
    assert_eq!(
        serde_json::to_value(sample_service()).unwrap(),
        service_value()
    );

    // LogSource 四种来源的形状。Unavailable 是任务书 None 变体的改名（避开 Option::None），序列化值不受影响。
    assert_eq!(
        serde_json::to_value(LogSource::Managed).unwrap(),
        json!("managed")
    );
    assert_eq!(
        serde_json::to_value(LogSource::File {
            path: "/tmp/psmate-test-demo/app.log".to_string()
        })
        .unwrap(),
        json!({"file": {"path": "/tmp/psmate-test-demo/app.log"}})
    );
    assert_eq!(
        serde_json::to_value(LogSource::Docker).unwrap(),
        json!("docker")
    );
    assert_eq!(
        serde_json::to_value(LogSource::Unavailable {
            reason: "输出留在 IDEA 的控制台里".to_string()
        })
        .unwrap(),
        json!({"unavailable": {"reason": "输出留在 IDEA 的控制台里"}})
    );

    // ServiceState、Stream、SourceStatus、告警。
    assert_eq!(
        serde_json::to_value(ServiceState::Starting).unwrap(),
        json!("starting")
    );
    assert_eq!(
        serde_json::to_value(ServiceState::Running).unwrap(),
        json!("running")
    );
    assert_eq!(
        serde_json::to_value(ServiceState::Stopped).unwrap(),
        json!("stopped")
    );
    assert_eq!(
        serde_json::to_value(ServiceState::Failed).unwrap(),
        json!("failed")
    );
    assert_eq!(
        serde_json::to_value(Stream::Stdout).unwrap(),
        json!("stdout")
    );
    assert_eq!(
        serde_json::to_value(Stream::Stderr).unwrap(),
        json!("stderr")
    );
    assert_eq!(serde_json::to_value(SourceStatus::Ok).unwrap(), json!("ok"));
    assert_eq!(
        serde_json::to_value(SourceStatus::Unavailable("docker 没在跑".to_string())).unwrap(),
        json!({"unavailable": "docker 没在跑"})
    );
    assert_eq!(
        serde_json::to_value(Warning::Orphan).unwrap(),
        json!("orphan")
    );
    assert_eq!(
        serde_json::to_value(Warning::Duplicate { count: 2 }).unwrap(),
        json!({"duplicate": {"count": 2}})
    );
    assert_eq!(
        serde_json::to_value(Warning::PortInUse { port: 5173 }).unwrap(),
        json!({"port_in_use": {"port": 5173}})
    );
    assert_eq!(
        serde_json::to_value(Warning::Exited { code: 137 }).unwrap(),
        json!({"exited": {"code": 137}})
    );

    // 既有枚举的 snake_case 取值不能变，core 的判定结果直接写进这些字段。
    assert_eq!(serde_json::to_value(Runtime::Node).unwrap(), json!("node"));
    assert_eq!(
        serde_json::to_value(Category::Frontend).unwrap(),
        json!("frontend")
    );
    assert_eq!(
        serde_json::to_value(Launcher::ClaudeCode).unwrap(),
        json!("claude_code")
    );
    // ZCode、VsCode 显式 rename 成 zcode、vscode，不走派生的 z_code、vs_code。
    assert_eq!(
        serde_json::to_value(Launcher::ZCode).unwrap(),
        json!("zcode")
    );
    assert_eq!(
        serde_json::to_value(Launcher::VsCode).unwrap(),
        json!("vscode")
    );
    assert_eq!(serde_json::to_value(Level::Warn).unwrap(), json!("warn"));

    // FromServer 分流：应答和事件都能解回来，且各归各位。
    let response = Response::Err {
        id: 3,
        error: ApiError::new(ErrorCode::Internal),
    };
    assert_eq!(
        decode_line(&encode(&response).unwrap()).unwrap(),
        FromServer::Response(response)
    );
    let event = Event::Snapshot(Box::new(sample_snapshot()));
    assert_eq!(
        decode_line(&encode(&event).unwrap()).unwrap(),
        FromServer::Event(event)
    );
}

#[test]
fn error_codes_are_snake_case() {
    let cases = [
        (ErrorCode::NotFound, "not_found"),
        (ErrorCode::NotManaged, "not_managed"),
        (ErrorCode::Ambiguous, "ambiguous"),
        (ErrorCode::DaemonUnavailable, "daemon_unavailable"),
        (ErrorCode::LogUnavailable, "log_unavailable"),
        (ErrorCode::InvalidArgument, "invalid_argument"),
        (
            ErrorCode::UnsupportedStateVersion,
            "unsupported_state_version",
        ),
        (ErrorCode::SpawnFailed, "spawn_failed"),
        (ErrorCode::Internal, "internal"),
    ];
    for (code, name) in cases {
        assert_eq!(serde_json::to_value(code).unwrap(), json!(name), "{name}");
        // 标准提示里带错误码本身和下一步怎么办。
        let err = ApiError::new(code);
        assert_eq!(err.code, code);
        assert!(
            err.message.contains(name),
            "标准提示应包含错误码 {name}：{}",
            err.message
        );
    }
}

#[test]
fn garbage_and_oversized_lines_are_rejected() {
    // 非 JSON 行。
    assert!(matches!(
        decode_line("这不是 JSON"),
        Err(DecodeError::Json(_))
    ));
    // 空行和只有换行的行。
    assert!(matches!(decode_line(""), Err(DecodeError::Empty)));
    assert!(matches!(decode_line("\n"), Err(DecodeError::Empty)));
    // 超过单行上限。
    let long = "x".repeat(MAX_LINE_BYTES + 1);
    match decode_line(&long) {
        Err(DecodeError::TooLong { bytes, limit }) => {
            assert_eq!(bytes, MAX_LINE_BYTES + 1);
            assert_eq!(limit, MAX_LINE_BYTES);
        }
        other => panic!("超长行应报 TooLong，实际是 {other:?}"),
    }
    // 刚好压在上限内的合法消息可以过。
    let ok = format!(
        "{{\"event\":\"done\",\"id\":\"{}\"}}",
        "k".repeat(MAX_LINE_BYTES - 24)
    );
    assert_eq!(
        decode_line(&ok).unwrap(),
        FromServer::Event(Event::Done {
            id: "k".repeat(MAX_LINE_BYTES - 24)
        })
    );
    // 请求方向的消息不能从 decode_line 过：那是客户端发给守护进程的。
    assert!(decode_line(r#"{"cmd":"list"}"#).is_err());
}
