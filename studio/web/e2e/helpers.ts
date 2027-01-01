import { expect, type APIRequestContext, type Page } from "@playwright/test";

export const TOKEN = "e2e";
export const auth = { Authorization: `Bearer ${TOKEN}` };
// the server wants a JSON content type even on a DELETE with no body
export const json = { ...auth, "Content-Type": "application/json" };

/** The editor with the token in the address bar, as a person opens it; waits for the diagram list. */
export async function openEditor(page: Page) {
  await page.goto(`/?token=${TOKEN}`);
  await expect(page.getByLabel("Diagram", { exact: true })).toBeVisible();
  await expect(page.getByLabel("Diagram", { exact: true }).locator("option", { hasText: "ieee9" })).toHaveCount(1);
}

export async function pick(page: Page, name: string) {
  await page.getByLabel("Diagram", { exact: true }).selectOption(name);
  await expect(page.locator(".react-flow__renderer")).toBeVisible();
  await ready(page);
}

/** The canvas is usable: React Flow shows a block only once it has measured it (before that it is visibility:hidden, so a focus() or an event on it does nothing), then fits the view. */
async function ready(page: Page) {
  await expect.poll(() => page.evaluate(() => [...document.querySelectorAll<HTMLElement>(".react-flow__node")].every((n) => getComputedStyle(n).visibility !== "hidden"))).toBe(true);
  await settled(page, ".react-flow__viewport");
}

export const node = (page: Page, id: string) => page.locator(`.react-flow__node[data-id="${id}"]`);
export const handle = (page: Page, id: string, port: string) => node(page, id).locator(`.react-flow__handle[data-handleid="${port}"]`);

/** Stop a run if one goes, so one spec's run never leaks into the next. */
export async function stopRun(request: APIRequestContext, name: string) {
  await request.delete(`/api/diagrams/${name}/run`, { headers: json });
}

/** Delete a diagram through the API (no error if it is not there). */
export async function removeDiagram(request: APIRequestContext, name: string) {
  await request.delete(`/api/diagrams/${name}`, { headers: json });
}

export type Diagram = { blocks: { id: string; type: string }[]; wires: { from: string; to: string }[] };

/** Copy diagram `from` to a fresh `to` through the API (any old `to` is deleted first) and return it. */
export async function copyDiagram(request: APIRequestContext, from: string, to: string): Promise<Diagram> {
  await removeDiagram(request, to);
  const { diagram } = await (await request.get(`/api/diagrams/${from}`, { headers: auth })).json();
  expect((await request.post("/api/diagrams", { headers: json, data: { name: to, diagram } })).ok()).toBeTruthy();
  return diagram as Diagram;
}

/** Every node's rectangle on screen, by id. */
export const rects = (page: Page) =>
  page.evaluate(() =>
    Object.fromEntries(
      [...document.querySelectorAll<HTMLElement>(".react-flow__node")].map((n) => {
        const r = n.getBoundingClientRect();
        return [n.dataset.id!, [r.left, r.top, r.right, r.bottom]];
      }),
    ),
  );

/** Every node's CSS transform, by id. */
export const transforms = (page: Page): Promise<Record<string, string>> =>
  page.evaluate(() => Object.fromEntries([...document.querySelectorAll<HTMLElement>(".react-flow__node")].map((n) => [n.dataset.id!, n.style.transform])));

/** Wait (bounded) until the canvas stops moving: `sel` (default every node) has the same transforms on two reads in a row. */
export async function settled(page: Page, sel = ".react-flow__node") {
  const read = () =>
    page.evaluate((s) => JSON.stringify([...document.querySelectorAll<HTMLElement>(s)].map((n) => [n.dataset.id, n.style.transform])), sel);
  let last = "";
  await expect
    .poll(async () => {
      const now = await read();
      const same = now === last;
      last = now;
      return same;
    })
    .toBe(true);
}

/** Start a live run and wait until its plots are open: they make the canvas smaller, and a double-click in that moment misses its block. */
export async function runLive(page: Page) {
  await page.getByRole("button", { name: "▶ Run live" }).click();
  await expect(page.locator(".pill.live")).toBeVisible();
  await expect(page.getByRole("img", { name: "Analog tags" })).toBeVisible();
  let last = "";
  await expect
    .poll(async () => {
      const now = JSON.stringify(await rects(page));
      const same = now === last;
      last = now;
      return same;
    })
    .toBe(true);
}

