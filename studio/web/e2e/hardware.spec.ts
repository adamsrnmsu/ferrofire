import { execFileSync } from "node:child_process";
import { expect, test, type APIRequestContext } from "@playwright/test";
import { json, openEditor, pick, smallFaults, stopRun } from "./helpers";

// A fake LabJack T4 runs inside the studio's container, on its own 127.0.0.1: the studio never connects to anything else.
const PORT = 5020;
const STATE = "/tmp/t4.state";
const docker = (...a: string[]) => execFileSync("docker", ["exec", "ff-e2e", ...a], { encoding: "utf8" });
const fake = () => {
  const m = /dac0=(\S+) writes=(\d+)/.exec(docker("cat", STATE));
  return { dac0: Number(m?.[1]), writes: Number(m?.[2]) };
};

const diagram = {
  version: 2,
  dt: 0.05,
  blocks: [
    { id: "t", type: "labjack_t4", params: { endpoint: `127.0.0.1:${PORT}` } },
    { id: "v", type: "constant", params: { value: 2.5 } },
    { id: "o", type: "output", params: { tag: "yy", kind: "analog" } },
  ],
  wires: [
    { from: "t.ain0", to: "o.in" },
    { from: "v.out", to: "t.dac0" },
  ],
};

test.describe.configure({ mode: "serial" });

// a fresh fake and diagram for each test
test.beforeEach(async ({ request }: { request: APIRequestContext }) => {
  docker("rm", "-f", STATE, `${STATE}.pid`);
  docker("sh", "-c", `perl /src/studio/web/e2e/fake_t4.pl ${PORT} ${STATE} >/dev/null 2>&1 &`);
  for (let i = 0; i < 50; i++) {
    try {
      fake();
      break;
    } catch {
      await new Promise((r) => setTimeout(r, 100));
    }
  }
  await request.delete("/api/diagrams/hw", { headers: json });
  const r = await request.post("/api/diagrams", { headers: json, data: { name: "hw", diagram } });
  expect(r.ok()).toBeTruthy();
});
test.afterEach(async ({ request }) => {
  await stopRun(request, "hw");
  await request.delete("/api/diagrams/hw", { headers: json });
  docker("sh", "-c", `kill $(cat ${STATE}.pid)`);
});

test("an armed Hardware mode keeps the small header at two rows", async ({ page }) => {
  await openEditor(page);
  await pick(page, "hw");
  await page.getByRole("button", { name: "Hardware mode" }).click();
  const dlg = page.getByRole("dialog", { name: "Hardware mode" });
  for (const step of ["Next", "Next", "Next", "Confirm"]) await dlg.getByRole("button", { name: step }).click();
  for (const width of [700, 414, 375, 320]) {
    await page.setViewportSize({ width, height: 640 });
    await expect(page.locator("header").getByRole("button", { name: "More" })).toBeVisible();
    expect.soft(await smallFaults(page), `armed at ${width}px`).toEqual([]);
  }
});

for (const [first, second] of [[414, 896], [896, 414]] as const) {
  test(`the Hardware dialog stays on its step from ${first} to ${second} and back`, async ({ page, request }) => {
    await openEditor(page);
    await pick(page, "hw");
    const turn = async (width: number) => {
      await page.setViewportSize({ width, height: width === 414 ? 896 : 414 });
      await expect(page.locator("header .more")).toHaveCount(width <= 700 ? 1 : 0);
    };
    await turn(first);
    const more = page.locator("header").getByRole("button", { name: "More" });
    if (first === 414) await more.click();
    await page.getByRole("button", { name: "Hardware mode" }).click();
    const dlg = page.getByRole("dialog", { name: "Hardware mode" });
    await dlg.getByRole("button", { name: "Next" }).click();
    await dlg.getByRole("button", { name: "Next" }).click();
    await expect(dlg).toContainText("ain0=1.5");
    for (const width of [second, first]) {
      await turn(width);
      await expect(dlg.getByRole("heading", { name: "Check" })).toBeVisible();
      await expect(dlg).toContainText("ain0=1.5");
      if (width === 414) expect((await dlg.getByRole("button", { name: "Cancel" }).boundingBox())!.height).toBeGreaterThanOrEqual(40);
    }
    await turn(second);
    await dlg.getByRole("button", { name: "Cancel" }).click();
    await expect(second === 414 ? more : page.getByRole("button", { name: "Hardware mode" })).toBeFocused();
    // a run takes the button away, and the dialog with it; it does not come back after Stop
    if (second === 414) await more.click();
    await page.getByRole("button", { name: "Hardware mode" }).click();
    expect((await request.post("/api/diagrams/hw/run", { headers: json, data: {} })).ok()).toBeTruthy();
    await expect(dlg).toHaveCount(0);
    await stopRun(request, "hw");
    await expect(page.locator(".pill.live")).toHaveCount(0);
    await expect(dlg).toHaveCount(0);
  });
}

