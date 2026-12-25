"""The published solutions of the IEEE PES 13, 34 and 123 node test feeders, for the manual test tests/verify_ieee_pes.rs.

  uv run --with xlrd==2.0.1 python -I tests/golden/gen_ieee_pes.py ZIP_DIR OUT_DIR      (make ieee-pes)

ZIP_DIR holds feeder13.zip, feeder34.zip and feeder123.zip from https://cmte.ieee.org/pes-testfeeders/resources/. The SHA-256
of each is checked. IEEE states no licence for them, so neither the zips nor the OUT_DIR/ieee_pes_<n>.json written here are ever
committed. Every number is read out of the files, none is typed here: the power-flow results come from the .doc in each zip (run
of 24 June 2004), the load and line tables from the .xls files. Output:
  {input|load|loss: {kW|kVAr: [A, B, C, total]}, cap_kvar: [A, B, C, total],
   volts: [[node, phase, |V| pu, angle deg]], amps: [[from node, to node, phase, sending-end A, angle deg]],
   taps: [[regulator node, phase, tap step]], lines: [[node a, node b, feet]],
   loads: [[node a, node b or null, "Y" or "D", "PQ", "I" or "Z", [kW ph-1, ph-2, ph-3], [kvar ph-1, ph-2, ph-3]]]}
A three-phase ganged regulator prints one tap line, for the phase it monitors.
"""
import hashlib, io, json, pathlib, re, shutil, subprocess, sys, tempfile, zipfile

import xlrd

SHA = {"13": "aa61a0d14ab1d91ee05ad9f4e7673852094cfcadfa37cc1e939963089fb054c4",
       "34": "90787963653b20d96ec9dc46d06d4452d467dbf5278a0ec6dd061a58e142a9d5",
       "123": "7aaddc0ccf3f282a340fdcbc3638a50f9654aab52b3dac026079b1da5b452d9b"}
NUM = r"-?\d*\.\d+"
KW = ("kW", "kVAr")


def doc_text(data):
    """The .doc as plain text, one line per line of the document, runs of spaces collapsed (macOS `textutil`, else LibreOffice)."""
    with tempfile.TemporaryDirectory() as tmp:
        src = pathlib.Path(tmp) / "in.doc"
        src.write_bytes(data)
        tool = ["textutil", "-convert", "txt"] if shutil.which("textutil") else ["soffice", "--headless", "--convert-to",
                "txt:Text (encoded):UTF8", "--outdir", tmp]
        subprocess.run([*tool, str(src)], check=True, capture_output=True)
        return re.sub(r"[ \t\xa0]+", " ", src.with_suffix(".txt").read_text())


def totals(text, start, end, key):
    """The four numbers (A, B, C, total) of the `key` row between two headings of the flow summary."""
    part = text[text.index(start):text.index(end)]
    row = next(l for l in part.splitlines() if re.match(rf"\s*{key}\s*:", l))
    got = [float(x) for x in re.findall(NUM, row)]
    assert len(got) == 4, row
    return got


def load_totals(text):
    """The LOAD block prints wye and delta parts; its `TOT :` rows (kW, then kvar) hold A, B, C and the total."""
    part = text[text.index("LOAD --(A-N)"):text.index("LOSSES ---")]
    rows = [[float(x) for x in re.findall(NUM, l)] for l in part.splitlines() if "TOT :" in l]
    assert all(len(r) == 4 for r in rows), rows
    return dict(zip(KW, rows[:2]))


def cap_total(text):
    part = text[text.index("A-kVA:"):]
    return [float(x) for x in re.findall(NUM, next(l for l in part.splitlines() if "TOT :" in l))]


def volts(text):
    out = []
    for line in text.splitlines():
        cells = line.split("|")
        if len(cells) == 5 and re.fullmatch(r"\s*\w+\s*", cells[0]) and "at" in line:
            for ph, cell in enumerate(cells[1:4], 1):
                m = re.fullmatch(rf"\s*({NUM})\s+at\s+({NUM})\s*", cell)
                assert m or not cell.strip(), line
                if m:
                    out.append([cells[0].strip(), ph, float(m[1]), float(m[2])])
    return out


