//! Judges files as they land, and held events again after a repair.

use crate::{
    config::Config,
    delivery,
    ledger::{Alert, COMMIT_FORMAT, Commit, FileInfo, Held, Ledger, Receipt, State, Versions},
    short_id,
    source::{FileKind, Records, Source},
    store::Store,
};
use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use futures::{StreamExt, TryStreamExt};
use judge::{Answer, Judge};
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use tokio::sync::OnceCell;

/// Files judged at the same time.
const AT_ONCE: usize = 8;

pub struct Engine {
    pub source: Source,
    pub judge: Judge,
    pub ledger: Ledger,
    logs: Store,
    versions: Versions,
    ruleset_recorded: OnceCell<()>,
}

/// What happened to one file.
#[derive(Debug)]
pub enum Outcome {
    /// This worker judged it.
    Judged(Commit),
    /// It was judged before, by this worker or another.
    Already(Commit),
    /// There is no such file.
    NotThere,
}

/// Totals for a run, also sent as metrics by the AWS worker.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Totals {
    pub files: usize,
    pub events: usize,
    pub alerts: usize,
    /// Events that at least one rule could not judge.
    pub held: usize,
    /// Files that could not be read.
    pub unreadable: usize,
    pub delivery_lists: usize,
    /// Files the source sent that are not in the bucket.
    pub missing: usize,
}

impl Totals {
    fn count(&mut self, commit: &Commit) {
        self.files += 1;
        self.events += commit.file.events;
        self.alerts += commit.alerts.len();
        self.held += commit.held.len();
        self.unreadable += usize::from(commit.unreadable.is_some());
    }

    pub fn add(&mut self, other: &Totals) {
        self.files += other.files;
        self.events += other.events;
        self.alerts += other.alerts;
        self.held += other.held;
        self.unreadable += other.unreadable;
        self.delivery_lists += other.delivery_lists;
        self.missing += other.missing;
    }
}

/// What judging held events again changed.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Rejudged {
    pub files: usize,
    pub held_before: usize,
    pub held_after: usize,
    pub new_alerts: Vec<Alert>,
}

impl Engine {
    /// `config` decides the answers. Logs are only ever read. The ledger is only ever added to.
    pub fn open(config: Config, logs: Store, ledger: Store) -> Result<Self> {
        Ok(Engine {
            judge: Judge::new(config.rules, &config.source.names(), &config.expect),
            source: config.source,
            ledger: Ledger::new(ledger),
            logs,
            versions: config.versions,
            ruleset_recorded: OnceCell::new(),
        })
    }

    /// Writes a commit, after making sure that the rules it speaks of are on record too.
    async fn record(&self, commit: &Commit) -> Result<bool> {
        let ruleset = || self.ledger.record_ruleset(&self.versions.rules, self.judge.rules());
        self.ruleset_recorded.get_or_try_init(ruleset).await?;
        self.ledger.record(commit).await
    }

    /// Judges every file and reads every delivery list below the place the logs were opened at.
    pub async fn run(&self) -> Result<Totals> {
        let paths = self.logs.list(self.logs.prefix()).await?;
        let of = |kind| paths.iter().filter(move |p| self.source.kind_of(p) == kind).cloned();
        let mut totals = self.handle_all(of(FileKind::Log).collect()).await?;
        // Lists come last, so that a file listed here has had its turn.
        totals.add(&self.handle_all(of(FileKind::DeliveryList).collect()).await?);
        Ok(totals)
    }

    async fn handle_all(&self, paths: Vec<String>) -> Result<Totals> {
        futures::stream::iter(paths)
            .map(|path| async move { self.handle(&path).await })
            .buffered(AT_ONCE)
            .try_fold(Totals::default(), |mut all, one| async move {
                all.add(&one);
                Ok(all)
            })
            .await
    }

    /// Does whatever one new object calls for. Calling it again for the same object is harmless.
    pub async fn handle(&self, path: &str) -> Result<Totals> {
        let mut totals = Totals::default();
        match self.source.kind_of(path) {
            FileKind::Other => {}
            FileKind::Log => {
                if let Outcome::Judged(commit) = self.judge_file(path).await? {
                    totals.count(&commit);
                }
            }
            FileKind::DeliveryList => {
                let list = self.source.delivery_list.as_ref().context("no delivery list")?;
                let Some(bytes) = self.logs.read(path).await? else {
                    bail!("{path} is not in {}", self.logs.name);
                };
                let delivery = delivery::parse(list.format, path, &bytes)?;
                self.ledger.record_delivery(&self.source.name, &delivery).await?;
                totals.delivery_lists = 1;
                // A listed file may be in the bucket and yet never have been judged, because the
                // message about it was lost. This is where that gets noticed and fixed.
                for file in &delivery.files {
                    match self.judge_file(&file.key).await? {
                        Outcome::Judged(commit) => totals.count(&commit),
                        Outcome::Already(_) => {}
                        Outcome::NotThere => totals.missing += 1,
                    }
                }
            }
        }
        Ok(totals)
    }

