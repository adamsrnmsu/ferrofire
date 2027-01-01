import { execFileSync } from "node:child_process";
import * as fs from "node:fs";
import { expect, test, type Page } from "@playwright/test";
import { auth, json, openEditor } from "./helpers";

// The range is tests/fixtures/range/e2e, loaded by `make e2e-up` (studio --range): a provider, e2e-fd (live, control port
// 127.0.0.3:1340), e2e-dead (nothing listens; its config lists ghost.level, which the provider does not serve) and opc, an
// OPC UA gateway (`ferrofire opc`, control port 127.0.0.6:1340, OPC UA on 127.0.0.5:4840) that polls e2e-fd over Modbus.
// Everything runs on loopback in the ff-e2e container. A perl ZMTP client (fd-ask.pl) stands in for the terminal UI, and
// `ferrofire opc write` is the OPC UA client.
test.describe.configure({ mode: "serial" });

const FIX = "../../tests/fixtures/range";
const docker = (...a: string[]) => execFileSync("docker", ["exec", "ff-e2e", ...a], { encoding: "utf8" });
const ask = (line: string) => docker("perl", "/src/studio/web/e2e/fd-ask.pl", "127.0.0.3:1340", line).trim();
/** `ferrofire opc write` in the container: the OPC UA client of the gateway. It prints the status code. */
const opcWrite = (tag: string, v: number) => docker("/src/target-linux/release/ferrofire", "opc", "write", "--url", "opc.tcp://127.0.0.5:4840", tag, String(v));
/** Write coil 0 of e2e-fd (`var_start`) straight over Modbus (FC5), past the gateway. Prints the reply, an echo, as hex. */
const coilWrite = (on: boolean, from = "127.0.0.1") =>
  docker("perl", "-MIO::Socket::INET", "-e", `$s = IO::Socket::INET->new(PeerAddr => "127.0.0.3:5020", LocalAddr => "${from}") or die; syswrite $s, pack("H*", "00010000000601050000${on ? "FF00" : "0000"}"); sysread $s, $r, 99; print unpack("H*", $r)`);
const node = (page: Page, host: string) => page.locator(`.react-flow__node[data-id="${host}"]`);

test.afterEach(async ({ request }) => {
  await request.delete("/api/range/arm", { headers: json });
  await request.post("/api/range/disconnect", { headers: json, data: {} });
  expect((await request.post("/api/range/reload", { headers: json, data: {} })).ok()).toBeTruthy();
});

const probe = (...a: string[]) => docker("/src/target-linux/release/ferrofire", "probe", "--server", "tcp://127.0.0.2:5555", ...a);
/** Wait up to 10 s for the provider to say `motor=<on>`. */
const motorIs = (on: boolean) => {
  for (let i = 0; i < 50 && !probe("read", "motor").includes(`motor=${on}`); i++) execFileSync("sleep", ["0.2"], { encoding: "utf8" });
  return probe("read", "motor").trim();
};

/** Stop the motor through the provider, so the write that follows has an effect whatever an earlier run left. */
function motorOff() {
  probe("write", "--confirm", "start=false,stop=true");
  motorIs(false);
  probe("write", "--confirm", "stop=false");
}

async function openRange(page: Page) {
  await openEditor(page);
  await page.getByRole("button", { name: "Range", exact: true }).click();
  await expect(page.getByLabel("Range network")).toBeVisible();
}

/** The Connect button on the network: the empty write feed and the Node tab have one too. */
const connect = (page: Page) => page.locator(".canvas").getByRole("button", { name: "Connect", exact: true }).click();
/** The rows of the write feed for the start coil of e2e-fd, which calls it var_start. The feed shows the name of the provider. */
const startRows = (page: Page) => page.getByRole("region", { name: "Write feed" }).getByRole("listitem").filter({ has: page.getByTitle("e2e-fd calls it var_start") });

