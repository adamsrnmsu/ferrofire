#!/usr/bin/env python3
"""spike_latest.py physics SIM | device LOOP CONFIG... : one federate of the `latest` spike (Task 6, bead ferrofire-rjf.6).

physics: a lockstep combination federate like `ferrofire run` today (period 0.1, uninterruptible), publishes tank/level = its own time
         each grant, reads endpoint tank/cmd, runs SIM simulated seconds and prints one JSON line: wall seconds, commands per sender and
         the delivery lag (physics time at receipt minus the sender's grant time carried in the payload).
device:  LOOP maxtime: request HELICS_TIME_MAXTIME each time (take early grants), period: request the next 0.1; one CONFIG = one
         federate; two CONFIGs = observer (values) plus source-only (messages) on two threads, the source-only one stepping by 0.1
         at most 1 s ahead of the observer. Per grant it reads the newest level, sends one message "<grant time>", and prints one JSON line: grants, newest
         level lag (grant time minus the level read), messages sent.
"""
import json
import sys
import threading
import time

import helics as h

MAX = h.HELICS_TIME_MAXTIME


def physics(sim):
    fed = h.helicsCreateCombinationFederateFromConfig("/helics/spike-physics.json")
    pub = h.helicsFederateGetPublicationByIndex(fed, 0)
    ep = h.helicsFederateGetEndpointByIndex(fed, 0)
    h.helicsFederateEnterExecutingMode(fed)
    t0 = time.time()
    got, lags, k = {}, {}, 0
    while k * 0.1 < sim:
        k += 1
        t = h.helicsFederateRequestTime(fed, round(k * 0.1, 6))
        h.helicsPublicationPublishDouble(pub, t)
        while h.helicsEndpointHasMessage(ep):
            m = h.helicsEndpointGetMessage(ep)
            src = m.source.split("/")[0]
            got[src] = got.get(src, 0) + 1
            lags.setdefault(src, []).append(round(t - float(m.data), 3))
    wall = time.time() - t0
    h.helicsFederateFinalize(fed)
    print(json.dumps({"role": "physics", "sim": sim, "wall": round(wall, 2), "speed": round(sim / wall, 2), "commands": got,
                      "min_cmd_lag": {s: min(v) for s, v in lags.items()}, "max_cmd_lag": {s: max(v) for s, v in lags.items()}}))


def step(fed, loop, now):
    return h.helicsFederateRequestTime(fed, MAX if loop == "maxtime" else round(now + 0.1, 6))


def device(loop, cfgs):
    feds = [h.helicsCreateCombinationFederateFromConfig(c) for c in cfgs]
    obs, out = feds[0], feds[-1]
    inp = h.helicsFederateGetInputByIndex(obs, 0)
    ep = h.helicsFederateGetEndpointByIndex(out, 0)
    for f in feds:
        h.helicsFederateEnterExecutingModeAsync(f)
    for f in feds:
        h.helicsFederateEnterExecutingModeComplete(f)
    st = {"grants": 0, "lags": [], "sent": 0, "last": 0.0, "level": 0.0}
    cv, done = threading.Condition(), [False]

    def observe():
        now, same = 0.0, 0
        while True:
            g = step(obs, loop, now)
            if g >= MAX / 2 or same >= 5:  # period mode never gets MAXTIME: 5 grants with the level stuck means the physics is gone
                break
            now = g
            lvl = h.helicsInputGetDouble(inp)
            same = same + 1 if lvl == st["level"] else 0
            with cv:
                st["grants"] += 1
                st["lags"].append(round(g - lvl, 3))
                st["last"], st["level"] = g, lvl
                if len(feds) == 1:
                    h.helicsEndpointSendBytes(ep, str(g).encode())
                    st["sent"] += 1
                cv.notify_all()
        with cv:
            done[0] = True
            cv.notify_all()

    th = threading.Thread(target=observe)
    th.start()
    if len(feds) == 2:  # the source-only federate steps on its own, at most 1 s of simulated time ahead of the observer (free-running
        # it would queue messages without bound; tied to the observer's grants it deadlocks the physics, which waits for it first)
        now = 0.0
        while True:
            with cv:
                cv.wait_for(lambda: done[0] or now + 0.1 <= st["last"] + 1.0 + 1e-9)
                if done[0]:
                    break
            now = h.helicsFederateRequestTime(out, round(now + 0.1, 6))
            h.helicsEndpointSendBytes(ep, str(now).encode())
            st["sent"] += 1
    th.join()
    for f in feds:
        h.helicsFederateFinalize(f)
    lags = sorted(st["lags"])
    print(json.dumps({"role": "device", "cfg": cfgs, "grants": st["grants"], "sent": st["sent"], "last_level": st["level"],
                      "median_level_lag": lags[len(lags) // 2] if lags else None, "max_level_lag": lags[-1] if lags else None}))


def judge(label, path, factor, period=0.1):
    """ok:/FAIL: lines for one candidate's output file (physics line plus device lines)."""
    rows = [json.loads(l) for l in open(path) if l.startswith("{")]
    ph = next((r for r in rows if r["role"] == "physics"), None)
    devs = [r for r in rows if r["role"] == "device"]
    bad = 0

    def chk(ok, what):
        nonlocal bad
        bad += not ok
        print(("ok:   " if ok else "FAIL: ") + label + ": " + what)

    if ph is None or len(devs) != 2:
        chk(False, "physics and two devices finished within the time limit (a deadlock if nothing printed): %s" % rows)
        return 1
    chk(ph["speed"] >= factor, "federation at %.1fx real time (need >= %gx)" % (ph["speed"], factor))
    chk(len(ph["commands"]) == 2 and min(ph["commands"].values()) > 0, "physics received commands from both devices: %s" % ph["commands"])
    chk(all(d["median_level_lag"] is not None and d["median_level_lag"] <= 2 * period and d["last_level"] >= ph["sim"] - 1 for d in devs),
        "devices saw the newest level: median lag %s, last level %s of %s" % ([d["median_level_lag"] for d in devs], [d["last_level"] for d in devs], ph["sim"]))
    d1 = [v for k, v in ph["min_cmd_lag"].items() if k.startswith("rtu1")]
    chk(bool(d1) and d1[0] >= 0.5 - 1e-6, "commands through the delay filter arrive >= 0.5 s late: %s" % ph["min_cmd_lag"])
    print("data: " + label + " " + json.dumps(ph))
    return bad


if sys.argv[1] == "judge":
    sys.exit(1 if judge(sys.argv[2], sys.argv[3], float(sys.argv[4])) else 0)
if sys.argv[1] == "physics":
    physics(float(sys.argv[2]))
else:
    device(sys.argv[2], sys.argv[3:])
