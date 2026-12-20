#!/usr/bin/env python3
"""provider_wrap.py -c solver.ini start: run bennu's unmodified pybennu-power-solver with timers wrapped around it from outside.

It patches no bennu logic, only wraps four callables to time them, then calls the same entry point the console script does:
  solve   opendssdirect.Solution.Solve (the OpenDSS power flow alone)
  step    OpenDSS.__solve (Solve + the provider's __update of every element + __save_and_clear_circuit)
  pack    OpenDSS.__pack_message (deepcopy of every element + jitter + the message string)
  publish Provider.publish (chunking and the ZMQ send of one message)
Every sample is (monotonic start s, duration s). The lists are dumped as JSON to $PROV_TIMES every 2 s and on exit.
"""
import atexit
import json
import os
import threading
import time
from functools import wraps

import opendssdirect as dss
from pybennu.distributed.provider import Provider
from pybennu.providers.power.power_daemon import server
from pybennu.providers.power.solvers.opendss import OpenDSS

T = {"solve": [], "step": [], "pack": [], "publish": []}


def timed(name, fn):
    @wraps(fn)
    def run(*a, **k):
        t = time.monotonic()
        try:
            return fn(*a, **k)
        finally:
            T[name].append((t, time.monotonic() - t))
    return run


dss.Solution.Solve = timed("solve", dss.Solution.Solve)
OpenDSS._OpenDSS__solve = timed("step", OpenDSS._OpenDSS__solve)
OpenDSS._OpenDSS__pack_message = timed("pack", OpenDSS._OpenDSS__pack_message)
Provider.publish = timed("publish", Provider.publish)


def pad(fn):
    """BASELINE_SHIM=1: the provider's __get_voltcurpow_2_terminal returns per-phase dicts for the two ends of a branch or
    transformer, and its __update indexes the far end by the near end's phase keys. On the 8500's centre-tapped load
    transformers the two ends have different keys and __update dies with KeyError. The shim only adds the missing keys as
    zeros, from outside; no bennu code is edited."""
    @wraps(fn)
    def run(*a, **k):
        r = fn(*a, **k)
        if not isinstance(r, tuple) or len(r) != 2:
            return r
        w1, w2 = r
        for p in set(w1) | set(w2):
            w1.setdefault(p, [0.0] * 6)
            w2.setdefault(p, [0.0] * 6)
        return w1, w2
    return run


if os.environ.get("BASELINE_SHIM") == "1":
    OpenDSS._OpenDSS__get_voltcurpow_2_terminal = pad(OpenDSS._OpenDSS__get_voltcurpow_2_terminal)


def dump():
    out = os.environ.get("PROV_TIMES", "/tmp/prov_times.json")
    with open(out + ".tmp", "w") as f:
        json.dump({k: list(v) for k, v in T.items()}, f)
    os.replace(out + ".tmp", out)


def loop():
    while True:
        time.sleep(2)
        dump()


threading.Thread(target=loop, daemon=True).start()
atexit.register(dump)
if __name__ == "__main__":
    raise SystemExit(server())
