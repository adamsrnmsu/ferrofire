import { expect, test } from "@playwright/test";
import { openEditor, pick, stopRun } from "./helpers";

test.afterEach(({ request }) => stopRun(request, "ieee9"));

async function run(page: import("@playwright/test").Page) {
  await openEditor(page);
  await pick(page, "ieee9");
  await page.getByRole("button", { name: "▶ Run live" }).click();
  await expect(page.locator(".bottom svg path[stroke]").first()).toBeAttached();
}

test("Open plots in a new window streams the same plot, and closing it brings the plot back", async ({ page }) => {
  await run(page);
  const popup = page.context().waitForEvent("page");
  await page.getByRole("button", { name: "Open plots in a new window" }).click();
  const win = await popup;
  await expect(win.locator("svg path[stroke]").first()).toBeAttached();
  // the time axis stays 0..120 s for the first two minutes, so watch the line grow instead
  const line = () => win.locator("svg path[stroke]").first().getAttribute("d");
  const before = await line();
  await expect.poll(line, { timeout: 10_000 }).not.toBe(before);
  // the plot fills the 700 px window, not the 190 px of the drawer
  await expect.poll(async () => (await win.locator("svg[role=img]").first().boundingBox())!.height).toBeGreaterThan(400);
  await win.close();
  await expect(page.locator(".bottom svg path[stroke]").first()).toBeAttached();
});

test("Expand plots makes the drawer and its plots taller, and Shrink plots gives them back", async ({ page }) => {
  await run(page);
  const h = async () => (await page.locator(".bottom").boundingBox())!.height;
  const plot = async () => (await page.locator(".bottom svg[role=img]").first().boundingBox())!.height;
  const before = await h();
  const plotBefore = await plot();
  await page.getByRole("button", { name: "Expand plots" }).click();
  await expect.poll(h).toBeGreaterThan(before);
  // the plot takes the space the drawer gained (ferrofire-bqj0: it stayed 190 px)
  await expect.poll(plot).toBeGreaterThan(plotBefore + 100);
  await page.getByRole("button", { name: "Shrink plots" }).click();
  await expect.poll(plot).toBe(plotBefore);
});
