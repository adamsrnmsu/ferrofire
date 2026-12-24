import { expect, test } from "@playwright/test";
import { auth, node, openEditor, pick, stopRun } from "./helpers";

test.describe.configure({ mode: "serial" });
test.afterEach(({ request }) => stopRun(request, "lock-and-dam"));

test("water palette and a live lock gate", async ({ page, request }) => {
  await openEditor(page);
  await expect(page.locator(".grp", { hasText: /^water$/i })).toHaveCount(1);
  await expect(page.locator(".chip", { hasText: /^(tank|reservoir|valve|pump|dosing|weir|spillway gate|turbine|miter gate|vessel)$/ })).toHaveCount(10);
  await expect(page.locator(".chip", { hasText: /^motor$/ })).toHaveCount(1);
  await pick(page, "lock-and-dam");
  await expect(node(page, "upper_gate")).toBeVisible();
  await page.getByRole("button", { name: "▶ Run live" }).click();
  await expect(page.locator(".pill.live")).toBeVisible();
  await page.getByRole("switch", { name: "upper_gate.cmd" }).click();
  await expect(page.getByRole("switch", { name: "upper_gate.cmd" })).toHaveAttribute("aria-checked", "true");
  await expect
    .poll(async () => (await (await request.get("/api/diagrams/lock-and-dam/run", { headers: auth })).json()).values["upper_gate.blocked"], { timeout: 10_000 })
    .toBe(1);
});
