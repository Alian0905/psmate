// 本文件由 src-tauri 的测试自动生成（cargo test -p psmate-app），
// 手改会被覆盖。命令清单以 lib.rs 的 generate_handler! 为准。
import { invoke } from "@tauri-apps/api/core";

export function list(...args: Parameters<typeof invoke<typeof list>>): ReturnType<typeof invoke<typeof list>> {
  return invoke("list", ...args);
}

export function stop(...args: Parameters<typeof invoke<typeof stop>>): ReturnType<typeof invoke<typeof stop>> {
  return invoke("stop", ...args);
}

export function start(...args: Parameters<typeof invoke<typeof start>>): ReturnType<typeof invoke<typeof start>> {
  return invoke("start", ...args);
}

export function restart(...args: Parameters<typeof invoke<typeof restart>>): ReturnType<typeof invoke<typeof restart>> {
  return invoke("restart", ...args);
}

export function logs(...args: Parameters<typeof invoke<typeof logs>>): ReturnType<typeof invoke<typeof logs>> {
  return invoke("logs", ...args);
}

export function cleanupOrphans(...args: Parameters<typeof invoke<typeof cleanup_orphans>>): ReturnType<typeof invoke<typeof cleanup_orphans>> {
  return invoke("cleanup_orphans", ...args);
}

export function setMeta(...args: Parameters<typeof invoke<typeof set_meta>>): ReturnType<typeof invoke<typeof set_meta>> {
  return invoke("set_meta", ...args);
}

export function ignore(...args: Parameters<typeof invoke<typeof ignore>>): ReturnType<typeof invoke<typeof ignore>> {
  return invoke("ignore", ...args);
}

export function groupCreate(...args: Parameters<typeof invoke<typeof group_create>>): ReturnType<typeof invoke<typeof group_create>> {
  return invoke("group_create", ...args);
}

export function groupRename(...args: Parameters<typeof invoke<typeof group_rename>>): ReturnType<typeof invoke<typeof group_rename>> {
  return invoke("group_rename", ...args);
}

export function groupDelete(...args: Parameters<typeof invoke<typeof group_delete>>): ReturnType<typeof invoke<typeof group_delete>> {
  return invoke("group_delete", ...args);
}

export function settingsGet(...args: Parameters<typeof invoke<typeof settings_get>>): ReturnType<typeof invoke<typeof settings_get>> {
  return invoke("settings_get", ...args);
}

export function settingsSet(...args: Parameters<typeof invoke<typeof settings_set>>): ReturnType<typeof invoke<typeof settings_set>> {
  return invoke("settings_set", ...args);
}

export function openUrl(...args: Parameters<typeof invoke<typeof open_url>>): ReturnType<typeof invoke<typeof open_url>> {
  return invoke("open_url", ...args);
}

export function revealProject(...args: Parameters<typeof invoke<typeof reveal_project>>): ReturnType<typeof invoke<typeof reveal_project>> {
  return invoke("reveal_project", ...args);
}

export function tailInTerminal(...args: Parameters<typeof invoke<typeof tail_in_terminal>>): ReturnType<typeof invoke<typeof tail_in_terminal>> {
  return invoke("tail_in_terminal", ...args);
}

export function hidePopover(...args: Parameters<typeof invoke<typeof hide_popover>>): ReturnType<typeof invoke<typeof hide_popover>> {
  return invoke("hide_popover", ...args);
}

