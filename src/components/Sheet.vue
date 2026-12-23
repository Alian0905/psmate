<script setup lang="ts">
defineProps<{ title: string; visible: boolean }>();
const emit = defineEmits<{ close: [] }>();
</script>
<template>
  <div v-if="visible" class="sheet-layer" @click.self="emit('close')">
    <div class="sheet" role="dialog">
      <h2>{{ title }}</h2>
      <slot></slot>
      <footer class="sheet-foot"><button class="btn is-primary" @click="emit('close')">好</button></footer>
    </div>
  </div>
</template>
