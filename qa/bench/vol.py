"""The worktree's build volume for the bench runners (ferrofire-qd6). Binaries live in the volume (tools/target-volume.sh), mounted at /src/target-linux
as `make` does, so a bench builds into the same cache. Generated config goes to the host dir target-bench/ (under the /src bind mount, which the volume does not hide).
The host reads a binary only through sha256() and export()."""
import pathlib, subprocess

ROOT = pathlib.Path(__file__).resolve().parent.parent.parent
IMG = "ff-rust:22.04"
VOL = subprocess.run([str(ROOT / "tools/target-volume.sh")], capture_output=True, text=True, check=True).stdout.strip()
MNT = ["-v", f"{ROOT}:/src", "-v", f"{VOL}:/src/target-linux"]


def _run(vol, *cmd, mounts=()):
    return subprocess.run(["docker", "run", "--rm", "--platform", "linux/arm64", "-v", f"{vol}:/t:ro", *mounts, IMG, *cmd], capture_output=True, text=True, check=True).stdout


def sha256(path, vol=VOL):
    """Hex sha256 of `path` (relative to target-linux, e.g. release/ferrofire) in the volume."""
    return _run(vol, "sha256sum", f"/t/{path}").split()[0]


def export(paths, dest, vol=VOL):
    """Copy files of the volume (paths relative to target-linux) into the host dir `dest`, by base name. Two paths with one base name would overwrite each other, so that raises."""
    if len({pathlib.PurePath(p).name for p in paths}) != len(paths):
        raise ValueError(f"export flattens by base name, duplicates in {paths}")
    _run(vol, "cp", "-f", *[f"/t/{p}" for p in paths], "/out", mounts=["-v", f"{dest}:/out"])
