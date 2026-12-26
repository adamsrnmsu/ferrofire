#!/usr/bin/env python3
"""Run the field-device channel bench (fdchan): the same tags served on N Modbus channels, by ONE process or by N processes.

Stacks (env STACKS):
  ferrofire-1p   one `ferrofire field-device`, N <modbus-server>s in one config
  ferrofire-np   N `ferrofire field-device` processes, one server each (control: same code, split like stock)
  stock-np       N `bennu-field-deviced` processes, one server each (stock runs one modbus-server per process)
  stock-1p       one `bennu-field-deviced` with the N-server config (sanity: stock serves only the first; run once, expected to fail on channel 2)
Every process of a device runs in ONE container (alias `rtu`), so the harness (alias `provider`, sharing its PID namespace) sums cpu and RSS over all of them.
Matrix: TAGS (10,50,100,1000) x CHANNELS (2,5,10) x STACKS x REPS (3); stack order rotates with the rep. Raw: OUTDIR (docs/bench/results/fdchan).
Env: REPS, TAGS, CHANNELS, STACKS, OUTDIR, SECS (5), FLIPS (30), RATES (10,100), STOCK_IMAGE (ffc-stock-2026.11.03:22.04), NOBUILD=1.
"""
import gzip, os, pathlib, subprocess, sys, time

ROOT = pathlib.Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / "qa/bench"))
import vol  # noqa: E402  (ferrofire-qd6: the build volume)
ENV = lambda k, d: os.environ.get(k, d).split(",")
REPS = int(os.environ.get("REPS", "3"))
TAGS, CHANNELS = [int(x) for x in ENV("TAGS", "10,50,100,1000")], [int(x) for x in ENV("CHANNELS", "2,5,10")]
STACKS = ENV("STACKS", "ferrofire-1p,ferrofire-np,stock-np")
SECS, FLIPS, RATES = os.environ.get("SECS", "5"), os.environ.get("FLIPS", "30"), os.environ.get("RATES", "10,100")
OUT = ROOT / os.environ.get("OUTDIR", "docs/bench/results/fdchan")
CFG = ROOT / "target-bench/fdchan/cfg"
LABEL, NET, PLAT, IMG = "ffchan=1", "ffchan", "linux/arm64", "ff-rust:22.04"
STOCK = os.environ.get("STOCK_IMAGE", "ffc-stock-2026.11.03:22.04")
MNT = vol.MNT
HARNESS = "/src/target-linux/fdchan-build/release/fdchan"
FF = "/src/target-linux/release/ferrofire"
BASE = 502


def sh(*a, check=True, **kw):
    return subprocess.run(a, check=check, text=True, **kw)


def out(*a):
    return sh(*a, capture_output=True, check=False).stdout.strip()


def build():
    sh("docker", "run", "--rm", "--platform", PLAT, *MNT, "-w", "/src", "-e", "CARGO_BUILD_JOBS=8", "-e", "CARGO_INCREMENTAL=0", IMG, "bash", "-c",
       "CARGO_TARGET_DIR=/src/target-linux cargo build --release && cd qa/bench/fdchan && CARGO_TARGET_DIR=/src/target-linux/fdchan-build cargo build --release --locked")


def cleanup():
    names = out("docker", "ps", "-a", "--filter", f"label={LABEL}", "--format", "{{.Names}}").split()
    if names:
        sh("docker", "rm", "-f", *names, check=False, capture_output=True)


def start_fd(stack, t, n):
    c = "/src/target-bench/fdchan/cfg"
    files = [f"{c}/T{t}-N{n}-1p.xml"] if stack.endswith("-1p") else [f"{c}/T{t}-p{BASE + k}.xml" for k in range(n)]
    common = ["docker", "run", "-d", "--label", LABEL, "--name", "ffc-fd", "--platform", PLAT, "--network", NET, "--network-alias", "rtu", *MNT]
    if stack.startswith("ferrofire"):
        script = " ".join(f"{FF} field-device --file {f} &" for f in files) + " wait"
        sh(*common, IMG, "bash", "-c", script, stdout=subprocess.DEVNULL)
    else:  # the stock daemon forks; the container lives as long as the first one does
        script = " && ".join(f"bennu-field-deviced --command start --env ch{k} --file {f}" for k, f in enumerate(files))   # --env: one pid file per instance
        sh(*common, STOCK, "bash", "-c", f"{script} && sleep 1 && exec tail --pid=$(pgrep -o bennu-field-d) -f /dev/null", stdout=subprocess.DEVNULL)


