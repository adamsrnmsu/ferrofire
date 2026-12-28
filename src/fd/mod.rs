//! `ferrofire field-device`: a Rust stand-in for `bennu-field-device` (docs/field-device-spec.md). The config loader,
//! datastore, provider link, logic engine and scan cycle live here; protocols are modules under `proto`.

pub mod cmdif;
pub mod config;
pub mod control;
pub mod eventlog;
pub mod helics;
pub mod input;
pub mod ladder;
pub mod ledger;
pub mod logic;
#[cfg(any(feature = "proto-iec61850", feature = "proto-iccp"))]
pub mod mms;
pub mod net;
pub mod offline;
pub mod proto;
pub mod scan;
pub mod store;
pub mod unread;

use config::{Config, Opts};
use scan::Output;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

/// How long a provider request waits for its reply (SPEC 3.2).
const PROVIDER_TIMEOUT_MS: i32 = 5000;
/// How long the device's stop waits for its external modules.
const MODULES_STOP: std::time::Duration = std::time::Duration::from_millis(5500);

/// (the group id is named: `crate::helics::Cli` is flattened in and is also called `Cli`)
#[derive(clap::Args, Default)]
#[group(id = "FieldDeviceCli")]
pub struct Cli {
    /// The sceptre config.xml (an absolute path, or searched in ., .., /etc/sceptre, /usr/share, /usr/local/share)
    #[arg(long, required_unless_present = "list_protocols")]
    file: Option<String>,
    /// Refuse stock quirks and soft failures (unknown tags in mappings, `&&` truncation)
    #[arg(long)]
    strict: bool,
    /// Modbus server: reproduce stock's 16-bit wrap of a value outside its register range (SPEC Q4) instead of clamping
    #[arg(long)]
    compat_wrap: bool,
    /// DNP3 server: sweep a tag the provider has not published yet as ONLINE 0, as stock does, instead of leaving it RESTART
    #[arg(long)]
    compat_startup: bool,
    /// Print the protocol modules this binary has and exit
    #[arg(long)]
    list_protocols: bool,
    /// Where installed external modules live (default $FERROFIRE_MODULES, else /opt/ferrofire/modules)
    #[arg(long)]
    modules_dir: Option<std::path::PathBuf>,
    /// Serve the control port (STATUS, LOG, REOPEN, REWIND and BY= beside the stock command interface verbs) at this endpoint; bare: tcp://127.0.0.1:1340. It has no
    /// authentication: bind a non-loopback address on a private network only
    #[arg(long, num_args = 0..=1, default_missing_value = control::DEFAULT)]
    control: Option<String>,
    /// HELICS overrides for a device with a `<helics>` section
    #[command(flatten)]
    helics: crate::helics::Cli,
}

/// Entry point of the subcommand; returns the process exit code.
pub fn main(cli: Cli) -> i32 {
    if cli.list_protocols {
        print!("{}", proto::list(proto::REGISTRY));
        return 0;
    }
    crate::trace::init();
    #[cfg(feature = "external")]
    if let Some(d) = cli.modules_dir {
        proto::external::manifest::set_dir(d);
    }
    let file = cli.file.unwrap_or_default();
    let mut cfg = match load(
        &file,
        proto::REGISTRY,
        &Opts {
            strict: cli.strict,
            compat_wrap: cli.compat_wrap,
            compat_startup: cli.compat_startup,
        },
    ) {
        Ok(c) => c,
        Err(e) => {
            tracing::error!(
                "bennu-field-device failed when loading the field device configuration file!\n{e}"
            );
            return 1;
        }
    };
    cfg.control = cli.control;
    crate::log::start("field-device");
    let code = match run_with(cfg, &cli.helics, CancellationToken::new(), true) {
        Ok(()) => 0,
        Err(e) => {
            tracing::error!("{e}");
            1
        }
    };
    crate::log::stop();
    code
}

pub fn load(
    file: &str,
    registry: &[(&str, proto::Start)],
    opts: &Opts,
) -> Result<Config, config::ConfigError> {
    let path = config::find_in(file, config::SEARCH)
        .ok_or_else(|| config::ConfigError(format!("{file}: not found")))?;
    let xml = std::fs::read_to_string(&path)
        .map_err(|e| config::ConfigError(format!("{}: {e}", path.display())))?;
    let dir = std::path::absolute(&path)
        .ok()
        .and_then(|p| p.parent().map(std::path::Path::to_path_buf))
        .unwrap_or_default();
    let mut cfg = Config::parse_in(&xml, &dir, registry, opts)?;
    cfg.file_sha256 = Some(crate::watch::hex(xml.as_bytes()));
    Ok(cfg)
}

