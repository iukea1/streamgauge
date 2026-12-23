//! Compares the judge with sigma-rust, a Sigma engine written by other people.
//!
//! sigma-rust has no third answer, so the comparison uses `judge_without_unknown`, where a missing
//! field simply does not match. The engines also read one thing differently, on purpose:
//! `errorCode: null` matches here when the key is absent. CloudTrail leaves `errorCode` out of
//! successful calls, and public rules rely on that. sigma-rust wants an explicit null.
//!
//! When the answers differ, absent fields are spelled out as null and the event is tried again.
//! Only what still differs counts. Usage: `compat <folder of Sigma rules> [events for each rule]`

use judge::{Check, Compare, Expectations, Glob, Judge, Names, Rule, Test};
use serde_json::{Map, Value, json};
use std::{collections::BTreeMap, fs, path::Path};

/// A small generator with a fixed seed, so every run sees the same events.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) % sides as u64) as usize
    }
}

fn fill(glob: &[Glob], dice: &mut Dice) -> String {
    glob.iter()
        .map(|part| match part {
            Glob::Text(text) => text.clone(),
            Glob::One => "q".into(),
            Glob::Many => ["", "mid", "a.b/c"][dice.roll(3)].into(),
        })
        .collect()
}

/// A value that should pass the check, in the type the rule uses.
fn passing(check: &Check, dice: &mut Dice) -> Option<Value> {
    let edge = ["", "zz", "C:\\x "][dice.roll(3)];
    Some(match &check.test {
        Test::Is(t) if t == "true" || t == "false" => json!(t == "true"),
        Test::Is(t) => t.parse::<i64>().map_or(json!(t), |n| json!(n)),
        Test::Contains(t) => json!(format!("{edge}{t}{edge}")),
        Test::StartsWith(t) => json!(format!("{t}{edge}")),
        Test::EndsWith(t) => json!(format!("{edge}{t}")),
        Test::Like(glob) | Test::Cased(glob) => json!(fill(glob, dice)),
        Test::Matches(regex) => json!(
            regex
                .as_str()
                .replace(['\\', '^', '$', '(', ')', '?', '+', '*', '[', ']'], "")
        ),
        Test::Null => return None,
        Test::Exists(yes) => return yes.then(|| json!("there")),
        Test::SameAs { .. } => json!("same"),
        Test::Number(Compare::Less | Compare::AtMost, n) => json!(*n as i64 - 1),
        Test::Number(_, n) => json!(*n as i64 + 1),
        Test::InNetwork(address, _) => json!(address.to_string()),
    })
}

fn put(event: &mut Map<String, Value>, path: &str, value: Value) {
    match path.split_once('.') {
        Some((head, rest)) if !event.contains_key(path) => {
            match event.entry(head).or_insert_with(|| json!({})) {
                Value::Object(inner) => put(inner, rest, value),
                _ => drop(event.insert(path.to_owned(), value)),
            }
        }
        _ => drop(event.insert(path.to_owned(), value)),
    }
}

fn event(checks: &[&Check], dice: &mut Dice) -> Value {
    let mut out = BTreeMap::new();
    for check in checks {
        match dice.roll(100) {
            0..60 => out.insert(&check.field, passing(check, dice)),
            60..75 => out.insert(
                &check.field,
                Some(json!(["other", "ZZ-9", ""][dice.roll(3)])),
            ),
            75..80 => out.insert(&check.field, None),
            _ => None,
        };
        if let Test::SameAs { field, .. } = &check.test {
            out.insert(
                field,
                Some(json!(["same", "xsamex", "different"][dice.roll(3)])),
            );
        }
    }
    let mut event = Map::new();
    for (path, value) in out {
        if let Some(value) = value {
            put(&mut event, path, value);
        }
    }
    Value::Object(event)
}

/// Spells out absent fields as null where the rule tests for null.
fn with_nulls(event: &Value, checks: &[&Check]) -> Value {
    let mut event = event.clone();
    for check in checks.iter().filter(|c| matches!(c.test, Test::Null)) {
        if judge::find(&event, &check.field) == judge::Found::Absent {
            put(event.as_object_mut().unwrap(), &check.field, Value::Null);
        }
    }
    event
}

fn rules(folder: &Path, out: &mut Vec<(String, String)>) {
    let mut paths: Vec<_> = fs::read_dir(folder)
        .expect("a folder")
        .map(|e| e.unwrap().path())
        .collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            rules(&path, out);
        } else if path.extension().is_some_and(|e| e == "yml") {
            out.push((
                path.file_stem().unwrap().to_string_lossy().into(),
                fs::read_to_string(&path).unwrap(),
            ));
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let folder = args
        .first()
        .expect("usage: compat <folder of Sigma rules> [events for each rule]");
    let each: usize = args.get(1).map_or(400, |n| n.parse().expect("a number"));
    let mut files = Vec::new();
    rules(Path::new(folder), &mut files);

    let (mut loaded, mut compared, mut events, mut hits) = (0, 0, 0, 0);
    let mut null = 0;
    let (mut refused, mut other_refused, mut differ) = (BTreeMap::new(), 0, Vec::new());
    for (name, yaml) in &files {
        let rule = match Rule::parse(name, yaml) {
            Ok(rule) => rule,
            Err(e) => {
                *refused
                    .entry(
                        e.0.split('`').next().unwrap_or("").to_owned()
                            + e.0.split('`').nth(1).unwrap_or(""),
                    )
                    .or_insert(0) += 1;
                continue;
            }
        };
        loaded += 1;
        let Ok(other) = sigma_rust::rule_from_yaml(yaml) else {
            other_refused += 1;
            continue;
        };
        compared += 1;
        let checks: Vec<Check> = rule.checks().into_iter().cloned().collect();
        let checks: Vec<&Check> = checks.iter().collect();
        let judge = Judge::new(
            vec![rule],
            &Names {
                kind: "eventName".into(),
                service: "eventSource".into(),
                ..Default::default()
            },
            &Expectations::default(),
        );
        let mut dice = Dice(7);
        let mut wrong = Vec::new();
        for _ in 0..each {
            let event = event(&checks, &mut dice);
            let ours = !judge.judge_without_unknown(&event).is_empty();
            let theirs = |event: &Value| {
                other.is_match(&sigma_rust::event_from_json(&event.to_string()).expect("an event"))
            };
            events += 1;
            hits += usize::from(ours);
            if ours == theirs(&event) {
                continue;
            }
            if ours == theirs(&with_nulls(&event, &checks)) {
                null += 1;
            } else {
                wrong.push((ours, event));
            }
        }
        if !wrong.is_empty() {
            differ.push((name, wrong.len(), wrong.remove(0)));
        }
    }
    println!(
        "{} rules, {loaded} loaded, {compared} compared, {events} events, {hits} matches",
        files.len()
    );
    println!("sigma-rust could not load {other_refused}");
    println!("not loaded, by reason: {refused:?}");
    println!("explained by absent against null: {null} events");
    println!("rules where the two engines still differ: {}", differ.len());
    for (name, count, (ours, event)) in differ.iter().take(25) {
        println!("  {name}: {count} events, for example ours={ours} on {event}");
    }
    if !differ.is_empty() {
        std::process::exit(1);
    }
}
