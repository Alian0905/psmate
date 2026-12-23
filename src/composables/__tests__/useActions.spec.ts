import { describe, it, expect, vi } from "vitest";
import { ref, computed } from "vue";
import { useActions } from "../useActions";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn().mockResolvedValue({ stopped: 1, freed_bytes: 1000 }),
}));

describe("useActions", () => {
  it("stop_calls_the_bridge_for_each_id", async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    const canAct = computed(() => true);
    const { stop } = useActions(canAct);
    await stop(["a", "b"]);
    expect(invoke).toHaveBeenCalledTimes(2);
  });

  it("actions_are_blocked_when_offline", async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    const canAct = computed(() => false);
    const { stop } = useActions(canAct);
    await stop(["a"]);
    expect(invoke).not.toHaveBeenCalled();
  });
});
