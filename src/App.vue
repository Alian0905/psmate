<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { useDaemon } from "./lib/daemon";
import { useServicesStore } from "./stores/services";
import { useAppearance } from "./composables/useAppearance";
import { detect_lang, messages_for, type Lang } from "./i18n";
import Toolbar from "./components/Toolbar.vue";
import ServiceList from "./components/ServiceList.vue";
import LogDrawer from "./components/LogDrawer.vue";
import PopoverLayout from "./components/PopoverLayout.vue";
import AiSheet from "./components/AiSheet.vue";
import SettingsSheet from "./components/SettingsSheet.vue";
import PopupMenu from "./components/PopupMenu.vue";
import type { MenuItem } from "./lib/rowMenu";
import { build_row_menu } from "./lib/rowMenu";

const lang: Lang = detect_lang(navigator.language);
const msg = computed(() => messages_for(lang));
useAppearance();

const { conn, snapshot, canAct } = useDaemon();
const all_services = computed(() => snapshot.value?.services ?? []);
const groups = computed(() => snapshot.value?.groups ?? []);

const store = useServicesStore(() => all_services.value);
const drawer_open = ref(false);
const ai_sheet = ref(false);
const settings_sheet = ref(false);
const menu_visible = ref(false);
const menu_items = ref<MenuItem[]>([]);
const menu_x = ref(0);
const menu_y = ref(0);

const category_label = computed(() => {
  if (!store.category.value) return msg.value.filterCategory;
  const map: Record<string, string> = {
    backend: lang === "zh-CN" ? "后端" : "Backend",
    frontend: lang === "zh-CN" ? "前端" : "Frontend",
    resident: lang === "zh-CN" ? "常驻" : "Resident",
    other: lang === "zh-CN" ? "其他" : "Other",
  };
  return map[store.category.value] ?? store.category.value;
});

const group_label = computed(() => {
  if (store.group.value === null) return msg.value.filterGroup;
  const g = groups.value.find((g) => g.id === store.group.value);
  return g?.name ?? store.group.value;
});

function on_row_select(id: string, event: MouseEvent): void {
  store.clickRow(id, { meta: event.metaKey, shift: event.shiftKey });
}

function on_context_menu(event: MouseEvent): void {
  event.preventDefault();
  if (store.selection.value.size === 0) return;
  const sel = all_services.value.filter((s) => store.selection.value.has(s.id));
  menu_items.value = build_row_menu(sel, groups.value, lang);
  menu_x.value = event.clientX;
  menu_y.value = event.clientY;
  menu_visible.value = true;
}

function on_menu_select(item: MenuItem): void {
  menu_visible.value = false;
  if (!item.action) return;
  const id = item.id ?? store.key.value ?? "";
  switch (item.action) {
    case "logs":
      drawer_open.value = true;
      break;
    case "rename":
      break;
    case "copy_cmd":
      if (navigator.clipboard) navigator.clipboard.writeText(all_services.value.find((s) => s.id === id)?.cmd ?? "");
      break;
    case "copy_port":
      { const port = all_services.value.find((s) => s.id === id)?.port;
        if (port) navigator.clipboard?.writeText(String(port));
        break; }
    case "open_url":
      { const svc = all_services.value.find((s) => s.id === id);
        if (svc?.port) invoke("open_url", { url: `http://localhost:${svc.port}` });
        break; }
    case "reveal":
      { const dir = all_services.value.find((s) => s.id === id)?.project_dir;
        if (dir) invoke("reveal_project", { path: dir });
        break; }
    case "tail":
      { const svc = all_services.value.find((s) => s.id === id);
        if (svc?.log_source && "path" in svc.log_source) invoke("tail_in_terminal", { path: svc.log_source.path });
        break; }
    case "ignore":
      actions.ignore(id, true);
      break;
    case "stop_sel":
      actions.stop([...store.selection.value]);
      break;
    case "start_sel":
      actions.start([...store.selection.value]);
      break;
  }
}

const actions = {
  stop: (ids: string[]) => { for (const id of ids) invoke("stop", { id }); },
  start: (ids: string[]) => { for (const id of ids) invoke("start", { id }); },
  ignore: (id: string, ignored: boolean) => invoke("ignore", { id, ignored }),
};

