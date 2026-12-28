//! ferrofire CLI. Also the `simulinksolver` entry point: selected when argv[0] ends in `simulinksolver`.

#![forbid(unsafe_code)]

use clap::{CommandFactory, Parser, Subcommand};
use ferrofire::model::{Model, Value};

#[derive(Parser)]
#[command(
    version,
    about = "Process and power-flow simulator for sceptre/phenix ranges"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Serve a model over the field-device REP protocol and publish its tags
    Run(ferrofire::bennu::RunArgs),
    /// Poll a field-device REP server and publish what it answers
    PullBridge(ferrofire::pull::PullCli),
    /// pybennu-power-solver compatible power-flow daemon
    Pypower(ferrofire::pypower::Cli),
    /// Shared-memory simulinksolver stand-in; takes `--model FILE`, ignores the legacy solver flags (-tf inf, -v, ...)
    #[command(disable_help_flag = true)]
    Simulink {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Offline run printing the model snapshot at t=0 and after N steps
    Check(CheckArgs),
    /// Toggle file logging, level and tail on a running process
    #[command(disable_help_flag = true)]
    Log {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Put the plant of a running provider (`run --rewind`) and its field devices back a number of seconds
    Rewind(ferrofire::rewind::Cli),
    /// Stop the plant of a running provider where a condition is true, or now, and show it next to its RTUs and gateway
    Break(ferrofire::breakpoint::BreakCli),
    /// Run a plant that `break` stopped for N model steps
    Step(ferrofire::breakpoint::StepCli),
    /// Let a plant that `break` stopped run on
    Continue(ferrofire::breakpoint::Provider),
    /// Query, read, write and watch tags on a running provider (bennu-probe equivalent)
    Probe(ferrofire::probe::ProbeCli),
    /// Talk SCPI to an instrument (the field device's <scpi-server> or a real one): send commands, read responses, check the error queue
    Scpi(ferrofire::scpi::client::ScpiArgs),
    /// Live view of tag values, age and staleness with a log pane (local process, datagram stream or recorded CSV)
    Top(ferrofire::top::TopArgs),
    /// Check a range's plumbing: provider reachable, multicast arriving, gaps, skew, stale tags; prints a fix per problem
    Doctor(ferrofire::doctor::DoctorArgs),
    /// pybennu groundtruth_monitor drop-in: provider datagrams -> Elasticsearch/OpenSearch bennu-YYYY.MM.DD
    #[cfg(feature = "elastic")]
    Groundtruth(ferrofire::groundtruth::Cli),
    /// Say which write did it: replay a recorded run offline with each write left out in turn
    Blame(ferrofire::blame::Cli),
    /// Say how many seconds are left to act after an event: for a person at the HMI, an OPC script and the logic of an RTU
    Margin(ferrofire::margin::Cli),
    /// Look for one write to an RTU that breaks a safety rule: the model and the logic of the RTUs run offline, with each write at each scan
    #[cfg(feature = "studio")]
    Prove(ferrofire::prove::Cli),
    /// Describe a tag from the model file: kind, expression, inputs, units, limits
    Explain {
        /// Model file
        #[arg(value_name = "MODEL.YAML")]
        path: String,
        tag: String,
    },
    /// Time a model's whole tick per event class against its dt; exit 1 when it does not fit
    Bench(ferrofire::bench::BenchArgs),
    /// Print a MATPOWER/PYPOWER case (.py or .m) as a version 2 block diagram of power blocks
    ImportCase {
        /// Case file
        #[arg(value_name = "CASE")]
        path: String,
    },
    /// Pack a model into a copy of a ferrofire executable: one file that is a provider
    Bundle {
        /// Model file
        #[arg(value_name = "MODEL.YAML")]
        model: String,
        /// Architecture of the output
        #[arg(long)]
        target: ferrofire::bundle::Arch,
        /// Executable to copy (default: this one)
        #[arg(long, value_name = "PATH")]
        base: Option<String>,
        /// Output file
        #[arg(short, value_name = "OUT")]
        o: String,
        /// A `ferrofire bench --json` report to carry; `run` warns when started on another host
        #[arg(long, value_name = "REPORT.JSON")]
        bench: Option<String>,
    },
    /// Stand-in for bennu-field-device: reads a sceptre config.xml, serves protocols over the provider's data
    FieldDevice(ferrofire::fd::Cli),
    /// OPC UA gateway: polls the RTUs of an opc_gateway.json and serves their points as OPC UA nodes
    #[cfg(feature = "proto-opcua")]
    Opc(ferrofire::opc::Cli),
    /// Supervise a pushable firmware executable as the field device; restart it when the firmware or config changes
    Watch(ferrofire::watch::Cli),
    /// Serve a directory of block diagrams over a JSON API and live events
    #[cfg(feature = "studio")]
    Studio(ferrofire::studio::StudioArgs),
    /// Check the guided lessons
    #[cfg(feature = "studio")]
    Lesson(ferrofire::lessons::Cli),
    /// List the starter templates, or write one into a directory
    Template(ferrofire::templates::Cli),
    /// Print a shell completion script
    Completions { shell: clap_complete::Shell },
}

/// Run as an install name (`simulinksolver`, `pybennu-power-solver`) when argv[0] says so.
fn by_install_name(prog: &str, rest: &[String]) -> bool {
    match prog {
        p if p.ends_with("simulinksolver") => ferrofire::simulink::main(rest),
        p if p.ends_with("pybennu-power-solver") => ferrofire::pypower::main(rest),
        _ => return false,
    }
    true
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (prog, rest) = args.split_first().expect("argv[0]");
    if by_install_name(prog, rest) {
        return;
    }
    dispatch(Cli::parse_from(bundled_args(&args)).cmd);
}

/// A bundled executable started without a subcommand runs its model; anything else is argv as given.
fn bundled_args(args: &[String]) -> Vec<String> {
    let Ok(exe) = std::env::current_exe() else {
        return args.to_vec(); // no path to look for a bundle in: behave as an unbundled executable
    };
    let Some(bundle) = ferrofire::bundle::embedded(&exe).unwrap_or_else(|e| fail(e)) else {
        return args.to_vec();
    };
    let top = |a: &String| {
        !a.starts_with('-') || matches!(a.as_str(), "-h" | "--help" | "-V" | "--version")
    };
    if args.get(1).is_some_and(top) {
        return args.to_vec();
    }
    let model = bundle.extract().unwrap_or_else(|e| fail(e));
    let mut run = vec![args[0].clone(), "run".into(), "--model".into()];
    run.push(model.to_string_lossy().into());
    run.extend_from_slice(&args[1..]);
    run
}

/// The subcommands that only read files or print; any other command is handed back.
fn offline(cmd: Cmd) -> Option<Cmd> {
    match cmd {
        Cmd::Check(a) => check(a),
        Cmd::Explain { path, tag } => explain(&path, &tag),
        Cmd::Completions { shell } => completions(shell),
        Cmd::ImportCase { path } => import_case(&path),
        Cmd::Template(a) => ferrofire::templates::main(a),
        #[cfg(feature = "studio")]
        Cmd::Lesson(a) => ferrofire::lessons::main(a),
        Cmd::Bundle {
            model,
            target,
            base,
            o,
            bench,
        } => bundle(&model, target, base, &o, bench.as_deref()),
        other => return Some(other),
    }
    None
}

/// The subcommands that look at a running range, or at a recorded or planned one.
fn inspect(cmd: Cmd) -> Option<Cmd> {
    match cmd {
        Cmd::Probe(a) => ferrofire::probe::main(a),
        Cmd::Scpi(a) => ferrofire::scpi::client::main(a),
        Cmd::Doctor(a) => ferrofire::doctor::main(a),
        Cmd::Top(a) => ferrofire::top::main(a),
        Cmd::Blame(a) => ferrofire::blame::main(a),
        Cmd::Margin(a) => ferrofire::margin::main(a),
        #[cfg(feature = "studio")]
        Cmd::Prove(a) => ferrofire::prove::main(a),
        other => return Some(other),
    }
    None
}

/// The subcommands that stop a running plant, let it go and put it back.
fn debug(cmd: Cmd) -> Option<Cmd> {
    match cmd {
        Cmd::Break(a) => ferrofire::breakpoint::break_main(a),
        Cmd::Step(a) => ferrofire::breakpoint::step_main(a),
        Cmd::Continue(a) => ferrofire::breakpoint::continue_main(a),
        Cmd::Rewind(a) => ferrofire::rewind::main(a),
        other => return Some(other),
    }
    None
}

/// The subcommands that act as the field device, exiting with its status.
fn device(cmd: Cmd) -> Option<Cmd> {
    match cmd {
        Cmd::FieldDevice(a) => {
            let code = ferrofire::fd::main(a);
            ferrofire::helics::finish(); // leaves the process itself when a federate call was abandoned
            std::process::exit(code)
        }
        Cmd::Watch(a) => std::process::exit(ferrofire::watch::main(a)),
        #[cfg(feature = "proto-opcua")]
        Cmd::Opc(a) => std::process::exit(ferrofire::opc::main(a)),
        Cmd::Bench(a) => std::process::exit(ferrofire::bench::main(a)),
        other => Some(other),
    }
}

fn dispatch(cmd: Cmd) {
    let cmd = offline(cmd).and_then(inspect).and_then(debug);
    let Some(cmd) = cmd.and_then(device) else {
        return;
    };
    match cmd {
        Cmd::Run(a) => ferrofire::bennu::main(a),
        Cmd::PullBridge(a) => ferrofire::pull::main(a),
        Cmd::Pypower(a) => ferrofire::pypower::run_cli(a),
        Cmd::Simulink { args } => ferrofire::simulink::main(&args),
        Cmd::Log { args } => ferrofire::log::main(&args),
        #[cfg(feature = "elastic")]
        Cmd::Groundtruth(a) => ferrofire::groundtruth::run_cli(a),
        #[cfg(feature = "studio")]
        Cmd::Studio(a) => ferrofire::studio::run(a).unwrap_or_else(|e| fail(e)),
        _ => {}
    }
}

/// Tag completion for `probe read|write|watch`, appended to the generated script: the names come from `probe cached-tags`
/// (the last `probe query`, read, write or watch). ponytail: elvish and powershell get the static script only.
fn tag_hook(shell: clap_complete::Shell) -> &'static str {
    use clap_complete::Shell::*;
    match shell {
        Bash => "\n_ferrofire_tags() {\n  local cur=${COMP_WORDS[COMP_CWORD]}\n  if [[ ${COMP_WORDS[1]} == probe && ${COMP_WORDS[2]} =~ ^(read|write|watch)$ && $cur != -* ]]; then\n    COMPREPLY=($(compgen -W \"$(ferrofire probe cached-tags 2>/dev/null)\" -- \"$cur\"))\n  else\n    _ferrofire \"$@\"\n  fi\n}\ncomplete -F _ferrofire_tags -o bashdefault -o default ferrofire\n",
        Zsh => "\n_ferrofire_tags() {\n  if [[ $words[2] == probe && $words[3] == (read|write|watch) && $words[CURRENT] != -* ]]; then\n    compadd -- ${(f)\"$(ferrofire probe cached-tags 2>/dev/null)\"}\n  else\n    _ferrofire \"$@\"\n  fi\n}\ncompdef _ferrofire_tags ferrofire\n",
        Fish => "\ncomplete -c ferrofire -n '__fish_seen_subcommand_from probe; and __fish_seen_subcommand_from read write watch' -f -a '(ferrofire probe cached-tags 2>/dev/null)'\n",
        _ => "",
    }
}