test("arm_walkthrough_and_banner", async ({ page }) => {
  await openEditor(page);
  await pick(page, "hw");
  const toggle = page.getByRole("button", { name: "Hardware mode" });
  await expect(toggle).toHaveAttribute("aria-pressed", "false");
  // Cancel leaves it off
  await toggle.click();
  await expect(page.getByRole("dialog", { name: "Hardware mode" })).toBeVisible();
  await page.getByRole("button", { name: "Cancel" }).click();
  await expect(toggle).toHaveAttribute("aria-pressed", "false");
  // the four steps
  await toggle.click();
  const dlg = page.getByRole("dialog", { name: "Hardware mode" });
  await expect(dlg.getByRole("heading", { name: "Warning" })).toBeVisible();
  await dlg.getByRole("button", { name: "Next" }).click();
  await expect(dlg.getByRole("heading", { name: "Devices" })).toBeVisible();
  await expect(dlg).toContainText(`127.0.0.1:${PORT}`);
  await expect(dlg).toContainText("dac0 (safe 0)");
  await dlg.getByRole("button", { name: "Next" }).click();
  await expect(dlg.getByRole("heading", { name: "Check" })).toBeVisible();
  await expect(dlg).toContainText("ain0=1.5");
  await dlg.getByRole("button", { name: "Next" }).click();
  await expect(dlg.getByRole("heading", { name: "Confirm" })).toBeVisible();
  await dlg.getByRole("button", { name: "Confirm" }).click();
  await expect(toggle).toHaveAttribute("aria-pressed", "true");
  expect(fake().writes, "the check wrote nothing").toBe(0);
  // run: the banner, and the fake sees the writes
  await page.getByRole("button", { name: "▶ Run live" }).click();
  await expect(page.getByText("HARDWARE LIVE")).toBeVisible();
  await expect.poll(() => fake().dac0, { timeout: 5000 }).toBe(2.5);
  await page.getByRole("button", { name: "Disarm" }).click();
  await expect(page.getByText("HARDWARE LIVE")).toHaveCount(0);
  await expect.poll(() => fake().dac0, { timeout: 5000 }).toBe(0);
  const writes = fake().writes;
  await page.waitForTimeout(600);
  expect(fake().writes, "no writes after Disarm").toBe(writes);
  // stopping ends the run; Hardware mode is off again
  await page.getByRole("button", { name: "■ Stop" }).click();
  await expect(page.locator(".pill.live")).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Hardware mode" })).toHaveAttribute("aria-pressed", "false");
});

test("reload_disarms", async ({ page, request }) => {
  await openEditor(page);
  await pick(page, "hw");
  const r = await request.post("/api/diagrams/hw/run", { headers: json, data: { hardware: true } });
  expect(r.ok()).toBeTruthy();
  await expect(page.getByText("HARDWARE LIVE")).toBeVisible();
  await expect.poll(() => fake().dac0, { timeout: 5000 }).toBe(2.5);
  await page.reload();
  await expect(page.getByLabel("Diagram", { exact: true })).toBeVisible();
  await expect
    .poll(async () => (await (await request.get("/api/diagrams/hw/run", { headers: json })).json()).hardware, { timeout: 10000 })
    .toBe("disarmed");
  await expect.poll(() => fake().dac0, { timeout: 5000 }).toBe(0);
  await pick(page, "hw");
  await expect(page.getByText("HARDWARE LIVE")).toHaveCount(0);
  await expect(page.getByText("Hardware disarmed")).toBeVisible();
});

test.describe("light theme", () => {
  test.use({ colorScheme: "light" });
  test("dialog_text_is_readable_on_white", async ({ page }) => {
    await openEditor(page);
    await pick(page, "hw");
    await page.getByRole("button", { name: "Hardware mode" }).click();
    const dlg = page.getByRole("dialog", { name: "Hardware mode" });
    await dlg.getByRole("button", { name: "Next" }).click();
    await expect(dlg).toContainText(`127.0.0.1:${PORT}`);
    // a secondary line, as the dialog shows while it reads the devices
    await dlg.evaluate((el) => el.insertAdjacentHTML("beforeend", '<p class="sub">note</p>'));
    // relative luminance of each text color: muted grey (#64748b) is 0.45, near-white is above 0.6
    const lum = (sel: string) =>
      dlg.locator(sel).first().evaluate((el) => {
        const c = getComputedStyle(el).color.match(/\d+/g)!.map((v) => Number(v) / 255);
        return 0.2126 * c[0]! + 0.7152 * c[1]! + 0.0722 * c[2]!;
      });
    for (const sel of ["h2", "h3", ".steps li", ".dev b", ".dev .mono", ".dev div", "p.sub"]) {
      expect(await lum(sel), sel).toBeLessThan(0.5);
    }
  });
});