onMounted(() => {
  useAppearance();
});
</script>

<template>
  <div class="app-shell" @contextmenu="on_context_menu">
    <Toolbar
      :lang="lang"
      :filter="store.stateFilter.value"
      :counts="store.counts.value"
      :category-label="category_label"
      :category-active="store.category.value !== null"
      :group-label="group_label"
      :group-active="store.group.value !== null"
      @filter="store.stateFilter.value = $event"
      @cat-menu="() => {}"
      @group-menu="() => {}"
      @search="store.query.value = $event"
    />
    <ServiceList
      :services="store.visible.value"
      :all="all_services"
      :key-id="store.key.value"
      :selection="store.selection.value"
      :lang="lang"
      :empty-filtered="all_services.length > 0"
      @select="on_row_select"
      @logs="() => { drawer_open = true }"
      @stop="actions.stop([$event])"
      @start="actions.start([$event])"
      @restart="actions.restart($event)"
      @rename="() => {}"
      @copy-port="() => {}"
    />
    <LogDrawer
      v-if="drawer_open"
      :lines="[]"
      level="all"
      query=""
      :follow="true"
      :lang="lang"
      source-kind="managed"
      source-label="日志"
      @close="drawer_open = false"
    />
    <PopupMenu :items="menu_items" :visible="menu_visible" @select="on_menu_select" />
    <AiSheet :visible="ai_sheet" @close="ai_sheet = false" />
    <SettingsSheet :visible="settings_sheet" :notify-new="true" :login-item="false" @close="settings_sheet = false" />
    <footer class="statusbar">
      <span>{{ conn === "online" ? msg.daemonOnline : msg.daemonOffline }}</span>
    </footer>
  </div>
</template>