/** A fresh diagram with one plc block `plc1` running an empty program `main`; returns once the studio has it. */
export async function plcDiagram(request: APIRequestContext, name: string) {
  await request.delete(`/api/diagrams/${name}`, { headers: json });
  const made = await request.post("/api/diagrams", { headers: json, data: { name } });
  expect(made.ok()).toBeTruthy();
  const ops = [
    { op: "add_block", id: "plc1", type: "plc", params: { program: "main" } },
    { op: "set_program", name: "main", program: { vars: [], rungs: [] } },
  ];
  const r = await request.post(`/api/diagrams/${name}/ops`, { headers: json, data: { ops, base_rev: ((await made.json()) as { rev: number }).rev } });
  expect(r.ok()).toBeTruthy();
}

/** The stored program `main` of a diagram. */
export async function program(request: APIRequestContext, name: string) {
  const d = (await (await request.get(`/api/diagrams/${name}`, { headers: auth })).json()) as { diagram: { programs: Record<string, unknown> } };
  return d.diagram.programs["main"];
}

/** What `validate` says about the program itself (the plc block's own check), not about unwired ports. */
export async function programIssues(request: APIRequestContext, name: string): Promise<string[]> {
  const v = (await (await request.post(`/api/diagrams/${name}/validate`, { headers: json })).json()) as { issues: { message: string; severity?: string }[] };
  return v.issues.filter((i) => i.severity !== "warning" && i.message.includes("plc1.main")).map((i) => i.message);
}

/** Open the ladder dialog of `plc1` in diagram `name`. */
export async function openLadder(page: Page, name: string) {
  await openEditor(page);
  await pick(page, name);
  await node(page, "plc1").click();
  await page.getByRole("button", { name: "Edit ladder", exact: true }).click();
  await expect(page.getByRole("application", { name: "Ladder editor" })).toBeVisible();
}

/** Small layout: what is wrong with the header, the More menu open or shut. */
export const smallFaults = (page: Page) =>
  page.evaluate(() => {
    const header = document.querySelector("header")!;
    const out: string[] = [];
    const shown = [...header.querySelectorAll("h1, select, button, a, .status")].filter((e) => e.checkVisibility({ visibilityProperty: true }));
    const panel = header.querySelector(".more-items");
    for (const e of shown) {
      const r = e.getBoundingClientRect();
      const name = e.getAttribute("aria-label") ?? e.textContent!.slice(0, 30);
      if (r.left < 0 || r.right > innerWidth + 0.5 || r.top < 0) out.push(`${name} is off screen`);
      // the menu scrolls inside itself when the screen is short, so only its box must end on screen
      if (!panel?.contains(e) && r.bottom > header.getBoundingClientRect().bottom + 0.5) out.push(`${name} is below the header`);
      if (e.matches("select, button, a") && (r.height < 40 || r.width < 40)) out.push(`${name} is ${r.width}x${r.height}, under 40px`);
    }
    if (panel?.checkVisibility({ visibilityProperty: true }) && panel.getBoundingClientRect().bottom > innerHeight) out.push("the menu ends below the screen");
    // two rows of 40px controls, their gap, padding and border
    if (header.getBoundingClientRect().height > 100) out.push(`header is ${header.getBoundingClientRect().height}px high`);
    if (document.documentElement.scrollWidth > innerWidth) out.push(`the page is ${document.documentElement.scrollWidth}px wide`);
    // main scrolls down on a phone, so a sideways overflow in it does not widen the page: look at it and at every control
    const main = document.querySelector("main")!;
    if (main.scrollWidth > main.clientWidth) out.push(`main is ${main.scrollWidth}px wide`);
    for (const e of document.querySelectorAll("main button, main select, main input, main summary, .toast")) {
      // the canvas pans, so its nodes may lie outside it
      if (e.closest(".react-flow__viewport") || !e.checkVisibility({ visibilityProperty: true })) continue;
      const r = e.getBoundingClientRect();
      if (r.left < -0.5 || r.right > innerWidth + 0.5) out.push(`${e.getAttribute("aria-label") ?? e.textContent!.slice(0, 30)} is cut off`);
    }
    return out;
  });

/** Open the tables that are folded under a result; waits for the first one. */
export async function unfold(page: Page) {
  const shut = page.locator("details.fold:not([open]) > summary:visible");
  await expect(page.locator("details.fold > summary:visible").first()).toBeVisible();
  while (await shut.count()) await shut.first().click();
}
