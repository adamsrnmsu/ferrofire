# Bundles

A bundle is a model packed into a copy of the `ferrofire` executable, so that one file is a ready-to-run provider. Copy it to a machine
with nothing installed and run it. Use it where you want to ship a plant without shipping the model files, the ferrofire archive and the
command line that goes with them.

## What is in the file

The file is the ferrofire executable followed by the model, and by any case files the model names (a power-flow `case` file, for
example). For a diagram, that is the file of its [`feeder` block](studio.md#feeder-block). A trailer at the end holds the payload's length and its SHA-256 checksum. At start the executable reads the trailer. If the
length or checksum does not hold it refuses to run, so a damaged copy never runs a partial model.

At start the bundled model is written to a temporary folder named `ferrofire-bundle-<checksum>`, and the provider runs from there. It is
written once and reused on later starts.

## Make one

From the command line:

```sh
ferrofire bundle models/waterway.yaml --target aarch64 -o provider
```

`--target` is `x86_64` or `aarch64`, the architecture of the machine that will run it. The output is a copy of the executable that runs
the command, so the target must match it. To bundle for the other architecture, or from a Mac, pass `--base` with a Linux executable
of the target architecture, for example the one inside a [release archive](install.md#which-archive):

```sh
ferrofire bundle models/waterway.yaml --target x86_64 --base ferrofire-2026.12.22-x86_64-linux-musl/ferrofire -o provider
```

Asked for the wrong architecture without `--base`, it says so and writes nothing:

```text
base /src/target-linux/debug/ferrofire is aarch64, target is x86_64
```

On a Mac the running executable is not a Linux program, and without `--base` the command stops with
`base is a macOS (Mach-O) executable: a bundle needs a Linux (ELF) ferrofire as its base`.

`--bench report.json` also carries a report written by `ferrofire bench --json`. A bundled provider started on a machine other than the one
the report came from prints a warning.

In the studio, **Bundle ▾** does the same for the open diagram and keeps the file in `<models folder>/bundles/<name>-<arch>`. A run-only
(version 1) model bundles the same way. See the [Studio guide](studio-guide.md#export-a-bundle).

## Run one

Started without a subcommand, a bundle runs its model, and takes the options of `ferrofire run`:

```sh
./provider --server tcp://127.0.0.1:5555
```

```text
Info: ferrofire run: /tmp/ferrofire-bundle-ceb6f925bb4bf1c2/waterway.yaml dt=0.05s; REP tcp://127.0.0.1:5555; RADIO udp://*;239.0.0.1:40000 group 54386972605942b every 0.1s
```

Every other subcommand still works on it, for example `./provider --version` or `./provider check --help`, so the same file can also
run `probe`, `top` and the rest. The bundle is a full ferrofire, so it is as large as the executable it was made from.

## See also

- [Frontends](frontends.md): the other ways to start the engine, and what a bundle replaces on a range.
- [Install](install.md): where Linux base executables come from.
