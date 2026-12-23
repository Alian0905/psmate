// 操作接线：把前端的停/启/重启/回收按钮转成 Tauri invoke 调用，
// 管理按钮的 pending 状态和 toast 反馈。连接断开时所有操作禁用。
import { ref, computed, type Ref, type ComputedRef } from "vue";
import { invoke } from "@tauri-apps/api/core";
import type { ApiError } from "../lib/daemon";

export function useActions(canAct: ComputedRef<boolean>) {
  const pending: Ref<Set<string>> = ref(new Set());
  const toast: Ref<string | null> = ref(null);
  let toast_timer: ReturnType<typeof setTimeout> | null = null;

  function show_toast(msg: string): void {
    toast.value = msg;
    if (toast_timer) clearTimeout(toast_timer);
    toast_timer = setTimeout(() => (toast.value = null), 2400);
  }

  function describe_error(err: unknown): string {
    const e = err as ApiError;
    if (e?.code && e?.message) return e.message;
    return String(err);
  }

  async function invoke_typed<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
    return invoke<T>(cmd, args);
  }

  async function stop(ids: string[]): Promise<void> {
    if (!canAct.value) return;
    for (const id of ids) {
      pending.value.add(id);
      try {
        await invoke_typed("stop", { id });
        show_toast(`已停止 ${id}`);
      } catch (err) {
        show_toast(describe_error(err));
      } finally {
        pending.value.delete(id);
      }
    }
  }

  async function start(ids: string[]): Promise<void> {
    if (!canAct.value) return;
    for (const id of ids) {
      pending.value.add(id);
      try {
        await invoke_typed("start", { id });
        show_toast(`正在启动 ${id}`);
      } catch (err) {
        show_toast(describe_error(err));
      } finally {
        pending.value.delete(id);
      }
    }
  }

  async function restart(id: string): Promise<void> {
    if (!canAct.value) return;
    pending.value.add(id);
    try {
      await invoke_typed("restart", { id });
      show_toast(`正在重启 ${id}`);
    } catch (err) {
      show_toast(describe_error(err));
    } finally {
      pending.value.delete(id);
    }
  }

  async function cleanup_orphans(): Promise<void> {
    if (!canAct.value) return;
    try {
      const report = await invoke_typed<{ stopped: number; freed_bytes: number }>("cleanup_orphans");
      const mb = Math.round(report.freed_bytes / 1048576);
      show_toast(`已回收 ${report.stopped} 个，释放 ${mb} MB`);
    } catch (err) {
      show_toast(describe_error(err));
    }
  }

  async function set_meta(id: string, name?: string, category?: string, group_id?: string): Promise<void> {
    if (!canAct.value) return;
    try {
      await invoke_typed("set_meta", { id, name, category, groupId: group_id });
    } catch (err) {
      show_toast(describe_error(err));
    }
  }

  async function ignore(id: string, ignored: boolean): Promise<void> {
    if (!canAct.value) return;
    try {
      await invoke_typed("ignore", { id, ignored });
    } catch (err) {
      show_toast(describe_error(err));
    }
  }

  return {
    pending, toast,
    stop, start, restart, cleanup_orphans, set_meta, ignore,
  };
}
