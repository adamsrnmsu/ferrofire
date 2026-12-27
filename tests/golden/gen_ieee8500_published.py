"""The published solutions of the IEEE 8500-node test feeder, for the manual test tests/verify_ieee8500_published.rs.

  uv run --with xlrd==2.0.1 python -I tests/golden/gen_ieee8500_published.py ZIP OUT_DIR      (make ieee8500-published)

ZIP is 8500node.zip from https://cmte.ieee.org/pes-testfeeders/resources/ (SHA-256 checked); it holds Solutions.zip, which
holds Solution-Balanced.xls and Solution-unBalanced.xls. No licence is stated, so neither the zip nor the
OUT_DIR/{balanced,unbalanced}.json written here are ever committed. Every number is read out of the files. Output:
  volts: [[BUS.node, |V| volt, angle deg]], amps: {class.name: [[|I| A, angle deg] * 12, four conductors per terminal]},
  powers: {class.name: [[kW, kvar] per terminal]}, taps: [[regulator, tap ratio]]
"""
import hashlib, io, json, pathlib, sys, zipfile

import xlrd

SHA = "999413e61587ff3aaee8f50421c03be7dba4e122c3f4b6e05146c00be37ef9c4"


def rows(book, sheet, *head):
    s = book.sheet_by_name(sheet)
    got = [str(c).strip() for c in s.row_values(0)]
    assert got[: len(head)] == list(head), (sheet, got)
    return [s.row_values(r) for r in range(1, s.nrows) if str(s.cell_value(r, 0)).strip()]


def text(cell):
    """A name cell; a numeric bus name is stored as a number."""
    return str(int(cell) if isinstance(cell, float) and cell.is_integer() else cell).strip()


def case(data):
    b = xlrd.open_workbook(file_contents=data)
    volts = []
    for r in rows(b, "Voltages", "Bus", "BasekV", "Node1", "Magnitude1", "Angle1", "pu1", "Node2"):
        for k in (2, 6, 10):
            if r[k]:  # node 0: the bus has fewer
                volts.append([f"{text(r[0])}.{int(r[k])}".upper(), r[k + 1], r[k + 2]])
    amps = {}
    for r in rows(b, "Currents", "Element", "I1_1", "Ang1_1"):
        name = text(r[0]).lower()
        assert name not in amps, name
        # per terminal: four (magnitude, angle) pairs, then the residual
        amps[name] = [[r[c], r[c + 1]] for t in range(3) for c in range(1 + 10 * t, 9 + 10 * t, 2)]
    powers = {}
    for r in rows(b, "Powers", "Element", "Terminal", "P(kW)", "Q(kvar)"):
        p = powers.setdefault(text(r[0]).lower(), [])
        assert int(r[1]) == len(p) + 1, r
        p.append([r[2], r[3]])
    taps = [[text(r[0]).lower(), r[1]] for r in rows(b, "Taps", "Name", "Tap")]
    return {"volts": volts, "amps": amps, "powers": powers, "taps": taps}


def main(zip_path, out):
    data = pathlib.Path(zip_path).read_bytes()
    assert hashlib.sha256(data).hexdigest() == SHA, f"{zip_path}: not the file this test was written against"
    inner = zipfile.ZipFile(io.BytesIO(zipfile.ZipFile(io.BytesIO(data)).read("Solutions.zip")))
    out = pathlib.Path(out)
    out.mkdir(parents=True, exist_ok=True)
    for name, xls in (("balanced", "Solution-Balanced.xls"), ("unbalanced", "Solution-unBalanced.xls")):
        got = case(inner.read(xls))
        (out / f"{name}.json").write_text(json.dumps(got))
        print(name, {k: len(v) for k, v in got.items()})


main(*sys.argv[1:])
