//! Text files as an item (task #173): read in pieces, whatever their size. The plan is `.taskmaster/docs/text-files-plan.md`.
//!
//! Nothing in here asks for a whole file, and nothing maps one into memory: if a mapped file is cut short or its drive goes
//! away, touching it ends the process.

pub mod encoding;
pub mod lines;
pub mod names;
pub mod rows;
pub mod session;
pub mod shown;
