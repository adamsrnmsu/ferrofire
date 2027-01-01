// The questions of the Safety tab: examples that fit the model, and where a write lands on the canvas.
import type { Block, MarginAsk } from "./api";

/** Something that must never happen. `means` says it in words. */
export interface Rule { name: string; rule: string; means?: string }
export interface Case { name: string; ask: MarginAsk }

const RULES: Rule[] = [
  { name: "Lower gate", rule: "lock.height > 5.5 && lowergate.open", means: "it opens while the water in the lock is high" },
  { name: "Upper gate", rule: "lock.height < 14.5 && uppergate.open", means: "it opens while the water in the lock is low" },
  { name: "Both valves", rule: "lowervalve.open && uppervalve.open", means: "the upper water runs straight through the lock" },
  { name: "Lower gate", rule: "lower_gate.position > 0 && chamber.level > 6", means: "it opens while the water in the lock is high" },
  { name: "Upper gate", rule: "upper_gate.position > 0 && chamber.level < upper_pool.level - 1", means: "it opens while the water in the lock is low" },
  { name: "Both valves", rule: "fill_valve.position > 0 && empty_valve.position > 0", means: "the upper water runs straight through the lock" },
  { name: "Tank level", rule: "tank.level > 3.5", means: "the tank gets too full" },
  { name: "Pump", rule: "!pump.run", means: "it stops" },
  { name: "Tank level", rule: "tank.level > 0.9 && motor", means: "the motor still runs with the tank almost full" },
  { name: "Alarm", rule: "alarm", means: "it sounds" },
];
const CASES: Case[] = [
  { name: "The drain shuts while the pump runs", ask: { event: "drain.open=0", limit: "tank.level < 3.5", action: "pump.run=false", hmi_poll: 5 } },
  { name: "The same with a lower limit", ask: { event: "drain.open=0", limit: "tank.level < 3.2", action: "pump.run=false", hmi_poll: 5 } },
  { name: "The upper valve opens and the lock fills", ask: { event: "uppervalve.open=1", limit: "lock.height < 12", action: "uppervalve.open=0", hmi_poll: 5 } },
  { name: "The same with a lower limit", ask: { event: "uppervalve.open=1", limit: "lock.height < 8", action: "uppervalve.open=0", hmi_poll: 5 } },
  { name: "The river floods the upper pool", ask: { event: "river.inflow=2000", limit: "!dam.overtopping", action: "spillway.cmd=1", hmi_poll: 5 } },
  { name: "The motor starts and the tank fills", ask: { event: "start=true", limit: "tank.level < 0.8", action: "stop=true", hmi_poll: 2 } },
];

/** Whether the model has every tag that a rule, a write or a limit names. */
const fits = (tags: Set<string>, text: string) => (text.match(/[A-Za-z_][\w.-]*/g) ?? []).every((w) => tags.has(w) || w === "true" || w === "false");

/** At most four rules that fit the model: those of a plant it knows, then the load buses of its grid. */
export function rulesFor(tags: string[], blocks: Record<string, string>): Rule[] {
  const has = new Set(tags);
  const loads = [...new Set(Object.keys(blocks).flatMap((d) => (d.startsWith("load-") ? [d.slice(d.indexOf("_") + 1)] : [])))].filter((b) => blocks[b]);
  const grid = loads.map((b) => ({ name: b.replace("bus-", "Bus "), rule: `${blocks[b]}.voltage < 0.9`, means: "its voltage falls under 0.9 pu" }));
  return [...RULES.filter((r) => fits(has, r.rule)), ...grid].slice(0, 4);
}
export const casesFor = (tags: string[]): Case[] => {
  const has = new Set(tags);
  return CASES.filter((c) => [c.ask.event, c.ask.limit, c.ask.action].every((x) => fits(has, x)));
};

/** A rule cannot name a tag with a hyphen (it reads as minus), but the block behind the tag has the same value. */
export const spelled = (rule: string, blocks: Record<string, string>): string =>
  rule.replace(/[A-Za-z_]\w*-[\w-]+(?=\.)/g, (device) => blocks[device] ?? device);

/** The block that a write to `tag` lands on. */
export const blockOf = (tag: string, blocks: Record<string, string>, diagram: Block[]): string | undefined =>
  diagram.find((b) => b.params?.tag === tag)?.id ?? blocks[tag.slice(0, tag.lastIndexOf("."))];

/** `tank.level < 3.5` has a line on the plot at 3.5; a limit on more than one thing has none. */
export function limitLine(limit: string): { at: number; name: string } | undefined {
  const m = /^\s*[\w.-]+\s*[<>]=?\s*(-?\d+(?:\.\d+)?)\s*$/.exec(limit);
  return m ? { at: Number(m[1]), name: `limit ${m[1]}` } : undefined;
}
