// PSMate 样式令牌：从设计稿 styles.css 搬的 CSS 变量。明暗两套 +
// prefers-reduced-motion 跟随（定稿第 7 节可访问性）。

import { onMounted, onUnmounted, ref } from "vue";

/** 当前外观（跟随系统明暗切换，不用重启）。 */
export function useAppearance() {
  const dark = ref(window.matchMedia("(prefers-color-scheme: dark)").matches);
  let media: MediaQueryList | null = window.matchMedia("(prefers-color-scheme: dark)");
  const apply = () => {
    dark.value = media?.matches ?? false;
    document.documentElement.dataset.appearance = dark.value ? "dark" : "light";
  };
  onMounted(() => {
    apply();
    media?.addEventListener("change", apply);
  });
  onUnmounted(() => media?.removeEventListener("change", apply));
  return { dark };
}
