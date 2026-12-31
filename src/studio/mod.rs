//! `ferrofire studio`: a workspace of v2 diagrams served to a canvas and to AI agents.

pub mod actions;
pub mod assets;
pub mod devices;
pub mod history;
pub mod http;
pub mod lessons;
pub mod mcp;
pub mod pace;
pub mod range;
pub mod range_arm;
pub mod range_http;
pub mod range_live;
pub mod range_points;
pub mod range_poll;
pub mod range_push;
pub mod range_source;
pub mod range_test;
mod range_tunnel;
pub mod range_values;
pub mod ripple;
pub mod run;
pub mod safety;
pub mod suggest;
#[cfg(feature = "elastic")]
pub mod tutor;
pub mod workspace;

use actions::Bases;
use clap::{Args, Subcommand};
use http::{AppState, Config};
use run::Runs;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use workspace::Workspace;

#[derive(Args, Debug, Clone)]
pub struct StudioArgs {
    /// Directory of diagram files (`<name>.yaml`) and generated bundles
    #[arg(long, default_value = ".")]
    pub dir: PathBuf,
    /// Address to serve on; anything but a loopback address needs --token
    #[arg(long, default_value = "127.0.0.1:7654")]
    pub listen: SocketAddr,
    /// Bearer token required on every request (`?token=` is accepted on /api/events)
    #[arg(long)]
    pub token: Option<String>,
    /// ferrofire executable to bundle into for x86_64 (default: this one, when it is x86_64)
    #[arg(long = "base-x86-64")]
    pub base_x86_64: Option<PathBuf>,
    /// ferrofire executable to bundle into for aarch64 (default: this one, when it is aarch64)
    #[arg(long = "base-aarch64")]
    pub base_aarch64: Option<PathBuf>,
    /// A SCEPTRE range directory (scenario, topology and field device configs) to show in the Range view
    #[arg(long, value_name = "DIR")]
    pub range: Option<PathBuf>,
    /// Connect the range at start, as the Connect button does
    #[arg(long, requires = "range")]
    pub range_connect: bool,
    /// Let a range POSTed to /api/range name loopback addresses (127.0.0.0/8, ::1); off by default so a POST cannot make Studio dial itself
    #[arg(long)]
    pub range_allow_loopback: bool,
    /// Serve MCP on stdin/stdout instead of HTTP
    #[arg(long)]
    pub mcp_stdio: bool,
    #[command(subcommand)]
    pub sub: Option<StudioCmd>,
}

#[derive(Subcommand, Debug, Clone)]
pub enum StudioCmd {
    /// Work with a SCEPTRE range
    Range {
        #[command(subcommand)]
        cmd: RangeCmd,
    },
}

#[derive(Subcommand, Debug, Clone)]
pub enum RangeCmd {
    /// Print the range issues, the sync drift and the values that a register cannot carry; exit 1 when one is an error
    Check {
        /// The range directory
        #[arg(long)]
        dir: PathBuf,
        /// Also compare the field device tags with the provider at this REP endpoint
        #[arg(long)]
        server: Option<String>,
        /// Also print the warnings of the value rules: a step that is coarse for the value, a zero that does not read back as zero
        #[arg(long)]
        warnings: bool,
    },
    /// Open `mm cc tunnel` to every TCP endpoint of the range and write the `reach` map of `<dir>/range.yaml`
    Tunnel {
        /// The range directory
        #[arg(long)]
        dir: PathBuf,
        /// The minimega namespace of the experiment
        #[arg(long)]
        namespace: String,
        /// The address of the minimega host, as Studio reaches it
        #[arg(long)]
        host_ip: std::net::IpAddr,
        /// The first port to listen on at the minimega host; each tunnel takes the next one
        #[arg(long, default_value_t = 42000, value_parser = clap::value_parser!(u16).range(1..))]
        base_port: u16,
    },
}

/// Refuses a token where it does nothing or is empty, and a public listen address without one. `--mcp-stdio` has no
/// listener, so it needs no token and refuses one.
fn check_listen(args: &StudioArgs) -> Result<(), String> {
    if args.mcp_stdio {
        return match args.token {
            Some(_) => Err("--token has no effect with --mcp-stdio: there is no listener".into()),
            None => Ok(()),
        };
    }
    if args.token.as_deref() == Some("") {
        return Err("--token must not be empty".into());
    }
    if !args.listen.ip().is_loopback() && args.token.is_none() {
        return Err(format!(
            "--listen {} is not a loopback address: pass --token",
            args.listen
        ));
    }
    Ok(())
}