def amps(text, phases):
    """Every `TO NODE` row: the current that leaves the node the row stands under. A row with fewer than three phases
    leaves the others blank, so its columns are the phases the receiving node has in the voltage profile."""
    out, at = [], None
    for line in text.splitlines():
        if m := re.match(r"\s*NODE:\s*(\w+)\s+VOLTS:", line):
            at = m[1]
        if m := re.match(r"\s*TO NODE\s+(\w+)[\s.<>VRG]*:(.*)AMP/DG", line):
            x = [float(v) for v in re.findall(NUM, m[2])]
            ph = phases[m[1]]
            assert len(x) == 2 * len(ph), line
            out += [[at, m[1], p, x[2 * i], x[2 * i + 1]] for i, p in enumerate(ph)]
    return out


def taps(text):
    out, reg = [], None
    for line in text[text.index("VOLTAGE REGULATOR DATA"):text.index("P O W E R")].splitlines():
        if m := re.match(r"\s*\w+\s+(RG\w+)\s+\w+\s+\w+\s+Phase", line):
            reg = m[1]
        elif m := re.match(rf"\s*([123])\s+(?:{NUM}\s+){{5}}(-?\d+)\s*$", line):
            out.append([reg, int(m[1]), int(m[2])])
    return out


def rows(z, pattern):
    """The rows of the .xls sheets whose name matches, node numbers as text."""
    for name in sorted(n for n in z.namelist() if re.search(pattern, n, re.I)):
        sheet = xlrd.open_workbook(file_contents=z.read(name)).sheet_by_index(0)
        for i in range(sheet.nrows):
            yield [str(int(c)) if isinstance(c, float) and k < 2 else c for k, c in enumerate(sheet.row_values(i))]


def loads(z):
    out = []
    for row in rows(z, r"(spot|distributed) loads? data\.xls$"):
        k = next((i for i, c in enumerate(row) if re.fullmatch(r"[YD]-\w+", str(c))), None)
        if k:
            conn, kind = row[k].split("-")
            kind = "PQ" if kind == "PR" else kind  # the 123's spreadsheet misprints node 4; its document says Y-PQ
            x = [float(c) for c in row[k + 1:k + 7]]
            out.append([row[0], row[1] if k == 2 else None, conn, kind, x[0::2], x[1::2]])
    return out


def lines(z):
    return [r[:3] for r in rows(z, r"(^|/)line data\.xls$") if r[0].isdigit() and isinstance(r[2], float)]


def main(src, dst):
    for n, sha in SHA.items():
        data = (pathlib.Path(src) / f"feeder{n}.zip").read_bytes()
        assert hashlib.sha256(data).hexdigest() == sha, f"feeder{n}.zip is not the file this was written for"
        with zipfile.ZipFile(io.BytesIO(data)) as z:
            doc = next(x for x in z.namelist() if x.endswith(".doc"))
            text = doc_text(z.read(doc))
            v = volts(text)
            phases = {}
            for node, ph, *_ in v:
                phases.setdefault(node, []).append(ph)
            golden = {
                "input": {k: totals(text, "SYSTEM ", "LOAD --", k) for k in KW},
                "load": load_totals(text),
                "loss": {k: totals(text, "LOSSES ---", "CAPAC --", k) for k in KW},
                "cap_kvar": cap_total(text),
                "taps": taps(text), "volts": v, "amps": amps(text, phases), "loads": loads(z), "lines": lines(z)}
        (pathlib.Path(dst) / f"ieee_pes_{n}.json").write_text(json.dumps(golden))
        print(n, {k: len(x) for k, x in golden.items()})


if __name__ == "__main__":
    main(*sys.argv[1:])
