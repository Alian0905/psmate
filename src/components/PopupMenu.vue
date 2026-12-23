<script setup lang="ts">
import type { MenuItem } from "../lib/rowMenu";

defineProps<{ items: MenuItem[]; visible: boolean }>();
const emit = defineEmits<{ select: [item: MenuItem] }>();
</script>
<template>
  <div v-if="visible" class="menu">
    <template v-for="(item, i) in items" :key="i">
      <div v-if="item.sep" class="menu-sep"></div>
      <button
        v-else
        class="menu-item"
        :class="{ 'is-disabled': item.disabled, 'is-checked': item.checked }"
        :disabled="item.disabled"
        @click="emit('select', item)"
      >
        <span v-if="item.checked">✓</span>{{ item.label }}
        <span v-if="item.sub" class="sub">{{ item.sub }}</span>
      </button>
    </template>
  </div>
</template>
