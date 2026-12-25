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

// ===== B00 回归新增（任务卡 B00-TESTS，设计09第4.3节最小用例）=====
// 合成Service最小构造辅助：语义上只定project_label用到的id/name/project，
// 其余字段按Service接口给确定性默认值，不引用真实用户项目或路径。
function make_service(id: string, name: string, project: string | null): Service {
  return {
    id,
    name,
    project,
    project_dir: null,
    category: "synthetic",
    category_manual: null,
    group_id: null,
    state: "running",
    runtime: "synthetic",
    runtime_label: "synthetic",
    launcher: "synthetic",
    via: null,
    started_at_ms: 0,
    stopped_at_ms: null,
    pid: null,
    port: null,
    mem_bytes: 0,
    managed: false,
    restartable: false,
    log_source: { kind: "none" },
    warnings: [],
    is_new: false,
    cmd: null,
  };
}

describe("project_label B00回归", () => {
  it("B00-L01: 跨项目同名服务都显示各自项目名", () => {
    // 两个纯合成服务都叫alpha-api，分属alpha和beta项目，互异固定id；
    // 有跨项目同名冲突时所有相关行都亮出各自项目。一次断言整组输出数组，
    // 避免第一行失败后第二行断言未执行。
    const alpha_row = make_service("b00-l01-alpha", "alpha-api", "alpha");
    const beta_row = make_service("b00-l01-beta", "alpha-api", "beta");
    const services = [alpha_row, beta_row];
    expect([
      project_label(alpha_row, services),
      project_label(beta_row, services),
    ]).toEqual(["alpha", "beta"]);
  });

  it("B00-L02: 无跨项目冲突且名字带项目前缀时精确为空串", () => {
    // 只有alpha项目的alpha-api一个服务，无冲突 ⇒ 保留现有前缀省略规则
    const row = make_service("b00-l02-alpha", "alpha-api", "alpha");
    const services = [row];
    expect(project_label(row, services)).toBe("");
  });

  it("B00-L03: 服务没有project时精确为空串", () => {
    const row = make_service("b00-l03-none", "web", null);
    const services = [row];
    expect(project_label(row, services)).toBe("");
  });

  it("B00-L04: 名字无项目前缀且无冲突时精确显示beta", () => {
    // 名字api不是beta前缀、无跨项目同名冲突、名字与项目名不同 ⇒ 精确显示beta
    const row = make_service("b00-l04-beta", "api", "beta");
    const services = [row];
    expect(project_label(row, services)).toBe("beta");
  });
});