fn completions(shell: clap_complete::Shell) {
    clap_complete::generate(
        shell,
        &mut Cli::command(),
        "ferrofire",
        &mut std::io::stdout(),
    );
    print!("{}", tag_hook(shell));
}

/// A `--write` as typed: the value is a number, `true`/`false`, or (once the model is loaded) a mode name.
type RawWrite = (f64, String, String);

/// `tag=value[@t]` -> (t, tag, value text).
fn parse_write(s: &str) -> Result<RawWrite, String> {
    let bad = || format!("`{s}`: expected tag=value[@t]");
    let (tv, t) = s.split_once('@').unwrap_or((s, "0"));
    let (tag, v) = tv.split_once('=').ok_or_else(bad)?;
    Ok((
        t.parse().map_err(|_| bad())?,
        tag.to_string(),
        v.to_string(),
    ))
}

/// The value of a write: a number, `true`/`false`, or the name of one of the tag's modes (its index).
fn write_number(m: &Model, tag: &str, v: &str) -> Result<f64, String> {
    let modes = m.input_modes(tag);
    match (v, modes.and_then(|ms| ms.iter().position(|n| n == v))) {
        (_, Some(i)) => Ok(i as f64),
        ("true", _) => Ok(1.0),
        ("false", _) => Ok(0.0),
        _ => v.parse().map_err(|_| match modes {
            Some(ms) => format!("`{tag}={v}`: not a number or a mode ({})", ms.join(", ")),
            None => format!("`{tag}={v}`: expected a number or true/false"),
        }),
    }
}

