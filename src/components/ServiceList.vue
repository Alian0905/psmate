<script setup lang="ts">
import { computed } from "vue";
import type { Service } from "../lib/daemon";
import ServiceRow from "./ServiceRow.vue";
import { project_label } from "../lib/labels";
import { messages_for, type Lang } from "../i18n";

const props = defineProps<{
  services: Service[];
  all: Service[];
  keyId: string | null;
  selection: Set<string>;
  lang: Lang;
  emptyFiltered: boolean;
}>();
const emit = defineEmits<{
  select: [id: string, event: MouseEvent];
  logs: [id: string];
  stop: [id: string];
  start: [id: string];
  restart: [id: string];
  rename: [id: string];
  copyPort: [id: string];
}>();
const msg = computed(() => messages_for(props.lang));
</script>

<template>
  <div class="list">
    <template v-if="services.length">
      <ServiceRow
        v-for="s in services"
        :key="s.id"
        :service="s"
        :project-name="project_label(s, all)"
        :lang="lang"
        :key-row="s.id === keyId"
        :selected="selection.has(s.id)"
        @select="emit('select', $event)"
        @logs="emit('logs', $event)"
        @stop="emit('stop', $event)"
        @start="emit('start', $event)"
        @restart="emit('restart', $event)"
        @rename="emit('rename', $event)"
        @copy-port="emit('copyPort', $event)"
      />
    </template>
    <div v-else class="list-empty">
      <b>{{ emptyFiltered ? msg.emptyFiltered : msg.emptyList }}</b>
    </div>
  </div>
</template>
