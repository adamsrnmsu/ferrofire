//! `free_port` hands a port to one process at a time (ww-xkw): mutator runs one `cargo test` per core in one network namespace,
//! and test binaries whose pids are close used to count up through the same ports and talk to each other's servers.

mod common;

use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};

/// Child half: print 20 ports, then stay alive (holding them) until the parent closes stdin.
#[test]
fn child_takes_ports() {
    if std::env::var_os("FF_PORTS_CHILD").is_none() {
        return;
    }
    // on one test thread libtest leaves "test child_takes_ports ... " on the line, and the parent waits for the lost port
    println!();
    for _ in 0..20 {
        println!("PORT {}", common::ports::free_port());
    }
    let _ = std::io::stdin().lines().count();
}

#[test]
fn processes_alive_together_never_share_a_port() {
    let exe = std::env::current_exe().unwrap();
    let mut kids: Vec<_> = (0..8)
        .map(|_| {
            Command::new(&exe)
                .args(["child_takes_ports", "--exact", "--nocapture"])
                .env("FF_PORTS_CHILD", "1")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap()
        })
        .collect();
    let mut seen = std::collections::HashSet::new();
    for kid in &mut kids {
        let out = BufReader::new(kid.stdout.as_mut().unwrap());
        let ports: Vec<u16> = out
            .lines()
            .map(|l| l.unwrap())
            .filter_map(|l| l.strip_prefix("PORT ").map(|p| p.parse().unwrap()))
            .take(20)
            .collect();
        assert_eq!(ports.len(), 20);
        for p in ports {
            assert!(seen.insert(p), "port {p} given to two live processes");
        }
    }
    for kid in &mut kids {
        drop(kid.stdin.take());
        kid.wait().unwrap();
    }
}
