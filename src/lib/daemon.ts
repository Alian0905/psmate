// PSMate daemon 事件层：监听 Tauri 事件，维护连接状态和最新快照。
// 壳（src-tauri/src/bridge.rs）负责与守护进程通信，这里只消费事件。

import { ref, computed, type Ref, type ComputedRef } from "vue";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export type ConnState = "connecting" | "online" | "offline";

/** daemon 推送的快照形状与 proto types.rs 的 Service 一一对应（Task 9 wire 测试钉住）。 */
export interface Service {
  id: string;
  name: string;
  project: string | null;
  project_dir: string | null;
  category: string;
  category_manual: string | null;
  group_id: string | null;
  state: string;
  runtime: string;
  runtime_label: string;
  launcher: string;
  via: string | null;
  started_at_ms: number;
  stopped_at_ms: number | null;
  pid: number | null;
  port: number | null;
  mem_bytes: number;
  managed: boolean;
  restartable: boolean;
  log_source: { kind: string; path?: string; reason?: string };
  warnings: Record<string, unknown>[];
  is_new: boolean;
  cmd: string | null;
}

export interface Snapshot {
  proto_version: number;
  seq: number;
  sampled_at_ms: number;
  services: Service[];
  groups: { id: string; name: string }[];
  sources: Record<string, string>;
}

export interface LogLine {
  t_ms: number;
  level: string;
  text: string;
}

export function useDaemon(): {
  conn: Ref<ConnState>;
  snapshot: Ref<Snapshot | null>;
  stale: ComputedRef<boolean>;
  canAct: ComputedRef<boolean>;
  lastSeq: Ref<number>;
} {
  const conn = ref<ConnState>("connecting");
  const snapshot = ref<Snapshot | null>(null);
  const lastSeq = ref(0);
  const stale = computed(() => conn.value !== "online");
  const canAct = computed(() => conn.value === "online" && !stale.value);

  const unlistens: UnlistenFn[] = [];

  listen<Snapshot>("psmate://snapshot", (event) => {
    snapshot.value = event.payload;
    lastSeq.value = event.payload.seq;
    conn.value = "online";
  }).then((un) => unlistens.push(un));

  listen<{ id: string; lines: LogLine[] }>("psmate://log", () => {
    // 日志行由日志抽屉组件消费（Task 6），这里只保证订阅建立。
  }).then((un) => unlistens.push(un));

  listen<string>("psmate://connection", (event) => {
    conn.value = event.payload === "online" ? "online" : "offline";
  }).then((un) => unlistens.push(un));

  return { conn, snapshot, stale, canAct, lastSeq };
}

export interface ApiError {
  code: string;
  message: string;
}