def run(rep, t, n, stack):
    base = OUT / f"{stack}_T{t}_N{n}_rep{rep}"
    if pathlib.Path(f"{base}.metrics.csv").exists() or pathlib.Path(f"{base}.expected-fail.txt").exists():
        return print("skip", base.name, flush=True)
    print("run ", base.name, time.strftime("%H:%M:%S"), flush=True)
    cleanup()
    t0, load0 = time.strftime("%FT%TZ", time.gmtime()), os.popen("uptime").read().split("load averages:")[-1].strip()
    sh("docker", "network", "create", NET, check=False, capture_output=True)
    start_fd(stack, t, n)
    time.sleep(2)
    procs = out("docker", "exec", "ffc-fd", "bash", "-c", "pgrep -c 'ferrofire|bennu-field-d' || true")
    ports = ",".join(str(BASE + k) for k in range(n))
    drv = sh("docker", "run", "--rm", "--label", LABEL, "--name", "ffc-drv", "--platform", PLAT, "--network", NET, "--network-alias", "provider", "--pid", "container:ffc-fd", *MNT, IMG,
             HARNESS, "--layout", f"/src/target-bench/fdchan/cfg/T{t}.json", "--stack", stack, "--fd-host", "rtu", "--ports", ports,
             "--out", "/src/" + str(base.relative_to(ROOT)), "--secs", SECS, "--flips", FLIPS, "--rates", RATES, capture_output=True, check=False, timeout=1800)
    fdlog = out("docker", "logs", "ffc-fd")
    cleanup()
    (OUT / f"{base.name}.driver.log").write_text(drv.stderr + drv.stdout)
    with gzip.open(f"{base}.fd.log.gz", "wt") as f:
        f.write(fdlog)
    binary = vol.sha256("release/ferrofire")[:16]
    (OUT / f"{base.name}.env.txt").write_text(
        f"stack {stack} tags {t} channels {n} rep {rep} processes_started {procs}\nstart {t0} end {time.strftime('%FT%TZ', time.gmtime())}\nharness_exit {drv.returncode}\n"
        f"commit {out('git', '-C', str(ROOT), 'rev-parse', 'HEAD')}\nferrofire_sha256 {binary}\nstock_image {STOCK} {out('docker', 'image', 'inspect', STOCK, '--format', '{{.Id}}')[:23]}\n"
        f"host_load_start {load0}\ndocker_vm {out('docker', 'info', '--format', 'cpus={{.NCPU}} mem={{.MemTotal}}')}\n")
    if drv.returncode:
        tail = (drv.stderr + drv.stdout)[-800:]
        if stack == "stock-1p" and drv.returncode == 3:   # expected: stock serves only the first <modbus-server>
            pathlib.Path(f"{base}.metrics.csv").rename(f"{base}.expected-fail.txt")
            return print("expected fail", base.name, tail.strip().splitlines()[-1:], flush=True)
        print("FAILED", base.name, tail, flush=True)
        pathlib.Path(f"{base}.metrics.csv").unlink(missing_ok=True)
        (OUT / f"{base.name}.failed.txt").write_text(drv.stderr + drv.stdout + "\n" + fdlog[-3000:])


if __name__ == "__main__":
    OUT.mkdir(parents=True, exist_ok=True)
    if not os.environ.get("NOBUILD"):
        build()
    sh("python3", str(ROOT / "qa/bench/fdchan/gen.py"), str(CFG))
    for rep in range(1, REPS + 1):
        for t in TAGS:
            for n in CHANNELS:
                k = (rep - 1) % len(STACKS)
                for stack in STACKS[k:] + STACKS[:k]:   # rotate who goes first
                    run(rep, t, n, stack)
