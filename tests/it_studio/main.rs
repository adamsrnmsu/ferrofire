//! Small analysis and studio tests that run on Linux only, folded into one binary (one module per old test file).

#[path = "../common/mod.rs"]
mod common;

mod analyze_ptdf;
mod studio_suggest;
mod verification_doc;
