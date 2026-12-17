"""Build one compact fixture per block from the raw firstscan output.
Usage: python3 make.py <dir> [known]. <dir> holds cases_<B>.json (inputs) and out/<B>.json (firstscan --json output).
With a second argument, the script copies the known_diff.json entries in this directory into the fixtures."""
import json, sys
src = sys.argv[1]
KNOWN = json.load(open("known_diff.json")) if len(sys.argv) > 2 else {}
for b in ["TON", "TOF", "TP", "CTU", "CTD", "R_TRIG", "F_TRIG"]:
    c = json.load(open(f"{src}/cases_{b}.json"))
    log = json.load(open(f"{src}/out/{b}.json"))["log"]
    q = [int(m["message"][2:]) for m in log if m["message"].startswith("q ")]
    v = [int(m["message"][2:]) for m in log if m["message"].startswith("v ")]
    assert len(q) == len(v) == len(c["a"])
    f = {"block": b, "scan_ms": 10, "a": c["a"], **{k: c[k] for k in ("b", "pt", "pv") if k in c}, "q": q, "v": v,
         "known_diff": KNOWN.get(b, [])}
    json.dump(f, open(f"{b.lower()}.json", "w"), indent=None, separators=(",", ":"))
    open(f"{b.lower()}.json", "a").write("\n")