/// Run the device until `stop` is cancelled (and, with `signals`, until SIGINT/SIGTERM). A receiver or provider link that cannot
/// start is logged and left out; the rest keeps running.
pub fn run(cfg: Config, stop: CancellationToken, signals: bool) -> Result<(), String> {
    run_with(cfg, &crate::helics::Cli::default(), stop, signals)
}

/// `run` with the `--helics-*` flags, which need a `<helics>` section. A federate that fails ends the device and is its error.
pub fn run_with(
    cfg: Config,
    flags: &crate::helics::Cli,
    stop: CancellationToken,
    signals: bool,
) -> Result<(), String> {
    // the runtime first: a failure to build it must not leave a federate thread running
    let mut rtb = runtime(cfg.modules.len());
    rtb.enable_all();
    let rt = rtb.build().map_err(|e| e.to_string())?;
    let fed = federate(&cfg, flags, &stop)?;
    let mut threads = receivers(&cfg, &stop);
    let outputs = cfg
        .outputs
        .iter()
        .map(|o| crate::transport::requester(&o.endpoint, PROVIDER_TIMEOUT_MS).map(Output::new))
        .collect::<Result<Vec<_>, _>>()?;
    // the external modules' tasks, waited for on stop; a compiled one is dropped at the runtime's shutdown as it always was
    let mut external = vec![];
    for (tag, start) in cfg.modules {
        tracing::info!("{tag}: starting");
        let task = rt.spawn(start(cfg.store.clone(), stop.clone()));
        if !proto::compiled(&tag) {
            external.push((tag, task));
        }
    }
    if let Some(ep) = cfg.control.clone() {
        rt.spawn(control::serve(
            ep,
            cfg.name.clone(),
            cfg.store.clone(),
            cfg.reopen,
            cfg.file_sha256.clone(),
            stop.clone(),
        ));
    }
    let (store, logic, ladder, cycle_ms) = (cfg.store.clone(), cfg.logic, cfg.ladder, cfg.cycle_ms);
    let stop2 = stop.clone();
    let reload = reload_flag(&rt, [signals, ladder.is_some()]);
    threads.push(std::thread::spawn(move || {
        scan::run(logic, ladder, outputs, store, cycle_ms, stop2, reload)
    }));
    rt.block_on(wait(&stop, signals));
    stop.cancel();
    rt.block_on(stopped(external));
    threads.into_iter().for_each(|t| {
        let _ = t.join();
    });
    let fed_end = federate_end(fed);
    rt.shutdown_timeout(std::time::Duration::from_secs(2));
    #[cfg(feature = "external")]
    if let Some(msg) = proto::external::take_fatal() {
        return Err(msg);
    }
    #[cfg(feature = "proto-opcua")]
    if let Some(msg) = proto::opcua::take_fatal() {
        return Err(msg);
    }
    fed_end
}

/// The flag that SIGUSR1 (from `ferrofire watch`) sets: the scan thread reloads the ladder program before its next
/// cycle. The signal is taken only when the device handles signals and runs a ladder (`wanted`).
fn reload_flag(rt: &tokio::runtime::Runtime, wanted: [bool; 2]) -> Arc<AtomicBool> {
    use tokio::signal::unix::{signal, SignalKind};
    let flag = Arc::<AtomicBool>::default();
    if wanted == [true; 2] {
        let _in_runtime = rt.enter();
        match signal(SignalKind::user_defined1()) {
            Ok(mut usr1) => {
                let flag = flag.clone();
                rt.spawn(async move {
                    while usr1.recv().await.is_some() {
                        flag.store(true, Ordering::Relaxed);
                    }
                });
            }
            Err(e) => tracing::error!("ladder: cannot take SIGUSR1: {e}"),
        }
    }
    flag
}

