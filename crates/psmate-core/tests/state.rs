//! 状态文件的测试。文件操作只落在临时目录里，不碰真实数据。

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use common::TempDir;
use psmate_core::state::{
    load, parse, root_schema, save, ManagedSpec, ServiceMeta, State, StateError, STATE_VERSION,
};
use psmate_proto::{Category, Group, MenuBarMode, Settings};

/// 造一份内容齐全的状态，供 round_trip 等测试用。env 只放白名单里的键。
fn sample_state() -> State {
    let mut env = BTreeMap::new();
    env.insert("PATH".to_string(), "/usr/bin:/bin".to_string());
    env.insert("HOME".to_string(), "/Users/demo".to_string());
    let mut services = BTreeMap::new();
    services.insert(
        "a1b2c3d4".to_string(),
        ServiceMeta {
            name: Some("ruoyi-admin".to_string()),
            category: Some(Category::Backend),
            group_id: Some("g-dev".to_string()),
            ignored: false,
            managed: Some(ManagedSpec {
                argv: vec![
                    "java".to_string(),
                    "-jar".to_string(),
                    "app.jar".to_string(),
                ],
                cwd: PathBuf::from("/tmp/psmate-test-demo/app"),
                env,
                last_pid: Some(1234),
                last_start_secs: Some(1_700_000_000),
                last_exit: None,
                last_stopped_at_ms: None,
            }),
        },
    );
    State {
        schema_version: STATE_VERSION,
        settings: Settings {
            login_item: false,
            notify_new: true,
            menubar_mode: MenuBarMode::Count,
            log_retention_days: 14,
        },
        groups: vec![Group {
            id: "g-dev".to_string(),
            name: "开发".to_string(),
        }],
        services,
    }
}

#[test]
fn defaults_are_spec_values() {
    // 定稿第 7 节的默认值：登录启动、新服务通知都开，菜单栏两者都显示，保留 7 天。
    let settings = Settings::default();
    assert!(settings.login_item);
    assert!(settings.notify_new);
    assert_eq!(settings.menubar_mode, MenuBarMode::Both);
    assert_eq!(settings.log_retention_days, 7);
    // 默认状态的版本号就是当前版本。
    assert_eq!(State::default().schema_version, STATE_VERSION);
}

#[test]
fn round_trip() {
    let tmp = TempDir::new("roundtrip");
    let path = tmp.path().join("state.json");
    let state = sample_state();
    save(&path, &state).expect("save 失败");
    let loaded = load(&path).expect("load 失败");
    assert_eq!(loaded, state);
}

#[test]
fn unsupported_version_keeps_file() {
    let tmp = TempDir::new("unsupported");
    let path = tmp.path().join("state.json");
    let text = r#"{"schema_version":2,"settings":{},"groups":[],"services":{}}"#;
    fs::write(&path, text).expect("写临时文件失败");
    let before_bytes = fs::read(&path).expect("读临时文件失败");
    let before_mtime = fs::metadata(&path)
        .and_then(|m| m.modified())
        .expect("读修改时间失败");

    // 版本比程序新 ⇒ 报 UnsupportedVersion(2)，文件一个字节不动（定稿第 10 节）。
    match load(&path) {
        Err(StateError::UnsupportedVersion(2)) => {}
        other => panic!("期望 UnsupportedVersion(2)，实际 {other:?}"),
    }

    let after_bytes = fs::read(&path).expect("读临时文件失败");
    let after_mtime = fs::metadata(&path)
        .and_then(|m| m.modified())
        .expect("读修改时间失败");
    assert_eq!(before_bytes, after_bytes, "文件字节不应变化");
    assert_eq!(before_mtime, after_mtime, "文件修改时间不应变化");
}