test("the hidden-hosts note is a plain line: no box, and a node is clickable at 390 px", async ({ page }) => {
  // ferrofire-02gf: the note sat in a Panel whose class "bottom" met the sheet rule `.bottom` (290 px, white)
  await page.route("**/api/range", async (route) => {
    const r = await route.fetch();
    await route.fulfill({ response: r, json: { ...(await r.json()), hidden: 4 } });
  });
  await page.setViewportSize({ width: 390, height: 844 });
  await openRange(page);
  const note = page.getByText("4 other hosts in the topology are not shown");
  await expect(note).toBeVisible();
  const box = await note.locator("xpath=..").evaluate((el) => ({ h: el.getBoundingClientRect().height, bg: getComputedStyle(el).backgroundColor }));
  expect(box.h).toBeLessThan(60);
  expect(box.bg).toBe("rgba(0, 0, 0, 0)");
  await node(page, "e2e-fd").click(); // no force: nothing covers it
});

test("a range of 200 hosts fits the view with no host on another", async ({ page }) => {
  // generated: 2 providers, 150 field devices, 30 on the scada side, 18 others
  const role = (i: number) => (i < 2 ? "provider" : i < 152 ? "fd-server" : i < 182 ? "hmi" : "plain");
  await page.route("**/api/range", async (route) => {
    const r = await route.fetch();
    const j = await r.json();
    const nodes = Array.from({ length: 200 }, (_, i) => ({ ...j.nodes[0], host: i === 2 ? "substation-north-feeder-protection-relay-000002" : `${role(i)}-${i}`, role: role(i) }));
    const edges = nodes.slice(2, 152).map((n, i) => ({ from: n.host, to: nodes[i % 2]!.host, kind: "provider" }));
    await route.fulfill({ response: r, json: { ...j, nodes, edges } });
  });
  await page.emulateMedia({ colorScheme: "dark" });
  await openRange(page);
  await expect(page.locator(".hnode")).toHaveCount(200);
  const view = (await page.getByLabel("Range network").boundingBox())!;
  await expect
    .poll(async () => {
      const b = await page.locator(".hnode").evaluateAll((els) => els.map((el) => el.getBoundingClientRect().toJSON() as DOMRect));
      const outside = b.filter((r) => r.left < view.x || r.right > view.x + view.width || r.top < view.y || r.bottom > view.y + view.height).length;
      const overlaps = b.filter((r, i) => b.slice(i + 1).some((q) => r.left < q.right && q.left < r.right && r.top < q.bottom && q.top < r.bottom)).length;
      return { outside, overlaps };
    })
    .toEqual({ outside: 0, overlaps: 0 });
  await page.screenshot({ path: "../../target/range-200.png" });
  const width = async () => (await page.locator(".hnode").first().boundingBox())!.width;
  const fitted = await width();
  await page.getByRole("button", { name: "Zoom In" }).click();
  await expect.poll(width).toBeGreaterThan(fitted);
});

test("the tag select in the Arm tab is light in the light theme", async ({ page }) => {
  await page.emulateMedia({ colorScheme: "light" });
  await openRange(page);
  await node(page, "e2e-fd").click();
  await page.getByRole("tab", { name: "Arm" }).click();
  const bg = await page.getByLabel("Tag to test").evaluate((el) => getComputedStyle(el).backgroundColor);
  const [r, g, b] = bg.match(/\d+/g)!.map(Number);
  expect((r! + g! + b!) / 3).toBeGreaterThan(200);
});

test("the stream reopens after it was closed, and the stale banner clears", async ({ page }) => {
  await page.addInitScript(() => {
    const Real = window.EventSource;
    const all: EventSource[] = [];
    (window as unknown as { streams: EventSource[] }).streams = all;
    window.EventSource = class extends Real {
      constructor(u: string | URL, o?: EventSourceInit) {
        super(u, o);
        all.push(this);
      }
    };
  });
  await openRange(page);
  const count = () => page.evaluate(() => (window as unknown as { streams: EventSource[] }).streams.length);
  expect(await count()).toBe(1);
  // what a browser does when it gives up on a stream: CLOSED, then an error event with no data
  await page.evaluate(() => {
    const es = (window as unknown as { streams: EventSource[] }).streams[0]!;
    es.close();
    es.dispatchEvent(new Event("error"));
  });
  await expect(page.getByRole("alert")).toContainText("Stream lost");
  await expect(page.getByRole("alert")).toHaveCount(0, { timeout: 10_000 });
  expect(await count()).toBe(2);
});

