//! Docker 容器来源：`docker ps --format '{{json .}}'`，一行一个 JSON 对象
//! （ADR-0002 决策四）。超时 1.5 秒。

use std::time::Duration;

use crate::collect::Container;

/// docker 的超时：1.5 秒（ADR-0002 决策三的实测修正值）。
pub const DOCKER_TIMEOUT: Duration = Duration::from_millis(1500);

/// `docker ps` 的参数：机器可读 JSONL。
pub(crate) const DOCKER_ARGS: &[&str] = &["ps", "--format", "{{json .}}"];

/// 解析 docker ps 的 JSONL 输出。跳过 `#` 注释行、空行和解析不了的行。
pub fn parse_docker_ps(jsonl: &str) -> Vec<Container> {
    let mut containers = Vec::new();
    for line in jsonl.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        containers.push(Container {
            id: str_field(&value, "ID"),
            name: str_field(&value, "Names"),
            image: str_field(&value, "Image"),
            ports: value
                .get("Ports")
                .and_then(|p| p.as_str())
                .map(host_ports)
                .unwrap_or_default(),
            status: str_field(&value, "Status"),
        });
    }
    containers
}

/// Ports 字段如 `0.0.0.0:8080->80/tcp, [::]:8080->80/tcp`：每条映射取宿主机
/// 端口（-> 左边），排序去重。
fn host_ports(text: &str) -> Vec<u16> {
    let mut ports = Vec::new();
    for segment in text.split(',') {
        let Some((local, _container)) = segment.trim().split_once("->") else {
            continue;
        };
        if let Some(port) = local_port(local.trim()) {
            if !ports.contains(&port) {
                ports.push(port);
            }
        }
    }
    ports.sort_unstable();
    ports
}

/// 宿主侧地址的端口：`0.0.0.0:8080`、`[::]:8080`。
fn local_port(addr: &str) -> Option<u16> {
    if let Some(close) = addr.rfind(']') {
        return addr[close..].strip_prefix("]:")?.parse().ok();
    }
    addr.rsplit_once(':')?.1.parse().ok()
}

/// 顶层字符串字段，缺字段给空串。
pub(crate) fn str_field(value: &serde_json::Value, key: &str) -> String {
    value
        .get(key)
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string()
}
