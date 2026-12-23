<script setup lang="ts">
defineProps<{ placeholder: string }>();
const emit = defineEmits<{ search: [value: string] }>();
</script>
<template>
  <label class="search">
    <input :placeholder="placeholder" @input="emit('search', ($event.target as HTMLInputElement).value)" />
  </label>
</template>