test("ingest of the ffarm64 range shows its hosts", async ({ page, request }) => {
  const read = (f: string) => fs.readFileSync(`${FIX}/ffarm64/${f}`, "utf8");
  const r = await request.post("/api/range", { headers: json, data: { scenario: read("ffarm64-scenario.yaml"), topology: read("ffarm64-topology.yaml") } });
  expect(r.ok()).toBeTruthy();
  const hosts: { host: string }[] = (await r.json()).nodes;
  expect(hosts.length).toBeGreaterThan(2);
  await openRange(page);
  for (const h of hosts) await expect(node(page, h.host)).toBeVisible();
});

test("connect shows green and red health, and the seeded drift", async ({ page }) => {
  await openRange(page);
  await connect(page);
  await expect(node(page, "e2e-fd")).toContainText("ok");
  await expect(node(page, "e2e-provider")).toContainText("ok");
  await expect(node(page, "e2e-dead")).toContainText("unreachable from Studio");
  await node(page, "e2e-dead").click();
  await page.getByRole("tab", { name: "Sync" }).click();
  const errors = page.getByRole("region", { name: "Tags the provider does not serve" });
  await expect(errors).toContainText("ghost.level");
  await expect(errors).toContainText("What to check");
  await expect(page.getByLabel("Sync summary")).toContainText("e2e-dead: 1 problem in 1 kind");
});

test("the side panel resizes with the keyboard, expands, collapses and keeps its width", async ({ page }) => {
  await openRange(page);
  await node(page, "e2e-fd").click();
  const panel = page.getByRole("complementary", { name: "Range panel" });
  const handle = page.getByRole("separator", { name: "Resize panel" });
  const width = async () => (await panel.boundingBox())!.width;
  await handle.focus();
  await page.keyboard.press("Home");
  expect(await width()).toBe(320);
  await page.keyboard.press("ArrowLeft");
  expect(await width()).toBe(344);
  await page.reload();
  await page.getByRole("button", { name: "Range", exact: true }).click();
  await expect(handle).toHaveAttribute("aria-valuenow", "344");
  await page.getByRole("button", { name: "Expand panel" }).click();
  expect(await width()).toBeGreaterThan(900);
  await page.getByRole("button", { name: "Restore panel size" }).click();
  await page.getByRole("button", { name: "Collapse panel" }).click();
  expect(await width()).toBeLessThan(80);
  await expect(page.getByLabel("Range network")).toBeVisible();
  await page.getByRole("button", { name: "Show panel" }).click();
  expect(await width()).toBe(344);
});

test("on a phone the panel is a bottom sheet", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await openRange(page);
  const panel = page.getByRole("complementary", { name: "Range panel" });
  const box = (await panel.boundingBox())!;
  expect(box.width).toBe(390);
  expect(box.y + box.height).toBe(844);
  expect(box.y).toBeGreaterThan(300);
  // no sideways scroll in the sheet (the header may hold long diagram names left by other specs)
  expect(await panel.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true);
});

test("a passing test shows a summary and one card for each step", async ({ page }) => {
  await openRange(page);
  await connect(page);
  await expect(node(page, "e2e-fd")).toContainText("ok");
  await node(page, "e2e-fd").click();
  await page.getByRole("tab", { name: "Test" }).click();
  await page.getByRole("button", { name: "Run test" }).click();
  // the fd of this range serves Modbus only: the click asks for a poll and no poll step comes
  await expect(page.getByLabel("Test summary")).toContainText("4 of 4 checks passed.");
  await expect(page.getByRole("complementary", { name: "Range panel" })).toContainText("room for one master");
  for (const t of ["Studio reaches the device", "The provider answers QUERY", "Every configured tag is served", "The device reports its status"]) {
    await expect(page.getByRole("region", { name: t })).toContainText("Pass");
  }
  await expect(page.getByRole("list", { name: "Endpoints" }).getByRole("listitem").first()).toContainText("ok");
});

test("a failing test keeps the later steps: not run steps say why, the missing tag has the help text", async ({ page }) => {
  await openRange(page);
  await connect(page);
  await expect(node(page, "e2e-fd")).toContainText("ok");
  await node(page, "e2e-dead").click();
  await page.getByRole("tab", { name: "Test" }).click();
  await page.getByRole("button", { name: "Run test" }).click();
  await expect(page.getByLabel("Test summary")).toContainText("checks passed. The main problem:");
  const reach = page.getByRole("region", { name: "Studio reaches the device" });
  await expect(reach).toContainText("Fail");
  await expect(reach.getByRole("list", { name: "Endpoints" })).toContainText("refused");
  const read = page.getByRole("region", { name: "Every configured tag is served" });
  await expect(read).toContainText("ghost.level");
  await expect(read).toContainText("What to check");
  const control = page.getByRole("region", { name: "The device reports its status" });
  await expect(control).toContainText("Not run: its endpoint did not accept a connection");
});

