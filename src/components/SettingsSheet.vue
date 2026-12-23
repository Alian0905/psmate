<script setup lang="ts">
import Sheet from "./Sheet.vue";
defineProps<{ visible: boolean; notifyNew: boolean; loginItem: boolean }>();
const emit = defineEmits<{ close: []; setNotify: [v: boolean]; setLogin: [v: boolean] }>();
</script>
<template>
  <Sheet title="设置" :visible="visible" @close="emit('close')">
    <div class="setting"><div>发现新服务时通知<span>AI 起了一个新服务会弹一条</span></div>
      <button class="switch" :class="{ 'is-on': notifyNew }" @click="emit('setNotify', !notifyNew)"></button></div>
    <div class="setting"><div>登录时启动<span>菜单栏里随时能看</span></div>
      <button class="switch" :class="{ 'is-on': loginItem }" @click="emit('setLogin', !loginItem)"></button></div>
  </Sheet>
</template>
