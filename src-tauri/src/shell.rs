//! 壳的外围动作：浏览器打开、Finder 显示、终端 tail。全部走系统命令，
//! 参数不进 shell 字符串拼接（tail 用 osascript 的 AppleScript，路径只
//! 以单引号壳传进去，内部单引号按 shell 规则转义）。

use std::path::Path;

#[derive(Debug, thiserror::Error)]
pub enum ShellError {
    #[error("路径含非 UTF-8 字符，没法拼命令")]
    NotUtf8,
}

/// 单引号壳转义：把路径包进 `'...'`，内部单引号写成 `'\''`。
fn shell_single_quote(path: &Path) -> Result<String, ShellError> {
    let raw = path.to_str().ok_or(ShellError::NotUtf8)?;
    Ok(format!("'{}'", raw.replace('\'', r#"'\''"#)))
}

/// 在 Terminal.app 里 `tail -f` 一个日志文件的 AppleScript（osascript 执行）。
pub fn apple_script_for_tail(log: &Path) -> Result<String, ShellError> {
    let quoted = shell_single_quote(log)?;
    Ok(format!(
        "tell application \"Terminal\"\nactivate\ndo script \"tail -f {quoted}\"\nend tell"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apple_script_escapes_quotes() {
        // 空格、单引号、双引号混在一起：单引号必须转义，双引号在 AppleScript
        // 字符串里本身安全，路径整体仍包在单引号壳里。
        let path = Path::new("/tmp/a b'c\"d/x.log");
        let script = apple_script_for_tail(path).expect("应能生成脚本");
        assert!(
            script.contains(r#"do script "tail -f '/tmp/a b'\''c"d/x.log'"#),
            "转义后的脚本不符合预期：{script}"
        );
        assert!(script.starts_with("tell application \"Terminal\""));
    }

    #[test]
    fn plain_path_stays_intact() {
        let script = apple_script_for_tail(Path::new("/Users/dev/logs/app.log"))
            .expect("普通路径应能生成脚本");
        assert!(script.contains("tail -f '/Users/dev/logs/app.log'"));
    }
}
