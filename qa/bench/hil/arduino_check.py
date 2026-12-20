#!/usr/bin/env python3
"""arduino_check.py --uno HOST:PORT [--ferrofire-bin PATH | --ferrofire-host HOST] [--pwm] : the UNO Q loopback rig's measured check.

Wiring (examples/hardware/arduino/README.md): DAC0 (pin A0) to A2, D6 to D2 (or, with --pwm, the RC-filtered D10 to A2). It drives ferrofire on
data/models/hil-loopback.yaml with hardware enabled, through its REP port:
  analog:  DAC0 ramps 0.5 to 3.0 V in 0.25 V steps (up, then down, --reps times); after settling, the read-back on A2 must be within 2 %
           of the 3.3 V span (5 % with --pwm). The round trip is the time from the WRITE until A2 is within the same band.
  digital: D6 toggles --toggles times; D2 must follow within 3 scan periods (--period-ms each) at p99.
Prints p50 / p99 / max of both round trips and exits 1 on a miss. A true DAC's analog round trip has no pinned bound; it is reported.
ferrofire runs here (--ferrofire-bin, default the release build) with the UNO's endpoint written into a copy of the model, or elsewhere
(--ferrofire-host HOST: `ferrofire run data/models/hil-loopback.yaml` already running there, REP on --rep-port). Needs pyzmq."""
import argparse
import os
import re
import signal
import subprocess
import sys
import tempfile
import time

import zmq

SPAN = 3.3
STEPS = [0.5 + 0.25 * i for i in range(11)]  # 0.5 .. 3.0 V
HERE = os.path.dirname(os.path.abspath(__file__))


def pct(xs, p):
    xs = sorted(xs)
    return xs[min(len(xs) - 1, int(p / 100 * len(xs)))]


class Rep:
    def __init__(self, endpoint):
        self.s = zmq.Context.instance().socket(zmq.REQ)
        self.s.setsockopt(zmq.RCVTIMEO, 3000)
        self.s.setsockopt(zmq.LINGER, 0)
        self.s.connect(endpoint)

    def ask(self, req):
        self.s.send_string(req)
        rsp = self.s.recv_string().rstrip("\0")
        if not rsp.startswith("ACK="):
            raise RuntimeError(f"{req}: {rsp}")
        return rsp[4:]

    def read(self, tag):
        v = self.ask(f"READ={tag}")
        return {"true": 1.0, "false": 0.0}[v] if v in ("true", "false") else float(v)

    def write(self, tag, v):
        self.ask(f"WRITE={tag}:{v}")


def wait_for(fn, timeout):
    """Seconds until fn() is true (polling flat out), or None."""
    t0 = time.perf_counter()
    while True:
        if fn():
            return time.perf_counter() - t0
        if time.perf_counter() - t0 > timeout:
            return None
        time.sleep(0.0005)  # a REP read costs a round trip already; spinning flat out only steals the CPU from ferrofire and the fake


def analog(rep, a):
    tol = (0.05 if a.pwm else 0.02) * SPAN
    settle = 0.4 if a.pwm else 0.15
    errs, trips, bad = [], [], []
    rep.write("dac_volts", 0)
    time.sleep(0.3)
    for _ in range(a.reps):
        for v in STEPS + STEPS[-2::-1]:
            rep.write("dac_volts", v)
            t0 = time.perf_counter()
            dt = wait_for(lambda: abs(rep.read("a2_volts") - v) <= tol, 2.0)
            if dt is None:
                bad.append(f"{v:.2f} V: A2 never came within {tol:.3f} V")
                continue
            trips.append(dt)
            time.sleep(max(0.0, settle - (time.perf_counter() - t0)))
            errs.append(abs(rep.read("a2_volts") - v) / SPAN * 100)
    rep.write("dac_volts", 0)
    return errs, trips, bad


def digital(rep, a):
    trips, bad = [], []
    for i in range(a.toggles):
        want = i % 2 == 0
        rep.write("d6_set", int(want))
        dt = wait_for(lambda: (rep.read("d2_read") > 0.5) == want, 2.0)
        if dt is None:
            bad.append(f"toggle {i}: D2 never followed")
        else:
            trips.append(dt)
        time.sleep(0.1)
    rep.write("d6_set", 0)
    return trips, bad


