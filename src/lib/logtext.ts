// 日志行的展示处理：去 ANSI 转义序列、\r 覆盖合并；显示截到 16 KiB。
const ANSI_RE = /\x1b\[[0-9;]*[a-zA-Z]/g;

export function clean_log_line(text: string): { shown: string; full: string; truncated: boolean } {
  const MAX = 16 * 1024;
  let cleaned = text.replace(ANSI_RE, "").replace(/\r(?=\n|$)/g, "");
  // \r 覆盖合并（进度条等）
  const parts = cleaned.split("\r");
  cleaned = parts[parts.length - 1] ?? cleaned;
  if (cleaned.length <= MAX) return { shown: cleaned, full: cleaned, truncated: false };
  return { shown: cleaned.slice(0, MAX) + "…", full: cleaned, truncated: true };
}
