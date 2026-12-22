import { expect, test, type Locator, type Page } from "@playwright/test";
import { openEditor, pick, stopRun } from "./helpers";

test.afterEach(({ request }) => stopRun(request, "ieee9"));

/** The numbers on the y axis of the analog plot. */
const yTicks = async (scope: Page | Locator) =>
  (await scope.getByRole("img", { name: "Analog tags" }).locator('text.axis[text-anchor="end"]').allTextContents()).map(Number);

async function pickTags(scope: Page | Locator, query: string) {
  await scope.getByRole("button", { name: "Clear" }).click();
  await scope.getByLabel("Filter plot tags").fill(query);
  await scope.getByRole("button", { name: "Select shown" }).click();
}

test("Percent of rating puts the line flows of a simulate run between 0 and 100 and names a tag with no rating", async ({ page }) => {
  await openEditor(page);
  await pick(page, "ieee9");
  await page.getByRole("button", { name: "Simulate" }).click();
  await page.getByText("Tags (", { exact: false }).click();
  await pickTags(page, "source_mw");
  await page.getByLabel("Filter plot tags").fill("bus-1.voltage");
  await page.getByRole("button", { name: "Select shown" }).click();
  await page.getByRole("button", { name: "Run", exact: true }).click();
  await expect(page.getByRole("img", { name: "Analog tags" })).toBeVisible();
  expect(Math.min(...(await yTicks(page)))).toBeLessThan(-10); // raw MW: some flows are negative

  await page.getByLabel("Normalize").selectOption({ label: "Percent of rating" });
  await expect(page.getByText("% of rating vs time (s)")).toBeVisible();
  await expect(page.getByText("No rating, so not shown: bus-1.voltage")).toBeVisible();
  const t = await yTicks(page);
  expect(Math.min(...t)).toBeGreaterThan(-10);
  expect(Math.max(...t)).toBeLessThan(110);
});

test("Absolute value in the live drawer turns the negative line flows positive", async ({ page }) => {
  await openEditor(page);
  await pick(page, "ieee9");
  await page.getByRole("button", { name: "▶ Run live" }).click();
  const drawer = page.locator(".drawer");
  await expect(drawer.locator("svg path[stroke]").first()).toBeAttached();
  await drawer.getByText("Tags (", { exact: false }).click();
  await pickTags(drawer, "source_mw");
  await expect.poll(async () => Math.min(...(await yTicks(drawer)))).toBeLessThan(-10);
  await drawer.getByLabel("Normalize").selectOption({ label: "Absolute value" });
  await expect(drawer.getByText("absolute vs time (s)")).toBeVisible();
  expect(Math.min(...(await yTicks(drawer)))).toBeGreaterThanOrEqual(0);
});
