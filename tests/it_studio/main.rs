//! Studio, ladder and template tests that run on Linux only, in one binary that links once.
//! `make test-one T=<file>` runs one of them.

#[path = "../common/mod.rs"]
mod common;
#[path = "../common/range_fake.rs"]
mod range_fake;

mod analyze_ptdf;
mod studio_devices;
mod studio_suggest;
mod subsystems;
mod verification_doc;

#[path = "../doctor.rs"]
mod doctor;
#[path = "../elastic.rs"]
mod elastic;
#[path = "../ladder.rs"]
mod ladder;
#[path = "../layout.rs"]
mod layout;
#[path = "../lessons.rs"]
mod lessons;
#[path = "../line.rs"]
mod line;
#[path = "../pypower.rs"]
mod pypower;
#[path = "../studio_actions.rs"]
mod studio_actions;
#[path = "../studio_http.rs"]
mod studio_http;
#[path = "../studio_mcp.rs"]
mod studio_mcp;
#[path = "../studio_range.rs"]
mod studio_range;
#[path = "../studio_range_live.rs"]
mod studio_range_live;
#[path = "../studio_range_poll.rs"]
mod studio_range_poll;
#[path = "../studio_range_safety.rs"]
mod studio_range_safety;
#[path = "../studio_range_source.rs"]
mod studio_range_source;
#[path = "../studio_range_values.rs"]
mod studio_range_values;
#[path = "../studio_tutor.rs"]
mod studio_tutor;
#[path = "../tc6.rs"]
mod tc6;
#[path = "../templates.rs"]
mod templates;
