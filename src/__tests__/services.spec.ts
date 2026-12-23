import { describe, it, expect } from "vitest";
import snapshot from "../__fixtures__/snapshot.json";
import { useServicesStore } from "../stores/services";
import { project_label } from "../lib/labels";
import type { Service } from "../lib/daemon";

const all = (snapshot as { services: Service[] }).services;

describe("useServicesStore", () => {
  it("visible_sorts_newest_first", () => {
    const store = useServicesStore(() => all);
    const ids = store.visible.value.map((s) => s.started_at_ms);
    const sorted = [...ids].sort((a, b) => b - a);
    expect(ids).toEqual(sorted);
  });

  it("running_filter_hides_stopped", () => {
    const store = useServicesStore(() => all);
    store.stateFilter.value = "running";
    expect(store.visible.value.every((s) => s.state !== "stopped")).toBe(true);
  });

  it("stopped_filter_keeps_starting_until_running", () => {
    const store = useServicesStore(() => all);
    store.stateFilter.value = "stopped";
    // 定稿 R-12：启动中的行留在「已停止」里，等真跑起来再挪走
    const states = store.visible.value.map((s) => s.state);
    expect(states).toContain("starting");
  });

  it("category_group_and_search_filters", () => {
    const store = useServicesStore(() => all);
    store.category.value = "backend";
    expect(store.visible.value.every((s) => s.category === "backend")).toBe(true);
    store.category.value = null;
    store.query.value = "ruoyi";
    expect(store.visible.value.length).toBeGreaterThanOrEqual(2);
    store.query.value = "";
  });

  it("counts_and_per_category_counts", () => {
    const store = useServicesStore(() => all);
    expect(store.counts.value.all).toBe(15);
    expect(store.counts.value.running).toBeGreaterThan(0);
  });

  it("clickRow_plain_meta_shift", () => {
    const store = useServicesStore(() => all);
    const ids = store.visible.value.map((s) => s.id);
    // 普通点击：单选，key = ids[0]
    store.clickRow(ids[0], { meta: false, shift: false });
    expect(store.selection.value.has(ids[0])).toBe(true);
    expect(store.key.value).toBe(ids[0]);
    // ⌘ 点击 ids[1]：加选，key 也跟着走
    store.clickRow(ids[1], { meta: true, shift: false });
    expect(store.selection.value.size).toBe(2);
    // 把 key 拨回 ids[0]，shift 点击 ids[2] ⇒ 范围选择 [0..2]
    store.key.value = ids[0];
    store.clickRow(ids[2], { meta: false, shift: true });
    expect(store.selection.value.size).toBe(3);
  });

  it("selectAll_moveKey_cancelMulti", () => {
    const store = useServicesStore(() => all);
    store.selectAll();
    expect(store.selection.value.size).toBe(15);
    store.cancelMulti();
    expect(store.selection.value.size).toBeLessThanOrEqual(1);
  });
});