test("failing tags are grouped by element, never broken inside a name, and Copy report copies them", async ({ page, request, context }) => {
  await context.grantPermissions(["clipboard-read", "clipboard-write"]);
  const read = (f: string) => fs.readFileSync(`${FIX}/e2e/${f}`, "utf8");
  const many = [..."abcdefgh"].map((c, i) => `<analog><id>x${i}</id><name>bus-alert.f_${c}_mw</name></analog>`).join("");
  const dead = read("injects/override/e2e-dead_config.xml").replace("</input>", `${many}</input>`);
  const r = await request.post("/api/range", { headers: json, data: { scenario: read("scenario.yaml"), topology: read("topology.yaml"), configs: { "e2e-dead": dead, "e2e-fd": read("injects/override/e2e-fd_config.xml") } } });
  expect(r.ok()).toBeTruthy();
  await openRange(page);
  await connect(page);
  await expect(node(page, "e2e-fd")).toContainText("ok");
  await node(page, "e2e-dead").click();
  await page.getByRole("tab", { name: "Test" }).click();
  await page.getByRole("button", { name: "Run test" }).click();
  const card = page.getByRole("region", { name: "Every configured tag is served" });
  await expect(card).toContainText("bus-alert · 8 fields");
  const tag = card.locator("code.tagn", { hasText: "bus-alert.f_a_mw" });
  const box = (await tag.boundingBox())!;
  const lineHeight = await tag.evaluate((el) => parseFloat(getComputedStyle(el).lineHeight) || 20);
  expect(box.height).toBeLessThan(lineHeight * 1.6);
  await page.getByRole("button", { name: "Copy report" }).click();
  await expect(page.getByRole("status").filter({ hasText: "Copied" })).toBeVisible();
  const text = await page.evaluate(() => navigator.clipboard.readText());
  expect(text).toContain("Test of e2e-dead");
  expect(text).toContain("bus-alert.f_a_mw: the provider does not serve this tag");
  expect(text).toContain("Not run: its endpoint did not accept a connection");
});

// Before each test that writes: the feed fills again from the ledger of e2e-fd at each Connect.
test("send a value from the empty feed: it leads to the Node tab, Send arms in place, and the feed says sent by Studio", async ({ page, request }) => {
  motorOff();
  await openRange(page);
  const feed = page.getByRole("region", { name: "Write feed" });
  await expect(feed).toContainText("No writes seen yet");
  await feed.getByRole("button", { name: "Connect" }).click();
  await expect(node(page, "e2e-fd")).toContainText("ok");
  await feed.getByRole("button", { name: "Send a value" }).click();
  const sends = page.getByRole("region", { name: "Tags you can write" });
  await expect(sends).toContainText("start can write: 0 or 1");
  await expect(sends.getByLabel("New value of start")).toBeFocused();
  await sends.getByLabel("New value of start").selectOption("1");
  await sends.getByRole("button", { name: "Send start" }).click();
  const dlg = page.getByRole("dialog", { name: "Arm range writes" });
  await expect(dlg).toContainText("To send start = 1, arm e2e-fd first");
  await dlg.getByRole("button", { name: "Arm e2e for 5 min and send" }).click();
  await expect(sends.getByRole("status")).toContainText("Sent start = 1: was 0, reads 1 now.");
  expect(motorIs(true)).toBe("motor=true");
  const row = feed.getByRole("listitem").filter({ hasText: "sent by Studio" });
  await expect(row.first()).toContainText("applied", { timeout: 20_000 });
  await expect(row.first()).toContainText("motor");
  // armed now: the next one goes at once
  await sends.getByLabel("New value of start").selectOption("0");
  await sends.getByRole("button", { name: "Send start" }).click();
  await expect(sends.getByRole("status")).toContainText("Sent start = 0: was 1, reads 0 now.");
  const audit = JSON.stringify(await (await request.get("/api/range/audit", { headers: auth })).json());
  expect(audit).toContain("result=ok: was 0, reads 1 now");
});

