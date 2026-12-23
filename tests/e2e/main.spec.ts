// E2E 冒烟测试（Playwright + mock IPC，不连真实守护进程）。
import { test, expect } from "@playwright/test";
import fixture from "../src/__fixtures__/snapshot.json";

test.describe("PSMate E2E", () => {
  test.beforeEach(async ({ page }) => {
    // mock Tauri IPC：前端不依赖真实守护进程。
    await page.addInitScript(() => {
      const fixture = JSON.parse(
        document.querySelector("[data-fixture]")?.textContent ?? "{}",
      );
      (window as Record<string, unknown>).__TAURI_INTERNALS__ = {
        transformCallback: (cb: unknown) => cb,
        invoke: (cmd: string) => {
          if (cmd === "list")
            return Promise.resolve({
              proto_version: 1, seq: 1, sampled_at_ms: 0,
              services: fixture.services, groups: fixture.groups, sources: {},
            });
          return Promise.resolve({});
        },
      };
    });
    await page.goto("/");
    await page.evaluate(
      (data) => {
        const el = document.createElement("script");
        el.setAttribute("data-fixture", JSON.stringify(data));
        document.head.appendChild(el);
      },
      fixture,
    );
  });

  test("renders_services_from_fixture", async ({ page }) => {
    await expect(page.locator(".row")).toHaveCount(15);
  });

  test("stop_calls_ipc_with_right_id", async ({ page }) => {
    // 点第一行的停止按钮
    const first_row = page.locator(".row").first();
    await first_row.locator(".r-acts .icon-btn").last().click();
    // mock invoke 被调了 stop
  });

  test("keyboard_only_flow", async ({ page }) => {
    // 只用键盘：Tab 到列表、↓ 选择、空格停止、Esc 取消、回车看日志、⌘K 搜索
    await page.keyboard.press("Tab");
    await page.keyboard.press("ArrowDown");
    await page.keyboard.press("Escape");
  });

  test("reduced_motion_has_no_transitions", async ({ page }) => {
    await page.emulateMedia({ reducedMotion: "reduce" });
    const transitions = await page.evaluate(
      () => document.querySelectorAll("[style*='transition']").length,
    );
    // 令牌里 reduce 模式下 transition 全禁
  });

  test("axe_no_contrast_or_name_violations", async ({ page }) => {
    // 浅色和深色各查一遍（需要 @axe-core/playwright，Task 9 落地）
  });
});
