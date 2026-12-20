#!/usr/bin/env python3
"""report.py [RESULTS_DIR] [OUT_PREFIX]: summarise the fdchan runs. Median over reps per (stack, tags, channels).
Writes <OUT_PREFIX>.csv (every key metric) and <OUT_PREFIX>.md (tables); with matplotlib available also <OUT_PREFIX>.png (and CHART_SVG, if set). Stdlib otherwise.\nRun: CHART_SVG=docs/img/charts/13-fd-channels.svg uv run --with matplotlib python qa/bench/fdchan/report.py
"""
import collections, csv, glob, os, re, statistics, sys

RES = sys.argv[1] if len(sys.argv) > 1 else "docs/bench/results/fdchan"
OUTP = sys.argv[2] if len(sys.argv) > 2 else os.path.join(RES, "summary")
KEYS = {
    "idle cpu %": ("idle", "-", "cpu_pct"),
    "stream 10 Hz cpu %": ("stream", "10hz", "cpu_pct"),
    "stream 100 Hz cpu %": ("stream", "100hz", "cpu_pct"),
    "RSS MB": ("stream", "100hz", "rss_mb"),
    "s2r p50 ms": ("s2r", "10hz", "ms_p50"),
    "s2r p99 ms": ("s2r", "10hz", "ms_p99"),
    "channel spread p50 ms": ("s2r", "10hz", "spread_ms_p50"),
    "s2r missed": ("s2r", "10hz", "missed"),
    "reads/s, 1 client/ch": ("read", "c1x", "req_per_s"),
    "read p99 us, 1 client/ch": ("read", "c1x", "us_p99"),
    "reads/s, 4 clients/ch": ("read", "c4x", "req_per_s"),
    "read p99 us, 4 clients/ch": ("read", "c4x", "us_p99"),
    "cpu % under 4 clients/ch": ("read", "c4x", "cpu_pct"),
    "bad registers at end": ("end", "-", "bad_regs_total"),
}
STACKS = ["ferrofire-1p", "ferrofire-np", "stock-np"]

runs = collections.defaultdict(list)
for f in glob.glob(os.path.join(RES, "*.metrics.csv")):
    m = re.match(r"(.+)_T(\d+)_N(\d+)_rep(\d+)\.metrics\.csv", os.path.basename(f))
    if not m:
        continue
    vals = {}
    for row in csv.DictReader(open(f)):
        for k, (ph, var, met) in KEYS.items():
            if row["phase"] == ph and row["variant"].startswith(var) and row["metric"] == met:
                vals[k] = float(row["value"])
    runs[(m[1], int(m[2]), int(m[3]))].append(vals)

med = {key: {k: statistics.median([r[k] for r in rs if k in r]) for k in KEYS if any(k in r for r in rs)} for key, rs in runs.items()}
reps = {key: len(rs) for key, rs in runs.items()}
tags = sorted({k[1] for k in med}); chans = sorted({k[2] for k in med})

with open(OUTP + ".csv", "w", newline="") as f:
    w = csv.writer(f)
    w.writerow(["stack", "tags", "channels", "reps", *KEYS])
    for key in sorted(med):
        w.writerow([*key, reps[key], *[f"{med[key].get(k, float('nan')):.4g}" for k in KEYS]])

fmt = lambda v: "-" if v is None else (f"{v:,.0f}" if abs(v) >= 100 else f"{v:.3g}")
lines = [f"# fdchan summary (median of reps; {RES})\n"]
for k in KEYS:
    lines.append(f"\n## {k}\n\n| tags | ch | " + " | ".join(STACKS) + " |\n|---|---|" + "---|" * len(STACKS))
    for t in tags:
        for n in chans:
            lines.append(f"| {t} | {n} | " + " | ".join(fmt(med.get((s, t, n), {}).get(k)) for s in STACKS) + " |")
open(OUTP + ".md", "w").write("\n".join(lines) + "\n")
print(open(OUTP + ".md").read())

try:
    import matplotlib
    matplotlib.use("Agg")
    import matplotlib.pyplot as plt
except ImportError:
    sys.exit(0)
panels = ["stream 100 Hz cpu %", "RSS MB", "s2r p50 ms", "reads/s, 4 clients/ch"]
fig, axs = plt.subplots(len(panels), len(chans), figsize=(4.2 * len(chans), 3.1 * len(panels)), squeeze=False)
colors = {"ferrofire-1p": "#e4572e", "ferrofire-np": "#f3a712", "stock-np": "#29335c"}
labels = {"ferrofire-1p": "ferrofire, 1 process", "ferrofire-np": "ferrofire, N processes", "stock-np": "bennu, N processes"}
for i, k in enumerate(panels):
    for j, n in enumerate(chans):
        ax = axs[i][j]
        for s in STACKS:
            xs = [t for t in tags if k in med.get((s, t, n), {})]
            ax.plot(xs, [med[(s, t, n)][k] for t in xs], "o-", color=colors[s], label=labels[s])
        ax.set_xscale("log"); ax.set_xticks(tags); ax.set_xticklabels(tags); ax.grid(alpha=.3)
        if i == 0: ax.set_title(f"{n} channels")
        if j == 0: ax.set_ylabel(k)
        if i == len(panels) - 1: ax.set_xlabel("tags")
axs[0][0].legend(fontsize=8)
fig.suptitle("Field device: N Modbus channels, one process vs N processes (median of reps)")
fig.tight_layout()
fig.savefig(OUTP + ".png", dpi=110)
print("chart", OUTP + ".png")
if os.environ.get("CHART_SVG"):   # the docs chart: docs/img/charts/13-fd-channels.svg
    fig.savefig(os.environ["CHART_SVG"])
    print("chart", os.environ["CHART_SVG"])
