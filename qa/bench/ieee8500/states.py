"""states.py OUT.md: the IEEE 8500 (Master-unbal.dss) in three states, side by side. Run by states.sh in ff-physics:22.04.

stock      OpenDSS as the case ships: static controls on, default tolerance, maxiterations 20 (Run_8500Node_Unbal.dss).
fixture    reference.tags of the feeder file: export.py's own default solve (controls on, maxiterations 15, repeated until
           converged), then controls off and a re-solve at 1e-8.
ferrofire  `ferrofire check data/models/ieee8500.yaml --steps 12000`: controls on, 600 s with no writes (states.sh).
"""
import itertools
import json
import os
import re
import sys

sys.path.insert(0, "/src/tools/dss-export")
import export as ex  # noqa: E402

d = ex.d
ROOT, OUT = "/src", os.path.abspath(sys.argv[1])
MASTER = f"{ROOT}/target/ieee8500/IEEETestCases/8500-Node/Master-unbal.dss"
VOLT = re.compile(r"bus_.*\.voltage_mag_p[123]$")
TAP = re.compile(r"transformer_(.*)\.tap_setting_wdg2$")
CAP = re.compile(r"shunt_.*\.active$")


def ferrofire_tags(path):
    out = {}
    with open(path) as f:
        head = next(f).strip()
        for line in f:
            name, value = line.rstrip("\n").rsplit("=", 1)
            out[name] = {"true": 1.0, "false": 0.0}.get(value) if value in ("true", "false") else float(value)
    return head, out


def stock():
    os.chdir(os.path.dirname(MASTER))
    ex.cmd("compile Master-unbal.dss")
    ex.cmd("set maxiterations=20")
    for calls in range(1, 11):
        d.Solution.Solve()
        if d.Solution.Converged():
            break
    assert d.Solution.Converged(), "stock solve did not converge"
    tags = ex.reference_tags()
    d.Solution.Solve()
    again = ex.reference_tags()
    moved = sum(tags[k] != again[k] for k in tags if TAP.match(k) or CAP.match(k))
    tol, mode = d.Solution.Convergence(), d.Solution.ControlMode()
    ex.cmd("set tolerance=1e-8 maxiterations=2000")  # controls still on: how much of a gap is the tolerance alone?
    ex.solve()
    return tags, calls, moved, tol, mode, ex.reference_tags()


with open(f"{ROOT}/target/ieee8500/ieee8500.feeder.json") as f:
    feeder = json.load(f)
regs = [f"transformer_{r['transformer']}.tap_setting_wdg2" for r in feeder["regulators"]]
head, ff = ferrofire_tags(f"{ROOT}/target/ieee8500-out/states-ferrofire.txt")
s, calls, moved, tol, mode, tight = stock()
states = {"stock": s, "fixture": feeder["reference"]["tags"], "ferrofire": ff}

caps = sorted(k for k in s if CAP.match(k))
volts = sorted(k for k in s if VOLT.match(k))
for name, t in states.items():
    missing = [k for k in volts + regs + caps if k not in t]
    assert not missing, f"{name} lacks {missing[:3]}"
live = [k for k in volts if any(t[k] > 0 for t in states.values())]
auto = [v for k, v in ff.items() if k.endswith(".auto")]


def substation(t, q):
    return sum(t[f"branch_ln5815900-1.{q}_power_src_p{k}"] for k in (1, 2, 3))


