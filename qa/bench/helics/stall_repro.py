#!/usr/bin/env python3
"""stall_repro.py [PHYSICS_JSON [RTU1_JSON [SECONDS]]]: the late or lost command of docs/helics.md ("RTUs that fall behind") with plain
HELICS federates and no ferrofire (ferrofire-o2so; HELICS issue 2924). Run it in the bench image:

  docker run --rm --init -v "$PWD/qa/bench/helics:/helics:ro" ff-physics:22.04 python3 /helics/stall_repro.py physics.json rtu1-delay.json

One broker, a physics and two RTUs, each its own process with the call order of ferrofire's. Again and again for SECONDS (50): stop all
three (SIGSTOP) for 3 s, continue them, send one command, time it until the physics has it. The first command that takes over 5 s ends the
run (LOST: not within 30 s); then the time state of every core and federate is written to /tmp/stall.json. Exit 1 on a late or lost command."""
import json
import math
import os
import signal
import subprocess
import sys
import time

import helics as h

HERE, PERIOD = os.path.dirname(os.path.abspath(__file__)), 0.1


def federate(name, config):
    fed = h.helicsCreateCombinationFederateFromConfig(os.path.join(HERE, config))
    ep, physics = h.helicsFederateGetEndpointByIndex(fed, 0), name == "tank"
    if not physics:
        h.helicsFederateSetFlagOption(fed, h.helics_flag_realtime, True)
    h.helicsFederateEnterExecutingMode(fed)
    granted, n, last = 0.0, 0, ""
    while granted < 9e9:
        if physics:
            while h.helicsEndpointHasMessage(ep):
                with open("/tmp/got", "a") as f:
                    f.write(h.helicsMessageGetString(h.helicsEndpointGetMessage(ep)) + "\n")
            for i in range(4):
                h.helicsPublicationPublishDouble(h.helicsFederateGetPublicationByIndex(fed, i), granted)
            n += 1
            target = n * PERIOD
        else:
            for i in range(4):
                h.helicsInputGetDouble(h.helicsFederateGetInputByIndex(fed, i))
            cmd = open(f"/tmp/{name}.cmd").read()
            if cmd != last:
                last = cmd
                h.helicsEndpointSendBytes(ep, cmd.encode())
            target = (math.floor(granted / PERIOD + 1e-9) + 1) * PERIOD
        granted = h.helicsFederateRequestTime(fed, target)


def main(physics="physics.json", rtu1="rtu1-delay.json", seconds="50"):
    for f in ("got", "rtu1.cmd", "rtu2.cmd"):
        open("/tmp/" + f, "w").close()
    broker = h.helicsCreateBroker("zmq", "", "-f 3 --local_interface=127.0.0.1")
    feds = [subprocess.Popen([sys.executable, __file__, "federate", n, c], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            for n, c in (("tank", physics), ("rtu1", rtu1), ("rtu2", "rtu2.json"))]
    time.sleep(5)
    t0, took = time.time(), []
    while time.time() - t0 < float(seconds) and max(took, default=0) <= 5:
        n = len(took) + 1
        rtu = f"rtu{n % 2 + 1}"
        for p in feds:
            p.send_signal(signal.SIGSTOP)
        time.sleep(3)
        for p in feds:
            p.send_signal(signal.SIGCONT)
        t, state = time.time(), None
        with open("/tmp/next", "w") as f:
            f.write(f"{rtu}:{n}")
        os.rename("/tmp/next", f"/tmp/{rtu}.cmd")
        while f"{rtu}:{n}\n" not in open("/tmp/got").read() and time.time() - t < 30:
            time.sleep(0.02)
            if state is None and time.time() - t > 5:
                state = h.helicsQueryBrokerExecute(h.helicsCreateQuery("root", "global_time_debugging"), broker)
                json.dump(state, open("/tmp/stall.json", "w"), indent=1)
        took.append(time.time() - t)
        time.sleep(0.5)
    for p in feds:
        p.kill()
    late = took[-1] > 5
    last = "" if not late else ", the last one LOST" if took[-1] >= 30 else ", the last one %.1f s late" % took[-1]
    print(f"HELICS {h.helicsGetVersion()} {physics} {rtu1}: {len(took)} commands{last}", flush=True)
    os._exit(late)  # the broker would wait for its killed federates


if __name__ == "__main__":
    federate(*sys.argv[2:]) if sys.argv[1:2] == ["federate"] else main(*sys.argv[1:])