    /// Judges a file unless it has been judged. Many workers may race: storage lets one win.
    pub async fn judge_file(&self, key: &str) -> Result<Outcome> {
        if let Some(commit) = self.ledger.latest(&self.source.name, key).await? {
            // The worker that wrote this may have stopped before it announced the alerts.
            self.ledger.announce(&commit).await?;
            return Ok(Outcome::Already(commit));
        }
        let Some(bytes) = self.logs.read(key).await? else {
            return Ok(Outcome::NotThere);
        };
        let commit = self.look(key, &bytes, 0, false).seal(None);
        if self.record(&commit).await? {
            self.ledger.announce(&commit).await?;
            return Ok(Outcome::Judged(commit));
        }
        match self.ledger.latest(&self.source.name, key).await? {
            Some(winner) => Ok(Outcome::Already(winner)),
            None => bail!("{key}: another worker's record vanished"),
        }
    }

    /// Judges held events again, for files with events from `from` on. With `everything`, judges
    /// every event again, which is how a new or changed rule reaches old logs.
    pub async fn rejudge(&self, from: DateTime<Utc>, everything: bool) -> Result<Rejudged> {
        let mut out = Rejudged::default();
        for commit in self.ledger.commits_since(&self.source.name, from).await? {
            let waiting = commit.unreadable.is_some() || !commit.held.is_empty();
            if commit.file.last.is_some_and(|last| last < from) || !(waiting || everything) {
                continue;
            }
            out.held_before += commit.held.len();
            let known: BTreeSet<String> = commit.alerts.iter().map(|a| a.id.clone()).collect();
            let now = self.rejudge_file(commit, everything).await?;
            out.held_after += now.held.len();
            out.files += 1;
            out.new_alerts.extend(now.alerts.into_iter().filter(|a| !known.contains(&a.id)));
        }
        Ok(out)
    }

    async fn rejudge_file(&self, before: Commit, everything: bool) -> Result<Commit> {
        let key = before.file.key.clone();
        let Some(bytes) = self.logs.read(&key).await? else {
            bail!("{key} was judged before, but is no longer in {}", self.logs.name);
        };
        let mut next = self.look(&key, &bytes, before.attempt + 1, true);
        // A damaged file may be replaced by a good copy. Any other change is refused.
        if next.file.sha256 != before.file.sha256 && before.unreadable.is_none() {
            bail!("{key} is not the file that was judged before: its content has changed");
        }
        if !everything && before.unreadable.is_none() {
            self.keep_to_held(&before, &mut next);
        }
        // An alert is a fact about a moment. It stays, even if a changed rule would now say no.
        let found: BTreeSet<&str> = before.alerts.iter().map(|a| a.id.as_str()).collect();
        next.alerts.retain(|a| !found.contains(a.id.as_str()));
        next.alerts.splice(0..0, before.alerts.iter().cloned());
        next.receipts = receipts(&next);

        let same_rules = next.versions.rules == before.versions.rules || !everything;
        if next.alerts == before.alerts
            && next.held == before.held
            && same_rules
            && next.unreadable == before.unreadable
        {
            return Ok(before);
        }
        let next = next.seal(Some(&before));
        if !self.record(&next).await? {
            bail!("{key} was judged again by another worker at the same time. Run this again");
        }
        self.ledger.announce(&next).await?;
        Ok(next)
    }

    /// Limits a fresh look at a file to the events and rules that were waiting. The other answers
    /// were definite, and a definite answer does not change when a lost field comes back.
    fn keep_to_held(&self, before: &Commit, next: &mut Commit) {
        let waiting: BTreeMap<usize, &Held> = before.held.iter().map(|h| (h.record, h)).collect();
        let was_waiting =
            |record: usize, rule: &str| waiting.get(&record).is_some_and(|held| held.concerns(rule));
        next.alerts.retain(|a| was_waiting(a.record, &a.rule));
        next.held.retain_mut(|held| {
            let unreadable = held.rules.is_empty();
            held.rules.retain(|rule| was_waiting(held.record, rule));
            unreadable || !held.rules.is_empty()
        });
        // A rule that has since been removed cannot judge its events. They stay held, so that the
        // rule is not taken for quiet if it ever comes back.
        let gone = |rule: &&String| !self.judge.rules().iter().any(|r| r.name == **rule);
        for old in &before.held {
            let rules: Vec<String> = old.rules.iter().filter(gone).cloned().collect();
            if !rules.is_empty() {
                next.held.push(Held { rules, ..old.clone() });
            }
        }
        next.held.sort_by_key(|h| h.record);
        // The file keeps the rule version that judged all of its events.
        next.versions.rules = before.versions.rules.clone();
    }