#[derive(clap::Args)]
struct CheckArgs {
    /// Model file
    #[arg(value_name = "MODEL.YAML")]
    path: String,
    /// Steps to run
    #[arg(long, default_value_t = 100)]
    steps: usize,
    /// Tick length in seconds (default: the model's)
    #[arg(long)]
    dt: Option<f64>,
    /// Set a tag at model time t, repeatable
    #[arg(long = "write", value_name = "TAG=VALUE[@T]", value_parser = parse_write)]
    writes: Vec<RawWrite>,
}

/// Print what defines `tag` in the model file.
fn explain(path: &str, tag: &str) {
    let yaml = std::fs::read_to_string(path).unwrap_or_else(|e| fail(format!("{path}: {e}")));
    let dir = std::path::Path::new(path).parent();
    match ferrofire::model::explain(&yaml, dir, tag) {
        Ok(s) => print!("{s}"),
        Err(e) => fail(e),
    }
}

/// Print the case at `path` as a diagram.
fn import_case(path: &str) {
    let case =
        ferrofire::power::case::load_file(std::path::Path::new(path)).unwrap_or_else(|e| fail(e));
    use ferrofire::model::diagram::import;
    for w in import::warnings(&case) {
        eprintln!("{w}");
    }
    print!(
        "{}",
        ferrofire::model::diagram::to_yaml(&import::import_case(&case))
    );
}

