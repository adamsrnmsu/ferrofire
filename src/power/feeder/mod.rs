//! The IEEE 8500 class of feeder: an unbalanced distribution network read from the file `tools/dss-export` has OpenDSS
//! write, assembled into one complex Y and solved natively. `file` is the format and its reader, `solve` the network
//! solve, `control` the regulator and capacitor controls in time mode, `tags` the model's tag set in pybennu's scheme `report` the voltage and loading report of a snapshot and
//! `picture` what a drawing of the feeder needs.

pub mod control;
pub mod file;
pub mod picture;
pub mod report;
pub mod solve;
pub mod tags;

pub use file::{assemble, read, Class, FeederFile};
pub use picture::{picture, Picture};
pub use report::{report, FeederReport, FeederSnapshot, FEEDER_UNSOLVED, RANGE_A};
pub use solve::{load_current, Network, CONTROL_ITER_CAP, CONTROL_TOL, ITER_CAP, TOL};
pub use tags::Feeder;
