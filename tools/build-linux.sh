#!/usr/bin/env bash
# Build ferrofire for aarch64-unknown-linux-gnu (glibc 2.35, jammy) in a container; outputs dist/ferrofire and dist/simulinksolver.
# Must be glibc, not musl: POSIX named semaphores in /dev/shm are shared with the glibc bennu-simulink-provider and
# musl's sem_t layout is incompatible. jammy = the guest images' glibc, so the binary runs on every guest.
# On an Apple-silicon Mac Docker Desktop runs linux/arm64 natively; set PLATFORM=linux/amd64 for an x86-64 build
# (emulated, slow). Non-arm64 builds get their own image tag (ff-rust:22.04-amd64), target dir (target-linux-amd64)
# and output dir (dist/linux-amd64/), so they never touch the arm64 image, artifacts or dist/ferrofire.
# CARGO_BUILD_JOBS, if set, is passed through to cargo (unset = cargo's default parallelism).
set -euo pipefail
here="$(cd "$(dirname "$0")/.." && pwd)"
plat="${PLATFORM:-linux/arm64}"
if [ "$plat" = linux/arm64 ]; then sfx=""; out=dist; else sfx="-${plat#linux/}"; out="dist/linux-${plat#linux/}"; fi
img="ff-rust:22.04$sfx"; tgt="target-linux$sfx"
docker image inspect "$img" >/dev/null 2>&1 || docker build --platform "$plat" -t "$img" "$here/infra/docker"
# TARGET_VOLUME=0: bind-mount target-linux (slow on Docker Desktop virtiofs); default: a named volume, see the Makefile (ferrofire-649). dist/ stays a bind mount.
vol=""; [ "${TARGET_VOLUME:-1}" = 0 ] || vol="-v $("$here/tools/target-volume.sh" "$here" "$sfx"):/src/$tgt"
docker run --rm --platform "$plat" -v "$here":/src $vol -w /src -e CARGO_TARGET_DIR="/src/$tgt" -e CARGO_FLAGS="${CARGO_FLAGS:-}" -e TGT="$tgt" -e OUT="$out" ${CARGO_BUILD_JOBS:+-e CARGO_BUILD_JOBS="$CARGO_BUILD_JOBS"} "$img" bash -c '
  set -e # a container that runs dist/ferrofire keeps cp from replacing it ("Text file busy")
  cargo build --release $CARGO_FLAGS
  mkdir -p $OUT; cp $TGT/release/ferrofire $OUT/ferrofire; cp $TGT/release/ferrofire $OUT/simulinksolver
  file $OUT/ferrofire; objdump -T $OUT/ferrofire | grep -o "GLIBC_[0-9.]*" | sort -uV | tail -1; echo "needed: $(readelf -d $OUT/ferrofire | grep -o "lib[a-z0-9_.+-]*\.so[0-9.]*" | tr "\n" " ")"'