/// Pack `model` into a copy of `base` (default: this executable).
fn bundle(
    model: &str,
    target: ferrofire::bundle::Arch,
    base: Option<String>,
    out: &str,
    bench: Option<&str>,
) {
    let base = base.map_or_else(
        || std::env::current_exe().unwrap_or_else(|e| fail(e)),
        Into::into,
    );
    let bench = bench.map(std::path::Path::new);
    ferrofire::bundle::write_with(&base, model.as_ref(), target, out.as_ref(), bench)
        .unwrap_or_else(|e| fail(e));
}

fn fail(msg: impl std::fmt::Display) -> ! {
    eprintln!("{msg}");
    std::process::exit(1)
}

/// `check --dt`, then the model's warnings and, for a feeder, the predicted worst tick (on stderr).
fn set_dt_and_predict(m: &mut Model, dt: Option<f64>, yaml: &str, path: &str) {
    if let Some(dt) = dt {
        if dt.is_nan() || dt <= 0.0 {
            fail("check: --dt must be > 0");
        }
        m.dt = dt;
    }
    if let Some(w) = ferrofire::bennu::tag_warning(m) {
        eprintln!("{w}");
    }
    match ferrofire::bench::predict(yaml, std::path::Path::new(path).parent(), m.dt) {
        Ok(lines) => lines.iter().for_each(|l| eprintln!("{l}")),
        Err(e) => fail(format!("{path}: {e}")),
    }
}

/// Offline run printing the snapshot at t=0 and after N steps; `--write tag=value@t` applies at model time t.
fn check(
    CheckArgs {
        path,
        steps,
        dt,
        writes,
    }: CheckArgs,
) {
    let yaml = std::fs::read_to_string(&path).unwrap_or_else(|e| fail(format!("{path}: {e}")));
    let mut m = Model::load_in(&yaml, std::path::Path::new(&path).parent())
        .unwrap_or_else(|e| fail(ferrofire::templates::load_error(e, &yaml, &path)));
    set_dt_and_predict(&mut m, dt, &yaml, &path);
    let writes: Vec<_> = writes
        .into_iter()
        .map(|(t, tag, v)| {
            write_number(&m, &tag, &v)
                .map(|x| (t, tag, Value::Analog(x)))
                .unwrap_or_else(|e| {
                    eprintln!("{e}\nFor more information, try '--help'.");
                    std::process::exit(2)
                })
        })
        .collect();
    for tag in ferrofire::blame::replay(&mut m, &writes, steps, |_, _| true) {
        eprintln!("write to unknown/readonly tag {tag} ignored");
    }
    println!("t={:.3}", m.time);
    for (tag, v) in m.snapshot() {
        match v {
            Value::Analog(x) => println!("{tag}={x:.6}"),
            Value::Binary(b) => println!("{tag}={b}"),
        }
    }
}
