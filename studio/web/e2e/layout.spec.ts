import { expect, test, type APIRequestContext, type Page } from "@playwright/test";
import { auth, json, node, openEditor, pick } from "./helpers";

// one diagram, a copy of ieee9 so the other specs keep their layout
test.describe.configure({ mode: "serial" });
const NAME = "arranged9";

async function copyIeee9(request: APIRequestContext) {
  await request.delete(`/api/diagrams/${NAME}`, { headers: json });
  const { diagram } = await (await request.get("/api/diagrams/ieee9", { headers: auth })).json();
  expect((await request.post("/api/diagrams", { headers: json, data: { name: NAME, diagram } })).ok()).toBeTruthy();
  return diagram as { blocks: { id: string; type: string }[] };
}

/** Every node's rectangle on screen, by id. */
const rects = (page: Page) =>
  page.evaluate(() =>
    Object.fromEntries(
      [...document.querySelectorAll<HTMLElement>(".react-flow__node")].map((n) => {
        const r = n.getBoundingClientRect();
        return [n.dataset.id!, [r.left, r.top, r.right, r.bottom]];
      }),
    ),
  );
const transforms = (page: Page) =>
  page.evaluate(() => Object.fromEntries([...document.querySelectorAll<HTMLElement>(".react-flow__node")].map((n) => [n.dataset.id!, n.style.transform])));

test.afterEach(async ({ request }) => {
  await request.delete(`/api/diagrams/${NAME}`, { headers: json });
});

test("arrange one-line, then undo", async ({ page, request }) => {
  const d = await copyIeee9(request);
  const buses = d.blocks.filter((b) => b.type === "bus").map((b) => b.id);
  await openEditor(page);
  await pick(page, NAME);
  await expect(node(page, buses[0]!)).toBeVisible();
  const before = await transforms(page);

  await page.getByRole("button", { name: /^Arrange/ }).click();
  await page.getByRole("menuitem", { name: "One-line" }).click();
  await expect(page.locator(".toast", { hasText: `Arranged` })).toBeVisible();
  await expect(page.locator(".node.bar")).toHaveCount(buses.length);
  await expect.poll(async () => JSON.stringify(await transforms(page))).not.toBe(JSON.stringify(before));
  // let the fit settle (the rectangles stop moving), then no two rectangles may meet
  let last = "";
  await expect.poll(async () => {
    const now = JSON.stringify(await rects(page));
    const same = now === last;
    last = now;
    return same;
  }).toBe(true);
  const r = Object.entries(await rects(page));
  expect(r.length).toBe(d.blocks.length);
  for (const [i, [a, p]] of r.entries()) {
    for (const [b, q] of r.slice(i + 1)) {
      const apart = p[2]! <= q[0]! || q[2]! <= p[0]! || p[3]! <= q[1]! || q[3]! <= p[1]!;
      expect(apart, `${a} meets ${b}`).toBe(true);
    }
  }

  await page.locator(".toast .undo").click();
  await expect.poll(async () => JSON.stringify(await transforms(page))).toBe(JSON.stringify(before));
  await expect(page.locator(".toast .undo")).toHaveCount(0);
});

test("an MCP arrange moves the canvas live", async ({ page, request }) => {
  await copyIeee9(request);
  await openEditor(page);
  await pick(page, NAME);
  const before = await transforms(page);
  const { rev } = await (await request.get(`/api/diagrams/${NAME}`, { headers: auth })).json();
  const r = await request.post("/mcp", {
    headers: { ...json, Accept: "application/json, text/event-stream" },
    data: { jsonrpc: "2.0", id: 1, method: "tools/call", params: { name: "arrange_diagram", arguments: { name: NAME, layout: "layered", base_rev: rev } } },
  });
  expect(r.ok()).toBeTruthy();
  expect(await r.text()).toContain("moved");
  await expect.poll(async () => JSON.stringify(await transforms(page))).not.toBe(JSON.stringify(before));
});

test("show kinds draws one box per group", async ({ page, request }) => {
  const d = await copyIeee9(request);
  const registry: { name: string; group: string }[] = await (await request.get("/api/blocks", { headers: auth })).json();
  const groups = new Set(d.blocks.map((b) => registry.find((t) => t.name === b.type)!.group));
  await openEditor(page);
  await pick(page, NAME);
  await expect(page.locator(".kind")).toHaveCount(0);
  await page.getByRole("button", { name: "Show kinds" }).click();
  await expect(page.locator(".kind")).toHaveCount(groups.size);
  // each box encloses its group's blocks
  const boxes = await page.evaluate(() => {
    const rect = (e: Element) => e.getBoundingClientRect();
    const subs = [...document.querySelectorAll(".kind")].map(rect);
    const nodes = [...document.querySelectorAll(".react-flow__node")].map(rect);
    return subs.map((s) => nodes.filter((n) => n.left >= s.left - 1 && n.right <= s.right + 1 && n.top >= s.top - 1 && n.bottom <= s.bottom + 1).length);
  });
  expect(boxes.reduce((a, b) => a + b, 0)).toBeGreaterThanOrEqual(d.blocks.length);
  await page.getByRole("button", { name: "Show kinds" }).click();
  await expect(page.locator(".kind")).toHaveCount(0);
});

test("a bus drawn as a bar keeps its voltage handle and the wire on it", async ({ page, request }) => {
  const d = await copyIeee9(request);
  const bus = d.blocks.find((b) => b.type === "bus")!.id;
  const ops = [
    { op: "add_block", id: "probe", type: "compare", at: [0, 0] },
    { op: "connect", from: `${bus}.voltage`, to: "probe.in1" },
  ];
  expect((await request.post(`/api/diagrams/${NAME}/ops`, { headers: json, data: { ops } })).ok()).toBeTruthy();
  await openEditor(page);
  await pick(page, NAME);
  await expect(node(page, bus).locator('.react-flow__handle[data-handleid="voltage"]')).toHaveCount(1);
  await expect(page.locator(`.react-flow__edge[data-id="${bus}.voltage->probe.in1"]`)).toHaveCount(1);
});