def stats(xs, unit=1000.0):
    return f"p50 {pct(xs, 50) * unit:.1f} / p99 {pct(xs, 99) * unit:.1f} / max {max(xs) * unit:.1f} ms"


def start_ferrofire(a, errf):
    with open(os.path.join(HERE, "../../../data/models/hil-loopback.yaml")) as f:
        yaml = f.read()
    yaml = yaml.replace("127.0.0.1:5020", a.uno)
    yaml = re.sub(r"period_ms: \d+", f"period_ms: {a.period_ms}", yaml)
    tmp = tempfile.NamedTemporaryFile("w", suffix=".yaml", delete=False)
    tmp.write(yaml)
    tmp.close()
    p = subprocess.Popen([a.ferrofire_bin, "run", tmp.name, "--server", f"tcp://127.0.0.1:{a.rep_port}"], stderr=errf)
    return p, tmp.name


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--uno", required=True, help="the board's Modbus endpoint HOST:PORT (used when ferrofire runs here)")
    ap.add_argument("--ferrofire-bin", default=os.path.join(HERE, "../../../target-linux/release/ferrofire"))
    ap.add_argument("--ferrofire-host", help="ferrofire already runs on HOST (REP on --rep-port); then --uno and --period-ms only label the report")
    ap.add_argument("--rep-port", type=int, default=5555)
    ap.add_argument("--period-ms", type=int, default=20, help="the device scan period (default 20)")
    ap.add_argument("--pwm", action="store_true", help="the PWM fallback: 5 %% band and a longer settle")
    ap.add_argument("--reps", type=int, default=3)
    ap.add_argument("--toggles", type=int, default=100)
    a = ap.parse_args()
    proc = tmp = rep = None
    errf = tempfile.TemporaryFile("w+")  # not a pipe: nothing reads it until ferrofire fails, and a full pipe would block it
    try:
        if a.ferrofire_host:
            host = a.ferrofire_host
        else:
            host = "127.0.0.1"
            proc, tmp = start_ferrofire(a, errf)
        rep = Rep(f"tcp://{host}:{a.rep_port}")
        if wait_for(lambda: _ok(rep), 15.0) is None:
            print("FAIL: ferrofire never reported uno_ok (is the board's Modbus server up?)")
            if proc:
                proc.terminate()
                proc.wait(timeout=5)
                errf.seek(0)
                print(errf.read()[-500:])
            return 1
        errs, atrips, abad = analog(rep, a)
        dtrips, dbad = digital(rep, a)
    finally:
        if rep and a.ferrofire_host:  # a remote ferrofire keeps rewriting the last values, so an error must zero them here
            for tag in ("dac_volts", "d6_set"):
                try:
                    rep.write(tag, 0)
                except Exception:
                    pass
        if proc:
            proc.send_signal(signal.SIGTERM)  # a clean stop writes the safe values
            try:
                proc.wait(timeout=10)
            except subprocess.TimeoutExpired:
                proc.kill()
        if tmp:
            os.unlink(tmp)
    lim = 5.0 if a.pwm else 2.0
    d99 = 3 * a.period_ms / 1000
    print(f"ferrofire on {host}, board {a.uno}, scan {a.period_ms} ms, {'PWM + RC' if a.pwm else 'true DAC'}")
    print(f"analog read-back error: max {max(errs, default=99):.2f} % of span (limit {lim} %), {len(errs)} points")
    print(f"analog round trip (DAC0 write to A2 in band): {stats(atrips) if atrips else 'none'}")
    print(f"digital round trip (D6 to D2):                {stats(dtrips) if dtrips else 'none'}")
    fails = abad + dbad
    if errs and max(errs) > lim:
        fails.append(f"analog error {max(errs):.2f} % > {lim} %")
    if dtrips and pct(dtrips, 99) > d99:
        fails.append(f"digital p99 {pct(dtrips, 99) * 1000:.1f} ms > 3 scans ({d99 * 1000:.0f} ms)")
    if not errs or not dtrips:
        fails.append("no samples")
    for f in fails[:10]:
        print("FAIL:", f)
    print("PASS" if not fails else "FAIL")
    return 1 if fails else 0


def _ok(rep):
    try:
        return rep.read("uno_ok") > 0.5
    except Exception:
        return False


if __name__ == "__main__":
    sys.exit(main())
