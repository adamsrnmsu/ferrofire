#!/usr/bin/env python3
"""baseline.py: bennu's unmodified OpenDSS provider (pybennu-power-solver, solver OpenDSS) on a feeder, timed from outside (ieee8500, ferrofire-1ij.4).

Runs in ff-physics:22.04. Starts provider_wrap.py (the provider plus four timers, see there), joins its publish group with a raw UDP
socket, then writes a load's `active` tag every --dt seconds for --seconds. The provider solves only on a WRITE and publishes every 2 s
from its own thread, so the loop times both: the write round trip is the solve step, the 2 s thread is the publish.

  python3 baseline.py --feeder /feeder/8500-Node/Master.dss --seconds 600 --dt 0.05 --out /out/baseline.json [--shim]

Writes <out> (JSON) and prints a summary. The report is written by report.py from that JSON.
"""
import argparse
import collections
import json
import multiprocessing
import os
import socket
import struct
import subprocess
import sys
import threading
import time

import zmq

HERE = os.path.dirname(os.path.abspath(__file__))
GROUP, PORT, SERVER = "239.0.0.1", 40000, "tcp://127.0.0.1:5555"


def pct(xs, p):
    xs = sorted(xs)
    return xs[min(len(xs) - 1, max(0, -(-len(xs) * p // 100) - 1))] if xs else None


def stats(xs):
    """n, p50, p99, max in milliseconds of a list of seconds."""
    if not xs:
        return {"n": 0, "p50_ms": None, "p99_ms": None, "max_ms": None}
    return {"n": len(xs), "p50_ms": pct(xs, 50) * 1e3, "p99_ms": pct(xs, 99) * 1e3, "max_ms": max(xs) * 1e3}


def capture(stop, conn, gap=0.5):
    """Own process (own GIL, so the write loop cannot starve it): join the publish group and fold every datagram into bursts.
    A burst is a run of datagrams with under `gap` s between them: one publish. Sends [bursts], socket drops at stop."""
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM, socket.IPPROTO_UDP)
    s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    s.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 1 << 26)
    s.bind(("", PORT))
    s.setsockopt(socket.IPPROTO_IP, socket.IP_ADD_MEMBERSHIP, struct.pack("4s4s", socket.inet_aton(GROUP), socket.inet_aton("0.0.0.0")))
    s.settimeout(0.2)
    bursts = []
    while not stop.is_set():
        try:
            d = s.recv(65535)
        except socket.timeout:
            continue
        t = time.monotonic()
        # ZMTP UDP framing: [group length][group][body]; every tag in the body ends with a comma
        if not bursts or t - bursts[-1]["t1"] > gap:
            bursts.append({"t0": t, "t1": t, "dg": 0, "bytes": 0, "tags": 0, "dg_max": 0})
        o = bursts[-1]
        o["t1"], o["dg"], o["bytes"], o["tags"] = t, o["dg"] + 1, o["bytes"] + len(d), o["tags"] + d.count(b",", 1 + d[0])
        o["dg_max"] = max(o["dg_max"], len(d))
    drops = None
    for line in open("/proc/net/udp").read().splitlines()[1:]:
        f = line.split()
        if f[1].endswith(":%04X" % PORT):
            drops = int(f[-1])
    conn.send((bursts, drops))


def udp_snmp():
    """The container's /proc/net/snmp Udp counters (InDatagrams, OutDatagrams, InErrors, RcvbufErrors, SndbufErrors ...)."""
    rows = [l.split() for l in open("/proc/net/snmp") if l.startswith("Udp:")]
    return dict(zip(rows[0][1:], map(int, rows[1][1:])))


def request(sock, msg):
    sock.send_string(msg + "\0")
    return sock.recv_string()


def wait_ready(sock, proc, timeout=300):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        if proc.poll() is not None:
            return None
        if sock.poll(0) == 0:
            sock.send_string("QUERY=\0")
        if sock.poll(2000):
            return sock.recv_string()
    return None


def scheme(tags):
    """Tag-name scheme from the live provider: class prefix -> count, fields, examples."""
    by = collections.defaultdict(lambda: {"tags": 0, "elements": set(), "fields": collections.Counter(), "examples": [], "regs": []})
    for t in tags:
        dev, _, field = t.partition(".")
        cls = dev.split("_", 1)[0]
        b = by[cls]
        b["tags"] += 1
        b["elements"].add(dev)
        b["fields"][field] += 1
        if dev not in b["examples"] and len(b["examples"]) < 3:
            b["examples"].append(dev)
        if dev not in b["regs"] and len(b["regs"]) < 3 and ("reg" in dev or "sw" in dev):
            b["regs"].append(dev)
    return {c: {"tags": b["tags"], "elements": len(b["elements"]), "fields": sorted(b["fields"]), "examples": b["examples"], "named_reg_or_sw": b["regs"]} for c, b in sorted(by.items())}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--feeder", required=True)
    ap.add_argument("--seconds", type=float, default=600)
    ap.add_argument("--dt", type=float, default=0.05)
    ap.add_argument("--out", required=True)
    ap.add_argument("--shim", action="store_true", help="BASELINE_SHIM=1: pad the far end's phase keys (see provider_wrap.py)")
    ap.add_argument("--maxiter", type=int, default=20, help="Set Maxiterations: the 8500 needs more than OpenDSS's default 15")
    a = ap.parse_args()
    os.makedirs(os.path.dirname(os.path.abspath(a.out)), exist_ok=True)
    work = os.path.dirname(os.path.abspath(a.out)) + "/work"
    os.makedirs(work, exist_ok=True)
    # the provider's case file: the feeder's own master, plus the one setting its solve needs; bennu code is not touched
    case = f"{work}/case.dss"
    open(case, "w").write(f"Redirect {a.feeder}\nSet Maxiterations={a.maxiter}\n")
    open(f"{work}/solver.ini", "w").write(
        f"[power-solver-service]\nsolver-type = OpenDSS\nserver-endpoint = {SERVER}\npublish-endpoint = udp://{GROUP}:{PORT}\ncase-file = {case}\njitter = disabled\n")
    times = f"{work}/prov_times.json"
    env = dict(os.environ, PROV_TIMES=times, BASELINE_SHIM="1" if a.shim else "0")
    res = {"feeder": a.feeder, "shim": a.shim, "dt_s": a.dt, "seconds": a.seconds}
    stop, (rx, tx) = multiprocessing.Event(), multiprocessing.Pipe(False)
    cap = multiprocessing.Process(target=capture, args=(stop, tx), daemon=True)
    cap.start()
    time.sleep(0.5)
    log = open(f"{work}/prov.out", "w")
    t_start = time.monotonic()
    proc = subprocess.Popen([sys.executable, f"{HERE}/provider_wrap.py", "-c", f"{work}/solver.ini", "start"], stdout=log, stderr=subprocess.STDOUT, env=env, cwd=work)
    z = zmq.Context().socket(zmq.REQ)
    z.setsockopt(zmq.LINGER, 0)
    z.connect(SERVER)
    q = wait_ready(z, proc)
    if q is None:
        log.flush()
        res["error"] = "provider did not come up"
        res["provider_tail"] = [l for l in open(f"{work}/prov.out").read().splitlines() if not l.startswith(("Updating", "swig"))][-12:]
        json.dump(res, open(a.out, "w"), indent=1)
        print("provider did not come up:\n" + "\n".join(res["provider_tail"]))
        return 1
    res["startup_s"] = time.monotonic() - t_start
    tags = q[4:].rstrip("\0").split(",")  # the reply ends in a NUL; left on, the last tag's field is a field of its own
    res["query_tags"] = len(tags)
    res["scheme"] = scheme(tags)
    # a load to toggle: any load_*.active
    target = next(t for t in tags if t.startswith("load_") and t.endswith(".active"))
    res["write_tag"] = target
    n_ok = n_err = 0
    rts, overruns = [], 0
    snmp0 = udp_snmp()
    t0 = time.monotonic()
    res["loop_start_mono"] = t0
    nxt, state = t0, True
    while time.monotonic() - t0 < a.seconds:
        nxt += a.dt
        state = not state
        s = time.monotonic()
        r = request(z, f"WRITE={target}:{'true' if state else 'false'}")
        e = time.monotonic()
        rts.append(e - s)
        if r.startswith("ACK"):
            n_ok += 1
        else:
            n_err += 1
            res.setdefault("write_errors", []).append(r[:200])
        if e > nxt:
            overruns += 1
        else:
            time.sleep(nxt - e)
    t1 = time.monotonic()
    time.sleep(2.5)  # the times file dumps every 2 s; the last publish may still be in flight when the provider stops (dropped below)
    proc.terminate()
    try:
        proc.wait(10)
    except subprocess.TimeoutExpired:
        proc.kill()
    pt = json.load(open(times))
    # only samples inside the loop (drop the startup solve, pack and publish)
    inside = {k: [d for st, d in v if st >= t0] for k, v in pt.items()}
    time.sleep(1)
    snmp1 = udp_snmp()
    res["udp_snmp_delta"] = {k: snmp1[k] - snmp0[k] for k in snmp0}
    stop.set()
    bursts, drops = rx.recv()
    # one publish = the bursts that start inside one Provider.publish call (a stalled sender can split a burst, so no gap rule)
    wins = [(st, st + d) for st, d in pt["publish"] if st >= t0]
    pubs = []
    for lo, hi in wins:
        mine = [b for b in bursts if lo - 0.05 <= b["t0"] <= hi + 0.05]
        if mine:
            pubs.append({"t0": min(b["t0"] for b in mine), "dg": sum(b["dg"] for b in mine), "bytes": sum(b["bytes"] for b in mine),
                         "tags": sum(b["tags"] for b in mine), "dg_max": max(b["dg_max"] for b in mine)})
    pub_gaps = [b["t0"] - a_["t0"] for a_, b in zip(pubs, pubs[1:])]
    res.update({
        "loop_s": t1 - t0, "writes": n_ok + n_err, "writes_ok": n_ok, "writes_err": n_err, "writes_late": overruns,
        "achieved_step_s": (t1 - t0) / max(1, n_ok + n_err),
        "write_rtt": stats(rts), "solve": stats(inside["solve"]), "step": stats(inside["step"]),
        "pack": stats(inside["pack"]), "publish": stats(inside["publish"]),
        "keeps_up": overruns == 0 and n_err == 0,
        "publishes": len(pubs), "publishes_short": sum(1 for p in pubs if p["tags"] != len(tags)), "capture_socket_drops": drops,
        "publish_period_s": {"p50": pct(pub_gaps, 50), "p99": pct(pub_gaps, 99), "max": max(pub_gaps) if pub_gaps else None},
        "tags_per_publish": stats_plain([p["tags"] for p in pubs]),
        "datagrams_per_publish": stats_plain([p["dg"] for p in pubs]),
        "bytes_per_publish": stats_plain([p["bytes"] for p in pubs]),
        "datagram_bytes_max": max((p["dg_max"] for p in pubs), default=None),
    })
    json.dump(res, open(a.out, "w"), indent=1)
    print(json.dumps({k: v for k, v in res.items() if k != "scheme"}, indent=1))
    return 0


def stats_plain(xs):
    return {"n": len(xs), "min": min(xs), "p50": pct(xs, 50), "max": max(xs)} if xs else {"n": 0}


if __name__ == "__main__":
    sys.exit(main())
