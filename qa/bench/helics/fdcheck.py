#!/usr/bin/env python3
"""fdcheck.py plain|delay|latest|behind|stall|kill: judge the field-device bench (rtu.xml on Modbus 5021/5022, physics tank-fed.yaml; run.sh starts them).

Raw Modbus/TCP (function 3 read, 6 write). Registers: 0 level (0..10 m), 1 command (0..1), 2 valve.open read back, 3 drain.open read
back, 4 the physics clock (0..600 s). rtu1 commands valve.open, rtu2 drain.open; each reads the other's tag back through the physics.
Latency = wall time from a Modbus write on one RTU to the changed read back on the other (write, grant, message, grant, publish, grant)."""
import socket
import struct
import subprocess
import sys
import time

mode = sys.argv[1]
bad = 0


def chk(ok, what):
    global bad
    bad += not ok
    print(("ok:   " if ok else "FAIL: ") + mode + ": " + what, flush=True)


class Rtu:
    def __init__(self, port):
        self.s, self.n = socket.create_connection(("127.0.0.1", port), timeout=5), 0

    def call(self, pdu):
        self.n += 1
        self.s.sendall(struct.pack(">HHHB", self.n, 0, len(pdu) + 1, 1) + pdu)
        h = self.s.recv(7)
        body = b""
        while len(body) < struct.unpack(">H", h[4:6])[0] - 1:
            body += self.s.recv(64)
        return body

    def read(self, addr):  # FC3, one register, 0..65535
        return struct.unpack(">H", self.call(struct.pack(">BHH", 3, addr, 1))[2:4])[0]

    def write(self, addr, raw):  # FC6
        self.call(struct.pack(">BHH", 6, addr, raw))


def connect(port):
    for _ in range(300):  # the device opens Modbus after the federation starts (broker waits for every federate)
        try:
            r = Rtu(port)
            if r.read(4) > 0:  # the physics clock has started
                return r
        except OSError:
            pass
        time.sleep(0.1)
    return None


r1, r2 = connect(5021), connect(5022)
chk(r1 is not None and r2 is not None, "both RTUs serve Modbus and a physics value reached them")
if bad:
    sys.exit(1)
lvl = lambda r: r.read(0) / 65535 * 10
clk = lambda r: r.read(4) / 65535 * 600

if mode in ("stall", "kill"):  # rtu1 stops answering HELICS; the physics is real time (physics-rt.json) and must carry on
    time.sleep(1)
    subprocess.run(["pkill", "-STOP" if mode == "stall" else "-KILL", "-f", "rtu1.xml"], check=True)  # no shell: -f would match it
    # 20 s after a kill: with the zmq core rtu2 got no new value after 6 to 12 s (docs/helics.md, A dead RTU)
    time.sleep(10 if mode == "stall" else 20)
    c1, w1 = clk(r2), time.time()
    time.sleep(5)
    c2, w2 = clk(r2), time.time()
    rate = (c2 - c1) / (w2 - w1)
    chk(0.85 <= rate <= 1.15, "rtu1 is gone and rtu2 serves a physics clock that follows the wall clock: %.2f simulated s per wall s (clock %.2f to %.2f)" % (rate, c1, c2))
    # drain.open starts at 0; register 3 is the physics's read back, not rtu2's own command
    r2.write(1, 65535)
    time.sleep(2)
    v = r2.read(3) / 65535
    chk(v > 0.9, "rtu1 is gone and an rtu2 command still reaches the physics: drain.open read back %.2f" % v)
    sys.exit(1 if bad else 0)

LATE_S = 5


def latency(src, dst_reg, dst, up):
    """Write 1.0 or 0.0 on src's command register; seconds until dst's read-back register shows it, None if not within 30 s: LOST.
    A command read back after more than LATE_S is only late."""
    t0 = time.time()
    src.write(1, 65535 if up else 0)
    while time.time() - t0 < 30:
        v = dst.read(dst_reg) / 65535
        if (v > 0.9) if up else (v < 0.1):
            return time.time() - t0
        time.sleep(0.01)
    return None


