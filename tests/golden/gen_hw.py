"""Independent Modbus register codec for the hw::decode / hw::encode corpus -> tests/golden/committed/hw_codec.json.

Python stdlib only (struct, math), so the reference shares no code with the Rust side. Rules it implements, from the
Modbus register layout and IEEE 754: a 32-bit value is two big-endian 16-bit words (word order picks which comes first),
a float32 is the nearest binary32 (ties to even) and is refused if that rounds to infinity, an integer is the nearest
whole number (halves away from zero) and is refused outside its range. Floats are stored as f64 bit patterns in hex.
Run: python3 -I tests/golden/gen_hw.py tests/golden/committed
"""
import json, math, struct, sys

f64 = lambda x: format(struct.unpack(">Q", struct.pack(">d", x))[0], "016x")
unf64 = lambda h: struct.unpack(">d", bytes.fromhex(h))[0]
FMT = {"u16": ">H", "i16": ">h", "u32": ">I", "i32": ">i"}
RANGE = {"u16": (0, 65535), "i16": (-32768, 32767), "u32": (0, 2**32 - 1), "i32": (-(2**31), 2**31 - 1)}


def to_words(raw, order):
    w = [int.from_bytes(raw[i:i + 2], "big") for i in range(0, len(raw), 2)]
    return w[::-1] if order == "little" and len(w) == 2 else w


def from_words(w, order):
    w = w[::-1] if order == "little" and len(w) == 2 else w
    return b"".join(x.to_bytes(2, "big") for x in w)


def decode(ty, order, w):
    if ty == "bit":
        return float(w[0] != 0)
    raw = from_words(w, order)
    return struct.unpack(">f" if ty == "f32" else FMT[ty], raw)[0]


def encode(ty, order, x):
    if not math.isfinite(x):
        return None
    if ty == "bit":
        return [int(x != 0.0)]
    if ty == "f32":
        try:
            return to_words(struct.pack(">f", x), order)
        except OverflowError:
            return None
    a = math.floor(abs(x))  # abs(x) - a is exact, unlike floor(abs(x) + 0.5) at 0.49999999999999994
    n = math.copysign(a + (abs(x) - a >= 0.5), x)
    lo, hi = RANGE[ty]
    return to_words(struct.pack(FMT[ty], int(n)), order) if lo <= n <= hi else None


def ulp32(e):
    return 2.0 ** (e - 23)


F32_MAX = struct.unpack(">f", bytes.fromhex("7f7fffff"))[0]
XS = [0.0, -0.0, 1.0, -1.0, 0.5, -0.5, 1.5, 2.5, -2.5, 0.49999999999999994, 2.4, 2.6, 3.3, 5.0, 1e-3,
      1.401298464324817e-45, -1.401298464324817e-45, 7e-46, 7.000000000000001e-46,  # smallest f32 subnormal and its tie
      1.1754943508222875e-38, 1.1754942e-38, 1e-40,  # f32 min normal and a subnormal
      1 + 2.0**-24, 1 + 2.0**-24 + 2.0**-52, 1 + 3 * 2.0**-24, 16777217.0,  # ties and just above, to even
      F32_MAX, -F32_MAX, F32_MAX + ulp32(104), F32_MAX + ulp32(104) * 1.0000001, 1e39, -1e39,
      32767.0, 32768.0, -32768.0, -32769.0, 32767.5, 32766.5, -32768.5, 65535.0, 65535.5, 65536.0, 65534.5, -0.5000001,
      2**31 - 1.0, 2.0**31, 2.0**31 - 0.5, -(2.0**31), -(2.0**31) - 0.5, -(2.0**31) - 1, 2**32 - 1.0, 2.0**32 - 0.5, 2.0**32,
      math.nan, math.inf, -math.inf]
XS += [e for x in XS[:60] for e in (math.nextafter(x, math.inf), math.nextafter(x, -math.inf)) if math.isfinite(x)]
WORDS = [[0, 0], [0x8000, 0], [0x7FC0, 0], [0x7F80, 0], [0xFF80, 0], [0x7F80, 1], [0xFFFF, 0xFFFF], [0x7FFF, 0xFFFF],
         [0x0000, 0x0001], [0x0001, 0x0000], [0x007F, 0xFFFF], [0x0080, 0], [0x7F7F, 0xFFFF], [0x40A0, 0], [0xC0A0, 0],
         [0x3F80, 0], [0x8000, 1], [0x0001, 0x8000], [0x4B80, 0], [0x1234, 0xABCD]]

dec, enc = [], []
for ty in ["bit", "u16", "i16", "u32", "i32", "f32"]:
    for order in ["big", "little"]:
        for w in WORDS:
            w = w[: 1 if ty in ("bit", "u16", "i16") else 2]
            if ty != "bit":
                v = decode(ty, order, w)
                dec.append({"ty": ty, "order": order, "regs": w, "nan": math.isnan(v), "value": f64(v)})
        for x in XS:
            enc.append({"ty": ty, "order": order, "x": f64(x), "words": encode(ty, order, x)})
dec.append({"ty": "bit", "order": "big", "regs": [7], "nan": False, "value": f64(1.0)})
dec.append({"ty": "bit", "order": "big", "regs": [0], "nan": False, "value": f64(0.0)})
json.dump({"decode": dec, "encode": enc}, open(sys.argv[1] + "/hw_codec.json", "w"), separators=(",", ":"))
print(len(dec), "decode cases,", len(enc), "encode cases")