    /// Judges every event in a file. Nothing is written.
    fn look(&self, key: &str, bytes: &[u8], attempt: u32, again: bool) -> Commit {
        let mut commit = Commit {
            format: COMMIT_FORMAT.into(),
            source: self.source.name.clone(),
            file: FileInfo { key: key.to_owned(), sha256: String::new(), events: 0, first: None, last: None },
            attempt,
            judged_at: Utc::now(),
            versions: self.versions.clone(),
            unreadable: None,
            receipts: vec![],
            alerts: vec![],
            held: vec![],
            prev: String::new(),
            hash: String::new(),
        };
        let Records { sha256, records } = match self.source.read(bytes) {
            Ok(records) => records,
            Err(e) => {
                commit.file.sha256 = crate::sha256(bytes);
                commit.unreadable = Some(format!("{e:#}"));
                return commit;
            }
        };
        commit.file.sha256 = sha256;
        commit.file.events = records.len();
        for (record, event) in records.iter().enumerate() {
            let Some(event) = event else {
                let missing = vec![UNREADABLE.to_owned()];
                commit.held.push(Held { record, event_time: None, rules: vec![], missing });
                continue;
            };
            let time = self.source.time_of(event);
            commit.file.first = commit.file.first.into_iter().chain(time).min();
            commit.file.last = commit.file.last.max(time);
            let mut held = Held { record, event_time: time, rules: vec![], missing: vec![] };
            let mut missing = BTreeSet::new();
            for verdict in self.judge.judge(event) {
                let rule = &self.judge.rules()[verdict.rule];
                if verdict.answer == Answer::Yes {
                    commit.alerts.push(self.alert(rule, event, key, record, time, again));
                } else {
                    held.rules.push(rule.name.clone());
                    missing.extend(verdict.missing);
                }
            }
            if !held.rules.is_empty() {
                held.missing = missing.into_iter().map(str::to_owned).collect();
                commit.held.push(held);
            }
        }
        commit.receipts = receipts(&commit);
        commit
    }

    fn alert(
        &self,
        rule: &judge::Rule,
        event: &Value,
        file: &str,
        record: usize,
        time: Option<DateTime<Utc>>,
        late: bool,
    ) -> Alert {
        let fields = &self.source.fields;
        let text = |field: &str| self.judge.text(event, field);
        let event_id = text(&fields.id);
        // The same event can arrive in two files. Its own ID keeps that to one alert.
        let identity = event_id.clone().unwrap_or_else(|| format!("{file}#{record}"));
        Alert {
            id: short_id(&format!("{}\n{identity}", rule.name)),
            rule: rule.name.clone(),
            title: rule.title.clone(),
            level: rule.level.clone(),
            event_time: time,
            event_id,
            event_kind: text(&fields.kind),
            event_service: text(&fields.service),
            actor: text(&fields.actor),
            address: text(&fields.address),
            file: file.to_owned(),
            record,
            late,
        }
    }
}

pub(crate) const UNREADABLE: &str = "the record could not be read";

fn receipts(commit: &Commit) -> Vec<Receipt> {
    let mut by_rule: BTreeMap<&str, Receipt> = BTreeMap::new();
    let blank = |rule: &str| Receipt {
        rule: rule.to_owned(),
        state: State::Blind,
        yes: 0,
        unknown: 0,
        why: BTreeMap::new(),
    };
    for alert in &commit.alerts {
        let receipt = by_rule.entry(&alert.rule).or_insert_with(|| blank(&alert.rule));
        receipt.yes += 1;
        receipt.state = State::Fired;
    }
    for held in &commit.held {
        for rule in &held.rules {
            let receipt = by_rule.entry(rule).or_insert_with(|| blank(rule));
            receipt.unknown += 1;
            *receipt.why.entry(held.missing.join(", ")).or_default() += 1;
        }
    }
    by_rule.into_values().collect()
}
