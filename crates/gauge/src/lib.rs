//! Reads log files from a bucket or folder, judges them, and records what was seen and what was not.
//!
//! The parts, in the order a file meets them:
//!
//! * [`source`]: how one kind of log is laid out, and how to read a file of it
//! * [`engine`]: judges a file, or judges its held events again
//! * [`ledger`]: the append-only record. One object for each judging of a file
//! * [`delivery`]: the source's own list of the files it sent
//! * [`ask`]: answers "did this rule fire?" with rows and a state
//! * [`learn`]: works out which fields should be present
//! * [`demo`]: a scripted failure and repair, on made-up logs

pub mod ask;
pub mod config;
pub mod delivery;
pub mod demo;
pub mod engine;
pub mod learn;
pub mod ledger;
pub mod source;
pub mod store;

use sha2::{Digest, Sha256};

pub(crate) fn sha256(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// A short, stable name for a longer text.
pub(crate) fn short_id(text: &str) -> String {
    sha256(text.as_bytes())[..16].to_owned()
}

/// `1 alert`, `2 alerts`.
pub(crate) fn plural(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}
