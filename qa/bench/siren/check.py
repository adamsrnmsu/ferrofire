"""Plays the wires of the SOAP rig for bennu's unchanged pybennu-siren and judges both directions (make siren-check, docs/siren.md).

Provider -> device: a value ferrofire publishes must show up as a write to the device's output pin (mw -> DAC0, breaker -> FIO4).
Device -> provider: a value this script puts on the device's input pin (AIN0, FIO6) must reach ferrofire through Siren's WRITE.
Times are unix ns from one clock: this script sets a clock at t0 and reads ferrofire's datagrams (pybennu's own Subscriber, as Siren does)
and the device log (writes.log) with the stamp they arrived at.
"""
import os
import random
import statistics
import sys
import threading
import time

from loguru import logger
from pybennu.distributed.client import Client
from pybennu.distributed.subscriber import Subscriber
import pybennu.distributed.swig._Endpoint as E

logger.remove()
HIL = os.environ.get("LJM_SHIM_DIR", "/tmp/hil")
N = int(os.environ.get("SAMPLES", "30"))
MW, BR = "generator-1_bus-243.mw", "branch-1_243-244.active"
V243, V244 = "bus-243.voltage", "bus-244.voltage"
fails = []


def check(ok, what):
    print(("ok: " if ok else "FAIL: ") + what, flush=True)
    if not ok:
        fails.append(what)


class Feed:
    """Time-stamped (ns, key, value) entries, appended by one thread, waited on by the main one."""

    def __init__(self):
        self.rows, self.lock = [], threading.Lock()

    def add(self, key, val):
        with self.lock:
            self.rows.append((time.time_ns(), key, val))

    def wait(self, key, match, t0, timeout=5.0):
        """First entry for `key` at or after t0 whose value satisfies `match`: (ns, value), else None."""
        end, i = time.time() + timeout, 0
        while time.time() < end:
            with self.lock:
                rows = self.rows[i:]
                i += len(rows)
            for ns, k, v in rows:
                if k == key and ns >= t0 and match(v):
                    return ns, v
            time.sleep(0.0002)
        return None


pub, dev = Feed(), Feed()


class Pub(Subscriber):
    def __init__(self, ep):
        Subscriber.__init__(self, ep)
        self.subscription_handler = self.on

    def on(self, msg):
        for p in msg.split(","):
            tag, _, val = p.partition(":")
            if tag in (MW, BR):
                pub.add(tag, val)


def tail_device():
    path, pos = f"{HIL}/writes.log", 0
    while True:
        try:
            with open(path) as f:
                f.seek(pos)
                text = f.read()
                text = text[:text.rfind("\n") + 1]  # Siren may be in the middle of the last line
                for line in text.splitlines():
                    ns, pin, val = line.split()
                    dev.rows.append((int(ns), pin, float(val)))
                pos += len(text)  # ASCII
        except FileNotFoundError:
            pass
        time.sleep(0.0002)


def pin(name, value):
    """Put a voltage (or 0/1) on an input pin, atomically, the way a wire changes."""
    with open(f"{HIL}/{name}.tmp", "w") as f:
        f.write(str(value))
    os.replace(f"{HIL}/{name}.tmp", f"{HIL}/{name}")


class Rep(Client):
    def __init__(self, ep):
        Client.__init__(self, ep)
        self.reply_handler = lambda d: setattr(self, "last", d.rstrip("\0"))  # every bennu reply ends with a NUL

    def read(self, tag):
        self.send("READ=" + tag)
        return self.last


def endpoint(s):
    e = E.new_Endpoint()
    E.Endpoint_str_set(e, s)
    return e


def stats(name, ms):
    ms = sorted(ms)
    q = lambda p: ms[min(len(ms) - 1, int(p * len(ms)))]
    print(f"latency {name}: n={len(ms)} min={ms[0]:.1f} p50={q(.5):.1f} p95={q(.95):.1f} p99={q(.99):.1f} max={ms[-1]:.1f} ms", flush=True)


def settle():
    time.sleep(1.0)  # let Siren's last poll see the pin


ip = os.environ["IP"]
Pub_ = Pub(endpoint(f"udp://{ip};239.0.0.1:40000"))
threading.Thread(target=Pub_.run, daemon=True).start()
threading.Thread(target=tail_device, daemon=True).start()
rep = Rep(endpoint("tcp://127.0.0.1:5555"))

# 0. Siren is up and has pushed what the wires say (FIO6=1, AIN0=4.2 V = 84 MW): both directions, once
t = time.time_ns() - int(60e9)
check(dev.wait("DAC0", lambda v: abs(v - 4.2) < 1e-3, t, 60) is not None, "Siren drove DAC0 = 4.2 V from the published 84 MW")
check(dev.wait("FIO4", lambda v: v == 1, t, 5) is not None, "Siren drove FIO4 = 1 from the published branch-1_243-244.active=true")
check(rep.read(BR) == "true" and abs(float(rep.read(MW)) - 84) < 1e-3, "ferrofire READ: breaker true, generator 84 MW after Siren's first poll")
settle()

