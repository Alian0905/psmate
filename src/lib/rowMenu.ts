// 右键菜单 / 下拉菜单 / ⋯ 菜单共用的菜单项类型和渲染辅助（设计稿 menuRow/menuCats/menuGroups 的 TS 版）。
import type { Service } from "../lib/daemon";
import { messages_for, type Lang } from "../i18n";

export interface MenuItem {
  label: string;
  action?: string;
  value?: string;
  id?: string;
  checked?: boolean;
  disabled?: boolean;
  icon?: string;
  kbd?: string;
  sub?: string;
  sep?: boolean;
}

/// 单条连接的右键菜单（设计稿 menuRow 的 TS 版）。
export function build_row_menu(
  sel: Service[],
  groups: { id: string; name: string }[],
  lang: Lang,
): MenuItem[] {
  const msg = messages_for(lang);
  const many = sel.length > 1;
  const s = sel[0];
  if (!s) return [];
  const all_orphans = sel.every((x) => x.warnings.some((w) => "orphan" in w));
  const running_count = sel.filter(
    (x) => x.state === "running" || x.state === "starting",
  ).length;
  const cat_label =
    sel.every((x) => x.category === s.category)
      ? category_label(s.category, lang)
      : lang === "zh-CN" ? "各不相同" : "Mixed";

  const items: MenuItem[] = [];
  items.push({
    label: msg.colName,
    action: "logs",
    id: s.id,
    kbd: "↵",
    disabled: many || s.log_source.kind === "unavailable",
  });
  items.push({
    label: lang === "zh-CN" ? "重命名…" : "Rename…",
    action: "rename",
    id: s.id,
    disabled: many,
  });
  items.push({
    label: many
      ? lang === "zh-CN" ? `移动 ${sel.length} 个到分组` : `Move ${sel.length} to group`
      : lang === "zh-CN" ? "移到分组" : "Move to group",
    icon: "folder",
    action: "move_menu",
    sub: "▸",
  });
  items.push({
    label: many
      ? lang === "zh-CN" ? `把这 ${sel.length} 个设为` : `Set ${sel.length} to`
      : lang === "zh-CN" ? "分类" : "Category",
    icon: "tag",
    action: "cat_menu_row",
    sub: cat_label,
  });
  items.push({ sep: true });
  items.push({
    label: lang === "zh-CN" ? "复制启动命令" : "Copy Start Command",
    icon: "copy",
    action: "copy_cmd",
    id: s.id,
    disabled: many || !s.cmd,
  });
  items.push({
    label: lang === "zh-CN" ? "复制端口" : "Copy Port",
    icon: "copy",
    action: "copy_port",
    id: s.id,
    disabled: many || !s.port,
  });
  items.push({
    label: lang === "zh-CN" ? "在浏览器中打开" : "Open in Browser",
    icon: "external",
    action: "open_url",
    id: s.id,
    disabled: many || s.state !== "running" || !s.port,
  });
  items.push({ sep: true });
  items.push({
    label: lang === "zh-CN" ? "在 Finder 中显示项目目录" : "Reveal Project in Finder",
    icon: "folder",
    action: "reveal",
    disabled: !sel.some((x) => x.project_dir),
  });
  items.push({
    label: lang === "zh-CN" ? "在终端里看日志" : "Tail in Terminal",
    icon: "terminal",
    action: "tail",
    id: s.id,
    disabled: many || s.log_source.kind === "unavailable",
  });
  items.push({ sep: true });
  items.push({
    label: many
      ? lang === "zh-CN" ? `忽略这 ${sel.length} 个` : `Ignore ${sel.length}`
      : lang === "zh-CN" ? "忽略这个服务" : "Ignore This Service",
    icon: "ignore",
    action: "ignore",
  });
  if (running_count > 0) {
    items.push({
      label: many
        ? lang === "zh-CN" ? `停止其中 ${running_count} 个在跑的` : `Stop ${running_count} Running`
        : lang === "zh-CN" ? "停止" : "Stop",
      icon: "stop",
      action: "stop_sel",
      kbd: lang === "zh-CN" ? "空格" : "Space",
    });
  } else {
    items.push({
      label: many
        ? lang === "zh-CN" ? `启动这 ${sel.length} 个` : `Start ${sel.length}`
        : lang === "zh-CN" ? "启动" : "Start",
      icon: "play",
      action: "start_sel",
      kbd: lang === "zh-CN" ? "空格" : "Space",
      disabled: !sel.some((x) => x.restartable),
    });
  }
  return items;
}

function category_label(cat: string, lang: Lang): string {
  const map: Record<string, { zh: string; en: string }> = {
    backend: { zh: "后端", en: "Backend" },
    frontend: { zh: "前端", en: "Frontend" },
    resident: { zh: "常驻", en: "Resident" },
    other: { zh: "其他", en: "Other" },
  };
  const entry = map[cat];
  return entry ? (lang === "zh-CN" ? entry.zh : entry.en) : cat;
}
