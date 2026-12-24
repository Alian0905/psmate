<script setup lang="ts">
import { computed } from "vue";
import type { Service } from "../lib/daemon";
import { messages_for, type Lang } from "../i18n";

const props = defineProps<{
  running: Service[];
  totalMem: string;
  lang: Lang;
}>();
const emit = defineEmits<{
  openWindow: [];
  stop: [id: string];
  cleanup: [];
}>();
const msg = computed(() => messages_for(props.lang));
const orphans = computed(() => props.running.filter((s) => s.warnings.some((w) => "orphan" in w)));
const orphanMem = computed(() => orphans.reduce((sum, s) => sum + s.mem_bytes, 0));
const fmt = (b: number) => b >= 1073741824 ? (b / 1073741824).toFixed(1) + " GB" : Math.round(b / 1048576) + " MB";
</script>

<template>
  <div class="popover">
    <header class="p-head"><b>{{ running.length }} {{ lang === 'zh-CN' ? '个在跑' : 'running' }}</b><span>{{ fmt(running.reduce((a, s) => a + s.mem_bytes, 0)) }}</span><span class="spacer"></span><button class="icon-btn" @click="emit('openWindow')">⬜</button></header>
    <div class="p-list">
      <div v-for="s in running" :key="s.id" class="p-row">
        <i class="p-dot"></i>
        <span class="p-name">{{ s.name }}</span>
        <span v-if="s.warnings.some(w => 'orphan' in w)" class="chip chip-warn">孤儿</span>
        <span class="p-port">{{ s.port ?? '' }}</span>
        <span class="p-mem">{{ fmt(s.mem_bytes) }}</span>
        <button class="icon-btn p-stop" @click="emit('stop', s.id)">■</button>
      </div>
      <div v-if="!running.length" class="list-empty">{{ lang === 'zh-CN' ? '没有在跑的服务' : 'No running services' }}</div>
    </div>
    <footer class="p-foot">
      <template v-if="orphans.length">
        <b>{{ orphans.length }} {{ lang === 'zh-CN' ? '个孤儿' : 'orphans' }}</b>
        <span>{{ lang === 'zh-CN' ? '可回收' : 'can reclaim' }} {{ fmt(orphanMem) }}</span>
        <button class="btn-mini" @click="emit('cleanup')">♻</button>
      </template>
      <span v-else>{{ lang === 'zh-CN' ? '没有残留进程' : 'No orphans' }}</span>
    </footer>
  </div>
</template>
