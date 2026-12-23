import { describe, it, expect, vi } from "vitest";
import { ref } from "vue";
import { useKeyboard } from "../useKeyboard";

function make_ctx(over: Partial<Record<string, unknown>> = {}) {
  return {
    keyId: ref<string | null>("a"),
    order: ref(["a", "b", "c"]),
    selectionSize: ref(1),
    menuOpen: ref(false),
    sheetOpen: ref(false),
    popoverVisible: ref(false),
    inputFocused: ref(false),
    drawerOpen: ref(false),
    ...over,
  };
}

function make_actions() {
  return {
    moveKey: vi.fn(), selectAll: vi.fn(), toggleDrawer: vi.fn(),
    spaceAction: vi.fn(), focusSearch: vi.fn(), closeMenu: vi.fn(),
    closeSheet: vi.fn(), closePopover: vi.fn(), blurInput: vi.fn(),
    closeDrawer: vi.fn(), cancelMulti: vi.fn(),
  };
}

function press(key: string, opts: { meta?: boolean; shift?: boolean } = {}) {
  return { key, metaKey: opts.meta ?? false, ctrlKey: false, shiftKey: opts.shift ?? false, preventDefault: vi.fn() } as unknown as KeyboardEvent;
}

describe("useKeyboard", () => {
  it("esc_order_matches_spec", () => {
    const ctx = make_ctx({ menuOpen: ref(true), sheetOpen: ref(true) });
    const actions = make_actions();
    const { handleKeydown } = useKeyboard(ctx, actions);
    handleKeydown(press("Escape"));
    expect(actions.closeMenu).toHaveBeenCalled();
    expect(actions.closeSheet).not.toHaveBeenCalled();
  });

  it("meta_a_selects_all", () => {
    const ctx = make_ctx();
    const actions = make_actions();
    const { handleKeydown } = useKeyboard(ctx, actions);
    handleKeydown(press("a", { meta: true }));
    expect(actions.selectAll).toHaveBeenCalledTimes(1);
  });

  it("space_triggers_space_action", () => {
    const ctx = make_ctx();
    const actions = make_actions();
    const { handleKeydown } = useKeyboard(ctx, actions);
    handleKeydown(press(" "));
    expect(actions.spaceAction).toHaveBeenCalledTimes(1);
  });

  it("typing_in_inputs_is_not_intercepted", () => {
    const ctx = make_ctx({ inputFocused: ref(true) });
    const actions = make_actions();
    const { handleKeydown } = useKeyboard(ctx, actions);
    handleKeydown(press("a"));
    expect(actions.selectAll).not.toHaveBeenCalled();
  });
});
