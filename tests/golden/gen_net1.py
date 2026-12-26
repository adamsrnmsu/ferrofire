"""Small JSON reference for Net1 from EPANET's own binary results file.

  python3 -I tests/golden/gen_net1.py target/refdata/nlv-mit/net1.out tests/golden/epanet/net1.json

net1.out (and Net1.inp) are from OpenWaterAnalytics/EPANET, MIT licence, see NOTICE. The layout is the one in the
EPANET 2 Users Manual, "Format of the Binary Output File": prolog, energy, one record per reporting time, epilog.
Values are 4-byte floats in the file's units (GPM flows, so ft heads). Kept: node heads, link flows, link status.
"""
import hashlib, json, struct, sys

src, out = sys.argv[1:3]
b = open(src, "rb").read()
MAGIC = 516114521
magic, version, nn, nt, nl, npumps, _, _, _, units, _, _, _, step, duration = struct.unpack_from("<15i", b, 0)
*_, periods, warning, end_magic = struct.unpack_from("<4f3i", b, len(b) - 28)
assert magic == end_magic == MAGIC, "magic number"
assert version == 20012 and warning == 0 and units == 1, "version, warning flag, GPM"
assert periods == duration // step + 1
at = 15 * 4 + 3 * 80 + 2 * 260 + 2 * 32


def read(fmt, n):
    global at
    v = struct.unpack_from(f"<{n}{fmt}", b, at)
    at += n * struct.calcsize(fmt)
    return list(v)


def ids(n):
    return [read("32s", 1)[0].split(b"\0")[0].decode() for _ in range(n)]


nodes, links = ids(nn), ids(nl)
starts, ends = read("i", nl), read("i", nl)
read("i", nl + nt)  # link types, tank node indexes
read("f", nt + nn + 2 * nl)  # tank areas, elevations, lengths, diameters
read("f", 7 * npumps + 1)  # energy per pump, demand charge
heads, flows, status = [], [], []
for _ in range(periods):
    demand = read("f", nn)
    heads.append(read("f", nn))
    read("f", 2 * nn)  # pressure, quality
    flows.append(read("f", nl))
    read("f", 3 * nl)  # velocity, head loss, quality
    status.append([int(s) for s in read("f", nl)])
    read("f", 3 * nl)  # setting, reaction rate, friction
    assert len(demand) == len(nodes) == nn
    for i, id in enumerate(nodes):  # mass balance: the parse is wrong if a junction does not close
        if id not in ("9", "2"):
            net = sum(q * ((e - 1 == i) - (s - 1 == i)) for q, s, e in zip(flows[-1], starts, ends))
            assert abs(net - demand[i]) < 2e-3, (id, net, demand[i])
assert at == len(b) - 28, "layout"
short = lambda rows: [[float(f"{x:.9g}") for x in r] for r in rows]
json.dump(
    {
        "source": "OpenWaterAnalytics/EPANET net1.out, MIT",
        "sha256": hashlib.sha256(b).hexdigest(),
        "format_version": version,
        "units": "head ft, flow gpm, time s",
        "nodes": nodes,
        "links": links,
        "step": step,
        "head": short(heads),
        "flow": short(flows),
        "status": status,
    },
    open(out, "w"),
    separators=(",", ":"),
)
