#!/bin/sh
# Fail if a compose host has other IPs than the topology, or if two services share an IP.
# Usage: ip-check.sh [compose.yml] [topology.yaml]
here=$(cd "$(dirname "$0")" && pwd)
compose=${1:-$here/docker-compose.yml}
topo=${2:-$here/../../../tests/fixtures/range/soap/topology.yaml}
docker compose -f "$compose" config --format json | python3 -c '
import json, re, sys
cfg = json.load(sys.stdin)
want, host = {}, None
for line in open(sys.argv[1]):
    m = re.match(r"\s*hostname:\s*(\S+)", line)
    if m:
        host = m.group(1)
        want[host] = set()
    m = re.match(r"\s*-?\s*address:\s*(\S+)", line)
    if m and host:
        want[host].add(m.group(1))
bad, seen = 0, {}
for name, svc in cfg["services"].items():
    h = svc.get("hostname", name)
    ips = {n["ipv4_address"] for n in svc.get("networks", {}).values() if n and n.get("ipv4_address")}
    for ip in ips:
        if seen.setdefault(ip, name) != name:
            print(f"FAIL {ip} used by {seen[ip]} and {name}"); bad = 1
    if h in want and ips != want[h]:
        print(f"FAIL {h}: compose {sorted(ips)}, topology {sorted(want[h])}"); bad = 1
    elif h in want:
        print(f"ok   {h}: {sorted(ips)}")
sys.exit(bad)
' "$topo"
