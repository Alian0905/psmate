// 日志抽屉仓库：行列表、级别/文字过滤、跟随/暂停。
import { ref, computed, type Ref, type ComputedRef } from "vue";
import type { LogLine } from "../lib/daemon";

export const useLogsStore = (source: () => LogLine[]) => {
  const lines: Ref<LogLine[]> = ref([]);
  const level: Ref<"all" | "Error" | "Warn" | "Info"> = ref("all");
  const query: Ref<string> = ref("");
  const follow: Ref<boolean> = ref(true);
  const unseen: Ref<number> = ref(0);

  const filtered = computed(() => {
    let result = lines.value;
    if (level.value !== "all") result = result.filter((l) => l.level === level.value);
    const q = query.value.trim().toLowerCase();
    if (q) result = result.filter((l) => l.text.toLowerCase().includes(q));
    return result;
  });

  function set_lines(new_lines: LogLine[]): void {
    lines.value = new_lines;
  }

  function open(): void { follow.value = true; unseen.value = 0; }
  function close(): void { lines.value = []; }
  function pause(): void { follow.value = false; }
  function resume(): void { follow.value = true; unseen.value = 0; }

  return { lines, level, query, follow, unseen, filtered, set_lines, open, close, pause, resume };
};