test("arm, test the path, then a device write shows in the feed with a moved tag", async ({ page, request }) => {
  motorOff();
  await openRange(page);
  await connect(page);
  await expect(node(page, "e2e-fd")).toContainText("ok");
  await node(page, "e2e-fd").click();
  await page.getByRole("tab", { name: "Arm" }).click();
  await expect(page.getByRole("button", { name: "Test the path" })).toBeDisabled();
  await page.getByRole("button", { name: "Arm range writes" }).click();
  const dlg = page.getByRole("dialog", { name: "Arm range writes" });
  await expect(dlg.getByText("check passed")).toBeVisible();
  await dlg.getByRole("button", { name: "Arm e2e for 5 min" }).click();
  await expect(page.getByRole("status", { name: "Range writes armed" })).toBeVisible();
  await page.getByLabel("Tag to test").selectOption("start");
  // it waits 10 s after any other write of the tag, and the test before this one wrote it
  await expect(async () => {
    await page.getByRole("button", { name: "Test the path" }).click();
    await expect(page.getByText(/The path works: the provider took the write\. The tag still reads/)).toBeVisible({ timeout: 1_000 });
  }).toPass({ timeout: 20_000 });
  const audit = await (await request.get("/api/range/audit", { headers: auth })).json();
  expect(JSON.stringify(audit)).toContain("e2e-fd");
  // a write from "the terminal UI": BY= names the person, the ledger says acked
  expect(ask("BY=ryan;WRITE=var_start:true")).toContain("ACK=");
  const feed = page.getByRole("region", { name: "Write feed" });
  await expect(startRows(page).filter({ hasText: "by ryan" }).first()).toBeVisible({ timeout: 20_000 });
  await expect(feed).toContainText("applied", { timeout: 20_000 });
  await expect(feed).toContainText("Moved after the write");
  await expect(node(page, "e2e-fd")).toContainText("writing");
});

test("a stranger on a decoy shows on its node, in the feed and in the Node tab, also after a reload", async ({ page, request }) => {
  const read = (f: string) => fs.readFileSync(`${FIX}/e2e/${f}`, "utf8");
  const topology = read("topology.yaml").replace("    - general:\n        hostname: e2e-fd\n", '    - labels: { decoy: "true" }\n      general:\n        hostname: e2e-fd\n');
  const r = await request.post("/api/range", { headers: json, data: { scenario: read("scenario.yaml"), topology, configs: { "e2e-fd": read("injects/override/e2e-fd_config.xml") } } });
  expect(r.ok()).toBeTruthy();
  await openRange(page);
  await connect(page);
  const decoy = node(page, "e2e-fd");
  await expect(decoy).toContainText("ok");
  await expect(decoy).toContainText("decoy");
  coilWrite(false, "127.0.0.9");
  await expect(decoy).toContainText("contacted by", { timeout: 20_000 });
  const said = /127\.0\.0\.9 contacted the decoy e2e-fd by modbus, .*It wrote start = false/;
  const alert = page.getByRole("region", { name: "Write feed" }).getByRole("alert");
  await expect(alert).toContainText(said, { timeout: 20_000 });
  await page.reload();
  await openRange(page);
  await expect(alert).toContainText(said);
  // the gateway of this rig and Studio both come from 127.0.0.1: that is no stranger
  await expect(alert).not.toContainText("127.0.0.1 ");
  await alert.getByRole("listitem").filter({ hasText: said }).getByRole("button", { name: "e2e-fd" }).click();
  await expect(page.getByRole("complementary", { name: "Range panel" }).getByRole("list", { name: "Decoy alerts" })).toContainText(said);
});

