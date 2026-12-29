//! Explains why two builds of a Solana program cost different compute units.
//!
//! ```no_run
//! use {cu_diff::{Diff, Harness, Scenario}, std::path::Path};
//!
//! # fn main() -> anyhow::Result<()> {
//! let scenario = Scenario::load(Path::new("scenario.json"))?;
//! let before = Harness::new(&scenario, Path::new("before.so"))?;
//! let after = Harness::new(&scenario, Path::new("after.so"))?;
//! for case in &scenario.cases {
//!     let diff = Diff::new(&before.run(case)?, &after.run(case)?);
//!     println!("{}: {:+} CU", case.name, diff.root.delta());
//! }
//! # Ok(())
//! # }
//! ```

mod diff;
mod markdown;
#[doc(hidden)]
pub mod meter;
mod profile;
mod report;
mod scenario;
mod symbols;
#[doc(hidden)]
pub mod tree;
#[doc(hidden)]
pub mod walk;

pub use {
    diff::{Cost, Diff, Frame, Own, Row},
    markdown::markdown,
    profile::{Harness, Outcome, Profile},
    report::text,
    scenario::{AccountRef, AccountState, Case, Scenario},
    tree::Kind,
};
