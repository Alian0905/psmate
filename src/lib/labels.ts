// 项目名显示规则（定稿 F-06）：服务名后面跟 git 仓库目录名；名字开头
// 就是项目名的不重复；别的项目有同名服务时都亮出来。
import type { Service } from "./daemon";

export function project_label(s: Service, all: Service[]): string {
  if (!s.project) return "";
  // 别的项目有同名服务时都带项目名；跨项目同名冲突优先于前缀省略（I0017）。
  const clash = all.some((o) => o.name === s.name && o.project !== s.project);
  if (clash) return s.project;
  // 名字以项目名开头的不重复显示。
  if (s.name.toLowerCase().startsWith(s.project.toLowerCase())) return "";
  return clash || s.name !== s.project ? s.project : "";
}