test("a fresh page shows an applied write as applied, and on a phone the graph keeps room beside the feed", async ({ page }) => {
  // ferrofire-y5iv: the replay kept the first state (queued). ferrofire-o3ad: at 390 px the graph was about 100 px high.
  motorOff();
  await openRange(page);
  await connect(page);
  await expect(node(page, "e2e-fd")).toContainText("ok");
  expect(ask("BY=ryan;WRITE=var_start:true")).toContain("ACK=");
  const feed = page.getByRole("region", { name: "Write feed" });
  await expect(feed).toContainText("applied", { timeout: 20_000 });
  await page.setViewportSize({ width: 390, height: 844 });
  await page.reload();
  await openRange(page);
  await expect(startRows(page).first()).toBeVisible();
  await expect(feed).toContainText("applied");
  await expect(feed).not.toContainText("queued");
  const graph = (await page.getByLabel("Range network").boundingBox())!;
  expect(graph.height).toBeGreaterThanOrEqual(240); // about 100 before the fix
  const sheet = (await page.getByRole("complementary", { name: "Range panel" }).boundingBox())!;
  expect(sheet.y + sheet.height).toBe(844);
});

test("the impact plot toggles between since page open and server history, and keeps the choice", async ({ page, request }) => {
  // ferrofire-kxdw: the server keeps 120 s of each tag, so the plot is full on load
  motorOff();
  await openRange(page);
  await connect(page);
  await expect(node(page, "e2e-fd")).toContainText("ok");
  expect(ask("BY=ryan;WRITE=var_start:true")).toContain("ACK=");
  const feed = page.getByRole("region", { name: "Write feed" });
  await expect(feed).toContainText("applied", { timeout: 20_000 });
  await startRows(page).filter({ hasText: "applied" }).getByRole("button", { name: "start", exact: true }).first().click();
  const plot = page.getByRole("region", { name: "Impact of the write" });
  await expect(plot.getByRole("radio", { name: "Since page open" })).toBeChecked();
  await plot.getByRole("radio", { name: "Server history" }).check();
  // the tags that moved: motor, start, tank.level
  await expect(plot.locator("path.trace").nth(1)).toHaveAttribute("d", /^M/, { timeout: 10_000 });
  expect((await request.get("/api/range/history", { headers: auth })).ok()).toBeTruthy();
  await page.reload();
  await openRange(page);
  await startRows(page).filter({ hasText: "applied" }).getByRole("button", { name: "start", exact: true }).first().click();
  await expect(plot.getByRole("radio", { name: "Server history" })).toBeChecked();
});

test("a reload shows the bar when the server is armed, and no bar when it ran out", async ({ page, request }) => {
  const { id } = await (await request.get("/api/range", { headers: auth })).json();
  const arm = await request.post("/api/range/arm", { headers: json, data: { minutes: 5, ack: "e2e", hosts: ["e2e-fd"], range_id: id } });
  expect(arm.ok()).toBeTruthy();
  await openRange(page);
  const bar = page.getByRole("status", { name: "Range writes armed" });
  await expect(bar).toContainText("e2e-fd");
  // the countdown is the time left on the server clock: about 5 minutes, not a browser guess
  await expect(bar).toContainText(/[45]:\d\d/);
  await request.delete("/api/range/arm", { headers: json });
  await openRange(page);
  await expect(bar).toHaveCount(0);
});

test("the keyboard selects a host and moves between the tabs", async ({ page }) => {
  await openRange(page);
  await page.getByRole("button", { name: "e2e-fd", exact: true }).focus();
  await page.keyboard.press("Enter");
  await expect(page.getByRole("tab", { name: "Node", selected: true })).toBeVisible();
  await expect(page.getByRole("complementary", { name: "Range panel" })).toContainText("e2e-fd");
  await page.getByRole("tab", { name: "Node", selected: true }).focus();
  await page.keyboard.press("ArrowRight");
  await expect(page.getByRole("tab", { name: "Sync", selected: true })).toBeFocused();
  await page.keyboard.press("End");
  await expect(page.getByRole("tab", { name: "Arm", selected: true })).toBeFocused();
  await page.keyboard.press("ArrowRight"); // wraps
  await expect(page.getByRole("tab", { name: "Node", selected: true })).toBeFocused();
});

test("a block never goes hidden when the range state changes", async ({ page }) => {
  // ferrofire-lheb: a new node object had no measured size, so React Flow hid it until a resize that may not come
  await openRange(page);
  await expect(page.locator(".react-flow__node").first()).toBeVisible();
  await page.evaluate(() => {
    const w = window as unknown as { hid: number };
    w.hid = 0;
    new MutationObserver(() => {
      if ([...document.querySelectorAll<HTMLElement>(".react-flow__node")].some((n) => n.style.visibility === "hidden")) w.hid++;
    }).observe(document.querySelector(".react-flow__viewport")!, { subtree: true, attributes: true, attributeFilter: ["style"] });
  });
  for (let i = 0; i < 5; i++) {
    await node(page, "e2e-fd").click();
    await node(page, "e2e-dead").click();
  }
  await connect(page);
  await expect(node(page, "e2e-fd")).toContainText("ok");
  expect(await page.evaluate(() => (window as unknown as { hid: number }).hid)).toBe(0);
});