# 1. provider -> device, analog: WRITE a new dispatch, time ferrofire's publish of it and Siren's DAC0 write
to_pub, to_dev = [], []
for _ in range(N):
    v = round(random.uniform(10, 90), 3)
    t0 = time.time_ns()
    rep.send(f"WRITE={MW}:{v}")
    p = pub.wait(MW, lambda x: abs(float(x) - v) < 1e-3, t0)
    d = p and dev.wait("DAC0", lambda x: abs(x - v / 20) < 1e-4, t0)
    if not d:
        check(False, f"{v} MW did not reach DAC0 (published: {bool(p)})")
        break
    to_pub.append((p[0] - t0) / 1e6)
    to_dev.append((d[0] - t0) / 1e6)
    time.sleep(random.uniform(0.02, 0.3))
else:
    check(True, f"{N} generator dispatches WRITTEN to ferrofire reached DAC0 as v/20 volts (0-100 MW to 0-5 V)")
    stats("ferrofire WRITE -> published", to_pub)
    stats("ferrofire WRITE -> device DAC0 (publish to device output)", to_dev)

# 2. device -> provider, analog: change AIN0, wait for ferrofire to publish (and READ) the new dispatch
lat = []
for _ in range(N):
    v = round(random.uniform(10, 90), 3)
    t0 = time.time_ns()
    pin("AIN0", v / 20)
    p = pub.wait(MW, lambda x: abs(float(x) - v) < 1e-3, t0)
    if not p:
        check(False, f"AIN0 = {v / 20:.4f} V never became {v} MW in ferrofire")
        break
    lat.append((p[0] - t0) / 1e6)
    time.sleep(random.uniform(0.0, 0.3))
else:
    check(abs(float(rep.read(MW)) - v) < 1e-3, f"READ {MW} = {v} after AIN0 changed {N} times")
    stats(f"device AIN0 -> ferrofire generator-1_bus-243.mw (Siren polls every {os.environ.get('POLL', '0.5')} s)", lat)
settle()

# 3. breaker, device -> provider: FIO6 low opens the line; the solve follows (bus 244 voltage moves), FIO4 follows the publish
v0 = float(rep.read(V244))
t0 = time.time_ns()
pin("FIO6", 0)
p = pub.wait(BR, lambda x: x == "false", t0)
check(p is not None and rep.read(BR) == "false", "FIO6 low: ferrofire branch-1_243-244.active went false")
end = time.time() + 3
while time.time() < end and abs(float(rep.read(V244)) - v0) < 1e-4:
    time.sleep(0.05)
v1 = float(rep.read(V244))
check(abs(v1 - v0) >= 1e-4, f"the solve followed the opened line: {V244} {v0:.5f} -> {v1:.5f} pu")
check(dev.wait("FIO4", lambda x: x == 0, t0) is not None, "ferrofire's published active=false came back out on FIO4 = 0")
t0 = time.time_ns()
pin("FIO6", 1)
check(pub.wait(BR, lambda x: x == "true", t0) is not None, "FIO6 high: the breaker closed again")
time.sleep(0.5)
check(abs(float(rep.read(V244)) - v0) < 1e-4, f"the solve followed the closed line: {V244} back to {v0:.5f} pu")
settle()

# 4. breaker latencies, both directions
up, down = [], []
M = max(2, N // 3 // 2 * 2)  # even: the line ends closed, FIO6 high, where Siren's state agrees with the model
for i in range(M):
    want = i % 2 == 0  # open, close, open ...
    t0 = time.time_ns()
    pin("FIO6", 0 if want else 1)
    p = pub.wait(BR, lambda x: x == ("false" if want else "true"), t0)
    if not p:
        check(False, "a breaker flip on FIO6 never reached ferrofire")
        break
    up.append((p[0] - t0) / 1e6)
    time.sleep(random.uniform(0.0, 0.3))
if len(up) == M:
    stats("device FIO6 -> ferrofire branch-1_243-244.active", up)
settle()
for i in range(M):
    want = i % 2 == 1  # state is closed here: open, close, ...
    t0 = time.time_ns()
    rep.send(f"WRITE={BR}:{'true' if want else 'false'}")
    p = pub.wait(BR, lambda x: x == ("true" if want else "false"), t0)
    d = p and dev.wait("FIO4", lambda x: x == (1 if want else 0), t0)
    if not d:
        check(False, "a breaker WRITE never reached FIO4")
        break
    down.append((d[0] - t0) / 1e6)
    time.sleep(random.uniform(0.02, 0.3))
else:
    stats("ferrofire WRITE of the breaker -> device FIO4", down)
    check(True, f"{len(up)} breaker flips in from the device and {len(down)} out to it")
sys.exit(1 if fails else 0)