lines = [
    f"# IEEE 8500: stock OpenDSS, the fixture and ferrofire with controls on, {os.environ['DATE']}",
    "",
    "Made by `make ieee8500-states` (`qa/bench/ieee8500/states.sh`). Case: `Master-unbal.dss` (unbalanced load) from "
    f"dss-extensions/electricdss-tst at `{os.environ['SHA']}`. OpenDSS: `{d.Basic.Version().splitlines()[0].strip()}`.",
    "",
    "**No published IEEE result is compared here.** The 8500-Node folder that `make ieee8500-export` fetches holds the DSS "
    "input files and no solution file. Every number below is computed: two by OpenDSS and one by ferrofire.",
    "",
    "## The three states",
    "",
    "| state | who solves | controls | solve |",
    "|---|---|---|---|",
    f"| stock | OpenDSS | the case's own RegControl and CapControl, static control mode (ControlMode {mode}) | "
    f"tolerance {tol:g}, maxiterations 20, converged after {calls} `Solve` call(s); one more `Solve` moved {moved} taps or capacitors |",
    "| fixture | OpenDSS | off, after the export's own default solve chose taps and capacitors (controls on, maxiterations 15, "
    "repeated until converged) | tolerance 1e-8 (`tools/dss-export/export.py`, `reference.tags` of "
    "the feeder file) |",
    f"| ferrofire | ferrofire | on ({sum(auto):.0f} of {len(auto)} `auto` tags are 1), time mode | "
    f"`ferrofire check data/models/ieee8500.yaml`, snapshot at {head} s with no writes |",
    "",
    "ferrofire loads the taps and capacitors that the export's solve chose (from the feeder file). The fixture holds the same "
    "ones, and the table below shows that they equal the stock ones. Equal "
    "taps and capacitors therefore show that the controls hold that state (`capbank3` has no control, "
    "so its row says nothing about them). They do not show that ferrofire would find it "
    "from neutral taps. Tap changes under load steps are checked against OpenDSS in time mode by "
    "`controls_follow_opendss_time_mode_8500` (`tests/feeder.rs`, not run by this script).",
    "",
    "## Regulator taps and capacitors",
    "",
    "| tag | stock | fixture | ferrofire |",
    "|---|---|---|---|",
]
for k in regs + caps:
    lines.append(f"| `{k}` | " + " | ".join(f"{t[k]:.5f}" if TAP.match(k) else f"{t[k]:.0f}" for t in states.values()) + " |")
differ = sum(len({round(t[k], 5) for t in states.values()}) > 1 for k in regs + caps)
lines += [
    "",
    f"Devices that differ between the states (to 1e-5): {differ} of {len(regs)} regulators and {len(caps)} capacitors.",
    "",
    "## Bus voltages",
    "",
    f"`voltage_mag_p1` to `_p3` of every bus, per unit, {len(live)} values that are nonzero in at least one state.",
    "",
    "| state | lowest | highest | substation kW | substation kvar |",
    "|---|---|---|---|---|",
]
for name, t in states.items():
    v = [t[k] for k in live if t[k] > 0]
    lines.append(f"| {name} | {min(v):.6f} | {max(v):.6f} | {substation(t, 'real'):.3f} | {substation(t, 'reactive'):.3f} |")
lines += ["", "Substation power is the sum of `branch_ln5815900-1.*_power_src_p1` to `_p3` (the line the case meters).", "",
          "| pair | worst gap (pu) | at | mean gap (pu) |", "|---|---|---|---|"]
for a, b in itertools.combinations(states, 2):
    gaps = [abs(states[a][k] - states[b][k]) for k in live]
    worst = max(range(len(gaps)), key=gaps.__getitem__)
    lines.append(f"| {a} against {b} | {gaps[worst]:.3e} | `{live[worst]}` | {sum(gaps) / len(gaps):.3e} |")
tight_gap = max(abs(tight[k] - states["fixture"][k]) for k in live)
tight_moved = sum(abs(tight[k] - s[k]) > 1e-5 for k in regs + caps)
lines += ["", "One more run, to separate the tolerance from the control switch: the stock circuit, controls still on, solved again at "
          f"tolerance 1e-8. {tight_moved} taps or capacitors moved, and the worst voltage gap to the fixture is {tight_gap:.3e} pu."]
lines += ["", "`ferrofire check` prints 6 decimals, so a gap with ferrofire has 5e-7 pu of print rounding."]
with open(OUT, "w") as f:
    f.write("\n".join(lines) + "\n")
print("\n".join(lines))
