// PSMate i18n：跟随系统语言，键在 zh-CN 和 en 两套里必须完全一致（测试钉住）。

export type Lang = "zh-CN" | "en";

const messages = {
  "zh-CN": {
    appName: "PSMate",
    filterRecent: "最近",
    filterRunning: "运行中",
    filterStopped: "已停止",
    filterCategory: "分类",
    filterGroup: "分组",
    searchPlaceholder: "搜索名称、端口、项目",
    stateStarting: "启动中",
    stateRunning: "运行中",
    stateStopped: "已停止",
    stateFailed: "异常退出",
    colName: "名字",
    colProject: "项目",
    colPort: "端口",
    colState: "状态",
    colLauncher: "启动者",
    colMem: "内存",
    daemonOnline: "已连接",
    daemonOffline: "连接断开",
    daemonOfflineHint: "守护进程没在跑，操作不可用。",
    emptyList: "还没有发现任何服务",
    emptyFiltered: "没有匹配的服务",
  },
  en: {
    appName: "PSMate",
    filterRecent: "Recent",
    filterRunning: "Running",
    filterStopped: "Stopped",
    filterCategory: "Category",
    filterGroup: "Group",
    searchPlaceholder: "Search name, port, project",
    stateStarting: "Starting",
    stateRunning: "Running",
    stateStopped: "Stopped",
    stateFailed: "Failed",
    colName: "Name",
    colProject: "Project",
    colPort: "Port",
    colState: "State",
    colLauncher: "Launcher",
    colMem: "Memory",
    daemonOnline: "Connected",
    daemonOffline: "Disconnected",
    daemonOfflineHint: "Daemon is not running; actions are disabled.",
    emptyList: "No services discovered yet",
    emptyFiltered: "No matching services",
  },
} as const;

export type MessageKey = keyof (typeof messages)["zh-CN"];

const locales: Record<Lang, Record<MessageKey, string>> = messages;

export function messages_for(lang: Lang): Record<MessageKey, string> {
  return locales[lang];
}

export function detect_lang(locale: string | undefined): Lang {
  return locale && locale.toLowerCase().startsWith("zh") ? "zh-CN" : "en";
}
