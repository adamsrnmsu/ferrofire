"""Modbus TCP server for the Arduino UNO Q's Linux side (ferrofire hardware-in-the-loop rig, examples/hardware/arduino/README.md).

The map (same layout as a LabJack T4 where it can be; float32 is high word first):
  input registers   0, 2, 4, 6      A0..A3 volts, float32 (A0 and A1 are the DAC pins and report 0, see the README)
  holding register  1000            DAC0 volts, float32 (clamped to 0..3.3 V)
  discrete inputs   2002..2005      D2..D5
  coils             2006..2009      D6..D9
Watchdog: no write for 1 s sets DAC0 to 0 V and D6..D9 low (and keeps them there until the next write).

Standard library only. The board side is a `Board`: `BridgeBoard` talks to the sketch over the Arduino Bridge (App Lab); the bench's
fake (qa/bench/hil/fake_unoq.py) subclasses `Board` and runs this same server, so the Modbus code is exercised without the hardware.
"""
import socketserver
import struct
import threading
import time

VREF = 3.3
WATCHDOG_S = 1.0
INPUT_STALE_S = 0.1  # the sketch pushes every 2 ms; older than this and the board is not sampling
INPUT_REGS, DAC_ADDR, DIN0, COIL0 = 8, 1000, 2002, 2006  # A0..A3 take 8 registers; D2..D5 and D6..D9 four bits each


class Board:
    """What the server needs from the hardware: set the outputs, sample the inputs. State serialises the calls under one lock."""

    def set_outputs(self, dac_volts, douts):  # douts: four bools for D6..D9
        raise NotImplementedError

    def read_inputs(self):  # -> ([A0..A3 volts], [D2..D5 bools]), or None when the inputs are not live
        raise NotImplementedError


class BridgeBoard(Board):
    """The sketch pushes `inputs` (A0..A3 as 12-bit counts, D2..D5 as bits) over the Bridge; we `notify` `set_out`."""

    def __init__(self, bridge=None, now=time.monotonic):
        if bridge is None:
            from arduino.app_utils import Bridge as bridge  # only on the board
        self.bridge, self.now = bridge, now
        self.last, self.stamp = None, 0.0
        bridge.provide("inputs", self._inputs)

    def _inputs(self, a0, a1, a2, a3, bits):
        self.last = ([c * VREF / 4095 for c in (a0, a1, a2, a3)], [bool(bits >> i & 1) for i in range(4)])
        self.stamp = self.now()

    def set_outputs(self, dac_volts, douts):
        counts = round(min(max(dac_volts, 0.0), VREF) / VREF * 4095)
        self.bridge.notify("set_out", counts, sum(1 << i for i, d in enumerate(douts) if d))

    def read_inputs(self):
        return self.last if self.last and self.now() - self.stamp <= INPUT_STALE_S else None  # a sketch that stopped pushing is not live


def f32_words(x):
    b = struct.pack(">f", x)
    return [int.from_bytes(b[:2], "big"), int.from_bytes(b[2:], "big")]


class Stale(Exception):
    """The inputs are not live (the sketch stopped pushing): a read of them fails, so ferrofire's ok goes false."""


class State:
    """The register map and the watchdog. `now` is injectable so a test can drive the clock."""

    def __init__(self, board, now=time.monotonic):
        self.board, self.now = board, now
        self.lock = threading.Lock()
        self.board_lock = threading.Lock()  # one thread at a time on the board, and a newer snapshot is never overtaken by an older one
        self.stale = True  # no live inputs yet; reads of A0..A3 and D2..D5 fail until there are
        self.dac = 0.0
        self.coils = [False] * 4
        self.ain = [0.0] * 4
        self.din = [False] * 4
        self.last_write = now()
        self.tripped = False

    def write(self, dac=None, set_coils=None):
        """set_coils: {index 0..3: bool}, merged under the lock so two writers cannot lose each other's bits."""
        with self.lock:
            if dac is not None:
                self.dac = min(max(dac, 0.0), VREF) if dac == dac else 0.0  # NaN reads as 0
            for i, v in (set_coils or {}).items():
                self.coils[i] = v
            self.last_write, self.tripped = self.now(), False
        self.sync()  # push the new outputs now, not at the next pass of the board loop

    def sync(self):
        """One pass of the board loop: apply the watchdog, push the outputs, sample the inputs."""
        with self.board_lock:
            with self.lock:
                if self.now() - self.last_write > WATCHDOG_S and not self.tripped:
                    self.dac, self.coils, self.tripped = 0.0, [False] * 4, True
                dac, coils = self.dac, list(self.coils)
            self.board.set_outputs(dac, coils)
            got = self.board.read_inputs()
            with self.lock:
                self.stale = got is None
                if got:
                    self.ain, self.din = list(got[0]), list(got[1])

    def read(self, fc, addr, n):
        """Values of `n` points of function code `fc` from `addr`, or None for an address outside the map."""
        with self.lock:
            words = {}
            for i in range(4):
                words[2 * i], words[2 * i + 1] = f32_words(self.ain[i])
            hold = dict(zip((DAC_ADDR, DAC_ADDR + 1), f32_words(self.dac)))
            tables = {
                4: words,
                3: hold,
                2: {DIN0 + i: int(v) for i, v in enumerate(self.din)},
                1: {COIL0 + i: int(v) for i, v in enumerate(self.coils)},
            }[fc]
            out = [tables.get(addr + i) for i in range(n)]
            if None not in out and self.stale and fc in (2, 4):
                raise Stale
        return None if None in out else out

    def write_values(self, fc, addr, vals):
        """FC 5/6/15/16. False for an address that is not writable."""
        if fc in (5, 15):
            if not all(COIL0 <= addr + i < COIL0 + 4 for i in range(len(vals))):
                return False
            self.write(set_coils={addr - COIL0 + i: bool(v) for i, v in enumerate(vals)})
            return True
        if addr != DAC_ADDR or len(vals) != 2:  # DAC0 is written as one float32, never half of it
            return False
        self.write(dac=struct.unpack(">f", struct.pack(">HH", *vals))[0])
        return True


