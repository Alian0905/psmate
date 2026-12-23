<script setup lang="ts">
import Sheet from "./Sheet.vue";
defineProps<{ visible: boolean }>();
const emit = defineEmits<{ close: [] }>();
</script>
<template>
  <Sheet title="让 AI 通过 PSMate 启动服务" :visible="visible" @close="emit('close')">
    <p class="sub">可选。不接入也能自动发现、启停、看状态。接入后 AI 起的服务日志完整、能重启。</p>
    <ol class="steps">
      <li><b>装命令行工具</b><div class="codebox">brew install psmate</div></li>
      <li><b>把规则加到 AI 的全局规则里</b>
        <div class="codebox">启动后端、前端、模型服务这类长驻进程时，用 psmate run 包一层再执行。<br/>启动前先执行 psmate ls 看是不是已经在跑。</div>
      </li>
      <li><b>以后照常让 AI 启动服务</b>，它会用 <code>psmate run -- 原命令</code> 替代。</li>
    </ol>
  </Sheet>
</template>
