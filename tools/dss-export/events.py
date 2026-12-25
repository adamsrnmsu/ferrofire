"""events.py MASTER_DSS FEEDER_JSON OUT.events.json [--load-model1] [--sample-tags=N]: OpenDSS's answer after each panel event.

Starts from the same base state as export.py (pass the same --load-model1), applies each event from that base (tolerance
1e-8, controls off), records the node voltages and restores the base. An event may carry `pre`: writes applied and solved
first, so a reclose starts from the open state. Writes use the tag names of the feeder model. Each event's reference tags
go to OUT.event-tags.json, as changes from the feeder file's (every tag, or a fixed-seed sample of N). Run in ff-physics:22.04.
"""
import functools
import json
import os
import random
import re
import sys

import numpy as np

import export as ex

d = ex.d
FORMAT, VERSION = "ferrofire-feeder-events", 1
SEED = 1  # of the tag sample
QUANTITIES = ("voltage_", "current_", "real_power", "reactive_power")


def round_v(v):
    return [[float(f"{x.real:.10g}"), float(f"{x.imag:.10g}")] for x in v]


class Plant:
    """The OpenDSS circuit with the tag-level writes the feeder model accepts, and a way back to the base."""

    def __init__(self, feeder):
        self.base_n = len(feeder["nodes"]) - len(feeder["floating"])
        self.nodes = feeder["nodes"][: self.base_n]
        assert ex.node_order() == self.nodes, "node order differs from the feeder file"
        self.floating = len(feeder["floating"])
        self.regs = feeder["regulators"]
        self.taps = {(r["transformer"], r["winding"]): r["tap"] for r in self.regs}
        self.caps = {}
        for name in ex.element_names("capacitor"):
            ex.select("capacitor", name)
            self.caps[name] = list(d.Capacitors.States())
        self.touched = set()
        self.base_v = ex.node_voltages()
        self.conductors = {e["name"]: e["phase"] for e in feeder["elements"] if e["class"] == "line"}

    def write(self, tag, value):
        m = re.fullmatch(r"(transformer|shunt|branch)_(.+)\.(tap_setting_wdg(\d)|active(?:_p(\d))?)", tag)
        assert m, f"unknown write tag {tag}"
        cls, name, field, wdg, ph = m.groups()
        self.touched.add(tag.rsplit(".", 1)[0])
        if cls == "transformer":
            ex.select("transformer", name)
            d.Transformers.Wdg(int(wdg))
            d.Transformers.Tap(value)
        elif cls == "shunt":
            ex.select("capacitor", name)
            d.Capacitors.States([int(value)] * len(self.caps[name]))
        else:
            ex.select("line", name)
            k = 0 if ph is None else self.conductors[name].index(int(ph)) + 1
            (d.CktElement.Close if value else d.CktElement.Open)(1, k)

    def restore(self):
        for key in self.touched:
            cls, name = key.split("_", 1)
            if cls == "transformer":
                for (t, w), tap in self.taps.items():
                    if t == name:
                        ex.select("transformer", t)
                        d.Transformers.Wdg(w)
                        d.Transformers.Tap(tap)
            elif cls == "shunt":
                ex.select("capacitor", name)
                d.Capacitors.States(self.caps[name])
            else:
                ex.select("line", name)
                d.CktElement.Close(1, 0)
        self.touched.clear()
        ex.solve()
        back = np.abs(ex.node_voltages() - self.base_v).max()
        assert back < 1e-5 * np.abs(self.base_v).max(), f"the base state did not come back: {back:.3e} V"

    def voltages(self):
        assert ex.node_order() == self.nodes, "the node order changed"
        v = ex.node_voltages()
        assert np.isfinite(v).all(), "OpenDSS returned a non-finite voltage"
        return np.concatenate([v, np.zeros(self.floating, dtype=complex)])


def rounded(x):
    """To 4 decimals and 6 digits: the tests allow 1e-3 or 1e-4 relative, angles 0.01 degree."""
    x = float(f"{round(x, 4):.6g}")
    return int(x) if x.is_integer() else x


def event_tags(base, writes):
    """OpenDSS's tags now, those of `base` ([(name, rounded value)]) that differ from it: {position in `base`: value}.
    A line or capacitor written inactive is opened here, so OpenDSS still calls it Enabled(): its tags follow export.py's
    rule for a disabled element instead, `active` 0 and every quantity 0."""
    tags = ex.reference_tags()
    for item in (t.removesuffix(".active") for t, x in dict(writes).items() if t.endswith(".active") and not x):
        off = [n for n in tags if n.startswith(f"{item}.") and n.split(".")[1].startswith(QUANTITIES)]
        assert off, f"no tags of {item}"
        tags.update(dict.fromkeys(off + [f"{item}.active"], 0.0))
    return {i: rounded(tags[n]) for i, (n, x) in enumerate(base) if rounded(tags[n]) != x}


