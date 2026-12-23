//! psmate-core：纯业务逻辑，不碰系统。
//!
//! 职责（对照 AGENTS.md 目录说明）：进程表、识别归类、谁起的、孤儿判定、
//! 告警规则、格式化、状态文件。不做系统调用，不碰进程、端口和文件系统；
//! 项目文件的读取通过接口注入，采集和进程操作都在 psmate-daemon。

pub mod classify;
pub mod format;
pub mod hints;
pub mod key;
pub mod launcher;
pub mod model;
pub mod orphan;
pub mod state;
