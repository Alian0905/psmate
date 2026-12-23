// 键盘操作：↑↓ 选择、⇧ 扩选、⌘A 全选、↵ 日志、空格启停、⌘K 搜索、
// Esc 依次关弹层。挂在 App.vue 的 window keydown 上。
import { computed, type Ref } from "vue";

export interface KeyContext {
  keyId: Ref<string | null>;
  order: Ref<string[]>;
  selectionSize: Ref<number>;
  menuOpen: Ref<boolean>;
  sheetOpen: Ref<boolean>;
  popoverVisible: Ref<boolean>;
  inputFocused: Ref<boolean>;
  drawerOpen: Ref<boolean>;
}

export function useKeyboard(ctx: KeyContext, actions: {
  moveKey: (delta: 1 | -1, extend: boolean) => void;
  selectAll: () => void;
  toggleDrawer: () => void;
  spaceAction: () => void;
  focusSearch: () => void;
  closeMenu: () => void;
  closeSheet: () => void;
  closePopover: () => void;
  blurInput: () => void;
  closeDrawer: () => void;
  cancelMulti: () => void;
}) {
  function handleKeydown(e: KeyboardEvent): void {
    const cmd = e.metaKey || e.ctrlKey;
    if (e.key === "Escape") {
      if (ctx.menuOpen.value) return actions.closeMenu();
      if (ctx.sheetOpen.value) return actions.closeSheet();
      if (ctx.selectionSize.value > 1) return actions.cancelMulti();
      if (ctx.popoverVisible.value) return actions.closePopover();
      if (ctx.inputFocused.value) return actions.blurInput();
      if (ctx.drawerOpen.value) return actions.closeDrawer();
      return;
    }
    if (cmd && e.key.toLowerCase() === "k") { e.preventDefault(); actions.focusSearch(); return; }
    if (ctx.inputFocused.value || ctx.sheetOpen.value) return;
    if (cmd && e.key.toLowerCase() === "a") { e.preventDefault(); actions.selectAll(); return; }
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      actions.moveKey(e.key === "ArrowDown" ? 1 : -1, e.shiftKey);
      return;
    }
    if (e.key === "Enter") {
      e.preventDefault();
      if (ctx.selectionSize.value === 1) actions.toggleDrawer();
      return;
    }
    if (e.key === " ") { e.preventDefault(); actions.spaceAction(); }
  }
  return { handleKeydown };
}
