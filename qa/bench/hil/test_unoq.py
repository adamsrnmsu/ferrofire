"""The UNO Q Modbus server (examples/hardware/arduino/ferrofire_modbus/python/main.py): map, exceptions and watchdog. python3 -m unittest qa/bench/hil/test_unoq.py"""
import os
import struct
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import fake_unoq as F

unoq = F.unoq


class Clock:
    t = 100.0

    def __call__(self):
        return self.t


def setup():
    clock = Clock()
    return unoq.State(F.FakeBoard(), clock), clock


def req(st, fc, addr, *rest):
    return unoq.respond(st, bytes([fc]) + struct.pack(">HH", addr, rest[0]) + (bytes(rest[1:]) if len(rest) > 1 else b""))


def f32(x):
    return struct.pack(">f", x)


class Map(unittest.TestCase):
    def test_dac_float_high_word_first_and_read_back_on_a2(self):
        st, _ = setup()
        w = req(st, 16, 1000, 2, 4, *f32(1.5))
        self.assertEqual(w, bytes([16]) + struct.pack(">HH", 1000, 2))
        st.sync()
        self.assertEqual(req(st, 3, 1000, 2), bytes([3, 4]) + f32(1.5))
        a2 = req(st, 4, 4, 2)
        self.assertAlmostEqual(struct.unpack(">f", a2[2:])[0], 1.5, delta=3.3 / 4095)

    def test_d6_coil_reads_back_on_d2(self):
        st, _ = setup()
        self.assertEqual(req(st, 5, 2006, 0xFF00), bytes([5]) + struct.pack(">HH", 2006, 0xFF00))
        st.sync()
        self.assertEqual(req(st, 2, 2002, 4), bytes([2, 1, 0b0001]))
        self.assertEqual(req(st, 1, 2006, 4), bytes([1, 1, 0b0001]))

    def test_fc15_writes_a_run_of_coils(self):
        st, _ = setup()
        self.assertEqual(req(st, 15, 2006, 3, 1, 0b101)[:1], bytes([15]))
        self.assertEqual(req(st, 1, 2006, 4), bytes([1, 1, 0b0101]))

    def test_exceptions(self):
        st, _ = setup()
        self.assertEqual(req(st, 4, 8, 1), bytes([0x84, 2]), "past A3")
        self.assertEqual(req(st, 3, 1001, 2), bytes([0x83, 2]), "not a float32 start of a known pair")
        self.assertEqual(req(st, 16, 1000, 1, 2, 0, 0), bytes([0x90, 2]), "half a float32")
        self.assertEqual(req(st, 16, 5, 2, 4, *f32(1.0)), bytes([0x90, 2]), "not the DAC")
        self.assertEqual(req(st, 6, 1000, 5), bytes([0x86, 2]))
        self.assertEqual(req(st, 5, 2006, 7), bytes([0x85, 3]), "bad coil value")
        self.assertEqual(req(st, 5, 2002, 0xFF00), bytes([0x85, 2]), "D2 is an input")
        self.assertEqual(unoq.respond(st, bytes([99])), bytes([0xE3, 1]))
        self.assertEqual(req(st, 3, 1000, 0), bytes([0x83, 3]))

    def test_dac_clamps_to_the_span_and_nan_is_zero(self):
        st, _ = setup()
        req(st, 16, 1000, 2, 4, *f32(9.0))
        self.assertEqual(st.dac, 3.3)
        req(st, 16, 1000, 2, 4, *f32(-1.0))
        self.assertEqual(st.dac, 0.0)
        req(st, 16, 1000, 2, 4, *f32(float("nan")))
        self.assertEqual(st.dac, 0.0)


class Threads(unittest.TestCase):
    def test_board_calls_never_overlap_and_coil_writes_do_not_lose_bits(self):
        import threading

        class Probe(F.FakeBoard):
            busy, overlap = False, False

            def set_outputs(self, dac_volts, douts):
                self.overlap |= self.busy
                self.busy = True
                import time

                time.sleep(0.0005)
                super().set_outputs(dac_volts, douts)
                self.busy = False

        st = unoq.State(Probe(), Clock())
        ts = [threading.Thread(target=lambda i=i: [req(st, 5, 2006 + i, 0xFF00) for _ in range(10)]) for i in range(4)] + [
            threading.Thread(target=lambda: [st.sync() for _ in range(10)])
        ]
        [t.start() for t in ts]
        [t.join() for t in ts]
        self.assertFalse(st.board.overlap)
        self.assertEqual(st.coils, [True] * 4)


class Stale(unittest.TestCase):
    def test_bridge_inputs_go_stale_when_the_sketch_stops_pushing(self):
        class Bridge:
            def provide(self, name, fn):
                self.fn = fn

            def notify(self, *a):
                pass

        clock, br = Clock(), Bridge()
        board = unoq.BridgeBoard(br, clock)
        self.assertIsNone(board.read_inputs(), "nothing pushed yet")
        br.fn(0, 0, 2048, 0, 0b0001)
        ain, din = board.read_inputs()
        self.assertAlmostEqual(ain[2], 3.3 * 2048 / 4095)
        self.assertEqual(din, [True, False, False, False])
        clock.t += unoq.INPUT_STALE_S - 0.01
        self.assertIsNotNone(board.read_inputs())
        clock.t += 0.02
        self.assertIsNone(board.read_inputs())

    def test_stale_inputs_fail_the_read_with_a_device_failure_but_outputs_still_work(self):
        st, _ = setup()
        st.sync()
        self.assertEqual(req(st, 4, 4, 2)[0], 4)
        st.board.read_inputs = lambda: None
        st.sync()
        self.assertEqual(req(st, 4, 4, 2), bytes([0x84, 4]))
        self.assertEqual(req(st, 2, 2002, 4), bytes([0x82, 4]))
        self.assertEqual(req(st, 3, 1000, 2)[0], 3, "the DAC reads back")
        self.assertEqual(req(st, 4, 8, 1), bytes([0x84, 2]), "a bad address is still an address error")
        st.board.read_inputs = lambda: ([0.0] * 4, [False] * 4)
        st.sync()
        self.assertEqual(req(st, 4, 4, 2)[0], 4, "and live inputs read again")


class Watchdog(unittest.TestCase):
    def test_a_second_without_a_write_zeroes_the_outputs_until_the_next_write(self):
        st, clock = setup()
        req(st, 16, 1000, 2, 4, *f32(2.0))
        req(st, 5, 2006, 0xFF00)
        clock.t += 0.9
        st.sync()
        self.assertEqual((st.dac, st.coils[0]), (2.0, True), "not yet")
        clock.t += 0.2
        st.sync()
        self.assertEqual((st.dac, st.coils), (0.0, [False] * 4))
        self.assertEqual((st.board.dac, st.board.douts), (0.0, [False] * 4), "and the board got them")
        req(st, 16, 1000, 2, 4, *f32(1.0))
        self.assertEqual(st.dac, 1.0, "a write after the trip works again")
        clock.t += 1.2
        st.sync()
        self.assertEqual(st.dac, 0.0, "and the watchdog trips again")

    def test_reads_do_not_feed_the_watchdog(self):
        st, clock = setup()
        req(st, 16, 1000, 2, 4, *f32(2.0))
        clock.t += 1.1
        req(st, 3, 1000, 2)
        st.sync()
        self.assertEqual(st.dac, 0.0)


if __name__ == "__main__":
    unittest.main()
