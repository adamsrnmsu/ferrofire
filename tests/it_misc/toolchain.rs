//! The toolchain is pinned once (rust-toolchain.toml); Cargo.toml's rust-version and the
//! ff-rust container must agree with it so local, CI and container builds are the same compiler.
use std::fs::read_to_string;

fn field(text: &str, key: &str) -> String {
    let line = text
        .lines()
        .find(|l| l.trim_start().starts_with(key))
        .unwrap_or_else(|| panic!("no {key}"));
    line.split('"')
        .nth(1)
        .unwrap_or_else(|| panic!("no quoted {key}"))
        .to_string()
}

#[test]
fn toolchain_pin_matches_rust_version_and_container() {
    let pin = field(
        &read_to_string("rust-toolchain.toml").expect("rust-toolchain.toml"),
        "channel",
    );
    assert!(pin.split('.').count() == 3, "pin an exact x.y.z, got {pin}");
    let msrv = field(&read_to_string("Cargo.toml").unwrap(), "rust-version");
    assert!(
        pin.starts_with(&msrv),
        "rust-version {msrv} must be a prefix of the pin {pin}"
    );
    let docker = read_to_string("infra/docker/Dockerfile").unwrap();
    assert!(
        docker.contains(&format!("--default-toolchain {pin}")),
        "Dockerfile must install {pin}"
    );
}

/// Cargo does not look for test files here (`autotests = false`): a tests/*.rs file that nothing names would never run.
#[test]
fn every_test_file_belongs_to_a_binary() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let read = |p: &str| std::fs::read_to_string(root.join(p)).unwrap();
    let mut named = read("Cargo.toml");
    let mut files = vec![];
    for e in std::fs::read_dir(root.join("tests")).unwrap() {
        let name = e.unwrap().file_name().into_string().unwrap();
        if name.starts_with("it_") {
            named += &read(&format!("tests/{name}/main.rs"));
            files.push(name);
        } else if let Some(file) = name.strip_suffix(".rs") {
            files.push(file.to_string());
        }
    }
    assert!(files.len() > 90, "only {} files found", files.len());
    files.retain(|f| {
        !named.contains(&format!("[[test]]\nname = \"{f}\"\n"))
            && !named.contains(&format!("#[path = \"../{f}.rs\"]\nmod {f};\n"))
    });
    assert!(files.is_empty(), "in no test binary: {files:?}");
}
