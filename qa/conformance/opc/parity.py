"""The helper of make opc-parity (qa/conformance/opc/parity.sh). Three modes, one config of the range (opc_gateway.json) for each:
  parity.py rtu CFG OUTDIR     host: write the fake RTU field-device XML (rtu-1.xml ...) the config reads and writes
  parity.py run CFG OUT        container: wait for the gateway, sample every node, write every writable node, lose and regain rtu-1; OUT is JSON
  parity.py compare CFG PY FF  host: judge the two OUT files (stdlib only); exit 1 on a mismatch
The tag of a point is its node name; a read and a write point of one node share it, as on the real RTU. Values are static, so two gateways
that poll at different times must still agree."""
import asyncio, json, os, socket, struct, subprocess, sys, time

OPC = "opc.tcp://127.0.0.1:4840"
SECS = int(os.environ.get("PAR_SECS", "60"))  # the sampling window
SECS_WARM = 60
VAL_TOL, WARM_TOL = 0.002, 0.05  # the bead's bar; the warm-up tolerance is wide because it only waits for the first poll
BINARY = ("discrete-input", "coil")


def plan(cfg):
    """node -> what the RTU holds and how the node is read and written."""
    out = {}
    for r in cfg["rtus"]:
        lo, hi = r.get("scale", cfg.get("scale", [0, 1000]))
        for i, p in enumerate(r["points"]):
            rd, wr = p["read"], p.get("write")
            dnp3 = r.get("protocol") == "dnp3"
            if rd["type"] in BINARY:
                init = float(i % 2)
            elif dnp3:
                init = 10.0 * (i + 1) + 0.25  # exact in float32
            else:
                init = round(lo + (hi - lo) * (0.05 + (i * 37 % 90) / 100), 3)
            out[p["node"]] = dict(rtu=r["name"], host=r["host"], dnp3=dnp3, port=r.get("port", 20000 if dnp3 else 502), unit=r.get("unit", 1),
                                  lo=lo, hi=hi, read=rd, write=wr, init=init, binary=rd["type"] in BINARY, index=i)
    return out


def rtu_xml(cfg):
    """rtu name -> XML of a field device that serves every read and write point of that RTU."""
    files = {}
    for r in cfg["rtus"]:
        nodes = [(n, v) for n, v in plan(cfg).items() if v["rtu"] == r["name"]]
        tags, servers = [], []
        for n, v in nodes:
            tag = "status>" + str(v["init"] >= 1).lower() + "</status" if v["binary"] else "value>" + str(v["init"]) + "</value"
            tags.append(f"<internal-tag><name>{n}</name><{tag}></internal-tag>")
            for a in (v["read"], v["write"]):
                if a is None:
                    continue
                rng = "" if a["type"] in BINARY or v["dnp3"] else f"<max-value>{v['hi']}</max-value><min-value>{v['lo']}</min-value>"
                servers.append(f"<{a['type']}><address>{a['address']}</address>{rng}<tag>{n}</tag></{a['type']}>")
        if r.get("protocol") == "dnp3":
            body = (f"<dnp3-server><endpoint>tcp://{r['host']}:{r['port']}</endpoint><address>{r.get('outstation', 10)}</address>"
                    f"<event-logging>/dev/null</event-logging>{''.join(servers)}</dnp3-server>")
        else:
            body = f"<modbus-server><endpoint>tcp://{r['host']}:{r.get('port', 502)}</endpoint><event-logging>/dev/null</event-logging>{''.join(servers)}</modbus-server>"
        files[r["name"]] = ("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<SCEPTRE><field-device><name>%s</name><cycle-time>20</cycle-time>\n<tags>%s</tags>\n"
                            "<comms>%s</comms></field-device></SCEPTRE>\n" % (r["name"], "".join(tags), body))
    return files


def to_raw(v, lo, hi):  # the gateways' own formula: opcua_gateway.py to_raw, spec section 9
    return max(0, min(65535, round((v - lo) / (hi - lo) * 65535)))


