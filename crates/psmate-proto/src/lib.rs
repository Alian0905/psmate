//! psmate-proto：守护进程 JSON 行协议 v1 的类型、编解码、Unix socket 客户端与传输辅助。

pub mod client;
pub mod daemon_launch;
pub mod paths;
pub mod types;
pub mod wire;

pub use types::*;

/// 协议版本号。客户端和守护进程用它核对是否兼容。
pub const PROTO_VERSION: u32 = 1;

#[cfg(test)]
mod tests {
    #[test]
    fn proto_version_is_one() {
        assert_eq!(super::PROTO_VERSION, 1);
    }
}
