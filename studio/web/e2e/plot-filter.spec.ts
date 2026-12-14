import { expect, test } from "@playwright/test";
import { openEditor, pick } from "./helpers";

test("typing bus narrows the plot tags, Select shown plots them all", async ({ page }) => {
  await openEditor(page);
  await pick(page, "ieee9");
  await page.getByRole("button", { name: "Simulate" }).click();
  await page.getByText("Tags (", { exact: false }).click();
  const count = page.locator(".picker [aria-live]");
  const total = Number((await count.textContent())!.split(" of ")[1]);
  await page.getByLabel("Filter plot tags").fill("bus");
  const shown = Number((await count.textContent())!.split(" of ")[0]);
  expect(shown).toBeGreaterThan(0);
  expect(shown).toBeLessThan(total);
  await page.getByRole("button", { name: "Clear" }).click();
  await page.getByRole("button", { name: "Select shown" }).click();
  await expect(page.locator(".picker summary")).toHaveText(`Tags (${Math.min(shown, 24)})`);
  await page.getByRole("button", { name: "Run", exact: true }).click();
  await expect(page.locator(".bottom svg path[stroke]")).toHaveCount(Math.min(shown, 24));
  await page.getByLabel("Filter plot tags").press("Escape");
  await expect(page.getByLabel("Filter plot tags")).toHaveValue("");
  await page.getByLabel("Filter plot tags").press("Escape");
  await expect(page.getByLabel("Filter plot tags")).toBeHidden();
});

test("picking the bus group plots only bus tags", async ({ page }) => {
  await openEditor(page);
  await pick(page, "ieee9");
  await page.getByRole("button", { name: "Simulate" }).click();
  await page.getByText("Tags (", { exact: false }).click();
  const group = page.getByLabel("Tag group");
  await group.selectOption({ label: (await group.locator("option", { hasText: /^bus \(/ }).textContent())! });
  await page.getByRole("button", { name: "Clear" }).click();
  await page.getByRole("button", { name: "Select shown" }).click();
  await page.getByRole("button", { name: "Run", exact: true }).click();
  await expect(page.locator(".bottom svg path[stroke]").first()).toBeAttached();
  const names = await page.locator(".bottom .legend > span").allTextContents();
  expect(names.length).toBeGreaterThan(0);
  for (const n of names) expect(n.replace("━", "").trim()).toMatch(/^bus-/);
});