def run(plant, base, tag_rows, name, pre, writes):
    for tag, val in pre:
        plant.write(tag, val)
    if pre:
        ex.solve()
    for tag, val in writes:
        plant.write(tag, val)
    ex.solve()
    ev = {"name": name, "writes": [[t, float(x)] for t, x in writes], "v": round_v(plant.voltages())}
    if pre:
        ev["pre"] = [[t, float(x)] for t, x in pre]
    tag_rows.append({"name": name, "changed": event_tags(base, pre + writes)})
    plant.restore()
    return ev


def dead_count(v):
    return int((np.abs(v) < 1.0).sum())


def build(plant, feeder, run):
    events = []
    for r in plant.regs:
        for sign, label in ((1, "+1"), (-1, "-1")):
            tap = round(r["tap"] + sign * r["step"], 10)
            if r["min"] - 1e-9 <= tap <= r["max"] + 1e-9:
                tag = f"transformer_{r['transformer']}.tap_setting_wdg{r['winding']}"
                events.append(run(f"tap {r['transformer']} {label}", [], [(tag, tap)]))
    for name in plant.caps:
        tag = f"shunt_{name}.active"
        events.append(run(f"cap open {name}", [], [(tag, 0)]))
        events.append(run(f"cap close {name}", [(tag, 0)], [(tag, 1)]))
    switches = [e for e in feeder["elements"] if e["class"] == "line" and e["switch"] and e["enabled"]]
    dead = []
    for e in switches:
        tag = f"branch_{e['name']}.active"
        events.append(run(f"switch open {e['name']}", [], [(tag, 0)]))
        events.append(run(f"switch reclose {e['name']}", [(tag, 0)], [(tag, 1)]))
        dead.append(dead_count(np.array([complex(*x) for x in events[-2]["v"]])))
    for e in switches:
        p = min(p for p in e["phase"] if p)  # the lowest phase of the line (phase 1 on every three-phase switch)
        tag = f"branch_{e['name']}.active_p{p}"
        events.append(run(f"switch phase {p} open {e['name']}", [], [(tag, 0)]))
        events.append(run(f"switch phase {p} reclose {e['name']}", [(tag, 0)], [(tag, 1)]))
    if len(switches) >= 2:
        top = sorted(range(len(switches)), key=lambda i: -dead[i])[:2]  # stable: the earlier switch wins a tie
        names = [switches[i]["name"] for i in top]
        events.append(run(f"island {names[0]} + {names[1]}", [], [(f"branch_{n}.active", 0) for n in names]))
    return events


def dump(path, doc):
    with open(path, "w") as f:
        json.dump(doc, f, separators=(",", ":"), allow_nan=False)


def main(master, feeder_path, out, load_model1, sample):
    out = os.path.abspath(out)
    feeder = json.load(open(feeder_path))
    ex.prepare(master, load_model1)
    plant = Plant(feeder)
    names = sorted(feeder["reference"]["tags"])
    if sample:
        names = sorted(random.Random(SEED).sample(names, sample))
    base = [(n, rounded(feeder["reference"]["tags"][n])) for n in names]
    tag_rows = []
    events = build(plant, feeder, functools.partial(run, plant, base, tag_rows))
    doc = {"format": FORMAT, "version": VERSION, "feeder": feeder["name"], "events": events}
    dump(out, doc)
    tags_doc = {"format": "ferrofire-feeder-event-tags", "version": VERSION, "feeder": feeder["name"], "events": tag_rows}
    if sample:  # without "tags", the positions are into the feeder file's sorted reference tags
        tags_doc["tags"] = names
    tags_out = out.removesuffix(".events.json") + ".event-tags.json"
    assert tags_out != out, "OUT must end in .events.json"
    dump(tags_out, tags_doc)
    print(f"{out}: {len(events)} events; {tags_out}: {len(names)} tags per event")


if __name__ == "__main__":
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    assert len(args) == 3, __doc__
    sample = next((int(a.split("=")[1]) for a in sys.argv if a.startswith("--sample-tags=")), 0)
    main(os.path.abspath(args[0]), os.path.abspath(args[1]), args[2], "--load-model1" in sys.argv, sample)
