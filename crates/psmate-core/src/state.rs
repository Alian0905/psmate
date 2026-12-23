//! 状态文件（state.json）的读写与校验。
//!
//! 这是「core 不做系统调用」约定的唯一例外：AGENTS.md 把状态文件划给 core，
//! 这里只做 load / save（含同目录临时文件加 rename 的原子替换）两种文件操作，
//! 除此外没有任何外界访问。
//!
//! 隐私（全局约束）：子进程的完整环境变量只在守护进程内存里使用，落盘
//! （ManagedSpec.env）只允许白名单里的少数几个键，防止密钥、token 之类
//! 的值被写进磁盘；parse 时其余键静默丢弃，不报错。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use psmate_proto::{Category, Group, Settings};

/// 状态文件支持的最高 schema_version。文件里的版本号更高说明它来自更新的
/// 程序，按定稿第 10 节不能静默按新语义跑，load 返回 UnsupportedVersion。
pub const STATE_VERSION: u32 = 1;

/// 落盘环境变量白名单（全局约束）：完整环境变量只在守护进程内存里用，
/// 状态文件只存这几个，避免把密钥、token 之类的值写进磁盘。
/// pub 是给 daemon 的写入口用的：落 ManagedSpec 前再滤一道（双保险，
/// 台账裁定 save 不过滤 env，写入口必须自己滤对）。
pub const ENV_WHITELIST: [&str; 11] = [
    "PATH",
    "HOME",
    "SHELL",
    "LANG",
    "JAVA_HOME",
    "NODE_OPTIONS",
    "VIRTUAL_ENV",
    "CONDA_PREFIX",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
];

/// 状态文件相关错误。
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum StateError {
    /// 文件版本比程序新（定稿第 10 节：版本不认得就进只读模式，不静默执行）。
    #[error("state.json 版本过新：schema_version {0} 高于程序支持的版本")]
    UnsupportedVersion(u32),
    /// 文件内容非法，消息里带字段路径。
    #[error("state.json 内容非法：{0}")]
    Invalid(String),
    /// 文件读写失败。
    #[error("state.json 读写失败：{0}")]
    Io(String),
}

/// 状态文件顶层结构：设置、分组、每个服务键的元数据。
/// 缺字段一律用各自类型的默认值，容忍手改文件少写字段。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct State {
    /// schema 版本号，见 STATE_VERSION。
    pub schema_version: u32,
    /// 应用设置。
    pub settings: Settings,
    /// 服务分组。
    pub groups: Vec<Group>,
    /// 每个服务键（key::service_key）对应的用户数据。
    pub services: BTreeMap<String, ServiceMeta>,
}

impl Default for State {
    /// 默认状态：版本号取当前 STATE_VERSION，其余用定稿默认值。
    /// load 对不存在的文件返回它，保证首次启动拿到的是可用状态。
    fn default() -> Self {
        State {
            schema_version: STATE_VERSION,
            settings: Settings::default(),
            groups: Vec::new(),
            services: BTreeMap::new(),
        }
    }
}

/// 每个服务键的用户数据：改名、分类、分组、忽略，以及托管服务的启动信息。
/// Default 是 Task 14 的 SetMeta/Ignore 用 `entry().or_default()` 建条目
/// 需要的（全新键先落一份全 None 的元数据）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ServiceMeta {
    /// 用户改的显示名，None 表示用原名。
    pub name: Option<String>,
    /// 用户手动指定的分类，None 表示按识别规则自动归类。
    pub category: Option<Category>,
    /// 所属分组 id，None 表示未分组。
    pub group_id: Option<String>,
    /// 是否忽略（不显示在列表里）。
    pub ignored: bool,
    /// 托管服务的启动信息，非托管为 None。
    pub managed: Option<ManagedSpec>,
}

/// 托管服务的启动信息。env 只允许白名单键（理由见模块注释），parse 时
/// 其余键静默丢弃。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ManagedSpec {
    /// 启动命令及参数。
    pub argv: Vec<String>,
    /// 工作目录。
    pub cwd: PathBuf,
    /// 只保留白名单键的环境变量。
    pub env: BTreeMap<String, String>,
    /// 最近一次启动的 pid。
    pub last_pid: Option<i32>,
    /// 最近一次启动的时间（进程 start_secs，和进程表对齐用）。
    pub last_start_secs: Option<u64>,
    /// 最近一次的退出码。
    pub last_exit: Option<i32>,
    /// 最近一次停止的时间（毫秒时间戳）。
    pub last_stopped_at_ms: Option<i64>,
}

