//! Small field device, health and toolchain tests that also run on macOS, folded into one binary (one module per old test file).

#[path = "../common/mod.rs"]
mod common;

mod fd_flap;
mod fd_robust;
mod fielddevice;
mod health;
mod toolchain;
