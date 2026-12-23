//! The append-only record. Objects are created once and never changed, so the bucket itself decides
//! which of two workers wins, and there is no database, queue or lock to look after.
//!
//! ```text
//! commits/<source>/<day>/<file id>/<attempt>.json   what one judging of one file found
//! rulesets/<version>.json                           which rules that version held
//! deliveries/<source>/<day>/<list id>.json          what the source says it sent
//! alerts/<rule>/<day>/<alert id>.json               a copy of each alert, to trigger messages
//! ```

use crate::{delivery::Delivery, sha256, short_id, store::Store};
use anyhow::{Context, Result, bail};
use chrono::{DateTime, NaiveDate, Utc};
use judge::Rule;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::collections::BTreeMap;

pub const COMMIT_FORMAT: &str = "streamgauge.commit/1";
const FIRST: &str = "0000000000000000000000000000000000000000000000000000000000000000";

/// Everything one judging of one file found. The highest attempt is the current truth about the
/// file. Earlier attempts stay as history.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Commit {
    pub format: String,
    pub source: String,
    pub file: FileInfo,
    pub attempt: u32,
    pub judged_at: DateTime<Utc>,
    pub versions: Versions,
    /// Set when the file could not be read at all. Every rule is then blind on it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unreadable: Option<String>,
    /// Rules that fired or could not judge something. Every other rule in the ruleset judged all
    /// the events and found nothing.
    pub receipts: Vec<Receipt>,
    pub alerts: Vec<Alert>,
    pub held: Vec<Held>,
    /// The hash of the attempt before this one, so a removed or edited attempt shows.
    pub prev: String,
    pub hash: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileInfo {
    pub key: String,
    /// Of the content after gzip is undone, which is what CloudTrail lists.
    pub sha256: String,
    pub events: usize,
    pub first: Option<DateTime<Utc>>,
    pub last: Option<DateTime<Utc>>,
}

/// Short hashes of the inputs that decided the answers.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Versions {
    pub rules: String,
    pub source: String,
    pub expect: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    pub rule: String,
    pub state: State,
    pub yes: usize,
    pub unknown: usize,
    /// What was missing, and on how many events.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub why: BTreeMap<String, usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    /// At least one event matched.
    Fired,
    /// Nothing matched, and the rule could have seen it.
    Quiet,
    /// Something was missing, so silence means nothing.
    Blind,
    /// Nobody has shown that this rule can see anything here.
    Unproven,
}

impl std::fmt::Display for State {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.pad(match self {
            State::Fired => "fired",
            State::Quiet => "quiet",
            State::Blind => "blind",
            State::Unproven => "unproven",
        })
    }
}

/// An alert points at its evidence. It does not copy text that an attacker could have written, such
/// as a user agent, because alerts are read by AI agents too.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Alert {
    pub id: String,
    pub rule: String,
    pub title: String,
    pub level: String,
    pub event_time: Option<DateTime<Utc>>,
    pub event_id: Option<String>,
    pub event_kind: Option<String>,
    pub event_service: Option<String>,
    pub actor: Option<String>,
    pub address: Option<String>,
    pub file: String,
    /// The record's place in the file, from zero.
    pub record: usize,
    /// True when the event was held first and only judged after a repair.
    pub late: bool,
}

/// An event some rules could not judge. It waits here until it can be judged.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Held {
    pub record: usize,
    pub event_time: Option<DateTime<Utc>>,
    /// The rules that said unknown. Empty means the record could not be read, so none could judge it.
    pub rules: Vec<String>,
    pub missing: Vec<String>,
}

impl Held {
    pub fn concerns(&self, rule: &str) -> bool {
        self.rules.is_empty() || self.rules.iter().any(|r| r == rule)
    }
}

impl Commit {
    /// Fills in the chain and the hash.
    pub fn seal(mut self, prev: Option<&Commit>) -> Self {
        self.prev = prev.map_or(FIRST, |p| &p.hash).to_owned();
        self.hash = self.expected_hash();
        self
    }

