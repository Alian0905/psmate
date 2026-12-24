<script setup lang="ts">
import { ref, computed } , computed } from "vue";
import type { LogLine } from "../lib/daemon";
import { messages_for, type Lang } from "../i18n";

const props = defineProps<{
  lines: LogLine[];
  level: string;
  query: string;
  follow: boolean;
  lang: Lang;
  sourceKind: string;
  sourceLabel: string;
}>();
const emit = defineEmits<{
  close: [];
  toggleFollow: [];
  setLevel: [value: string];
  setQuery: [value: string];
  copyLogs: [];
}>();
const msg = computed(() => messages_for(props.lang));
const filtered = computed(() => {
  let result = props.lines;
  if (props.level !== "all") result = result.filter((l) => l.level === props.level);
  const q = props.query.trim().toLowerCase();
  if (q) result = result.filter((l) => l.text.toLowerCase().includes(q));
  return result;
});
</script>

<template>
  <section class="drawer">
    <header class="d-head">
      <b>{{ sourceKind === 'managed' ? (lang === 'zh-CN' ? '日志' : 'Logs') : sourceLabel }}</b>
      <span class="spacer"></span>
      <button class="icon-btn" @click="emit('close')">✕</button>
    </header>
    <div class="d-filter">
      <select :value="level" @change="emit('setLevel', ($event.target as HTMLSelectElement).value)">
        <option value="all">All</option><option value="Error">Error</option>
        <option value="Warn">Warn</option><option value="Info">Info</option>
      </select>
      <input :value="query" :placeholder="lang === 'zh-CN' ? '过滤日志…' : 'Filter logs…'" @input="emit('setQuery', ($event.target as HTMLInputElement).value)" />
      <button class="btn" @click="emit('copyLogs')">⧉ {{ lang === 'zh-CN' ? '复制' : 'Copy' }}</button>
    </div>
    <div class="d-body">
      <div v-for="(line, i) in filtered" :key="i" class="logline" :class="'is-' + line.level">
        <time>{{ new Date(line.t_ms).toLocaleTimeString() }}</time>
        <b class="lv">{{ line.level }}</b>
        <span>{{ line.text }}</span>
      </div>
    </div>
  </section>
</template>
