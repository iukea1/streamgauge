use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Which fields should be present, learned from a healthy period and then reviewed by people.
///
/// This is what turns "the field is missing" into either "fine, it is never there" or "unknown".
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Expectations {
    /// Fields that were studied. A missing field outside this list is always unknown,
    /// because nobody has checked whether it should be there.
    pub covered: BTreeSet<String>,
    /// Expected on kinds of event that were too rare to study on their own.
    pub always: BTreeSet<String>,
    /// Expected fields for each kind of event, such as each CloudTrail `eventName`.
    pub by_kind: BTreeMap<String, BTreeSet<String>>,
    /// Services that logged at least one event.
    #[serde(default)]
    pub sources_seen: BTreeSet<String>,
}

impl Expectations {
    /// Should `field` be present on an event of this kind? `None` means the kind itself is missing.
    pub fn expects(&self, kind: Option<&str>, field: &str) -> bool {
        if !self.covered.contains(field) {
            return true;
        }
        match kind {
            // Without a kind the event could be any of them, so any that expects the field counts.
            None => self.always.contains(field) || self.by_kind.values().any(|f| f.contains(field)),
            Some(kind) => self.by_kind.get(kind).unwrap_or(&self.always).contains(field),
        }
    }
}