/// The workspace and settings for `args`; see `check_listen` for what it refuses.
pub fn state(args: &StudioArgs) -> Result<AppState, String> {
    check_listen(args)?;
    let hosts = if args.listen.ip().is_unspecified() {
        "*".to_string()
    } else {
        args.listen.to_string()
    };
    let bases = Bases {
        x86_64: args.base_x86_64.clone(),
        aarch64: args.base_aarch64.clone(),
    };
    let ws = Arc::new(Mutex::new(Workspace::open(&args.dir)?));
    let runs = Arc::new(Runs::new(tokio::sync::broadcast::channel(256).0));
    // a run ends with its diagram; the thread ends when the workspace (and so its event channel) is dropped
    let (events, weak, stopper) = (
        ws.lock().unwrap().subscribe(),
        Arc::downgrade(&ws),
        runs.clone(),
    );
    std::thread::spawn(move || {
        let exists = |n: &str| {
            weak.upgrade()
                .is_none_or(|w| w.lock().unwrap().get(n).is_ok())
        };
        run::watch_deleted(events, stopper, exists)
    });
    let range = match &args.range {
        Some(d) => range_http::RangeState::open(d)?,
        None => Default::default(),
    };
    let range = range
        .with_audit(args.dir.join("range-audit.jsonl"))
        .with_loopback(args.range_allow_loopback);
    let range = Arc::new(range);
    if args.range_connect {
        range.connect();
    }
    Ok(AppState {
        ws,
        runs,
        range,
        #[cfg(feature = "elastic")]
        tutor: Arc::new(tutor::Tutor::new(
            args.listen.ip().is_loopback(),
            std::env::var("FERROFIRE_AI_KEY").ok(),
            std::env::var("FERROFIRE_TUTOR_MODEL").ok(),
        )),
        cfg: Arc::new(Config {
            dir: args.dir.clone(),
            token: args.token.clone(),
            hosts: vec![hosts],
            bases: bases.with_host(),
        }),
    })
}

pub fn run(args: StudioArgs) -> Result<(), String> {
    if let Some(StudioCmd::Range {
        cmd: RangeCmd::Check {
            dir,
            server,
            warnings,
        },
    }) = &args.sub
    {
        let out = &mut std::io::stdout();
        let bad = range_http::check_dir(dir, server.as_deref(), *warnings, out)?;
        return if bad {
            Err("the range has errors".into())
        } else {
            Ok(())
        };
    }
    if let Some(StudioCmd::Range {
        cmd:
            RangeCmd::Tunnel {
                dir,
                namespace,
                host_ip,
                base_port,
            },
    }) = &args.sub
    {
        let out = &mut std::io::stdout();
        return range_tunnel::run(dir, namespace, *host_ip, *base_port, out);
    }
    let st = state(&args)?;
    let rt = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
    rt.block_on(async {
        if args.mcp_stdio {
            rescan(&st);
            let r = mcp::serve_stdio(st.clone()).await;
            stop_runs(&st.runs);
            return r;
        }
        let listener = tokio::net::TcpListener::bind(args.listen)
            .await
            .map_err(|e| format!("{}: {e}", args.listen))?;
        eprintln!("ferrofire studio on http://{}", args.listen);
        rescan(&st);
        // no graceful shutdown of the server: /api/events streams never end, so it would hang; every edit is already on disk.
        // A stop signal instead ends every run, so each device gets its `safe` values before the process exits.
        // the peer address is what decides whether the tutor accepts a key
        let app = http::router_with(st.clone(), mcp::route(st.clone()));
        let served = axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        );
        let r = tokio::select! {
            r = served => r.map_err(|e| e.to_string()),
            () = stop_signal() => Ok(()),
        };
        st.range.stop();
        // stopping waits on devices: a second signal ends the wait
        tokio::spawn(async {
            stop_signal().await;
            std::process::exit(130)
        });
        stop_runs(&st.runs);
        r
    })
}

/// Resolves on SIGINT or SIGTERM.
async fn stop_signal() {
    use tokio::signal::unix::{signal, SignalKind};
    let (Ok(mut term), Ok(mut int)) = (
        signal(SignalKind::terminate()),
        signal(SignalKind::interrupt()),
    ) else {
        return std::future::pending().await;
    };
    tokio::select! { _ = term.recv() => {}, _ = int.recv() => {} }
}

/// End every run and wait: dropping a run's model writes `safe` to its devices. A run armed meanwhile is stopped too.
pub(crate) fn stop_runs(runs: &Runs) {
    while let Some(name) = runs.list().into_iter().next() {
        let _ = runs.stop(&name, "studio stopped");
    }
}

/// Poll the directory for edits made outside this process, once a second.
fn rescan(st: &AppState) {
    let ws = st.ws.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            // reads the directory and parses files: not on a runtime worker, and no lock held across the await
            let ws = ws.clone();
            tokio::task::spawn_blocking(move || ws.lock().unwrap().rescan())
                .await
                .ok();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stop_runs_ends_every_run() {
        let runs = Runs::new(tokio::sync::broadcast::channel(8).0);
        let y = "version: 2\ndt: 5\nblocks:\n  - {id: c, type: constant, params: {value: 1}}\n";
        let d = crate::model::diagram::parse(y).unwrap();
        let dir = std::env::temp_dir();
        for n in ["a", "b"] {
            let t = Duration::from_millis(50);
            runs.start(n, &d, 1, &dir, t, false, || true).unwrap();
        }
        assert_eq!(runs.list().len(), 2);
        stop_runs(&runs);
        assert!(runs.list().is_empty());
    }
}
