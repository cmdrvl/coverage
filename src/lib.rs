//! Deterministic population coverage and statistical adequacy.
//!
//! Given observed records, the population they are claimed to represent and
//! a spec of thresholds, `coverage` reports how much of that population the
//! records are, whether the sample is large, independent and spread enough,
//! and the bands `assess` routes on.
//!
//! [`engine::evaluate`] is the pure core: tables in memory in, metrics and
//! bands out. The command-line tool in [`cli`] reads the files, checks
//! locks, prints the report and records the run.

#![forbid(unsafe_code)]
// A run produces at most one refusal, and it is the family's shared type
// (`cmdrvl_core::refusal::Refusal`), so its size on the error path is moot.
#![allow(clippy::result_large_err)]

pub mod cli;
pub mod decimal;
pub mod engine;
pub mod refusal;
pub mod report;
pub mod spec;

pub use engine::{Evaluation, Request, Table, Universe, evaluate};
pub use refusal::{Refusal, RefusalCode};
pub use report::{Outcome, Report, Signals};
pub use spec::Spec;
