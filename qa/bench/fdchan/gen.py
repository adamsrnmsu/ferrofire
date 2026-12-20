#!/usr/bin/env python3
"""gen.py OUTDIR: configs and layouts of the field-device channel bench (fdchan). Stdlib only, deterministic.

Tags are fdmicro's layout (qa/bench/fdmicro/gen.py: probe, one counter per datagram, then 1 binary in 4 and analog), at T = 10, 50, 100, 1000 tags, 10 Hz.
Per T:
  T<t>.json                  the layout the harness reads
  T<t>-p<port>.xml           ONE <modbus-server> on <port> (the N-process stacks start one file per port, 502 .. 502+N-1)
  T<t>-N<n>-1p.xml           N <modbus-server>s on 502 .. 502+N-1 in one file (ferrofire one process; stock reads only the first)
Every server maps every tag the same way, so every channel serves the same values.
"""
import json, os, re, sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "fdmicro"))
import gen as fdmicro  # noqa: E402

TAGS, CHANNELS, HZ, BASE = (10, 50, 100, 1000), (2, 5, 10), 10, 502
SERVER = re.compile(r"<modbus-server>.*?</modbus-server>", re.S)


def servers(xml, ports, name):
    block = SERVER.search(xml).group(0)
    many = "\n            ".join(block.replace("tcp://0.0.0.0:502", f"tcp://0.0.0.0:{p}") for p in ports)
    return SERVER.sub(lambda _: many, xml).replace("<name>rtu-1</name>", f"<name>{name}</name>")


if __name__ == "__main__":
    out = sys.argv[1]
    os.makedirs(out, exist_ok=True)
    for t in TAGS:
        lay = fdmicro.layout(dict(n=t, kmax=t // 50 + 2, hz=HZ))
        json.dump(lay, open(f"{out}/T{t}.json", "w"), separators=(",", ":"))
        one = fdmicro.xml(lay, "mb")
        for k in range(max(CHANNELS)):
            open(f"{out}/T{t}-p{BASE + k}.xml", "w").write(servers(one, [BASE + k], f"rtu-{k + 1}"))
        for n in CHANNELS:
            open(f"{out}/T{t}-N{n}-1p.xml", "w").write(servers(one, [BASE + k for k in range(n)], "rtu-1"))
