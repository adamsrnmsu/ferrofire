"""The 39-bus and 68-bus cases of the IEEE PES TR-18 small-signal benchmarks and their published power flows, for the manual
test tests/verify_tr18.rs.

  python3 -I tests/golden/gen_tr18.py REF_DIR OUT_DIR      (needs pdftotext from poppler)

REF_DIR holds ieee39-report.pdf, ieee39-powerflow.zip, nets-nyps68-report.pdf and nets-nyps68.zip; the SHA-256 of each is
checked. No licence is stated, so neither these files nor what is written to OUT_DIR are ever committed. Every number is read
out of the files, none is typed here.
  39: input from report Tables 7 (network) and 8 (setpoints, loads); solution from Table 9, and at 8 digits from y0.csv in
      the zip (report Table 11 gives the layout).
  68: input from data16m_benchmark.m in the zip; solution from report Table 1.
Output: case<n>.m (MATPOWER, MW and MVAr, 100 MVA; case39t9.m is case39.m with the loads of Table 9) and <solution>.txt with rows `bus |V| angle_deg Pg Qg` (nan: no unit).
"""
import cmath, hashlib, io, math, pathlib, re, subprocess, sys, zipfile

SHA = {"ieee39-report.pdf": "a6571178217d6e11a147a61e9eb861c8113a9c0b3ce06cf0052b9fa3dc391af5",
       "ieee39-powerflow.zip": "d14c231edf8c00b461298fc162aefc0a3d5af15480c6882ddb09baa9118490f8",
       "nets-nyps68-report.pdf": "0b042a2c90ea17649794266055cb686004531edb91882a02b8fd101f76c5b685",
       "nets-nyps68.zip": "4eb2c87d8377ef67763d1caafd91c608c9a6ea83d7ae7a44fa6ed639304f127f"}
BASE = 100.0
nan = math.nan


def read(ref, name):
    data = (ref / name).read_bytes()
    assert hashlib.sha256(data).hexdigest() == SHA[name], f"{name}: unexpected SHA-256"
    return data


def pdf_text(ref, name):
    read(ref, name)
    return subprocess.run(["pdftotext", "-layout", str(ref / name), "-"], check=True, capture_output=True, text=True).stdout


def rows(text):
    """The lines that are a bus number followed by numbers (or `-`, or a type word), as lists of cells."""
    cells = (l.split() for l in text.splitlines())
    return [c for c in cells if len(c) > 3 and all(re.fullmatch(r"-?\d+(\.\d+)?|-|PV|PQ|Gen\d+", x) for x in c)]


def between(text, start, end):
    part = text[text.rindex(start):]
    return part[:part.index(end)]


def bus_row(n, kind, pd, qd, gs=0.0, bs=0.0):
    return [n, kind, pd, qd, gs, bs, 1, 1.0, 0.0, 1.0, 1, 1.5, 0.5]


def gen_row(bus, pg, vg, qmax=9999.0, qmin=-9999.0):
    return [bus, pg, 0.0, qmax, qmin, vg, BASE, 1, 9999.0, 0.0]


def branch_row(f, t, r, x, b, tap, shift):
    return [f, t, r, x, b, 0, 0, 0, tap, shift, 1, -360, 360]


def write_case(out, n, bus, gen, branch):
    def mat(key, data):
        return f"mpc.{key} = [\n" + "".join("\t" + " ".join(repr(x) for x in r) + ";\n" for r in data) + "];\n"
    (out / f"case{n}.m").write_text(f"function mpc = case{n}\nmpc.baseMVA = {BASE};\n" +
                                    mat("bus", bus) + mat("gen", gen) + mat("branch", branch))


def write_sol(out, name, sol):
    (out / f"{name}.txt").write_text("".join(" ".join(repr(float(x)) for x in r) + "\n" for r in sol))


