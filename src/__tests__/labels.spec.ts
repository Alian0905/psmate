import { describe, it, expect } from "vitest";
import snapshot from "../__fixtures__/snapshot.json";
import { project_label } from "../lib/labels";
import type { Service } from "../lib/daemon";

const all = (snapshot as { services: Service[] }).services;

describe("project_label", () => {
  it("hides_when_managed_service_has_no_project", () => {
    // PostgreSQL 没有项目 ⇒ 标签为空
    const row = all.find((s) => s.name === "PostgreSQL")!;
    expect(project_label(row, all)).toBe("");
  });
  it("shows_when_project_exists_and_no_prefix", () => {
    // ruoyi-admin（xh-park-platform）名字不含项目名前缀且有同名冲突 ⇒ 显示项目名
    const row = all.find((s) => s.id === "a1b2c3d4")!;
    expect(project_label(row, all)).toBe("xh-park-platform");
  });

  it("shows_when_name_differs", () => {
    const row = all.find((s) => s.id === "a1b2c3d4")!;
    expect(project_label(row, all)).toBe("xh-park-platform");
  });

  it("shows_when_clash", () => {
    // 两个 ruoyi-admin 分属不同项目 ⇒ 都带项目名
    const rows = all.filter((s) => s.name === "ruoyi-admin");
    expect(rows.length).toBe(2);
    for (const row of rows) {
      expect(project_label(row, all)).not.toBe("");
    }
  });
});
