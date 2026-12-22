//! psmate-proto：守护进程协议与传输层。
//!
//! 职责（对照 AGENTS.md 目录说明）：协议数据类型、错误码、JSON 行编解码、
//! Unix socket 客户端、拉起守护进程、PSMATE_HOME 目录约定。
//! 只做协议和传输，不依赖其他自有 crate。

/// 协议版本号。客户端和守护进程用它核对是否兼容。
pub const PROTO_VERSION: u32 = 1;

#[cfg(test)]
mod tests {
    #[test]
    fn proto_version_is_one() {
        assert_eq!(super::PROTO_VERSION, 1);
    }
}
