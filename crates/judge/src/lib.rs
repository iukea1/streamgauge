//! Judges log events against Sigma rules with three answers: yes, no or unknown.
//!
//! Most engines treat a missing field as "does not match". This one asks a further question: *should*
//! the field have been there? If it should, the answer is [`Answer::Unknown`], and the caller can hold
//! the event and judge it again later.
//!
//! The crate does no input or output, so it builds for servers, laptops and WebAssembly alike.

mod answer;
mod event;
mod expect;
mod judge;
mod sigma;

pub use answer::Answer;
pub use event::{Found, find};
pub use expect::Expectations;
pub use judge::{Judge, Names, Verdict};
pub use sigma::{Check, Compare, Expr, Glob, Rule, RuleError, Test};