if mode == "behind":  # all three engines stop for 3 s (SIGSTOP) and fall behind the wall clock; each command is written right after SIGCONT
    sent, took = 0, []
    for n in range(12):
        src, reg, dst = ((r1, 2, r2), (r2, 3, r1))[n % 2]
        subprocess.run(["pkill", "-STOP", "-f", "ferrofire"], check=True)
        time.sleep(3)
        subprocess.run(["pkill", "-CONT", "-f", "ferrofire"], check=True)
        sent += 1
        t = latency(src, reg, dst, n // 2 % 2 == 0)
        if t is None:  # a clock that stands still here means the physics gets no more grants: nothing later can arrive either
            c = clk(r1)
            time.sleep(2)
            print("data: behind: command %d LOST; the physics clock went from %.1f to %.1f in 2 s" % (sent, c, clk(r1)), flush=True)
            break
        took.append(t)
    late = sum(t > LATE_S for t in took)
    chk(len(took) == sent and not late, "after a 3 s stall of all three: %d commands sent, %d read back from the physics, %d of them late (over %d s), %d lost; slowest %.2f s" % (sent, len(took), late, LATE_S, sent - len(took), max(took, default=0)))
    sys.exit(1 if bad else 0)

l0 = lvl(r1)
if mode == "latest":  # the physics is far ahead by now and moving fast: the level is anywhere in range, the two RTUs close together
    chk(0 <= l0 <= 10 and abs(l0 - lvl(r2)) < 1.0, "the physics level is served over Modbus by both RTUs: %.3f and %.3f" % (l0, lvl(r2)))
else:
    chk(2.0 <= l0 <= 3.0 and abs(l0 - lvl(r2)) < 0.3, "the physics level (init 2.5 m) is served over Modbus by both RTUs: %.3f and %.3f" % (l0, lvl(r2)))

time.sleep(1)
c1, w1 = clk(r1), time.time()
if mode == "latest":
    time.sleep(1)
    c2, w2 = clk(r1), time.time()
    rate = (c2 - c1) / (w2 - w1)
    # bound: pace latest must not hold the lockstep physics (period 0.1) to real time: at least 3 simulated s per wall s (the spike
    # saw 76x to 284x); the clock register saturates at 600 s, which counts as faster still (it started less than a minute ago)
    chk(rate >= 3 or c2 >= 599.9, "physics runs well ahead of real time: %.1f simulated s per wall s (clock %.2f to %.2f)" % (rate, c1, c2))
else:
    time.sleep(5)
    c2, w2 = clk(r1), time.time()
    rate = (c2 - c1) / (w2 - w1)
    # bound: the RTUs are real time with rt_lag/rt_lead 0.2, so over 5 s the physics clock must follow the wall clock within 15 percent
    chk(0.85 <= rate <= 1.15, "physics grants take their simulated time: %.2f simulated s per wall s (clock %.2f to %.2f)" % (rate, c1, c2))


lat = {(who, up): [] for who in ("valve", "drain") for up in (True, False)}  # per command and direction (up writes 1.0, down 0.0)
for i in range(3):
    for up in (True, False):
        before = lvl(r2)
        lat["valve", up].append(latency(r1, 2, r2, up))
        if up:
            time.sleep(2)
            if i == 0 and mode != "latest":  # a physics far ahead of real time has long since filled the tank
                # bound: valve.open 1 gives 0.5 m/s in, minus the outflow 0.2*sqrt(L) (tank-fed.yaml ODE); the level has drained to about 1 m by
                # now, so about 0.3 m/s over the 1.5 to 1.8 s the valve is effective before this read (the read-back latency and the 0.5 s filter
                # eat the rest of the 2 s): measured 0.54 plain, 0.46 delay. 0.3 to 0.7 pins the sign and excludes no valve effect (negative) and no outflow (1.0)
                chk(0.3 <= lvl(r2) - before <= 0.7, "the level rose by the ODE's net inflow with the valve open: %.3f from %.3f" % (lvl(r2), before))
        lat["drain", up].append(latency(r2, 3, r1, up))
        time.sleep(0.5)
allv = [x for v in lat.values() for x in v]
chk(None not in allv, "every Modbus write reached the physics and came back, none LOST (not within 30 s) (%s)" % lat)
if None in allv:
    sys.exit(1)
chk(max(allv) <= LATE_S, "no command was late (over %d s): slowest %.2f s" % (LATE_S, max(allv)))
med = lambda v: sorted(v)[len(v) // 2]
for up in (True, False):
    d = "up" if up else "down"
    mv, md = med(lat["valve", up]), med(lat["drain", up])
    print("data: %s %s median write-to-readback latency: rtu1 valve %.3f s, rtu2 drain %.3f s" % (mode, d, mv, md), flush=True)
    if mode != "delay":
        # bound: three grants of 0.1 s plus polling and scan jitter, so 1.5 s is generous; the two paths are alike within 0.15 s
        chk(max(lat["valve", up] + lat["drain", up]) < 1.5 and abs(mv - md) < 0.15, "without a filter both %s commands land within one grant of each other (%.3f vs %.3f s)" % (d, mv, md))
    else:
        # bound: the 0.5 s delay filter on rtu1's endpoint, plus at most one period (0.1 s) and one grant of jitter
        chk(0.3 <= mv - md <= 0.9, "the delay filter (0.5 s) on rtu1's endpoint delays its %s commands by %.3f s over rtu2's" % (d, mv - md))
sys.exit(1 if bad else 0)
