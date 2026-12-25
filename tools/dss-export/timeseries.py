"""timeseries.py MASTER_DSS OUT.json SCENARIO [--load-model1]: OpenDSS's taps and capacitor states, step by step, with its
controls in time mode (`controlmode=time stepsize=dt`, one solve per step) under load steps. The oracle of the ferrofire
regulator and capacitor controls; run in ff-physics:22.04 (export.sh).

Starts from export.py's base state. Line-drop compensation (R, X) is set to 0, as ferrofire does not model it. SCENARIO
is `ieee13`, `ieee123` or `ieee8500` below: extra DSS commands, dt, the number of steps and the load steps.
"""
import json
import os
import random
import sys

import export as ex

d = ex.d
FORMAT, VERSION = "ferrofire-feeder-controls", 1



def dense(seed, seconds):
    """Load steps a few seconds apart, so that they land on running timers."""
    r, t, out = random.Random(seed), 60.0, []
    while t < seconds - 60:
        out.append((round(t, 1), r.choice([0.0, 0.3, 0.6, 1.0])))
        t += 1 + 30 * r.random()
    return out


# (dt, steps, [(at second, share of the loads in service)], extra commands)
SCENARIOS = {
    # IEEE 13 and 123 have no CapControl: these add some, so the capacitor rules are checked on a small feeder too
    "ieee13": (0.1, 9000, [(100, 0.3), (320, 1.0), (500, 0.4), (540, 1.0), (700, 0.0)], [
        "new capcontrol.c1 capacitor=cap1 element=line.692675 terminal=1 type=kvar ptratio=1 ctratio=1 "
        "onsetting=100 offsetting=-250 voltoverride=y vmin=2300 vmax=2520 delay=30 delayoff=20 deadtime=60",
        "new capcontrol.c2 capacitor=cap2 element=line.684611 terminal=1 type=kvar ptratio=1 ctratio=1 "
        "onsetting=20 offsetting=-40 voltoverride=y vmin=2300 vmax=2520 delay=40 delayoff=25 deadtime=90"]),
    "ieee123": (0.1, 9000, [(100, 0.3), (320, 1.0), (500, 0.6), (700, 0.0)], [
        "new capcontrol.c83 capacitor=c83 element=line.l115 terminal=1 type=kvar ptratio=1 ctratio=1 "
        "onsetting=150 offsetting=-250 voltoverride=n delay=30 delayoff=20 deadtime=60"]),
    "ieee8500": (0.05, 12000, [(60, 0.3), (300, 1.0), (480, 0.6)], []),
    # all load off, then back: a regulator sits at its limit and has to reverse from there
    "ieee8500-limit": (0.05, 16000, [(40, 0.0), (250, 1.0), (500, 0.2), (700, 0.8)], []),
}
# a load step on the step where a timer is due, and many load steps (this seed starts a new timer while one a follow-up left still waits)
SCENARIOS["ieee13-due"] = (0.1, 3000, [(100, 0.3), (120.1, 1.0)], SCENARIOS["ieee13"][3])
SCENARIOS["ieee123-due"] = (0.1, 3000, [(100, 0.3), (115.1, 1.0)], SCENARIOS["ieee123"][3])
SCENARIOS["ieee123-dense"] = (0.1, 12000, dense(6, 1200), SCENARIOS["ieee123"][3])
for seed in range(1, 5):  # 8500: large load steps a few seconds apart, where a loose solve ends taps apart
    SCENARIOS[f"ieee8500-dense{seed}"] = (0.05, 12000, dense(seed, 600), [])


def loads_in_service(names, share):
    """The first `share` of the loads, spread evenly over the list (load k stays when the count of kept loads rises at k)."""
    return [int((k + 1) * share) > int(k * share) for k in range(len(names))]


def state(regs, caps):
    out = {}
    for c in regs:
        ex.select("transformer", c["transformer"])
        d.Transformers.Wdg(c["winding"])
        out[f"transformer_{c['transformer']}.tap_setting_wdg{c['winding']}"] = round(d.Transformers.Tap(), 8)
    for c in caps:
        ex.select("capacitor", c["capacitor"])
        out[f"shunt_{c['capacitor']}.active"] = float(d.Capacitors.States()[0])
    return out


def run(master, out, scenario, load_model1):
    out = os.path.abspath(out)
    dt, steps, load_steps, extra = SCENARIOS[scenario]
    ex.prepare(master, load_model1)
    for text in extra:
        ex.cmd(text)
    ex.cmd("batchedit regcontrol..* R=0 X=0")
    ex.solve()
    regs, caps = ex.reg_controls(), ex.cap_controls()
    names = ex.element_names("load")
    on = [True] * len(names)
    ex.cmd(f"set mode=duty number=1 stepsize={dt}s controlmode=time maxcontroliter=100")
    d.Solution.DblHour(-dt / 3600)  # step 0 is at time 0: ferrofire's first solve, before its first step
    last = state(regs, caps)
    doc = {"format": FORMAT, "version": VERSION, "scenario": scenario, "dt": dt, "steps": steps, "reg_controls": regs,
           "cap_controls": caps, "initial": last, "writes": [], "changes": []}
    at = {round(t / dt): share for t, share in load_steps}
    for k in range(steps + 1):
        if k in at:
            want = loads_in_service(names, at[k])
            for name, a, b in zip(names, on, want):
                if a != b:
                    ex.cmd(f"edit load.{name} enabled={'yes' if b else 'no'}")
                    doc["writes"].append([k, f"load_{name}.active", float(b)])
            on = want
        d.Solution.Solve()
        assert d.Solution.Converged(), f"step {k}: OpenDSS did not converge"
        now = state(regs, caps)
        doc["changes"] += [[k, tag, v] for tag, v in now.items() if v != last[tag]]
        last = now
    hours = d.Solution.DblHour()
    assert abs(hours * 3600 - steps * dt) < dt / 2, f"OpenDSS's clock is at {hours * 3600} s, not {steps * dt} s"
    with open(out, "w") as f:
        json.dump(doc, f, separators=(",", ":"), allow_nan=False)
    taps = sum("tap_" in tag for _, tag, _ in doc["changes"])
    print(f"{out}: {steps} steps of {dt} s, {len(regs)} regulator and {len(caps)} capacitor controls, "
          f"{taps} tap and {len(doc['changes']) - taps} capacitor changes")


if __name__ == "__main__":
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    assert len(args) == 3, __doc__
    run(os.path.abspath(args[0]), args[1], args[2], "--load-model1" in sys.argv)
