//! Works out which fields should be present, from logs of a healthy period.

use crate::{config::Config, source::FileKind, store::Store};
use anyhow::{Result, bail};
use judge::{Expectations, Found, Judge};
use std::collections::{BTreeMap, BTreeSet};

/// A field counts as expected when it was there this often.
const SHARE: f64 = 0.995;
/// Kinds of event seen less often than this say too little about their fields.
const ENOUGH: usize = 50;

pub struct Learned {
    pub expect: Expectations,
    pub events: usize,
    pub kinds: usize,
    /// Kinds that were too rare to study. They use the `always` list.
    pub rare: Vec<String>,
}

#[derive(Default)]
struct Kind {
    events: usize,
    fields: BTreeMap<String, Seen>,
}

#[derive(Default, Clone, Copy)]
struct Seen {
    present: usize,
    /// Events on which the field could have been present. If CloudTrail writes
    /// `"requestParameters": null`, that says nothing about the fields inside it.
    possible: usize,
}

impl Seen {
    fn is_usual(self) -> bool {
        self.possible >= ENOUGH && self.present as f64 >= SHARE * self.possible as f64
    }
}

/// Studies every log file below the place the logs were opened at.
pub async fn learn(config: &Config, logs: &Store) -> Result<Learned> {
    let source = &config.source;
    let fields: BTreeSet<String> = config
        .rules
        .iter()
        .flat_map(|rule| rule.fields())
        .chain([source.fields.kind.as_str(), source.fields.service.as_str()])
        .map(str::to_owned)
        .collect();
    // A judge with no rules, used only because it knows every spelling of a field.
    let reader = Judge::new(vec![], &source.names(), &Expectations::default());

    let mut kinds: BTreeMap<String, Kind> = BTreeMap::new();
    let mut sources_seen = BTreeSet::new();
    let paths = logs.list(logs.prefix()).await?;
    for path in paths.iter().filter(|p| source.kind_of(p) == FileKind::Log) {
        let Some(bytes) = logs.read(path).await? else {
            continue;
        };
        for event in source.read(&bytes)?.records.into_iter().flatten() {
            sources_seen.extend(reader.text(&event, &source.fields.service));
            let Some(name) = reader.text(&event, &source.fields.kind) else {
                continue;
            };
            let kind = kinds.entry(name).or_default();
            kind.events += 1;
            for field in &fields {
                let parent = field.rsplit_once('.').map(|(parent, _)| reader.find(&event, parent));
                if parent == Some(Found::Null) {
                    continue;
                }
                let seen = kind.fields.entry(field.clone()).or_default();
                seen.possible += 1;
                seen.present += usize::from(reader.find(&event, field) != Found::Absent);
            }
        }
    }
    let events: usize = kinds.values().map(|k| k.events).sum();
    if events == 0 {
        bail!("no {} events below {}", source.name, logs.name);
    }

    let overall = |field: &String| {
        let all = kinds.values().filter_map(|k| k.fields.get(field));
        all.fold(Seen::default(), |sum, one| Seen {
            present: sum.present + one.present,
            possible: sum.possible + one.possible,
        })
    };
    let always = fields.iter().filter(|f| overall(f).is_usual()).cloned().collect();
    let (common, rare): (Vec<_>, Vec<_>) = kinds.iter().partition(|(_, k)| k.events >= ENOUGH);
    let by_kind = common
        .into_iter()
        .map(|(name, kind)| {
            let expected = kind.fields.iter().filter(|(_, seen)| seen.is_usual());
            (name.clone(), expected.map(|(field, _)| field.clone()).collect())
        })
        .collect();
    Ok(Learned {
        expect: Expectations { covered: fields, always, by_kind, sources_seen },
        events,
        kinds: kinds.len(),
        rare: rare.into_iter().map(|(name, _)| name.clone()).collect(),
    })
}

/// The file that people review and commit.
pub fn to_yaml(learned: &Learned, logs: &str) -> Result<String> {
    let header = format!(
        "# Which fields should be present. Written by `gauge learn` from {} events below {logs}.\n\
         # Review changes to this file as you would a rule: a field removed here is a field nobody misses.\n",
        learned.events
    );
    Ok(header + &serde_saphyr::to_string(&learned.expect)?)
}
