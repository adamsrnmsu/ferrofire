"""The checks of make opc-e2e (qa/conformance/opc/e2e.sh). `client.py 1` runs the checks against a live RTU, `client.py 2` after the RTU stopped.
One PASS or FAIL line for each check. Exit 1 if any check failed."""
import asyncio, json, socket, struct, sys, time
from asyncua import Client, ua

URL = "opc.tcp://ff-opc-dut:4840"
RTU = ("ff-opc-rtu", 5020)
CFG = json.load(open("/tmp/gateway.json"))
NODES = sorted(p["node"] for r in CFG["rtus"] for p in r["points"])
STATUS = [r["name"] + ".status" for r in CFG["rtus"]]  # 1 while the RTU answers, 0 when lost, always Good
SP, LEVEL = "rtu1.setpoint", "rtu1.level"
bad = 0


def report(name, ok, detail=""):
    global bad
    bad += not ok
    print(f"{'PASS' if ok else 'FAIL'} {name}" + (f": {detail}" if detail and not ok else ""), flush=True)


async def check(name, fn):
    try:
        ok = await fn()
        report(name, ok is not False, "returned False")
    except Exception as e:  # a check that raises has failed
        report(name, False, f"{type(e).__name__}: {e}")


def modbus(pdu):
    """One Modbus/TCP request to the RTU (unit 1); the reply PDU."""
    with socket.create_connection(RTU, timeout=5) as s:
        s.sendall(struct.pack(">HHHB", 1, 0, len(pdu) + 1, 1) + pdu)
        r = s.recv(256)
    return r[7:]


def hr_read():
    return struct.unpack(">H", modbus(struct.pack(">BHH", 3, 40000, 1))[2:4])[0]


def hr_write(raw):
    modbus(struct.pack(">BHH", 6, 40000, raw))


async def until(cond, secs=20):
    end = time.time() + secs
    while time.time() < end:
        if await cond():
            return True
        await asyncio.sleep(0.2)
    return False


class Seen:
    def __init__(self):
        self.vals = []

    def datachange_notification(self, node, val, data):
        self.vals.append(val)


async def phase1():
    async with Client(URL) as c:
        report("connect with security None", True)

        async def ns():
            return await c.get_namespace_index("urn:waterway:opc") == 2
        await check("namespace urn:waterway:opc is index 2", ns)

        async def endpoints():
            eps = await c.get_endpoints()
            return {e.SecurityPolicyUri.rsplit("#", 1)[-1] for e in eps} == {"None"}
        await check("endpoints offer security None only (no Basic256Sha256)", endpoints)

        async def browse():
            kids = await c.nodes.objects.get_children()
            got = sorted(k.nodeid.Identifier for k in kids if k.nodeid.NamespaceIndex == 2)
            return got == sorted(NODES + STATUS)
        await check("browse ns=2 lists the configured nodes and one status node per RTU", browse)

        def node(n):
            return c.get_node(ua.NodeId(n, 2))

        async def read():
            dv = await node(LEVEL).read_data_value()
            return dv.StatusCode.is_good() and abs(dv.Value.Value - 250.0) < 1.0
        await check("read rtu1.level is Good and 250", lambda: until(read, 10))

        async def subscribe():
            seen = Seen()
            sub = await c.create_subscription(100, seen)
            await sub.subscribe_data_change(node(SP))
            hr_write(32768)  # the RTU changes: 500.0 of 0..1000
            ok = await until(lambda: asyncio.sleep(0, any(abs(v - 500.0) < 0.1 for v in seen.vals)))
            await sub.delete()
            return ok
        await check("subscription receives a data change from the RTU", subscribe)

        async def write():
            await node(SP).write_value(750.0)
            return await until(lambda: asyncio.sleep(0, abs(hr_read() - 49151) <= 1))
        await check("write rtu1.setpoint reaches the RTU register", write)

        async def denied():
            try:
                await node(LEVEL).write_value(1.0)
            except ua.UaStatusCodeError as e:
                return e.code == ua.StatusCodes.BadUserAccessDenied
            return False
        await check("write to read-only rtu1.level is BadUserAccessDenied", denied)


async def phase2():
    async with Client(URL) as c:
        async def bad_nodes():
            dvs = [await c.get_node(ua.NodeId(n, 2)).read_data_value(raise_on_bad_status=False) for n in NODES]
            return all(not d.StatusCode.is_good() for d in dvs)
        await check("RTU stopped: its nodes turn Bad", lambda: until(bad_nodes, 30))

        async def lost():
            dvs = [await c.get_node(ua.NodeId(n, 2)).read_data_value(raise_on_bad_status=False) for n in STATUS]
            return all(d.StatusCode.is_good() and d.Value.Value == 0.0 for d in dvs)
        await check("RTU stopped: its status node reads 0, with status Good", lambda: until(lost, 30))


asyncio.run(phase1() if sys.argv[1] == "1" else phase2())
sys.exit(1 if bad else 0)
