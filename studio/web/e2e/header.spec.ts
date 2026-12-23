import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";
import { copyDiagram, json, openEditor, pick, removeDiagram, smallFaults, stopRun } from "./helpers";

// a long name, so the diagram picker is at its widest
const NAME = "substation-protection-and-load-shedding-study-north";

test.afterEach(async ({ request }) => {
  await stopRun(request, NAME);
  await removeDiagram(request, NAME);
});

/** What is wrong with the header at this width; empty when every control is on screen, on one line and clear of the others. */
const faults = (page: Page) =>
  page.evaluate(() => {
    const header = document.querySelector("header")!;
    const items = [...header.children].map((e) => ({ name: e.textContent!.slice(0, 30), r: e.getBoundingClientRect() }));
    const out: string[] = [];
    for (const [i, { name, r }] of items.entries()) {
      for (const { name: other, r: q } of items.slice(i + 1))
        if (r.left < q.right - 0.5 && q.left < r.right - 0.5 && r.top < q.bottom - 0.5 && q.top < r.bottom - 0.5) out.push(`${name} overlaps ${other}`);
    }
    for (const e of header.querySelectorAll("h1, select, button, .sub, .status")) {
      // a label has wrapped when one piece of its text starts below another: any font size, no pixel limit
      const range = document.createRange();
      range.selectNodeContents(e);
      const text = e.matches("select") ? [] : [...range.getClientRects()];
      const r = e.getBoundingClientRect();
      const name = e.textContent!.slice(0, 30);
      if (r.left < 0 || r.right > innerWidth || r.top < 0 || r.bottom > header.getBoundingClientRect().bottom) out.push(`${name} is off screen`);
      if (text.some((a) => text.some((b) => a.top >= b.bottom - 1))) out.push(`${name} wraps`);
    }
    if (document.querySelector("main")!.getBoundingClientRect().top < header.getBoundingClientRect().bottom) out.push("header covers the canvas");
    if (document.documentElement.scrollHeight > innerHeight || document.documentElement.scrollWidth > innerWidth) out.push("the page scrolls");
    return out;
  });

async function fitsEveryWidth(page: Page, state: string) {
  for (const width of [1024, 1200, 1280, 1440, 1600]) {
    await page.setViewportSize({ width, height: 800 });
    expect.soft(await faults(page), `${state} at ${width}px`).toEqual([]);
    for (const button of ["Arrange ▾", "Bundle ▾"]) {
      const toggle = page.locator("header").getByRole("button", { name: button });
      await toggle.click();
      const box = (await page.locator("header [role=menu]").boundingBox())!;
      expect.soft(box.x, `${button} menu left, ${state} at ${width}px`).toBeGreaterThanOrEqual(0);
      expect.soft(box.x + box.width, `${button} menu right, ${state} at ${width}px`).toBeLessThanOrEqual(width);
      await toggle.click();
    }
  }
}

test("every header control stays on screen on a narrow window", async ({ page, request }) => {
  await copyDiagram(request, "ieee9", NAME);
  await openEditor(page);
  await pick(page, NAME);
  await page.getByRole("button", { name: "▶ Run live" }).click();
  await expect(page.locator(".pill.live")).toBeVisible();
  await fitsEveryWidth(page, "live run");

  await page.getByRole("button", { name: "■ Stop" }).click();
  await expect(page.locator(".pill.live")).toHaveCount(0);
  // the studio reports the first load error only, so one issue with a long block id is the widest pill
  const ops = [{ op: "add_block", id: "an_unwired_comparison_block_with_a_very_long_identifier", type: "compare", params: { op: ">" }, at: [0, 0] }];
  expect((await request.post(`/api/diagrams/${NAME}/ops`, { headers: json, data: { ops } })).ok()).toBeTruthy();
  await expect(page.locator("header .pill.warn")).toContainText("1 issue");
  await fitsEveryWidth(page, "a long issue");
});

const SMALL = [700, 414, 375, 320];

async function fitsSmall(page: Page, state: string, more = true) {
  for (const width of SMALL) {
    await page.setViewportSize({ width, height: 740 });
    const toggle = page.locator("header").getByRole("button", { name: "More" });
    // the header redraws after the resize: wait for the small one before measuring
    await expect(toggle).toHaveCount(more ? 1 : 0);
    expect.soft(await smallFaults(page), `${state} at ${width}px`).toEqual([]);
    if (!more) continue;
    await toggle.click();
    await expect(toggle).toHaveAttribute("aria-expanded", "true");
    expect.soft(await smallFaults(page), `${state}, More open at ${width}px`).toEqual([]);
    for (const sub of ["Arrange ▾", "Bundle ▾"]) {
      const button = page.locator("header").getByRole("button", { name: sub });
      if (!(await button.count())) continue;
      await button.click();
      expect.soft(await smallFaults(page), `${state}, ${sub} open at ${width}px`).toEqual([]);
      await button.click();
    }
    await toggle.click();
    await expect(toggle).toHaveAttribute("aria-expanded", "false");
  }
}