/// The runtime for a device that serves `modules` protocol servers. One server runs on the thread that waits for the stop, so a request
/// never crosses threads (a 2-worker pool measured worse at 10 tags x 2 channels: 152k reads/s and 118 us p99 against 208k and 83 us). Several servers
/// get a pool of two workers: one worker per core made every request wake or steal across threads (2 workers beat 18 by 2.4x at
/// 1000 tags x 10 channels). `TOKIO_WORKER_THREADS`, when set, picks a pool of that size for any count. No task of a one-server device may block.
fn runtime(modules: usize) -> tokio::runtime::Builder {
    let pinned = std::env::var_os("TOKIO_WORKER_THREADS").is_some();
    if modules <= 1 && !pinned {
        return tokio::runtime::Builder::new_current_thread();
    }
    let mut rtb = tokio::runtime::Builder::new_multi_thread();
    if !pinned {
        rtb.worker_threads(2);
    }
    rtb
}

/// The input receivers that start; one that cannot is logged and left out.
fn receivers(cfg: &Config, stop: &CancellationToken) -> Vec<std::thread::JoinHandle<()>> {
    let mut threads = vec![];
    for spec in &cfg.inputs {
        match input::spawn(spec, cfg.store.clone(), stop.clone()) {
            Ok(t) => threads.push(t),
            Err(e) => tracing::error!("input {e}"),
        }
    }
    threads
}

/// The device's federate thread when the config has `<helics>`; the `--helics-*` flags without it are an error.
fn federate(
    cfg: &Config,
    flags: &crate::helics::Cli,
    stop: &CancellationToken,
) -> Result<Option<std::thread::JoinHandle<Result<(), String>>>, String> {
    let Some(h) = cfg.helics.clone() else {
        return flags_need_helics(flags).map(|()| None);
    };
    let owner = cfg.outputs.len(); // the command points' owner follows the outputs
    helics::spawn(
        h,
        flags,
        owner,
        cfg.cycle_ms,
        cfg.store.clone(),
        stop.clone(),
    )
    .map(Some)
}

/// The `--helics-*` flags are an error without a `<helics>` section to apply to.
fn flags_need_helics(flags: &crate::helics::Cli) -> Result<(), String> {
    match [&flags.broker, &flags.name, &flags.lib]
        .iter()
        .any(|f| f.is_some())
    {
        true => Err("--helics-* flags need a <helics> section in the device config".into()),
        false => Ok(()),
    }
}

/// How the device's federate thread ended (`Ok` when there is none).
fn federate_end(t: Option<std::thread::JoinHandle<Result<(), String>>>) -> Result<(), String> {
    t.map_or(Ok(()), |t| {
        t.join()
            .unwrap_or_else(|_| Err("helics: the federate thread panicked".into()))
    })
}

/// Give the external modules until `MODULES_STOP` after the stop to end (stopping one may take 5 s); the runtime's shutdown drops
/// what is left.
async fn stopped(external: Vec<(String, tokio::task::JoinHandle<()>)>) {
    let end = tokio::time::Instant::now() + MODULES_STOP;
    for (tag, task) in external {
        if tokio::time::timeout_at(end, task).await.is_err() {
            tracing::warn!("<{tag}> did not end within {MODULES_STOP:?} of the stop");
        }
    }
}