def ieee39(ref, out):
    text = pdf_text(ref, "ieee39-report.pdf")
    num = lambda x: 0.0 if x == "-" else float(x)
    net = [r for r in rows(between(text, "Table 7: Network data", "Power and Voltage Setpoints")) if len(r) == 7]
    assert len(net) == 46, len(net)
    branch = [branch_row(int(r[0]), int(r[1]), *map(float, r[2:5]), num(r[5]), num(r[6])) for r in net]
    setp = [r for r in rows(between(text, "Table 8: Power and voltage", "This completes")) if r[1] in ("PV", "PQ")]
    assert [int(r[0]) for r in setp] == list(range(1, 40))
    bus, gen, units = [], [], {}
    for r in setp:
        n, pv = int(r[0]), r[1] == "PV"
        slack = pv and r[5] == "-"  # the one unit with no power setpoint
        bus.append(bus_row(n, 3 if slack else 2 if pv else 1, num(r[3]), num(r[4])))
        if pv:
            gen.append(gen_row(n, num(r[5]), float(r[2])))
            units[int(r[7][3:])] = n
    write_case(out, 39, bus, gen, branch)

    table = rows(between(text, "Table 9: Power flow results", "Small Disturbance Analysis"))
    table = [r for r in table if len(r) in (7, 8, 10)]
    assert [int(r[0]) for r in table] == list(range(1, 40))
    sol = []
    for r in table:
        # bus V angle P Q, then Pl Ql, Pg Qg unit, or both
        pq = r[-3:-1] if len(r) in (8, 10) else (nan, nan)
        sol.append([r[0], r[1], r[2], *pq])
    write_sol(out, "sol39", sol)
    # The load column of Table 9 is not Table 8 at every bus (the report disagrees with itself), so a second case takes it.
    loads = {int(r[0]): (0.0 - float(r[5]), 0.0 - float(r[6])) for r in table if len(r) in (7, 10)}
    write_case(out, "39t9", [bus_row(b[0], b[1], *loads.get(b[0], (0.0, 0.0))) for b in bus], gen, branch)

    with zipfile.ZipFile(io.BytesIO(read(ref, "ieee39-powerflow.zip"))) as z:
        y = [float(x) for x in z.read("y0.csv").decode().split()]
    assert len(y) == 617, len(y)
    # Table 11: generator k owns 13 values from 13*(k-1), starting Vr Vi Ir Ii; bus n owns 4 from 130+4*(n-1), Vr Vi first.
    at = lambda i: complex(y[i], y[i + 1])
    pq = {n: at(13 * (k - 1)) * at(13 * (k - 1) + 2).conjugate() * BASE for k, n in units.items()}
    full = []
    for n in range(1, 40):
        v = at(130 + 4 * (n - 1))
        s = pq.get(n, complex(nan, nan))
        full.append([n, abs(v), math.degrees(cmath.phase(v)), s.real, s.imag])
    write_sol(out, "sol39_y0", full)


def nets68(ref, out):
    with zipfile.ZipFile(io.BytesIO(read(ref, "nets-nyps68.zip"))) as z:
        m = re.sub(r"%.*", "", z.read("data16m_benchmark.m").decode("latin-1"))

    def matrix(key):
        body = re.search(rf"^\s*{key}\s*=\s*\[(?:\.\.\.)?(.*?)\]\s*;", m, re.S | re.M)[1]
        return [[float(x) for x in r.split()] for r in body.split(";") if r.split()]

    data, line = matrix("bus"), matrix("line")  # the file comment says 86 lines; the matrix has 83 rows
    assert (len(data), len(line)) == (68, 83), (len(data), len(line))
    bus, gen = [], []
    for n, v, _, pg, _, pl, ql, gs, bs, kind, qmax, qmin in data:
        # loadflow.m: type 1 swing, 2 PV, 3 load; a zero Q limit means none
        bus.append(bus_row(int(n), {1: 3, 2: 2, 3: 1}[kind], pl * BASE, ql * BASE, gs * BASE, bs * BASE))
        if kind != 3:
            gen.append(gen_row(int(n), pg * BASE, v, (qmax or 9999) * BASE, (qmin or -9999) * BASE))
    branch = [branch_row(int(f), int(t), r, x, b, tap, shift) for f, t, r, x, b, tap, shift in line]
    write_case(out, 68, bus, gen, branch)

    text = pdf_text(ref, "nets-nyps68-report.pdf")
    table = [r for r in rows(between(text, "The bus results are tabulated", "Table 1: Bus results")) if len(r) == 8]
    assert [int(r[0]) for r in table] == list(range(1, 69))
    sol = [[r[0], r[1], r[2], *((float(r[3]) * BASE, float(r[4]) * BASE) if r[7] != "3" else (nan, nan))] for r in table]
    write_sol(out, "sol68", sol)


if __name__ == "__main__":
    ref, out = map(pathlib.Path, sys.argv[1:3])
    out.mkdir(parents=True, exist_ok=True)
    ieee39(ref, out)
    nets68(ref, out)
