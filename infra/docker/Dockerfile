FROM ubuntu:22.04
# Ubuntu's own hostnames (ports/archive/security.ubuntu.com) are flaky or unresolvable from some networks (GitHub runners).
# apt-retry: per-file retries, a failed index fetch is an error, two attempts against the default mirrors, then
# the sources are pointed at a third-party mirror (MIRROR) and retried.
ARG MIRROR=http://mirror.us.leaseweb.net
COPY apt-retry /usr/local/bin/apt-retry
RUN printf 'Acquire::Retries "5";\nAPT::Update::Error-Mode "any";\n' > /etc/apt/apt.conf.d/80retry
RUN apt-retry curl gcc g++ pkg-config cmake file binutils ca-certificates git make && curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain 1.99.1
ENV PATH=/root/.cargo/bin:/root/.local/bin:$PATH
# Quality gates (ub-mode): rustfmt, clippy, coverage for crapper/mutator.
RUN rustup component add rustfmt clippy llvm-tools-preview \
 && curl -sSfL "https://github.com/taiki-e/cargo-llvm-cov/releases/latest/download/cargo-llvm-cov-$(uname -m)-unknown-linux-gnu.tar.gz" | tar xz -C /root/.cargo/bin
# uv, then unclebob's crapper (CRAP), dryer (duplication) and mutator (mutation testing), pinned.
# mutator imports crapper, so it gets crapper in its own tool venv.
# crapper imports download from tree_sitter_language_pack, gone in 2.0.0, so crapper and mutator need the same pins as dryer.
# dryer's parser is pinned too: tree-sitter 0.27 / language-pack 1.28 score the same src as 14 new duplicates (CI, 2026-11-29).
RUN curl -LsSf https://astral.sh/uv/install.sh | env UV_INSTALL_DIR=/root/.local/bin sh
ARG CRAPPER=git+https://github.com/unclebob/crapper@6fd92c4c9bcc56efb64a2f8743d5a2993bcfd42d
RUN uv tool install --python 3.11 "$CRAPPER" \
      --with tree-sitter==0.26.1 --with tree-sitter-language-pack==1.25.0 \
 && uv tool install --python 3.11 git+https://github.com/unclebob/dryer@66ff6d21a42c04afcad89c78a80066176d1294b0 \
      --with tree-sitter==0.26.1 --with tree-sitter-language-pack==1.25.0 \
 && uv tool install --python 3.11 git+https://github.com/unclebob/mutator@a5a0cb803b66e0cdb8bf471b3b08af701d424a41 --with "$CRAPPER" \
      --with tree-sitter==0.26.1 --with tree-sitter-language-pack==1.25.0
# Supply chain gate: licences + advisories + bans (deny.toml), pinned.
ARG DENY=0.20.2
RUN curl -sSfL "https://github.com/EmbarkStudios/cargo-deny/releases/download/${DENY}/cargo-deny-${DENY}-$(uname -m)-unknown-linux-musl.tar.gz" | tar xz --strip-components=1 -C /root/.cargo/bin --wildcards '*/cargo-deny'
# Parallel test runner for the coverage gate (`cargo llvm-cov nextest` in make crap): every test of every binary runs at once
# instead of one binary after another. Pinned.
ARG NEXTEST=0.9.152
RUN curl -sSfL "https://github.com/nextest-rs/nextest/releases/download/cargo-nextest-${NEXTEST}/cargo-nextest-${NEXTEST}-$(uname -m)-unknown-linux-gnu.tar.gz" | tar xz -C /root/.cargo/bin cargo-nextest
# Fuzzing (make fuzz): cargo-fuzz needs a nightly toolchain for the sanitizer flags; the project itself stays on the pinned stable.
RUN rustup toolchain install nightly --profile minimal && cargo install --locked cargo-fuzz
# MQTT tests (tests/mqtt_net.rs) start a real Mosquitto broker as a child process; openssl makes the throwaway CA for the TLS case.
RUN apt-retry --no-install-recommends mosquitto mosquitto-clients openssl && rm -rf /var/lib/apt/lists/*
# HELICS (BSD-3-Clause) for the `helics` feature's tests: libhelics is dlopen'd at run time, never linked (docs/superpowers/specs/2026-11-21-helics-federate-design.md).
# The shared release bundles libzmq (rpath) and needs only glibc; pinned by sha256 per architecture.
ARG HELICS=3.7.1
RUN case "$(uname -m)" in \
      aarch64) sha=32e8fbf63525c6f00ff580bd6281fa5372683ca8194dd328f1a0c3a0c01a1120 ;; \
      x86_64)  sha=6f4ad54f1330ecdec951661be7c3851fa055febdf7cb9e6d3753cbff9b4d1a8d ;; \
    esac \
 && curl -sSfL -o /tmp/helics.tgz "https://github.com/GMLC-TDC/HELICS/releases/download/v${HELICS}/Helics-shared-${HELICS}-Linux-$(uname -m).tar.gz" \
 && echo "$sha  /tmp/helics.tgz" | sha256sum -c - \
 && mkdir /opt/helics && tar xzf /tmp/helics.tgz -C /opt/helics --strip-components=1 && rm /tmp/helics.tgz
ENV FERROFIRE_HELICS_LIB=/opt/helics/lib64/libhelics.so