    pub fn expected_hash(&self) -> String {
        let bare = Commit { hash: String::new(), ..self.clone() };
        sha256(&serde_json::to_vec(&bare).expect("a commit is plain data"))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Ruleset {
    pub rules: Vec<RulesetEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RulesetEntry {
    pub name: String,
    pub hash: String,
}

/// What `gauge verify` found.
#[derive(Debug, Default)]
pub struct Checked {
    pub files: usize,
    pub attempts: usize,
    pub problems: Vec<String>,
}

#[derive(Clone)]
pub struct Ledger {
    store: Store,
}

impl Ledger {
    pub fn new(store: Store) -> Self {
        Ledger { store }
    }

    pub fn name(&self) -> &str {
        &self.store.name
    }

    /// Where a file's attempts live. This depends on the file's path and nothing else, so every
    /// worker, now or later, computes the same place.
    fn folder(&self, source: &str, key: &str) -> String {
        let day = day_in(key).map_or("undated".to_owned(), |d| d.to_string());
        self.store.path(&format!("commits/{source}/{day}/{}", short_id(key)))
    }

    /// Records an attempt. Returns false if another worker recorded it first.
    pub async fn record(&self, commit: &Commit) -> Result<bool> {
        let folder = self.folder(&commit.source, &commit.file.key);
        let path = format!("{folder}/{:06}.json", commit.attempt);
        self.store.create(&path, pretty(commit)).await
    }

    pub async fn latest(&self, source: &str, key: &str) -> Result<Option<Commit>> {
        let paths = self.store.list(&self.folder(source, key)).await?;
        match paths.last() {
            Some(path) => Ok(Some(parse(path, &self.must_read(path).await?)?)),
            None => Ok(None),
        }
    }

    /// The latest attempt for every file that may hold events from this time on.
    pub async fn commits_since(&self, source: &str, from: DateTime<Utc>) -> Result<Vec<Commit>> {
        // The day in a file's name can differ from the day of its events around midnight.
        let first = from.date_naive().pred_opt().unwrap_or_default();
        let mut latest = BTreeMap::new();
        for path in self.days(&format!("commits/{source}"), first).await? {
            if let Some((folder, _)) = path.rsplit_once('/') {
                latest.insert(folder.to_owned(), path.clone());
            }
        }
        self.read_many(latest.into_values().collect()).await
    }

    pub async fn record_delivery(&self, source: &str, delivery: &Delivery) -> Result<bool> {
        let day = delivery.to.date_naive();
        let name = format!("deliveries/{source}/{day}/{}.json", short_id(&delivery.key));
        self.store.create(&self.store.path(&name), pretty(delivery)).await
    }

    /// Delivery lists that end at or after this time, oldest first.
    pub async fn deliveries_since(&self, source: &str, from: DateTime<Utc>) -> Result<Vec<Delivery>> {
        let paths = self.days(&format!("deliveries/{source}"), from.date_naive()).await?;
        let mut all: Vec<Delivery> = self.read_many(paths).await?;
        all.sort_by(|a, b| (a.to, &a.key).cmp(&(b.to, &b.key)));
        Ok(all)
    }

    pub async fn record_ruleset(&self, version: &str, rules: &[Rule]) -> Result<()> {
        let rules =
            rules.iter().map(|r| RulesetEntry { name: r.name.clone(), hash: r.hash.clone() }).collect();
        let path = self.store.path(&format!("rulesets/{version}.json"));
        self.store.create(&path, pretty(&Ruleset { rules })).await?;
        Ok(())
    }

    pub async fn ruleset(&self, version: &str) -> Result<Ruleset> {
        let path = self.store.path(&format!("rulesets/{version}.json"));
        parse(&path, &self.must_read(&path).await?)
    }

    /// Writes each alert as its own object, which is what triggers messages. Safe to repeat: an
    /// alert that is already there is left alone, so a crash halfway leaves nothing out and a
    /// second run tells nobody twice.
    pub async fn announce(&self, commit: &Commit) -> Result<usize> {
        let mut new = 0;
        for alert in &commit.alerts {
            let day = alert.event_time.map_or("undated".to_owned(), |t| t.date_naive().to_string());
            let path = self.store.path(&format!("alerts/{}/{day}/{}.json", alert.rule, alert.id));
            new += usize::from(self.store.create(&path, pretty(alert)).await?);
        }
        Ok(new)
    }

    /// Recomputes every hash and follows every chain.
    pub async fn verify(&self) -> Result<Checked> {
        let paths = self.store.list(&self.store.path("commits")).await?;
        let commits = self.store.read_all(paths.clone()).await?;
        let mut out = Checked::default();
        let mut before: Option<(String, Commit)> = None;
        for (path, bytes) in paths.iter().zip(&commits) {
            let folder = path.rsplit_once('/').map_or("", |(folder, _)| folder);
            let commit: Commit = match parse(path, bytes) {
                Ok(commit) => commit,
                Err(e) => {
                    out.problems.push(format!("{path}: {e:#}"));
                    continue;
                }
            };
            let last = before.take().filter(|(f, _)| f == folder).map(|(_, commit)| commit);
            out.attempts += 1;
            out.files += usize::from(last.is_none());
            let expected = last.as_ref().map_or((0, FIRST), |c| (c.attempt + 1, &c.hash));
            if commit.hash != commit.expected_hash() {
                out.problems.push(format!("{path}: the content does not fit its hash"));
            } else if (commit.attempt, commit.prev.as_str()) != expected {
                out.problems.push(format!("{path}: the attempt before it is missing or changed"));
            }
            before = Some((folder.to_owned(), commit));
        }
        Ok(out)
    }

    /// Everything below `<below>/<day>/` for days from `first` on. Undated files sort last, so they
    /// are always included.
    async fn days(&self, below: &str, first: NaiveDate) -> Result<Vec<String>> {
        let below = self.store.path(below);
        self.store.list_after(&below, &format!("{below}/{first}")).await
    }

    async fn read_many<T: DeserializeOwned>(&self, paths: Vec<String>) -> Result<Vec<T>> {
        let all = self.store.read_all(paths.clone()).await?;
        paths.iter().zip(&all).map(|(path, bytes)| parse(path, bytes)).collect()
    }

    async fn must_read(&self, path: &str) -> Result<Vec<u8>> {
        match self.store.read(path).await? {
            Some(bytes) => Ok(bytes),
            None => bail!("{path} is missing from {}", self.store.name),
        }
    }
}

fn parse<T: DeserializeOwned>(path: &str, bytes: &[u8]) -> Result<T> {
    serde_json::from_slice(bytes).with_context(|| format!("{path} is damaged"))
}

fn pretty<T: Serialize>(value: &T) -> Vec<u8> {
    let mut out = serde_json::to_vec_pretty(value).expect("the ledger holds plain data");
    out.push(b'\n');
    out
}

/// The last date in a path, written as `2026/12/14`, `2026-12-14` or `20261214`.
fn day_in(path: &str) -> Option<NaiveDate> {
    let digits = |text: &str| text.bytes().all(|b| b.is_ascii_digit());
    (0..path.len()).rev().find_map(|at| {
        let year = path.get(at..at + 4)?;
        let rest = path.get(at + 4..)?;
        let (month, day) = match rest.as_bytes().first()? {
            b'/' | b'-' => (rest.get(1..3)?, rest.get(4..6)?),
            _ => (rest.get(..2)?, rest.get(2..4)?),
        };
        if !(year.starts_with("20") && digits(year) && digits(month) && digits(day)) {
            return None;
        }
        NaiveDate::from_ymd_opt(year.parse().ok()?, month.parse().ok()?, day.parse().ok()?)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_day_in_a_path() {
        let day = |p: &str| day_in(p).map(|d| d.to_string());
        let trail = "AWSLogs/111122223333/CloudTrail/us-east-1/2026/12/14/111122223333_CloudTrail_us-east-1_20261215T0005Z_abc.json.gz";
        assert_eq!(day(trail).as_deref(), Some("2026-12-15"));
        assert_eq!(day("logs/2026-12-14/x.json").as_deref(), Some("2026-12-14"));
        assert_eq!(day("logs/2026/12/14/x.json").as_deref(), Some("2026-12-14"));
        assert_eq!(day("logs/111122223333/x.json"), None);
        assert_eq!(day("20"), None);
    }
}
