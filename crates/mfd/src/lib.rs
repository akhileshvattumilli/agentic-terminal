//! Library face of `mfd`, so the classifier and the rewrite formatter can be tested in-process
//! (`crates/mfd/tests/wrinkles.rs`) instead of only through the hook's process boundary.
//! The binary (`src/main.rs`) is a thin dispatcher over this.

pub mod hook;
pub mod init;
