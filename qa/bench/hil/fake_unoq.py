#!/usr/bin/env python3
"""fake_unoq.py [--port N] [--host H] [--dac-off-pct P] [--pwm] : the UNO Q's Modbus map and watchdog in software, on 127.0.0.1 by default.

It runs the same server as the board (examples/hardware/arduino/ferrofire_modbus/python/main.py) over a software `Board`: the jumpers of the
rig are wired in software (DAC0 to A2 through a 12-bit DAC and 12-bit ADC, D6 to D2). --dac-off-pct adds P % of the 3.3 V span to the DAC's
output (a broken DAC, for the check's negative control); --pwm lags the analog loopback with the 2-stage RC filter of the PWM fallback.
Stdlib only; run in any container with Python 3."""
import argparse
import importlib.util
import os

HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("unoq_main", os.path.join(HERE, "../../../examples/hardware/arduino/ferrofire_modbus/python/main.py"))
unoq = importlib.util.module_from_spec(spec)
spec.loader.exec_module(unoq)


class FakeBoard(unoq.Board):
    def __init__(self, off_pct=0.0, pwm=False):
        self.off, self.pwm = off_pct / 100 * unoq.VREF, pwm
        self.dac, self.douts = 0.0, [False] * 4
        self.filt = [0.0, 0.0]  # the two RC stages
        self.t = None

    def set_outputs(self, dac_volts, douts):
        self.dac, self.douts = dac_volts, list(douts)

    def read_inputs(self):
        v = round(min(max(self.dac + self.off, 0.0), unoq.VREF) / unoq.VREF * 4095) * unoq.VREF / 4095  # 12-bit DAC, then 12-bit ADC
        if self.pwm:  # two RC stages, tau 2.2 ms each (README), stepped by the sync period
            import time

            now = time.monotonic()
            dt, self.t = (0.002 if self.t is None else now - self.t), now
            k = min(dt / 0.0022, 1.0)
            self.filt[0] += (v - self.filt[0]) * k
            self.filt[1] += (self.filt[0] - self.filt[1]) * k
            v = self.filt[1]
        return [0.0, 0.0, v, 0.0], [self.douts[0], False, False, False]  # D6 jumpered to D2


if __name__ == "__main__":
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--host", default="127.0.0.1")
    ap.add_argument("--port", type=int, default=5020)
    ap.add_argument("--dac-off-pct", type=float, default=0.0)
    ap.add_argument("--pwm", action="store_true")
    a = ap.parse_args()
    print(f"fake UNO Q on {a.host}:{a.port}", flush=True)
    unoq.serve(FakeBoard(a.dac_off_pct, a.pwm), a.host, a.port)