async fn wait(stop: &CancellationToken, signals: bool) {
    use tokio::signal::unix::{signal, SignalKind};
    let on = |k| signal(k).ok();
    let (mut int, mut term) = (on(SignalKind::interrupt()), on(SignalKind::terminate()));
    let sig = async {
        match (signals, int.as_mut(), term.as_mut()) {
            (true, Some(i), Some(t)) => tokio::select! { _ = i.recv() => (), _ = t.recv() => () },
            _ => std::future::pending().await,
        }
    };
    tokio::select! { _ = stop.cancelled() => (), _ = sig => () }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A relative `<ladder><file>` resolves against the config's directory, not the cwd.
    #[test]
    fn load_resolves_ladder_file_against_the_config_dir() {
        let d = std::env::temp_dir().join(format!("ff-fdload-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let prog = r#"{"vars":[{"name":"start","address":"%IX0.0","type":"BOOL"},{"name":"motor","address":"%QX0.0","type":"BOOL"}],"rungs":[[{"contact":"start"},{"coil":"motor"}]]}"#;
        std::fs::write(d.join("p.json"), prog).unwrap();
        let xml = "<SCEPTRE><field-device><name>d</name>\
            <input><endpoint>udp://a</endpoint><binary><id>I1</id><name>p.s</name></binary></input>\
            <output><endpoint>tcp://x</endpoint><binary><id>O1</id><name>p.m</name></binary></output>\
            <tags><external-tag><name>start</name><io>I1</io><type>binary</type></external-tag>\
            <external-tag><name>motor</name><io>O1</io><type>binary</type></external-tag></tags>\
            <ladder><file>p.json</file></ladder></field-device></SCEPTRE>";
        std::fs::write(d.join("config.xml"), xml).unwrap();
        let cfg = load(
            d.join("config.xml").to_str().unwrap(),
            &[],
            &Opts {
                strict: false,
                compat_wrap: false,
                compat_startup: false,
            },
        );
        assert!(cfg.unwrap().ladder.is_some());
    }
    use crate::bennu::{frame, group_for};
    use crate::test_ports::free_port;
    use std::net::UdpSocket;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    /// A provider REP that ACKs everything and reports each request.
    fn provider(
        port: u16,
        stop: CancellationToken,
    ) -> (mpsc::Receiver<String>, std::thread::JoinHandle<()>) {
        let (tx, rx) = mpsc::channel();
        let rep = zmq::Context::new().socket(zmq::REP).unwrap();
        rep.set_rcvtimeo(100).unwrap();
        rep.bind(&format!("tcp://127.0.0.1:{port}")).unwrap();
        let h = std::thread::spawn(move || {
            while !stop.is_cancelled() {
                if let Ok(m) = rep.recv_bytes(0) {
                    tx.send(String::from_utf8_lossy(&m).into_owned()).unwrap();
                    rep.send("ACK=\0", 0).unwrap();
                }
            }
        });
        (rx, h)
    }

    fn device(udp: u16, tcp: u16) -> String {
        format!(
            "<SCEPTRE><field-device><name>d</name><cycle-time>30</cycle-time>\
            <tags><external-tag><name>ti</name><io>I0</io><type>analog</type></external-tag>\
            <external-tag><name>to</name><io>O0</io><type>analog</type></external-tag>\
            <external-tag><name>tf</name><io>O1</io><type>analog</type></external-tag></tags>\
            <input><endpoint>udp://127.0.0.1:{udp}</endpoint><analog><id>I0</id><name>in.p</name></analog></input>\
            <output><endpoint>tcp://127.0.0.1:{tcp}</endpoint><analog><id>O0</id><name>out.p</name></analog><analog><id>O1</id><name>fake.p</name></analog></output>\
            <comms><fake-server><tag>tf</tag></fake-server></comms>\
            <logic>to = ti * 2</logic></field-device></SCEPTRE>"
        )
    }

    #[test]
    fn provider_data_flows_through_logic_to_the_provider_and_modules_run() {
        let (udp, tcp) = (free_port(), free_port());
        let stop = CancellationToken::new();
        let (reqs, prov) = provider(tcp, stop.clone());
        let cfg =
            Config::parse(&device(udp, tcp), proto::fake::REGISTRY, &Opts::default()).unwrap();
        let store = cfg.store.clone();
        let stop2 = stop.clone();
        let dev = std::thread::spawn(move || run(cfg, stop2, false));
        let ep = format!("udp://127.0.0.1:{udp}");
        let sender = UdpSocket::bind("127.0.0.1:0").unwrap();
        let (mut saw_out, mut saw_fake) = (false, false);
        let t = Instant::now();
        while !(saw_out && saw_fake) && t.elapsed() < Duration::from_secs(10) {
            let _ = sender.send_to(&frame(&group_for(&ep), b"in.p:10,\0"), ("127.0.0.1", udp));
            while let Ok(r) = reqs.recv_timeout(Duration::from_millis(50)) {
                saw_out |= r.contains("out.p:20.000000");
                saw_fake |= r.contains("fake.p:1.000000");
            }
        }
        stop.cancel();
        dev.join().unwrap().unwrap();
        prov.join().unwrap();
        assert!(saw_out, "logic result never reached the provider");
        assert!(saw_fake, "the module never wrote");
        assert_eq!(store.get_f64("ti"), Some(10.0));
        assert_eq!(store.get_f64("to"), Some(20.0));
    }

    #[test]
    fn a_bad_input_is_logged_and_the_rest_runs_and_a_bad_output_is_an_error() {
        let xml = "<field-device><name>d</name><input><endpoint>nope</endpoint><analog><name>a</name></analog></input></field-device>";
        let cfg = Config::parse(xml, &[], &Opts::default()).unwrap();
        let stop = CancellationToken::new();
        stop.cancel();
        assert_eq!(run(cfg, stop, false), Ok(()));
        let xml = "<field-device><name>d</name><output><endpoint>bogus</endpoint></output></field-device>";
        let cfg = Config::parse(xml, &[], &Opts::default()).unwrap();
        assert!(run(cfg, CancellationToken::new(), false)
            .unwrap_err()
            .contains("bogus"));
    }

    #[test]
    fn flag_without_a_helics_section_is_an_error() {
        use crate::helics::Cli as H;
        let flags = [
            H {
                broker: Some("tcp://b".into()),
                ..H::default()
            },
            H {
                name: Some("n".into()),
                ..H::default()
            },
            H {
                lib: Some("l".into()),
                ..H::default()
            },
        ];
        for f in flags {
            let cfg = Config::parse(
                "<field-device><name>d</name></field-device>",
                &[],
                &Opts::default(),
            )
            .unwrap();
            let e = run_with(cfg, &f, CancellationToken::new(), false).unwrap_err();
            assert!(e.contains("--helics-*") && e.contains("<helics>"), "{e}");
        }
        // no flag, no section: runs (and stops at once)
        let cfg = Config::parse(
            "<field-device><name>d</name></field-device>",
            &[],
            &Opts::default(),
        )
        .unwrap();
        let stop = CancellationToken::new();
        stop.cancel();
        assert_eq!(
            run_with(cfg, &crate::helics::Cli::default(), stop, false),
            Ok(())
        );
    }

    #[cfg(feature = "helics")]
    #[test]
    fn a_federate_that_cannot_start_is_the_devices_error_and_nothing_runs() {
        let dir = std::env::temp_dir().join(format!("fd-helics-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("rtu.json"), "{}").unwrap();
        let xml = "<field-device><name>d</name><helics><config>rtu.json</config><library>/nonexistent/libhelics.so</library></helics></field-device>";
        let cfg = Config::parse_in(xml, &dir, &[], &Opts::default()).unwrap();
        let e = run(cfg, CancellationToken::new(), false).unwrap_err();
        assert!(e.starts_with("helics: "), "{e}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn main_lists_protocols_loads_files_and_reports_errors() {
        let cli = |file: Option<&str>, list| Cli {
            file: file.map(String::from),
            list_protocols: list,
            ..Default::default()
        };
        assert_eq!(main(cli(None, true)), 0);
        assert_eq!(main(cli(Some("/nonexistent/fd.xml"), false)), 1);
        let dir = std::env::temp_dir().join(format!("fd-main-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let bad = dir.join("bad.xml");
        std::fs::write(&bad, "<nope/>").unwrap();
        assert_eq!(main(cli(bad.to_str(), false)), 1);
        let e = load(bad.to_str().unwrap(), &[], &Opts::default())
            .err()
            .unwrap();
        assert!(e.0.contains("no <field-device>"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn load_reads_a_file() {
        let dir = std::env::temp_dir().join(format!("fd-load-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ok = dir.join("ok.xml");
        std::fs::write(&ok, "<field-device><name>from-file</name></field-device>").unwrap();
        assert_eq!(
            load(ok.to_str().unwrap(), &[], &Opts::default())
                .unwrap()
                .name,
            "from-file"
        );
        std::fs::create_dir_all(dir.join("d")).unwrap(); // a directory is not readable as a file
        let e = load(dir.join("d").to_str().unwrap(), &[], &Opts::default())
            .err()
            .unwrap();
        assert!(e.0.contains("/d:"), "{e}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn one_server_runs_on_the_waiting_thread() {
        let rt = |n| runtime(n).enable_all().build().unwrap();
        let here = std::thread::current().id();
        let on = |n| {
            rt(n).block_on(async {
                tokio::spawn(async { std::thread::current().id() })
                    .await
                    .unwrap()
            })
        };
        assert_eq!(on(1), here);
        assert_eq!(on(0), here);
        assert_ne!(on(2), here);
    }
}