#[test]
fn invalid_field_is_reported_with_path() {
    let text = concat!(
        r#"{"schema_version":1,"#,
        r#""settings":{"login_item":true,"notify_new":true,"menubar_mode":"both","log_retention_days":5},"#,
        r#""groups":[],"services":{}}"#
    );
    let err = parse(text).expect_err("非法值应当报错");
    match err {
        StateError::Invalid(msg) => {
            assert!(
                msg.contains("log_retention_days"),
                "错误消息应带字段路径：{msg}"
            );
        }
        other => panic!("期望 Invalid，实际 {other:?}"),
    }
}

#[test]
fn unknown_fields_are_ignored() {
    // 顶层、settings、group、service 里都塞一个不认识的字段，解析应全部忽略。
    let text = concat!(
        r#"{"schema_version":1,"unknown_top":true,"#,
        r#""settings":{"login_item":true,"notify_new":true,"menubar_mode":"mem","log_retention_days":30,"unknown_setting":1},"#,
        r#""groups":[{"id":"g1","name":"一组","unknown_group":1}],"#,
        r#""services":{"k1":{"name":"web","category":"frontend","group_id":"g1","ignored":true,"unknown_meta":1}}}"#
    );
    let state = parse(text).expect("解析失败");
    assert_eq!(state.schema_version, 1);
    assert_eq!(state.settings.menubar_mode, MenuBarMode::Mem);
    assert_eq!(state.settings.log_retention_days, 30);
    assert_eq!(state.groups.len(), 1);
    assert_eq!(state.groups[0].name, "一组");
    let meta = &state.services["k1"];
    assert_eq!(meta.name.as_deref(), Some("web"));
    assert_eq!(meta.category, Some(Category::Frontend));
    assert!(meta.ignored);
    assert!(meta.managed.is_none());
}

#[test]
fn save_is_atomic_and_private() {
    let tmp = TempDir::new("atomic");
    let path = tmp.path().join("state.json");
    save(&path, &sample_state()).expect("save 失败");

    // 目录里没有临时文件残留。
    let leftovers: Vec<String> = fs::read_dir(tmp.path())
        .expect("读临时目录失败")
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains(".tmp"))
        .collect();
    assert!(
        leftovers.is_empty(),
        "目录里不应有临时文件残留：{leftovers:?}"
    );

    // 权限是 0600。st_mode 里含文件类型位，掩掉后只比较权限位。
    let mode = fs::metadata(&path)
        .expect("读元数据失败")
        .permissions()
        .mode()
        & 0o7777;
    assert_eq!(mode, 0o600, "state.json 权限应为 0600，实际 {:o}", mode);

    // 写出来的内容自己能读回来。
    load(&path).expect("save 出来的文件 load 失败");
}

/// load 对不存在的文件返回默认状态。这个语义任务书的测试清单没列，
/// 但 Task 14 的 StateStore 依赖它（首次启动无文件 ⇒ 可用的默认状态）。
#[test]
fn load_missing_file_returns_default_state() {
    let tmp = TempDir::new("missing");
    let path = tmp.path().join("no-such-state.json");
    let state = load(&path).expect("文件不存在应返回默认状态而不是报错");
    assert_eq!(state, State::default());
}

#[test]
fn schema_file_is_up_to_date() {
    let schema_text =
        serde_json::to_string_pretty(&root_schema()).expect("schema 序列化失败") + "\n";
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../schemas/state.schema.json");
    let existing = fs::read_to_string(&path);
    match existing {
        Ok(text) => {
            assert_eq!(
                text, schema_text,
                "schemas/state.schema.json 与 root_schema() 不一致：结构变了就重新生成并提交该文件"
            );
        }
        // 文件不存在时首次生成并失败一次：人检查过再提交，第二次运行通过。
        Err(_) => {
            fs::create_dir_all(path.parent().expect("schema 路径应有父目录"))
                .expect("创建 schemas 目录失败");
            fs::write(&path, &schema_text).expect("写出 schema 文件失败");
            panic!(
                "schemas/state.schema.json 不存在，已首次生成，检查内容后提交，再跑一次测试确认"
            );
        }
    }
}
