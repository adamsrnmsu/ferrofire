# GNU Octave from Debian trixie apt, for the MATPOWER 8.1 goldens (tools/golden-cpf.sh, tools/golden-opf.sh). Not used by the tests.
FROM debian:trixie@sha256:3cda3ca472ce45507a5109c6a3907093e24d9ae67d55954c9a07a45665dafba2
RUN apt-get update -qq && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends octave >/dev/null \
    && rm -rf /var/lib/apt/lists/*