# ---------------------------------------------------------------- run (inside the container)
def modbus(v, pdu):
    with socket.create_connection((v["host"], v["port"]), timeout=5) as s:
        s.sendall(struct.pack(">HHHB", 1, 0, len(pdu) + 1, v["unit"]) + pdu)
        return s.recv(256)[7:]


def rtu_state(node, v):
    """The write point on the RTU: a register count, a coil (0 or 1), or for DNP3 the tag value (from the device's control port)."""
    w = v["write"]
    if v["dnp3"]:
        out = subprocess.run(["ferrofire", "top", "--fd", f"tcp://{v['host']}:1340", "--once", "--json"], capture_output=True, text=True, timeout=20).stdout
        return {j["tag"]: j["value"] for j in map(json.loads, out.splitlines())}[node]
    if w["type"] == "coil":
        return modbus(v, struct.pack(">BHH", 1, w["address"], 1))[2] & 1
    return struct.unpack(">H", modbus(v, struct.pack(">BHH", 3, w["address"], 1))[2:4])[0]


async def until(cond, secs):
    """Seconds until `await cond()` is true, or None."""
    t0 = time.time()
    while time.time() - t0 < secs:
        if await cond():
            return round(time.time() - t0, 1)
        await asyncio.sleep(0.25)
    return None


def rtu_ctl(verb, r):
    subprocess.run(["sh", "/w/rtu.sh", verb, r["name"], r["host"]], check=True)


async def run(cfg, out_path):
    from asyncua import Client, ua
    P = plan(cfg)
    c = Client(OPC)
    for _ in range(120):  # the gateway may still be starting
        try:
            await c.connect()
            break
        except Exception:
            await asyncio.sleep(0.5)
    else:
        await c.connect()
    try:
        kids = await c.nodes.objects.get_children()
        nodes = {n: c.get_node(ua.NodeId(n, 2)) for n in P}
        res = dict(browse=sorted(k.nodeid.Identifier for k in kids if k.nodeid.NamespaceIndex == 2), ns2=await c.get_namespace_index("urn:waterway:opc"))
        res["type"] = {n: int(await x.read_data_type_as_variant_type()) for n, x in nodes.items()}
        res["writable"] = {n: bool((await x.read_attribute(ua.AttributeIds.UserAccessLevel)).Value.Value & 2) for n, x in nodes.items()}

        async def read(names=None):
            names = names or list(nodes)
            dvs = await asyncio.gather(*(nodes[n].read_data_value(raise_on_bad_status=False) for n in names))
            return {n: (d.Value.Value, d.StatusCode.is_good(), hex(d.StatusCode.value)) for n, d in zip(names, dvs)}

        async def settled():
            return all(g and v is not None and abs(v - P[n]["init"]) <= WARM_TOL for n, (v, g, _) in (await read()).items())
        res["warmup_s"] = await until(settled, SECS_WARM)
        # 1. read: every second for SECS seconds
        res["samples"], t0 = [], time.time()
        while time.time() - t0 < SECS:
            res["samples"].append(await read())
            await asyncio.sleep(max(0.0, 1 - (time.time() - t0) % 1))
        # 2. write every writable node, then read the RTU
        sent, expect = {}, {}
        for n, v in P.items():
            w = v["write"]
            if not w:
                continue
            sent[n] = float(1 - round(v["init"])) if w["type"] == "coil" else (40.0 + v["index"] * 0.5 if v["dnp3"] else round(v["lo"] + 0.7 * (v["hi"] - v["lo"]), 3))
            expect[n] = sent[n] if v["dnp3"] else (int(sent[n]) if w["type"] == "coil" else to_raw(sent[n], v["lo"], v["hi"]))

        async def send(names):
            for n in names:
                await nodes[n].write_value(ua.DataValue(ua.Variant(sent[n], ua.VariantType.Double)))

        def missed():
            return [n for n in sent if abs(rtu_state(n, P[n]) - expect[n]) > 1]

        async def landed():
            return not missed()
        # The Python gateway can echo a stale poll value over a write (docs/opc-gateway-parity.md, ferrofire-wu4f), also a moment after the
        # first read-back is right. So a write must stay right for 1 s; a node that is wrong is written again, and each resend is counted.
        await send(sent)
        res["resends"] = {}
        for attempt in range(4):
            await until(landed, 5)
            await asyncio.sleep(1)
            bad = missed()
            if not bad:
                break
            for n in bad:
                res["resends"][n] = res["resends"].get(n, 0) + 1
            await send(bad)
        res["writes"] = {n: dict(sent=sent[n], expect=expect[n], rtu=rtu_state(n, P[n])) for n in sent}

        def eng(n):  # what the node must show once a poll has read the RTU register back
            v, raw = P[n], res["writes"][n]["rtu"]
            return raw if v["dnp3"] or v["binary"] else round(v["lo"] + raw / 65535 * (v["hi"] - v["lo"]), 3)

        async def read_back():
            return all(g and abs(x - eng(n)) <= VAL_TOL for n, (x, g, _) in (await read(list(sent))).items())
        await asyncio.sleep(3)  # more than a poll: a node shows what the client wrote until the next poll replaces it with the RTU value
        res["readback_s"] = await until(read_back, 20)
        res["after"] = await read(list(sent))
        # 3. lose rtu-1 (kill its device), then bring it back
        first = cfg["rtus"][0]
        mine = [n for n, v in P.items() if v["rtu"] == first["name"]]
        rtu_ctl("stop", first)

        async def all_bad():
            return not any(g for _, g, _ in (await read(mine)).values())
        res["bad_s"] = await until(all_bad, 40)
        s = await read()
        res["bad_codes"] = sorted({s[n][2] for n in mine})
        res["others_good"] = all(g for n, (_, g, _) in s.items() if n not in mine)
        rtu_ctl("start", first)

        async def all_good():
            return all(g for _, g, _ in (await read(mine)).values())
        res["good_again_s"] = await until(all_good, 40)
    finally:
        await c.disconnect()
    json.dump(res, open(out_path, "w"))