test("the arm dialog holds the focus, Escape closes it and the focus returns", async ({ page }) => {
  await openRange(page);
  await connect(page);
  await expect(node(page, "e2e-fd")).toContainText("ok");
  await page.getByRole("button", { name: "e2e-fd", exact: true }).click();
  await page.getByRole("tab", { name: "Arm" }).click();
  const opener = page.getByRole("button", { name: "Arm range writes" });
  await opener.focus();
  await page.keyboard.press("Enter");
  const dlg = page.getByRole("dialog", { name: "Arm range writes" });
  await expect(dlg).toBeVisible();
  await expect(dlg.getByRole("checkbox").first()).toBeFocused();
  // Tab never leaves the dialog
  for (let i = 0; i < 12; i++) {
    await page.keyboard.press("Tab");
    expect(await dlg.evaluate((d) => d.contains(document.activeElement))).toBe(true);
  }
  await page.keyboard.press("Escape");
  await expect(dlg).toHaveCount(0);
  await expect(opener).toBeFocused();
});

test("a dropped event stream shows a banner, and it goes when the stream is back", async ({ page }) => {
  // keep the page's EventSource, so the test can raise what the browser raises when the connection drops and when it is back
  await page.addInitScript(() => {
    const W = window as unknown as { __es: EventSource[]; EventSource: typeof EventSource };
    const Real = W.EventSource;
    W.__es = [];
    W.EventSource = class extends Real {
      constructor(u: string | URL, o?: EventSourceInit) {
        super(u, o);
        W.__es.push(this);
      }
    };
  });
  await openRange(page);
  const banner = page.getByRole("alert").filter({ hasText: "Stream lost" });
  await expect(banner).toHaveCount(0);
  await page.evaluate(() => (window as unknown as { __es: EventSource[] }).__es[0]!.dispatchEvent(new Event("error")));
  await expect(banner).toContainText("may be old");
  await page.evaluate(() => (window as unknown as { __es: EventSource[] }).__es[0]!.dispatchEvent(new Event("open")));
  await expect(banner).toHaveCount(0);
});

test("armed push of the config of e2e-fd: the device reports the new hash, and undo brings the old one back", async ({ page }) => {
  await openRange(page);
  await connect(page);
  await expect(node(page, "e2e-fd")).toContainText("ok");
  await node(page, "e2e-fd").click();
  await page.getByRole("tab", { name: "Arm" }).click();
  await page.getByRole("button", { name: "Arm range writes" }).click();
  const dlg = page.getByRole("dialog", { name: "Arm range writes" });
  await expect(dlg.getByText("check passed")).toBeVisible();
  await dlg.getByRole("button", { name: "Arm e2e for 5 min" }).click();
  await expect(page.getByRole("status", { name: "Range writes armed" })).toBeVisible();
  await page.getByRole("tab", { name: "Sync" }).click();
  const card = page.getByRole("region", { name: "Running config" });
  await expect(card).toContainText("The device runs another config than the file.");
  await page.getByRole("button", { name: "Push config" }).click();
  await expect(page.getByRole("group", { name: "Confirm push" })).toContainText("/tmp/e2e/live/e2e-fd.xml");
  await page.getByRole("button", { name: "Push to e2e-fd" }).click();
  await expect(page.getByText("The device reports the new hash.")).toBeVisible({ timeout: 20_000 });
  await expect(card).toContainText("The device runs the file that Studio has.");
  await page.getByRole("button", { name: "Undo last push" }).click();
  await page.getByRole("button", { name: "Undo on e2e-fd" }).click();
  await expect(card).toContainText("The device runs another config than the file.", { timeout: 20_000 });
  await expect(node(page, "e2e-fd")).toContainText("ok", { timeout: 20_000 });
});