/// 把 JSON 文本解析成 State。
/// 未知字段一律忽略；schema_version 高于 STATE_VERSION 报 UnsupportedVersion；
/// 语义非法（如 log_retention_days 不在 3/7/14/30）报 Invalid 并带字段路径；
/// ManagedSpec.env 里不在白名单的键静默丢弃。
pub fn parse(text: &str) -> Result<State, StateError> {
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|e| StateError::Invalid(e.to_string()))?;
    // 先看版本号：比程序新就直接报错，不往下解析（文件一个字节不动）。
    let version = value
        .get("schema_version")
        .and_then(|v| v.as_u64())
        .ok_or_else(|| StateError::Invalid("schema_version 缺失或不是非负整数".to_string()))?;
    if version > STATE_VERSION as u64 {
        return Err(StateError::UnsupportedVersion(
            u32::try_from(version).unwrap_or(u32::MAX),
        ));
    }
    let mut state: State =
        serde_json::from_value(value).map_err(|e| StateError::Invalid(e.to_string()))?;
    validate_settings(&state.settings)?;
    for meta in state.services.values_mut() {
        if let Some(managed) = &mut meta.managed {
            managed
                .env
                .retain(|key, _| ENV_WHITELIST.contains(&key.as_str()));
        }
    }
    Ok(state)
}

/// settings 的语义校验：日志保留天数只允许 3、7、14、30（定稿第 7 节）。
fn validate_settings(settings: &Settings) -> Result<(), StateError> {
    const ALLOWED: [u32; 4] = [3, 7, 14, 30];
    if !ALLOWED.contains(&settings.log_retention_days) {
        return Err(StateError::Invalid(format!(
            "settings.log_retention_days 的值 {} 不在允许集合 3、7、14、30 里",
            settings.log_retention_days
        )));
    }
    Ok(())
}

/// 从 path 读状态文件并解析。文件不存在时返回默认 State——首次启动还没有
/// 状态文件是常态，Task 14 的 StateStore 依赖这个语义；其余读错误报 Io。
pub fn load(path: &Path) -> Result<State, StateError> {
    match std::fs::read_to_string(path) {
        Ok(text) => parse(&text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(State::default()),
        Err(e) => Err(StateError::Io(e.to_string())),
    }
}

/// 把 state 原子写进 path：先写同目录的临时文件（带随机后缀），写完 rename
/// 替换目标，权限 0600；中途失败就删掉临时文件，目标文件保持原样。
pub fn save(path: &Path, state: &State) -> Result<(), StateError> {
    let text = serde_json::to_string_pretty(state)
        .map_err(|e| StateError::Io(format!("序列化失败：{e}")))?;
    let dir = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| StateError::Invalid(format!("路径不含有效文件名：{}", path.display())))?;
    // 随机后缀用时间纳秒加进程号：同目录并发保存也不会撞名。
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let tmp_path = dir.join(format!("{file_name}.tmp-{}-{nanos}", std::process::id()));

    let result = write_and_rename(&tmp_path, path, text.as_bytes());
    if result.is_err() {
        // 失败时清理临时文件；删除本身再失败就不报了，目标是保住原文件。
        let _ = std::fs::remove_file(&tmp_path);
    }
    result
}

/// 写临时文件（权限 0600）并 rename 到目标路径，完成原子替换。
fn write_and_rename(tmp_path: &Path, target: &Path, bytes: &[u8]) -> Result<(), StateError> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(tmp_path)
        .map_err(|e| StateError::Io(format!("创建临时文件失败：{e}")))?;
    file.write_all(bytes)
        .map_err(|e| StateError::Io(format!("写临时文件失败：{e}")))?;
    // 创建时的 mode 会被 umask 影响，这里显式钉死 0600。
    file.set_permissions(std::fs::Permissions::from_mode(0o600))
        .map_err(|e| StateError::Io(format!("设置权限失败：{e}")))?;
    // rename 前把数据刷到磁盘，掉电也不会留下半个文件。
    file.sync_all()
        .map_err(|e| StateError::Io(format!("刷盘失败：{e}")))?;
    std::fs::rename(tmp_path, target).map_err(|e| StateError::Io(format!("原子替换失败：{e}")))?;
    Ok(())
}

/// 生成 state.json 的 JSON Schema。schemas/state.schema.json 由测试
/// schema_file_is_up_to_date 生成并比对，改结构后跑一次测试更新该文件。
pub fn root_schema() -> schemars::schema::RootSchema {
    schemars::schema_for!(State)
}
