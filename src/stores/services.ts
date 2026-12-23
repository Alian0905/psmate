// 服务列表仓库：筛选、排序、多选（定稿 R-12：按启动时间从新到旧平铺）。
import { ref, computed, type Ref, type ComputedRef } from "vue";
import type { Service } from "../lib/daemon";

export type StateFilter = "recent" | "running" | "stopped";

export const useServicesStore = (
  source: () => Service[],
) => {
  const stateFilter: Ref<StateFilter> = ref("recent");
  const category: Ref<string | null> = ref(null);
  const group: Ref<string | null> = ref(null);
  const query: Ref<string> = ref("");
  const selection: Ref<Set<string>> = ref(new Set());
  const key: Ref<string | null> = ref(null);

  const isLive = (s: Service) => s.state === "running" || s.state === "starting";

  const visible = computed(() => {
    const q = query.value.trim().toLowerCase();
    return source()
      .filter((s) => {
        if (stateFilter.value === "running" && s.state === "stopped") return false;
        if (stateFilter.value === "running" && !isLive(s)) return false;
        if (stateFilter.value === "stopped" && s.state === "running") return false;
        if (category.value && s.category !== category.value) return false;
        if (group.value !== null && s.group_id !== group.value) return false;
        if (!q) return true;
        return [s.name, s.project, s.port?.toString(), s.runtime_label, s.cmd]
          .join(" ")
          .toLowerCase()
          .includes(q);
      })
      .sort((a, b) => b.started_at_ms - a.started_at_ms);
  });

  const counts = computed(() => {
    const all = source();
    const running = all.filter(isLive).length;
    return { all: all.length, running, stopped: all.length - running };
  });

  function clickRow(id: string, mods: { meta: boolean; shift: boolean }): void {
    if (mods.meta) {
      if (selection.value.has(id)) selection.value.delete(id);
      else selection.value.add(id);
      key.value = id;
    } else if (mods.shift && key.value) {
      const ids = visible.value.map((s) => s.id);
      const a = ids.indexOf(key.value);
      const b = ids.indexOf(id);
      if (a >= 0 && b >= 0) {
        selection.value = new Set(ids.slice(Math.min(a, b), Math.max(a, b) + 1));
        key.value = id;
      }
    } else {
      selection.value = new Set([id]);
      key.value = id;
    }
  }

  function selectOnly(id: string): void {
    selection.value = new Set([id]);
    key.value = id;
  }

  function selectAll(): void {
    selection.value = new Set(visible.value.map((s) => s.id));
  }

  function cancelMulti(): void {
    if (selection.value.size > 1) selection.value = new Set(key.value ? [key.value] : []);
    else selection.value.clear();
  }

  return {
    stateFilter, category, group, query,
    visible, counts,
    selection, key,
    clickRow, selectOnly, selectAll, cancelMulti,
  };
};