# ---------------------------------------------------------------- compare (host)
def compare(cfg, a, b):
    P = plan(cfg)
    py, ff = (json.load(open(f)) for f in (a, b))
    bad = []

    def check(name, ok, detail=""):
        print(("PASS " if ok else "FAIL ") + name + ("" if ok else f": {detail}"))
        if not ok:
            bad.append(name)
    both = (("python", py), ("ferrofire", ff))
    status = [r["name"] + ".status" for r in cfg["rtus"]]  # ferrofire only: one status node per RTU (ferrofire-z9mh.17)
    check("same node set in ns=2 (browse; ferrofire adds one status node per RTU), namespace index 2",
          py["browse"] == sorted(P) and ff["browse"] == sorted([*P, *status]) and py["ns2"] == ff["ns2"] == 2, (py["browse"][:2], ff["browse"][:2]))
    check("same data type (all Double)", py["type"] == ff["type"] and set(py["type"].values()) == {11}, set(ff["type"].values()))  # 11 is ua.VariantType.Double
    check("same writable nodes (UserAccessLevel write bit)", py["writable"] == ff["writable"] == {n: bool(v["write"]) for n, v in P.items()}, "differ")
    for nm, g in both:
        check(f"{nm}: every node Good with the RTU value within {SECS_WARM}s", g["warmup_s"] is not None, "warm-up timed out")
    maxd, maxe, qbad, worst = 0.0, 0.0, 0, ""
    for n, v in P.items():
        pv = [s[n][0] for s in py["samples"]]
        fv = [s[n][0] for s in ff["samples"]]
        d = max(max(pv) - min(fv), max(fv) - min(pv))
        if d > maxd:
            maxd, worst = d, n
        maxe = max(maxe, max(abs(x - v["init"]) for x in pv + fv))
        qbad += sum(s[n][1] != t[n][1] for s, t in zip(py["samples"], ff["samples"])) + sum(not s[n][1] for s in py["samples"] + ff["samples"])
    print(f"nodes {len(P)}, samples {len(py['samples'])} python / {len(ff['samples'])} ferrofire; max value diff {maxd:.4f} (node {worst}); max diff to the RTU value {maxe:.4f}")
    check(f"values agree within {VAL_TOL}", maxd <= VAL_TOL, f"{maxd} at {worst}")
    check("quality: every sample Good in both gateways", qbad == 0, f"{qbad} samples")
    wr = {}
    for n, v in P.items():
        if not v["write"]:
            continue
        x, y = py["writes"][n], ff["writes"][n]
        tol = 0.001 if v["dnp3"] else 1
        wr[n] = max(abs(x["rtu"] - x["expect"]), abs(y["rtu"] - y["expect"]), abs(x["rtu"] - y["rtu"]))
        if wr[n] > tol:
            check(f"write {n}", False, f"python {x}, ferrofire {y}")
    unit = "value" if any(v["dnp3"] for v in P.values()) else "counts"
    err = [max(abs(g["writes"][n]["rtu"] - g["writes"][n]["expect"]) for n in wr) for _, g in both]
    print(f"writes {len(wr)} nodes; RTU minus expected: python {err[0]:.4f}, ferrofire {err[1]:.4f}; python minus ferrofire {max(abs(py['writes'][n]['rtu'] - ff['writes'][n]['rtu']) for n in wr):.4f} ({unit})")
    for nm, g in both:
        rs = g.get("resends", {})
        if nm == "ferrofire":
            check("ferrofire: every write lands on the first send", not rs, rs)
        elif rs:  # a known Python gateway bug, not hidden: the final RTU value must still be right (checked above)
            print(f"NOTE python gateway bug (ferrofire-wu4f): {len(rs)} of {len(wr)} writes left a stale poll value on the RTU and were sent again: {rs}")
    ad = max((abs(py["after"][n][0] - ff["after"][n][0]) for n in wr), default=0)
    print(f"nodes read back after the writes: python {py['readback_s']} s, ferrofire {ff['readback_s']} s; max diff of the two nodes {ad:.4f} (one count is {(max(v["hi"] - v["lo"] for v in P.values()) / 65535):.4f} at the widest range)")
    check(f"read-back: after a poll each written node shows its own RTU's value (within {VAL_TOL})", py["readback_s"] is not None and ff["readback_s"] is not None)
    check("writes: the RTU holds the written value (within 1 count) after each gateway", not [n for n in wr if wr[n] > (0.001 if P[n]["dnp3"] else 1)])
    for nm, g in both:
        print(f"{nm}: rtu-1 lost: Bad after {g['bad_s']} s {g['bad_codes']}, other RTU still Good {g['others_good']}; Good again after {g['good_again_s']} s")
        check(f"{nm}: a lost RTU turns its nodes Bad and the other RTU stays Good, then recovers", g["bad_s"] is not None and g["others_good"] and g["good_again_s"] is not None)
    return 1 if bad else 0


if __name__ == "__main__":
    mode, cfg_path = sys.argv[1], sys.argv[2]
    cfg = json.load(open(cfg_path))
    if mode == "rtu":
        for name, xml in rtu_xml(cfg).items():
            open(os.path.join(sys.argv[3], name + ".xml"), "w").write(xml)
    elif mode == "rtus":
        print(*(f"{r['name']} {r['host']}" for r in cfg["rtus"]), sep="\n")
    elif mode == "run":
        asyncio.run(run(cfg, sys.argv[3]))
    else:
        sys.exit(compare(cfg, sys.argv[3], sys.argv[4]))
