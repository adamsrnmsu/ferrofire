# Install

ferrofire is one executable, `ferrofire`, with the studio editor built in. Each [release](https://github.com/adamsrnmsu/ferrofire/releases)
has five archives and a checksum file:

- `ferrofire-<version>-x86_64-linux-musl.tar.gz`
- `ferrofire-<version>-x86_64-linux-gnu.tar.gz`
- `ferrofire-<version>-aarch64-linux-musl.tar.gz`
- `ferrofire-<version>-aarch64-linux-gnu.tar.gz`
- `ferrofire-<version>-aarch64-macos.tar.gz`, a native build for Apple Silicon
- `SHA256SUMS`

`<version>` is the release without its leading `v`: release `v2026.12.22` has `ferrofire-2026.12.22-...`. Each archive unpacks into a
folder of the same name holding `ferrofire`, `README.md`, `LICENSE` and `NOTICE`.

## Which archive

`aarch64` is the same CPU family as `arm64`: pick `aarch64` for an ARM64 machine such as a Raspberry Pi, an AWS Graviton instance or an Apple
Silicon Mac. `x86_64` is a normal Intel or AMD 64-bit PC.

| You are on | Use |
|---|---|
| A Mac with Apple Silicon (M1 or later) | `aarch64-macos` |
| Linux, and you do not need `simulink` mode | `linux-musl` for your CPU |
| Linux, and you use `simulink` mode with stock bennu's Simulink provider | `linux-gnu` for your CPU |
| Not sure which Linux | `linux-musl`; it runs on any Linux of that CPU |

- `musl` is fully static, with no libc dependency. It cannot do `simulink` mode against a glibc bennu provider, because musl lays out POSIX
  shared memory and semaphores differently.
- `gnu` is linked against glibc only, built for glibc 2.17, so it runs on glibc 2.17 and newer (CentOS 7, Debian 9, Ubuntu 16.04 and newer).
  Use it for `simulink` mode with the stock bennu Simulink provider.
- `aarch64-macos` links only macOS system libraries and is ad-hoc signed, not notarized. `simulink` mode needs the Linux bennu provider,
  so use a Linux archive for that on a range.

## Download

With the [GitHub CLI](https://cli.github.com/), which picks the latest release:

```sh
gh release download --repo adamsrnmsu/ferrofire --pattern '*x86_64-linux-musl.tar.gz' --pattern SHA256SUMS
```

Or with `curl`, naming the version:

```sh
VERSION=2026.12.22
curl -LO https://github.com/adamsrnmsu/ferrofire/releases/download/v$VERSION/ferrofire-$VERSION-x86_64-linux-musl.tar.gz
curl -LO https://github.com/adamsrnmsu/ferrofire/releases/download/v$VERSION/SHA256SUMS
```

## Verify and unpack

In the folder with both downloads:

```sh
sha256sum --ignore-missing -c SHA256SUMS      # on a Mac: shasum -a 256 --ignore-missing -c SHA256SUMS
tar xzf ferrofire-*-x86_64-linux-musl.tar.gz
cd ferrofire-*-x86_64-linux-musl
./ferrofire --version
```

`SHA256SUMS` lists every archive in the release, and `--ignore-missing` skips the ones you did not download. Then go to the
[Quick start](quickstart.md).

## macOS

A copy downloaded with a browser is quarantined by Gatekeeper. Clear it once:

```sh
xattr -d com.apple.quarantine ferrofire
```

A download with `gh release download` or `curl` is not quarantined. Then:

```sh
./ferrofire studio --dir models
```

and open <http://127.0.0.1:7654>.

!!! note "Bundles for Linux from a Mac"
    The running executable on a Mac is not a Linux program, so `bundle` for a Linux target needs a Linux base. Pass `--base-aarch64` and
    `--base-x86-64` to the studio, or `--base` to `ferrofire bundle`, with the binary from a Linux archive. Without it,
    `ferrofire bundle` stops with `base is a macOS (Mach-O) executable`. The Bundle menu of the studio says the same for the
    architecture of the Mac. For the other architecture, it reports that there is no base executable and names the flag to pass. See
    [Bundles](bundles.md).

!!! note "Multicast on one Mac"
    To publish and subscribe on the same Mac, use `udp://127.0.0.1;239.0.0.1:40000` on both sides. With the default `*` interface,
    a subscriber on the same Mac did not receive the updates.

## Nightly

`nightly` is a prerelease rebuilt every Monday (or by hand) from the head of `main`. It is an **untested** build of that commit, not a
version; the release title names the commit. Use a `vYYYY.M.D` release for anything that matters.

## What was tried where

- `musl`: runs on any Linux kernel with the matching CPU. The aarch64 build ran (`--version`, `check --help`) on CentOS 7 (glibc 2.17), Debian 9, Ubuntu 16.04, Alpine and BusyBox.
- `gnu`: needs glibc 2.17 or newer; every release build is checked to need no newer glibc symbol. `--version` ran on CentOS 7, Debian 9 and Ubuntu 16.04 for both CPUs (x86_64 under emulation).
- Both x86_64 builds run `--version` on every release build.
- `aarch64-macos`: the Quick start was run from the release archive on Apple Silicon.

## `simulinksolver`

`simulinksolver` is not a separate download. It is `ferrofire` run under that name: `ln -s ferrofire simulinksolver`. Use the `gnu`
archive (or `make linux`) for `simulink` mode on a range.

## Shell completions and help

Every subcommand has `--help`. A mistyped subcommand or flag gets a "did you mean" suggestion, and a malformed command line exits 2.
`ferrofire completions bash|zsh|fish|elvish|powershell` prints a completion script, for example
`ferrofire completions bash > /etc/bash_completion.d/ferrofire`.

## Build from source

You do not need Rust on the host. Every build and test runs in a container, and the pinned compiler is in `rust-toolchain.toml`.

- **Docker** is required.
- **[uv](https://docs.astral.sh/uv/)** is required for `make docs` (this site) and `make golden` (reference results for the tests).
- **Node** is required for `make web`, which builds the studio editor that the next build embeds. Without it the binary builds, and
  `ferrofire studio` serves a short "no editor" notice instead of the editor.

```sh
git clone https://github.com/adamsrnmsu/ferrofire && cd ferrofire
make web      # the studio editor (Node)
make linux    # glibc aarch64 binaries into dist/ (x86_64: PLATFORM=linux/amd64 tools/build-linux.sh)
```

Other targets, and the test gates, are in [Development](development.md).
