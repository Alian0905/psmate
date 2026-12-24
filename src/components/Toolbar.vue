<script setup lang="ts">
import { computed } from "vue";
import { messages_for, type Lang } from "../i18n";
import type { StateFilter } from "../stores/services";

const props = defineProps<{
  lang: Lang;
  filter: StateFilter;
  counts: { all: number; running: number; stopped: number };
  categoryLabel: string;
  categoryActive: boolean;
  groupLabel: string;
  groupActive: boolean;
}>();
const emit = defineEmits<{
  filter: [value: StateFilter];
  catMenu: [];
  groupMenu: [];
  search: [value: string];
}>();
const msg = computed(() => messages_for(props.lang));
</script>

<template>
  <div class="toolbar">
    <div class="seg">
      <button class="seg-btn" :class="{ 'is-on': filter === 'recent' }" data-action="filter" data-value="recent" @click="emit('filter', 'recent')">
        {{ msg.filterRecent }} <small>{{ counts.all }}</small>
      </button>
      <button class="seg-btn" :class="{ 'is-on': filter === 'running' }" data-action="filter" data-value="running" @click="emit('filter', 'running')">
        {{ msg.filterRunning }} <small>{{ counts.running }}</small>
      </button>
      <button class="seg-btn" :class="{ 'is-on': filter === 'stopped' }" data-action="filter" data-value="stopped" @click="emit('filter', 'stopped')">
        {{ msg.filterStopped }} <small>{{ counts.stopped }}</small>
      </button>
    </div>
    <button class="popup" :class="{ 'is-active': categoryActive }" @click="emit('catMenu')">{{ categoryLabel }}</button>
    <button class="popup" :class="{ 'is-active': groupActive }" @click="emit('groupMenu')">{{ groupLabel }}</button>
    <span class="spacer"></span>
    <label class="search">
      <input :placeholder="msg.searchPlaceholder" @input="emit('search', ($event.target as HTMLInputElement).value)" />
    </label>
  </div>
</template>
