//! Re-export of the shared stream resolution state.
//!
//! `ResolvedStream` lives in `data::stream` so future upstream changes to
//! stream resolution land in the data crate without touching the app crate.

pub use data::stream::ResolvedStream;
