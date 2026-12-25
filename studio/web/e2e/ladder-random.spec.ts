import { expect, test } from "@playwright/test";
import { json, openLadder, plcDiagram, program, programIssues } from "./helpers";

// A seeded random walk of editor gestures against a real studio. Slow (about a minute), so it is not part of
// `npm run check`; `make web-e2e` runs it. The studio never checks a program at edit time, so "never refuses"
// means: after every gesture `validate` has no complaint about the program, and the editor's own refusals are
// the only ones that happen. A vacuous run (nothing accepted) fails.
const STEPS = 300;
const SEED = 20261130;
test.setTimeout(10 * 60_000);

function rng(seed: number) {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

test("300 random gestures leave a program the server accepts", async ({ page, request }) => {
  const next = rng(SEED);
  const below = (n: number) => Math.floor(next() * n);
  await plcDiagram(request, "e2e-random");
  await openLadder(page, "e2e-random");
  const svg = page.getByRole("img", { name: "Ladder diagram" });
  const tools = ["NO contact", "NC contact", "Coil", "Set coil", "Reset coil", "TON", "TOF", "TP", "CTU", "CTD", "Compare", "Move", "Math"];
  const rungs = ["Add rung", "Rung up", "Rung down", "Delete rung", "Undo", "Redo"];
  let tags = 0;
  let changed = 0;
  let before = JSON.stringify(await program(request, "e2e-random"));
  const log: string[] = [];

  const finishPicker = async () => {
    const box = page.getByRole("combobox", { name: "Tag" });
    if (!(await box.isVisible())) return;
    const r = next();
    if (r < 0.1) return void (await box.press("Escape"));
    const opts = page.getByRole("listbox", { name: "Tags" }).getByRole("option");
    const n = await opts.count();
    // the last option is "New tag…"; take it when there is nothing else, or by chance
    if (n === 1 || r < 0.45) {
      await opts.nth(n - 1).click();
      await page.getByLabel("Name", { exact: true }).fill(`v${++tags}`);
      await page.getByLabel("Kind", { exact: true }).selectOption(["in", "out", "mem"][below(3)]!);
      await page.getByLabel("Type", { exact: true }).selectOption(["BOOL", "INT", "REAL", "TIME"][below(4)]!);
      await page.getByRole("button", { name: "Create tag" }).click();
      // a refused tag leaves the form open; close it
      if (await page.getByLabel("Name", { exact: true }).isVisible()) await page.getByLabel("Name", { exact: true }).press("Escape");
    } else await opts.nth(below(n - 1)).click();
  };

  for (let i = 0; i < STEPS; i++) {
    const r = next();
    let what: string;
    if (r < 0.3) {
      const cells = svg.locator("g[data-path]");
      const n = await cells.count();
      const k = below(n);
      what = `select #${k}/${n}`;
      await cells.nth(k).click({ force: true }); // slots at a branch's edge overlap; the top one wins
    } else if (r < 0.62) {
      const t = tools[below(tools.length)]!;
      what = `tool ${t}`;
      await page.getByRole("button", { name: t, exact: true }).click();
      await finishPicker();
    } else if (r < 0.77) {
      const key = ["b", "l", "Delete", "ArrowRight", "ArrowLeft", "ArrowDown", "ArrowUp"][below(7)]!;
      what = `key ${key}`;
      await page.getByRole("application", { name: "Ladder editor" }).focus();
      await page.keyboard.press(key);
    } else if (r < 0.8) {
      what = "shift-extend";
      await page.getByRole("application", { name: "Ladder editor" }).focus();
      await page.keyboard.press("Shift+ArrowRight");
      await page.keyboard.press("Shift+ArrowRight");
      await page.keyboard.press("b");
    } else if (r < 0.92) {
      const b = rungs[below(rungs.length)]!;
      what = `button ${b}`;
      const btn = page.getByRole("dialog").getByRole("button", { name: b, exact: true }); // the header has an Undo and a Redo too
      if (await btn.isEnabled()) await btn.click();
    } else {
      // an in-place field on whatever is selected, with a plausible or a bad value
      const f = page.locator(".ladder-props input").first();
      what = "field";
      if (await f.isVisible()) {
        await f.fill(["0", "5", "250", "x", "-3", "1.5"][below(6)]!);
        await f.press("Enter");
      }
    }
    // let the edit land: the dialog's toolbar is disabled while one is in flight
    await expect(page.getByRole("button", { name: "Add rung", exact: true }), `step ${i}: ${log.slice(-5).join(" | ")} | ${what}`).toBeEnabled();
    const now = JSON.stringify(await program(request, "e2e-random"));
    if (now !== before) changed++;
    before = now;
    log.push(what);
    expect(await programIssues(request, "e2e-random"), `after step ${i}: ${log.slice(-6).join(" | ")}`).toEqual([]);
  }
  expect(changed).toBeGreaterThan(STEPS / 4);
  await page.getByRole("application", { name: "Ladder editor" }).screenshot({ path: "test-results/ladder-random.png" });
  await request.delete("/api/diagrams/e2e-random", { headers: json });
});
