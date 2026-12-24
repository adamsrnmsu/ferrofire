import AxeBuilder from "@axe-core/playwright";
import { expect, test } from "@playwright/test";
import { readFileSync } from "node:fs";
import { auth, copyDiagram, openEditor, pick, removeDiagram } from "./helpers";

const NAME = "devices-e2e";
test.beforeEach(async ({ request }) => {
  await copyDiagram(request, "tank-start-stop", NAME);
});
test.afterEach(async ({ request }) => {
  await removeDiagram(request, NAME);
});

test("an RTU and a FEP are made, saved and downloaded", async ({ page, request }) => {
  await openEditor(page);
  await pick(page, NAME);
  await page.getByRole("button", { name: "Devices…", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "Devices" });
  await dialog.getByRole("button", { name: "+ RTU" }).click();
  await dialog.getByRole("button", { name: "Add all published" }).click();
  await expect(dialog.getByRole("checkbox", { name: /^tank\.level/ })).toBeChecked();
  await dialog.getByRole("button", { name: "+ FEP" }).click();
  await dialog.getByRole("checkbox", { name: "rtu1" }).check();
  // by keyboard
  await dialog.getByRole("button", { name: "Save" }).press("Enter");
  await expect(dialog.getByRole("button", { name: "Download all" })).toBeEnabled();
  const { diagram } = await (await request.get(`/api/diagrams/${NAME}`, { headers: auth })).json();
  expect(diagram.devices.map((d: { name: string; points: { at: number }[] }) => [d.name, d.points.map((p) => p.at)])).toEqual([
    ["rtu1", [0, 1, 2]],
    ["fep1", [0, 1, 2]],
  ]);
  const [download] = await Promise.all([page.waitForEvent("download"), dialog.getByRole("button", { name: "Download fep1.xml" }).click()]);
  expect(download.suggestedFilename()).toBe("fep1.xml");
  const xml = readFileSync(await download.path(), "utf8");
  expect(xml).toContain("<dnp3-server>");
  expect(xml).toContain("<modbus-client>");
  for (const theme of ["dark", "light"]) {
    await page.evaluate((t) => (document.documentElement.dataset.theme = t), theme);
    for (const device of [/^rtu1/, /^fep1/]) {
      await dialog.getByRole("button", { name: device }).click();
      const results = await new AxeBuilder({ page }).analyze();
      expect(results.violations.map((v) => ({ id: v.id, targets: v.nodes.map((n) => n.target.join(" ")) }))).toEqual([]);
    }
  }
});