def respond(st, pdu):
    """One request PDU -> response PDU."""
    fc = pdu[0]

    def err(code):
        return bytes([fc | 0x80, code])

    try:
        if fc in (1, 2, 3, 4):
            addr, n = struct.unpack(">HH", pdu[1:5])
            if not 1 <= n <= (2000 if fc < 3 else 125):
                return err(3)
            vals = st.read(fc, addr, n)
            if vals is None:
                return err(2)
            if fc < 3:
                bits = bytearray((n + 7) // 8)
                for i, v in enumerate(vals):
                    bits[i // 8] |= v << (i % 8)
                return bytes([fc, len(bits)]) + bytes(bits)
            return bytes([fc, 2 * n]) + b"".join(struct.pack(">H", v) for v in vals)
        if fc == 5:
            addr, v = struct.unpack(">HH", pdu[1:5])
            if v not in (0, 0xFF00):
                return err(3)
            return pdu[:5] if st.write_values(5, addr, [v == 0xFF00]) else err(2)
        if fc == 6:
            return err(2)  # the only writable registers are a float32 pair
        if fc == 15:
            addr, n, nb = struct.unpack(">HHB", pdu[1:6])
            if not 1 <= n <= 1968 or nb != (n + 7) // 8 or len(pdu) != 6 + nb:
                return err(3)
            vals = [pdu[6 + i // 8] >> (i % 8) & 1 for i in range(n)]
            return pdu[:5] if st.write_values(15, addr, vals) else err(2)
        if fc == 16:
            addr, n, nb = struct.unpack(">HHB", pdu[1:6])
            if not 1 <= n <= 123 or nb != 2 * n or len(pdu) != 6 + nb:
                return err(3)
            vals = struct.unpack(f">{n}H", pdu[6:])
            return pdu[:5] if st.write_values(16, addr, list(vals)) else err(2)
    except struct.error:
        return err(3)
    except Stale:
        return err(4)  # server device failure
    return err(1)


class Handler(socketserver.BaseRequestHandler):
    def handle(self):
        buf = b""
        while True:
            chunk = self.request.recv(4096)
            if not chunk:
                return
            buf += chunk
            while len(buf) >= 8:
                tid, proto, ln, unit = struct.unpack(">HHHB", buf[:7])
                if proto != 0 or not 2 <= ln <= 254:
                    return
                if len(buf) < 6 + ln:
                    break
                pdu, buf = buf[7 : 6 + ln], buf[6 + ln :]
                rsp = respond(self.server.state, pdu)
                self.request.sendall(struct.pack(">HHHB", tid, 0, len(rsp) + 1, unit) + rsp)


class Server(socketserver.ThreadingTCPServer):
    allow_reuse_address = True
    daemon_threads = True

    def __init__(self, addr, state):
        super().__init__(addr, Handler)
        self.state = state


def serve(board, host="0.0.0.0", port=502, sync_s=0.002):
    st = State(board)
    srv = Server((host, port), st)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    while True:
        st.sync()
        time.sleep(sync_s)


if __name__ == "__main__":
    import os
    import sys

    # No authentication: whoever can reach the port can drive the DAC and the coils. Set the host to the board's LAN address to bind only it.
    # Arguments (`main.py 5020 <ip>`) win over FERROFIRE_MODBUS_PORT / FERROFIRE_MODBUS_HOST, which App Lab can set since it passes no arguments.
    port = sys.argv[1] if len(sys.argv) > 1 else os.environ.get("FERROFIRE_MODBUS_PORT", "502")
    host = sys.argv[2] if len(sys.argv) > 2 else os.environ.get("FERROFIRE_MODBUS_HOST", "0.0.0.0")
    serve(BridgeBoard(), host=host, port=int(port))