// Last in the file: the write goes on to the start coil of e2e-fd and to the provider.
test("the OPC UA gateway shows its tags, live values and RTU edge, syncs, and an OPC UA write to it shows in the feed", async ({ page }) => {
  await openRange(page);
  const gw = node(page, "opc");
  await expect(gw).toContainText("OPC UA gateway");
  await expect(page.getByTestId("rf__edge-opc>e2e-fd")).toBeAttached();
  await gw.click();
  const panel = page.getByRole("complementary", { name: "Range panel" });
  const points = panel.getByRole("table", { name: "Points", exact: true });
  for (const t of ["e2e-fd.motor", "e2e-fd.level", "e2e-fd/status"]) await expect(points).toContainText(t);
  const operator = panel.getByRole("region", { name: "Tags an operator can write" });
  await expect(operator).toContainText("e2e-fd.start ends in e2e-fd as start");
  await expect(panel.getByRole("table", { name: "Endpoints" })).toContainText("tcp://127.0.0.5:4840");
  await connect(page);
  const connected = Date.now();
  await expect(gw).toContainText("ok");
  // the values come from the gateway control port (READ), keyed by host, not from the provider
  const value = (t: string) => points.getByRole("row").filter({ hasText: t }).first().getByRole("cell").nth(1);
  await expect(value("e2e-fd/status")).toHaveText("1");
  await page.getByRole("tab", { name: "Arm" }).click();
  await expect(panel).toContainText("takes writes on its OPC UA port");
  await page.getByRole("tab", { name: "Test" }).click();
  await page.getByRole("button", { name: "Run test" }).click();
  await expect(page.getByLabel("Test summary")).toContainText("2 of 2 checks passed.");
  await page.getByRole("tab", { name: "Node" }).click();
  // a real OPC UA client write. A write of the value a tag holds is a repeat and starts no watch (Store::put), and earlier tests leave
  // start true: 0, then 1, so one is real. The motor stops between them (after the 0, which e2e-fd passes on), so the 1
  // starts it
  expect(opcWrite("e2e-fd.start", 0)).toContain("Good");
  await expect(operator).toContainText("now 0");
  motorOff();
  // Studio must see the stop too: it reads the provider twice a second, and a stop and a start between two reads are no move
  await expect(value("e2e-fd.motor")).toHaveText("0", { timeout: 20_000 });
  expect(opcWrite("e2e-fd.start", 1)).toContain("Good");
  await expect(operator).toContainText("now 1");
  expect(motorIs(true)).toBe("motor=true");
  const rows = page.getByRole("region", { name: "Write feed" }).getByRole("listitem");
  const gwRow = rows.filter({ hasText: "e2e-fd.start" }).filter({ hasText: "opcua" });
  await expect(gwRow.first()).toContainText(/\sopc\s+opcua\s/, { timeout: 20_000 });
  await expect(gwRow.first()).toContainText("acked");
  // the gateway wrote the start coil of e2e-fd over Modbus: that ledger entry is the one whose effect is watched. The motor
  // was switched just before, and it is listed all the same (ferrofire-impw). It also comes back: the provider's datagram
  // reaches e2e-fd, the gateway polls it, and its own e2e-fd.motor row turns 1
  const fdRow = startRows(page).filter({ hasText: "modbus" }).filter({ hasText: "Moved after the write" });
  await expect(fdRow.first()).toContainText("applied", { timeout: 20_000 });
  await expect(fdRow.first()).toContainText("motor");
  await expect(value("e2e-fd.motor")).toHaveText("1", { timeout: 20_000 });
  // both ledgers have that write. The next one goes past the gateway: only the RTU has it. Studio cannot tell the source of a
  // direct write from the first 3 s after Connect, and it stays unknown (docs/studio.md "Where a write came from")
  await expect(gwRow.first()).toContainText("from the HMI");
  await expect(fdRow.first()).toContainText("from the HMI");
  await page.waitForTimeout(Math.max(0, connected + 5_000 - Date.now()));
  expect(coilWrite(false)).toBe("000100000006010500000000");
  const direct = startRows(page).filter({ hasText: "modbus" }).first();
  await expect(direct).toContainText("false", { timeout: 20_000 });
  await expect(direct).toContainText("no source", { timeout: 20_000 });
  await expect(fdRow.filter({ hasText: "= true" }).first()).toContainText("from the HMI");
});