<style>
.app-shell {
  display: flex; flex-direction: column; height: 100vh;
  background: var(--bg); color: var(--text);
}
.toolbar { display: flex; align-items: center; gap: 6px; padding: 6px 12px; background: var(--bg-2); border-bottom: 1px solid var(--hair); }
.seg { display: flex; gap: 0; border-radius: 6px; overflow: hidden; }
.seg-btn { padding: 3px 10px; border: none; background: transparent; color: var(--text-2); cursor: pointer; font-size: 12px; }
.seg-btn.is-on { background: var(--accent-soft); color: var(--accent); font-weight: 600; }
.seg-btn small { margin-left: 3px; font-size: 10px; }
.popup { padding: 3px 10px; border: 1px solid var(--hair); border-radius: 6px; background: transparent; color: var(--text-2); cursor: pointer; font-size: 12px; }
.popup.is-active { color: var(--accent); border-color: var(--accent); }
.search input { padding: 4px 10px; border: 1px solid var(--hair); border-radius: 6px; background: var(--bg); color: var(--text); font-size: 12px; width: 180px; }
.spacer { flex: 1; }
.list { flex: 1; overflow-y: auto; }
.row { display: flex; align-items: center; padding: 8px 12px; border-bottom: 1px solid var(--hair); cursor: pointer; }
.row.is-key { background: var(--accent); color: #fff; }
.row.is-selected { background: var(--sel-tint); }
.r-main { flex: 1; }
.l1 { display: flex; align-items: center; gap: 6px; }
.name { font-weight: 600; }
.proj { color: var(--text-3); font-size: 11px; }
.port { padding: 1px 5px; border-radius: 4px; background: var(--bg-2); font-size: 11px; color: var(--text-2); border: none; cursor: pointer; }
.tag-new { padding: 1px 5px; border-radius: 4px; background: var(--ok); color: #fff; font-size: 10px; font-weight: 600; }
.l2 { display: flex; gap: 10px; margin-top: 2px; font-size: 11px; color: var(--text-2); }
.r-metric { width: 80px; text-align: right; font-size: 12px; }
.r-acts { display: flex; gap: 4px; margin-left: 8px; }
.icon-btn { padding: 3px 6px; border: none; background: transparent; color: var(--text-2); cursor: pointer; border-radius: 4px; font-size: 12px; }
.icon-btn:hover { background: var(--bg-2); }
.icon-btn:disabled { opacity: 0.35; cursor: default; }
.list-empty { display: flex; align-items: center; justify-content: center; padding: 40px; color: var(--text-3); }
.statusbar { display: flex; padding: 4px 12px; font-size: 11px; color: var(--text-2); background: var(--bg-2); border-top: 1px solid var(--hair); }
.menu { position: fixed; z-index: 100; min-width: 200px; background: var(--pop-bg); border-radius: 7px; box-shadow: var(--shadow-pop); padding: 4px; }
.menu-item { display: flex; align-items: center; gap: 6px; width: 100%; padding: 4px 10px; border: none; background: transparent; color: var(--text); cursor: pointer; border-radius: 4px; font-size: 12.5px; text-align: left; }
.menu-item:hover { background: var(--accent); color: #fff; }
.menu-item.is-disabled { color: var(--text-3); cursor: default; }
.menu-item.is-disabled:hover { background: transparent; color: var(--text-3); }
.menu-sep { height: 1px; margin: 4px 8px; background: var(--hair); }
.sub { margin-left: auto; font-size: 11px; color: var(--text-3); }
.drawer { border-top: 1px solid var(--hair); background: var(--bg-2); }
.d-head { display: flex; align-items: center; padding: 6px 12px; }
.d-filter { display: flex; gap: 6px; padding: 0 12px 6px; }
.d-body { max-height: 200px; overflow-y: auto; padding: 0 12px; }
.logline { display: flex; gap: 8px; padding: 2px 0; font-family: monospace; font-size: 11px; }
.logline time { color: var(--text-3); }
.logline .lv { width: 40px; font-weight: 600; }
.logline.is-Error .lv { color: var(--err); }
.logline.is-Warn .lv { color: var(--warn); }
.sheet-layer { position: fixed; inset: 0; z-index: 200; display: flex; align-items: center; justify-content: center; background: rgba(0, 0, 0, 0.4); }
.sheet { background: var(--bg); border-radius: 12px; padding: 24px; width: 400px; max-height: 80vh; overflow-y: auto; }
.sheet h2 { font-size: 16px; margin-bottom: 12px; }
.sub { color: var(--text-2); font-size: 12px; margin-bottom: 12px; }
.steps { list-style: decimal; padding-left: 20px; }
.steps li { margin-bottom: 8px; font-size: 13px; }
.codebox { padding: 8px 10px; background: var(--bg-2); border-radius: 6px; font-family: monospace; font-size: 12px; margin-top: 4px; }
.setting { display: flex; align-items: center; justify-content: space-between; padding: 8px 0; border-bottom: 1px solid var(--hair); }
.setting span { display: block; font-size: 11px; color: var(--text-2); }
.switch { width: 36px; height: 20px; border-radius: 10px; border: none; background: var(--hair); cursor: pointer; position: relative; }
.switch.is-on { background: var(--accent); }
.btn { padding: 4px 12px; border: 1px solid var(--hair); border-radius: 6px; background: transparent; color: var(--text); cursor: pointer; font-size: 12px; }
.btn.is-primary { background: var(--accent); color: #fff; border-color: var(--accent); }
.chip { padding: 1px 5px; border-radius: 4px; font-size: 10px; font-weight: 600; }
.chip-warn { background: var(--warn); color: #000; }
.p-head { display: flex; align-items: center; gap: 6px; padding: 8px 12px; font-size: 13px; font-weight: 600; }
.p-list { max-height: 380px; overflow-y: auto; }
.p-row { display: flex; align-items: center; gap: 6px; padding: 6px 12px; border-bottom: 1px solid var(--hair); }
.p-dot { width: 8px; height: 8px; border-radius: 50%; background: var(--ok); }
.p-name { flex: 1; font-weight: 500; }
.p-port { color: var(--text-2); font-size: 11px; }
.p-mem { color: var(--text-2); font-size: 11px; width: 60px; text-align: right; }
.p-foot { display: flex; align-items: center; gap: 6px; padding: 6px 12px; border-top: 1px solid var(--hair); font-size: 11px; }
.btn-mini { padding: 2px 8px; border: 1px solid var(--hair); border-radius: 4px; background: transparent; cursor: pointer; font-size: 11px; }
</style>
