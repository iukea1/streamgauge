//! Answers "did this rule fire?" with rows and a state. An empty answer always says what kind of
//! empty it is, because people and AI agents both read silence as "all clear".

use crate::{
    delivery::{self, Coverage},
    engine::{Engine, UNREADABLE},
    ledger::{Alert, Commit, State},
    plural,
};
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use judge::Rule;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Everything recorded about a period, ready to answer for any rule.
pub struct Window<'a> {
    engine: &'a Engine,
    sources_seen: BTreeSet<String>,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    commits: Vec<Commit>,
    /// For each ruleset version: the rules it held, and the hash of each.
    rulesets: HashMap<String, HashMap<String, String>>,
    coverage: Coverage,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub rule: String,
    pub title: String,
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    pub state: State,
    /// True when the source's own list shows that every file arrived. Until then, quiet is
    /// provisional.
    pub confirmed: bool,
    pub rows: Vec<Alert>,
    pub events_judged: usize,
    /// Events this rule could not judge.
    pub could_not_judge: usize,
    pub missing_files: Vec<String>,
    pub why: Vec<String>,
    /// The one line an agent must obey. Only a confirmed quiet answer supports closing a case.
    pub may_close_as_benign: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
}

impl<'a> Window<'a> {
    pub async fn load(
        engine: &'a Engine,
        sources_seen: &BTreeSet<String>,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
    ) -> Result<Self> {
        let source = &engine.source;
        let commits = engine.ledger.commits_since(&source.name, from).await?;
        let coverage = delivery::coverage(&engine.ledger, source, &commits, from, to).await?;
        let commits: Vec<Commit> = commits.into_iter().filter(|c| overlaps(c, from, to)).collect();
        let mut rulesets = HashMap::new();
        for version in commits.iter().map(|c| &c.versions.rules).collect::<BTreeSet<_>>() {
            let names = engine.ledger.ruleset(version).await?.rules;
            rulesets.insert(version.clone(), names.into_iter().map(|r| (r.name, r.hash)).collect());
        }
        let sources_seen = sources_seen.iter().map(|s| s.to_lowercase()).collect();
        Ok(Window { engine, sources_seen, from, to, commits, rulesets, coverage })
    }

    pub fn report_all(&self) -> Vec<Report> {
        self.engine.judge.rules().iter().map(|rule| self.report(rule)).collect()
    }

    pub fn report_on(&self, name: &str) -> Result<Report> {
        let rule = self.engine.judge.rules().iter().find(|r| r.name == name);
        Ok(self.report(rule.with_context(|| format!("no rule is called {name}"))?))
    }

    fn report(&self, rule: &Rule) -> Report {
        let inside = |t: Option<DateTime<Utc>>| t.is_none_or(|t| self.from <= t && t <= self.to);
        let mut rows: BTreeMap<&str, &Alert> = BTreeMap::new();
        let (mut events, mut held, mut unreadable) = (0, 0, 0);
        let (mut before_rule, mut before_change) = (0, 0);
        let mut causes: BTreeMap<String, usize> = BTreeMap::new();
        for commit in &self.commits {
            let ours = commit.alerts.iter().filter(|a| a.rule == rule.name && inside(a.event_time));
            rows.extend(ours.map(|a| (a.id.as_str(), a)));
            let judged_by = self.rulesets[&commit.versions.rules].get(&rule.name);
            if commit.unreadable.is_some() {
                unreadable += 1;
            } else if judged_by.is_none() {
                before_rule += 1;
            } else if judged_by != Some(&rule.hash) {
                before_change += 1;
            } else {
                let mine = |h: &&crate::ledger::Held| h.concerns(&rule.name) && inside(h.event_time);
                let mut waiting = 0;
                for h in commit.held.iter().filter(mine) {
                    waiting += 1;
                    *causes.entry(h.missing.join(", ")).or_default() += 1;
                }
                held += waiting;
                events += commit.file.events - waiting;
            }
        }

        let mut why = Vec::new();
        for (cause, count) in causes {
            why.push(match cause == UNREADABLE {
                true => format!("{} could not be read", plural(count, "record")),
                false => format!("{} without {cause}, which should be there", plural(count, "event")),
            });
        }
        if unreadable > 0 {
            why.push(format!("{} could not be read", plural(unreadable, "file")));
        }
        if before_rule > 0 {
            why.push(format!("{before_rule} files were judged before this rule existed"));
        }
        if before_change > 0 {
            why.push(format!("{} judged by an older version of this rule", plural(before_change, "file")));
        }
        let missing = &self.coverage.missing;
        if !missing.is_empty() {
            why.push(format!("{} sent by the source but never received", plural(missing.len(), "file")));
        }
        let nothing = self.commits.is_empty() && !self.coverage.confirmed;
        if nothing {
            why.push("no logs were judged for this period".into());
        }
        let blind = !why.is_empty();

        let services = rule.limited_to(&self.engine.source.fields.service);
        let unproven = match &services {
            // A rule for every service is shown to work by any event at all.
            None => None,
            Some(services) if services.is_disjoint(&self.sources_seen) => {
                let names: Vec<&str> = services.iter().map(String::as_str).collect();
                Some(format!("{} has never logged an event here", names.join(" or ")))
            }
            Some(_) => None,
        };
        let state = match (rows.is_empty(), blind, &unproven) {
            (false, ..) => State::Fired,
            (true, true, _) => State::Blind,
            (true, false, Some(_)) => State::Unproven,
            (true, false, None) => State::Quiet,
        };
        if state == State::Unproven {
            why.extend(unproven);
        }
        if state == State::Quiet {
            why.extend(self.coverage.waiting_for.iter().cloned());
        }
        let next = if held > 0 {
            Some("repair the field, then run `gauge rejudge`".to_owned())
        } else if !missing.is_empty() {
            Some("find out where the missing files went".to_owned())
        } else if before_rule + before_change > 0 {
            Some("run `gauge rejudge --everything` to take the rule back over old logs".to_owned())
        } else if state == State::Quiet && !self.coverage.confirmed {
            Some("ask again after the next delivery list".to_owned())
        } else {
            None
        };
        Report {
            rule: rule.name.clone(),
            title: rule.title.clone(),
            from: self.from,
            to: self.to,
            state,
            confirmed: self.coverage.confirmed,
            rows: rows.into_values().cloned().collect(),
            events_judged: events,
            could_not_judge: held,
            missing_files: missing.clone(),
            why,
            may_close_as_benign: state == State::Quiet && self.coverage.confirmed,
            next,
        }
    }
}

/// Could this file hold events from the period? A file that could not be read might.
fn overlaps(commit: &Commit, from: DateTime<Utc>, to: DateTime<Utc>) -> bool {
    match (commit.file.first, commit.file.last) {
        (Some(first), Some(last)) => first <= to && last >= from,
        _ => commit.unreadable.is_some() || !commit.held.is_empty(),
    }
}
