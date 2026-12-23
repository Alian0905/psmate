<script setup lang="ts">
import type { Service } from "../lib/daemon";
import { messages_for, type Lang } from "../i18n";

const props = defineProps<{
  service: Service;
  projectName: string;
  lang: Lang;
  keyRow: boolean;
  selected: boolean;
}>();
const emit = defineEmits<{
  select: [id: string, event: MouseEvent];
  logs: [id: string];
  stop: [id: string];
  start: [id: string];
  restart: [id: string];
  rename: [id: string];
  copyPort: [id: string];
  toggleGroup: [groupId: string];
}>();
</script>

<template>
  <div
    class="row"
    :class="[service.state === 'running' ? 'is-running' : 'is-stopped', { 'is-key': keyRow, 'is-selected': selected && !keyRow }]"
    :data-id="service.id"
    @click="emit('select', service.id, $event)"
  >
    <div class="r-main">
      <div class="l1">
        <span class="name" @dblclick.stop="emit('rename', service.id)">{{ service.name }}</span>
        <span v-if="projectName" class="proj">{{ projectName }}</span>
        <button v-if="service.port && service.state === 'running'" class="port" @click.stop="emit('copyPort', service.id)" :title="String(service.port)">{{ service.port }}</button>
        <span v-if="service.is_new" class="tag-new">新发现</span>
      </div>
      <div class="l2">
        <span>{{ service.runtime_label }}</span>
        <span class="src"><i :style="{ background: 'var(--dot-' + service.launcher + ', var(--text-3))' }"></i>{{ service.via || service.launcher }}</span>
        <span v-if="service.state === 'running'">运行中</span>
        <span v-else-if="service.state === 'starting'">启动中…</span>
        <span v-else-if="service.state === 'failed'">异常退出</span>
        <span v-else>已停止</span>
      </div>
    </div>
    <div class="r-metric"><b>{{ service.state === 'running' || service.state === 'starting' ? Math.round(service.mem_bytes / 1048576) + ' MB' : '—' }}</b></div>
    <div class="r-acts">
      <button class="icon-btn" :disabled="service.log_source.kind === 'unavailable'" @click.stop="emit('logs', service.id)">⌘</button>
      <button v-if="service.state === 'running'" class="icon-btn" :disabled="!service.restartable" @click.stop="emit('restart', service.id)">↻</button>
      <button v-if="service.state === 'running'" class="icon-btn" @click.stop="emit('stop', service.id)">■</button>
      <button v-else class="icon-btn" :disabled="!service.restartable" @click.stop="emit('start', service.id)">▶</button>
    </div>
  </div>
</template>