test("on a small screen the header fits: rare buttons are in the More menu", async ({ page, request }) => {
  test.setTimeout(180_000);
  await copyDiagram(request, "ieee9", NAME);
  await openEditor(page);
  await fitsSmall(page, "no diagram");
  // picked on a wide window: below 700px the side panels leave the canvas no width, which pick waits for
  await page.setViewportSize({ width: 1024, height: 740 });
  await pick(page, NAME);
  await expect(page.locator("header .pill.ok")).toBeVisible();
  await fitsSmall(page, "editor");

  const header = page.locator("header");
  const more = header.getByRole("button", { name: "More" });
  const lessons = header.getByRole("button", { name: "Lessons" });
  await expect(more).toHaveAttribute("aria-haspopup", "true");
  await expect(header.getByRole("button", { name: "▶ Run live" })).toBeVisible();
  await expect(lessons).toBeHidden();
  await more.click();
  for (const name of ["Undo", "Redo", "Validate", "Simulate", "Arrange ▾", "Show subsystems", "Bundle ▾", "New from template…", "Lessons", "Tutor", "Import…", "Toggle theme"])
    await expect(header.getByRole("button", { name, exact: true })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(lessons).toBeHidden();
  await expect(more).toBeFocused();
  await more.click();
  await page.locator("main").click({ position: { x: 5, y: 5 } });
  await expect(lessons).toBeHidden();
  // Escape closes a menu opened with a click that did not focus the button (Safari, Firefox on macOS)
  await more.evaluate((b: HTMLElement) => {
    (document.activeElement as HTMLElement).blur();
    b.click();
  });
  await expect(lessons).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(lessons).toBeHidden();
  // Escape in a submenu closes the submenu only
  await more.click();
  const arrange = header.getByRole("button", { name: "Arrange ▾" });
  await arrange.click();
  await page.keyboard.press("Escape");
  await expect(arrange).toHaveAttribute("aria-expanded", "false");
  await expect(arrange).toBeFocused();
  await expect(more).toHaveAttribute("aria-expanded", "true");
  const plcs = ["p1", "p2"].map((id) => ({ op: "add_block", id, type: "plc", params: { program: "" }, at: [0, 0] }));
  expect((await request.post(`/api/diagrams/${NAME}/ops`, { headers: json, data: { ops: plcs } })).ok()).toBeTruthy();
  const ladder = header.getByRole("button", { name: "Ladder ▾" });
  await ladder.click();
  await expect(header.getByRole("menuitem", { name: "p1" })).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(ladder).toHaveAttribute("aria-expanded", "false");
  await expect(ladder).toBeFocused();
  await expect(more).toHaveAttribute("aria-expanded", "true");
  await page.keyboard.press("Escape");
  await expect(lessons).toBeHidden();
  const gone = [{ op: "remove_block", id: "p1" }, { op: "remove_block", id: "p2" }];
  expect((await request.post(`/api/diagrams/${NAME}/ops`, { headers: json, data: { ops: gone } })).ok()).toBeTruthy();
  await expect(ladder).toHaveCount(0);
  // an item closes the menu and does its work; a dialog from a submenu is still drawn
  await more.click();
  await lessons.click();
  await expect(lessons).toBeHidden();
  await more.click();
  await expect(lessons).toHaveAttribute("aria-pressed", "true");
  await lessons.click();
  await more.click();
  await header.getByRole("button", { name: "Arrange ▾" }).click();
  await header.getByRole("menuitem", { name: "Geographic..." }).click();
  const dialog = page.getByRole("dialog");
  await expect(dialog).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);

  for (const name of ["Tutor", "Lessons", "Simulate"]) {
    await more.click();
    await header.getByRole("button", { name, exact: true }).click();
    await fitsSmall(page, name);
    await more.click();
    await header.getByRole("button", { name, exact: true }).click();
  }

  await header.getByRole("button", { name: "▶ Run live" }).click();
  await expect(page.locator(".pill.live")).toBeVisible();
  await fitsSmall(page, "live run");
  await more.click();
  await header.getByRole("button", { name: "Analyze" }).click();
  await fitsSmall(page, "Analyze");
  await more.click();
  await header.getByRole("button", { name: "Analyze" }).click();
  await header.getByRole("button", { name: "■ Stop" }).click();
  await expect(page.locator(".pill.live")).toHaveCount(0);

  const ops = [{ op: "add_block", id: "an_unwired_comparison_block_with_a_very_long_identifier", type: "compare", params: { op: ">" }, at: [0, 0] }];
  expect((await request.post(`/api/diagrams/${NAME}/ops`, { headers: json, data: { ops } })).ok()).toBeTruthy();
  await expect(header.locator(".pill.warn")).toContainText("1 issue");
  await fitsSmall(page, "a long issue");

  await header.getByRole("button", { name: "Range", exact: true }).click();
  await fitsSmall(page, "range", false);
  await expect(header.getByRole("button", { name: "Toggle theme" })).toBeVisible();
});

test("axe on the small header with More open, both themes", async ({ page }) => {
  await page.setViewportSize({ width: 375, height: 740 });
  await openEditor(page);
  const more = page.locator("header").getByRole("button", { name: "More" });
  for (const theme of ["one theme", "the other"]) {
    await more.click();
    const results = await new AxeBuilder({ page }).analyze();
    expect(results.violations.map((v) => ({ id: v.id, targets: v.nodes.map((n) => n.target.join(" ")) })), theme).toEqual([]);
    await page.getByRole("button", { name: "Toggle theme" }).click();
  }
});
