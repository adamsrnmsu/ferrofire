#!/bin/sh
# Sourced by e2e.sh and parity.sh (set `here` first). The container setup that both need.
FF_BIN=${FF_BIN:-$here/../../../target-linux/debug/ferrofire}
# opc_box NAME IMAGE [docker run options]: a running container with the ferrofire binary at /usr/local/bin/ferrofire
opc_box() {
  _n=$1; _img=$2; shift 2
  docker run -d --name "$_n" "$@" "$_img" sleep 900 >/dev/null
  docker cp "$FF_BIN" "$_n":/usr/local/bin/ferrofire
}
# opc_pip NAME PACKAGE...: pip install in that container
opc_pip() { _n=$1; shift; docker exec "$_n" pip install -q --no-cache-dir --disable-pip-version-check "$@" >/dev/null; }
