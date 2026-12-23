//! `gauge demo`: breaks a field, shows what gets missed, repairs it and recovers the alert.
//!
//! Every log here is made up. The rules, the engine and the ledger are the real ones.

use crate::{
    ask::{Report, Window},
    config::{Config, expect_file},
    engine::Engine,
    learn, plural,
    source::FileKind,
    store::Store,
};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, TimeDelta, TimeZone, Utc};
use flate2::{Compression, write::GzEncoder};
use judge::Answer;
use serde_json::{Value, json};
use std::{
    fs,
    io::{IsTerminal, Write},
    path::{Path, PathBuf},
};

const ACCOUNT: &str = "111122223333";
const REGION: &str = "us-east-1";
const EVENTS_IN_A_FILE: usize = 170;
const MINUTES_IN_A_FILE: i64 = 5;

const SOURCE: &str = include_str!("../../../sources/cloudtrail.yaml");
const RULES: [(&str, &str); 6] = [
    ("bucket-deleted", include_str!("../../../rules/cloudtrail/bucket-deleted.yml")),
    ("console-login-without-mfa", include_str!("../../../rules/cloudtrail/console-login-without-mfa.yml")),
    ("guardduty-detector-deleted", include_str!("../../../rules/cloudtrail/guardduty-detector-deleted.yml")),
    ("key-scanner-used", include_str!("../../../rules/cloudtrail/key-scanner-used.yml")),
    ("root-user-active", include_str!("../../../rules/cloudtrail/root-user-active.yml")),
    ("trail-stopped", include_str!("../../../rules/cloudtrail/trail-stopped.yml")),
];

/// What the demo found, so that a test can check it.
#[derive(Debug, PartialEq)]
pub struct Summary {
    pub alerts_without_unknown: usize,
    pub held: usize,
    pub recovered: usize,
    pub held_after: usize,
    pub missing_files: usize,
    pub recovered_from_file: usize,
}

/// Runs the whole story in `folder`, which must not exist yet.
pub async fn run(folder: &Path, out: &mut impl Write) -> Result<Summary> {
    ensure!(!folder.exists(), "{} already exists. Remove it, or pass --dir", folder.display());
    let color = std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none();
    let paint = |code: &str, text: &str| match color {
        true => format!("\x1b[{code}m{text}\x1b[0m"),
        false => text.to_owned(),
    };
    let (red, amber, green, dim) = ("1;31", "1;33", "1;32", "2");
    let step = |n: usize, text: &str| format!("\n{}  {}", paint("1;36", &n.to_string()), paint("1", text));
    let shown = folder.display();

    for (name, text) in RULES {
        write(&folder.join("rules/cloudtrail").join(format!("{name}.yml")), text)?;
    }
    write(&folder.join("sources/cloudtrail.yaml"), SOURCE)?;
    writeln!(out, "Streamgauge demo: break a field, keep the alert")?;
    writeln!(out, "{}", paint(dim, &format!("The logs are made up. Files go to {shown}/")))?;

    // ---- 1 ----
    let mut trail = Trail::new(folder);
    let day = |d: u32, h: u32| Utc.with_ymd_and_hms(2026, 12, d, h, 0, 0).unwrap();
    trail.write_hours("healthy", day(13, 0), 4, &mut |_, _| {})?;
    let healthy = Store::open(&folder.join("healthy").to_string_lossy())?;
    let learned = learn::learn(&load(folder)?, &healthy).await?;
    write(&expect_file(folder, "cloudtrail"), &learn::to_yaml(&learned, "healthy")?)?;
    writeln!(out, "{}", step(1, "A healthy day teaches it which fields to expect"))?;
    writeln!(out, "   {} events, {} kinds of event", count(learned.events), learned.kinds)?;

    // ---- 2 ----
    let scan_at = day(14, 3) + TimeDelta::seconds(17 * 60 + 42);
    let mut changed = 0;
    let mut dice = Dice(41);
    trail.write_hours("logs", day(14, 0), 6, &mut |time, events| {
        if time <= scan_at && scan_at < time + TimeDelta::minutes(MINUTES_IN_A_FILE) {
            events.push(key_scan(scan_at));
        }
        for event in events.iter_mut().filter(|_| time >= day(14, 3)) {
            let is_scan = event["eventID"] == json!(SCAN_ID);
            if is_scan || dice.roll(20) == 0 {
                rename(event, "userAgent", "user_agent");
                changed += 1;
            }
        }
    })?;
    writeln!(out, "{}", step(2, "The next day, the source changes its format"))?;
    writeln!(out, "   From 03:00, {changed} records spell `userAgent` as `user_agent`.")?;
    writeln!(out, "   At 03:17, somebody tests a stolen key with a secret scanner.")?;
    writeln!(out, "   That record is one of the {changed}.")?;

    // ---- 3 ----
    let (from, to) = (day(14, 0), day(14, 6));
    let engine = open(folder).await?;
    let totals = engine.run().await?;
    let plain = alerts_without_unknown(&engine, folder, "key-scanner-used").await?;
    let config = load(folder)?;
    let before = report(&engine, &config, "key-scanner-used", from, to).await?;
    writeln!(out, "{}", step(3, &format!("Two kinds of tool judge {} events", count(totals.events))))?;
    writeln!(
        out,
        "   A tool with two answers    {}   {}",
        paint(red, &alerts(plain)),
        paint(dim, "looks like a calm day")
    )?;
    writeln!(
        out,
        "   Streamgauge                {}   {}",
        alerts(before.rows.len()),
        paint(amber, &format!("BLIND on {} events", before.could_not_judge))
    )?;
    writeln!(
        out,
        "\n   $ gauge ask key-scanner-used --json     {}",
        paint(dim, "# what an AI agent sees, shortened")
    )?;
    let short = json!({
        "state": before.state, "rows": before.rows, "could_not_judge": before.could_not_judge,
        "why": before.why, "may_close_as_benign": before.may_close_as_benign, "next": before.next,
    });
    for line in serde_json::to_string_pretty(&short)?.lines() {
        writeln!(out, "   {line}")?;
    }

    // ---- 4 ----
    let source_file = folder.join("sources/cloudtrail.yaml");
    let repaired = SOURCE.replace("also_called: {}", "also_called:\n  userAgent: [user_agent]");
    ensure!(repaired != SOURCE, "the repair did not change sources/cloudtrail.yaml");
    write(&source_file, &repaired)?;
    writeln!(out, "{}", step(4, "Somebody repairs the field in sources/cloudtrail.yaml"))?;
    writeln!(out, "   {}", paint(red, "- also_called: {}"))?;
    writeln!(out, "   {}", paint(green, "+ also_called:"))?;
    writeln!(out, "   {}", paint(green, "+   userAgent: [user_agent]"))?;

    // ---- 5 ----
    let engine = open(folder).await?;
    let rejudged = engine.rejudge(from, false).await?;
    writeln!(out, "{}", step(5, "gauge rejudge"))?;
    writeln!(
        out,
        "   Judged again: the {} held events, not all {}",
        rejudged.held_before,
        count(totals.events)
    )?;
    for alert in &rejudged.new_alerts {
        let time = alert.event_time.context("the scan has a time")?;
        writeln!(out, "   {}  {}", paint(red, "LATE ALERT"), alert.title)?;
        writeln!(
            out,
            "               {} at {}, from {}",
            alert.level,
            time.format("%H:%M:%S"),
            alert.address.as_deref().unwrap_or("?")
        )?;
        writeln!(out, "               {}", alert.actor.as_deref().unwrap_or("?"))?;
    }
    writeln!(out, "   Still held: {}", rejudged.held_after)?;

    // ---- 6 ----
    let deleted_at = day(14, 6) + TimeDelta::seconds(41 * 60 + 8);
    trail.write_hours("logs", day(14, 6), 1, &mut |time, events| {
        if time <= deleted_at && deleted_at < time + TimeDelta::minutes(MINUTES_IN_A_FILE) {
            events.push(bucket_deletion(deleted_at));
        }
    })?;
    let lost = trail.files.iter().find(|f| f.first <= deleted_at && deleted_at <= f.last);
    let lost = lost.context("the deletion is in a file")?.key.clone();
    let (there, aside) = (folder.join("logs").join(&lost), folder.join("lost.json.gz"));
    fs::rename(&there, &aside)?;
    trail.write_hours("logs", day(14, 7), 1, &mut |_, _| {})?;
    engine.run().await?;
    let (from, to) = (day(14, 6), day(14, 7));
    let blind = report(&engine, &config, "bucket-deleted", from, to).await?;
    writeln!(out, "{}", step(6, "Later, one log file never arrives"))?;
    writeln!(out, "   CloudTrail's own hourly list names 12 files. The bucket holds 11.")?;
    writeln!(
        out,
        "   bucket-deleted   {}   {}",
        alerts(blind.rows.len()),
        paint(amber, &format!("BLIND: {}", blind.why.join(", ")))
    )?;
    fs::rename(&aside, &there)?;
    let totals = engine.run().await?;
    let after = report(&engine, &config, "bucket-deleted", from, to).await?;
    writeln!(out, "   The file turns up and is judged like any other:")?;
    writeln!(
        out,
        "   bucket-deleted   {}   {}",
        paint(red, &alerts(after.rows.len())),
        after.rows.first().map_or("", |a| &a.title)
    )?;

    // ---- 7 ----
    writeln!(out, "{}", step(7, "Every rule, with the reason behind each zero"))?;
    let window = Window::load(&engine, &config.expect.sources_seen, day(14, 0), to).await?;
    write!(out, "{}", table(&window.report_all(), "   "))?;
    writeln!(out, "\nLook around:")?;
    let program = std::env::args().next().unwrap_or_else(|| "gauge".into());
    writeln!(out, "   {program} --config {shown} --logs {shown}/logs --ledger {shown}/ledger \\")?;
    writeln!(out, "     ask --from 2026-12-14 --to 2026-12-14T07:00Z")?;
    Ok(Summary {
        alerts_without_unknown: plain,
        held: before.could_not_judge,
        recovered: rejudged.new_alerts.len(),
        held_after: rejudged.held_after,
        missing_files: blind.missing_files.len(),
        recovered_from_file: totals.alerts,
    })
}

/// The table that `gauge ask` prints.
pub fn table(reports: &[Report], indent: &str) -> String {
    let width = reports.iter().map(|r| r.rule.len()).max().unwrap_or(0);
    let mut out = String::new();
    for r in reports {
        let note = match (r.why.is_empty(), r.confirmed) {
            (false, _) => r.why.join("; "),
            (true, true) => "every file arrived".into(),
            (true, false) => String::new(),
        };
        let line =
            format!("{indent}{:width$}  {:8}  {:9}  {note}", r.rule, r.state, plural(r.rows.len(), "alert"));
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}

fn load(folder: &Path) -> Result<Config> {
    Config::load(folder, "cloudtrail", None)
}

async fn open(folder: &Path) -> Result<Engine> {
    let place = |name: &str| Store::open(&folder.join(name).to_string_lossy());
    Engine::open(load(folder)?, place("logs")?, place("ledger")?)
}

async fn report(
    engine: &Engine,
    config: &Config,
    rule: &str,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
) -> Result<Report> {
    Window::load(engine, &config.expect.sources_seen, from, to).await?.report_on(rule)
}

/// Judges the same files the way most tools do: a missing field simply does not match.
async fn alerts_without_unknown(engine: &Engine, folder: &Path, rule: &str) -> Result<usize> {
    let logs = Store::open(&folder.join("logs").to_string_lossy())?;
    let mut yes = 0;
    for path in logs.list("").await? {
        if engine.source.kind_of(&path) != FileKind::Log {
            continue;
        }
        let bytes = logs.read(&path).await?.context("a listed file")?;
        for event in engine.source.read(&bytes)?.records.into_iter().flatten() {
            let verdicts = engine.judge.judge_without_unknown(&event);
            let ours = |v: &&judge::Verdict| engine.judge.rules()[v.rule].name == rule;
            yes += verdicts.iter().filter(ours).filter(|v| v.answer == Answer::Yes).count();
        }
    }
    Ok(yes)
}

fn write(path: &Path, text: &str) -> Result<()> {
    fs::create_dir_all(path.parent().context("a file in a folder")?)?;
    fs::write(path, text).with_context(|| format!("cannot write {}", path.display()))
}

fn alerts(n: usize) -> String {
    plural(n, "alert")
}

fn count(n: usize) -> String {
    let digits = n.to_string();
    let head = digits.len() % 3;
    let mut parts: Vec<&str> = if head > 0 { vec![&digits[..head]] } else { vec![] };
    parts.extend((head..digits.len()).step_by(3).map(|at| &digits[at..at + 3]));
    parts.join(",")
}

// ---- made-up logs ------------------------------------------------------------------------------

/// A small generator with a fixed seed, so the demo prints the same thing every time.
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn roll(&mut self, sides: u64) -> u64 {
        self.next() % sides
    }
}

struct File {
    key: String,
    sha256: String,
    first: DateTime<Utc>,
    last: DateTime<Utc>,
}

/// Writes files the way CloudTrail does: a log file every five minutes, and an hourly digest that
/// names them, holds their hashes and points at the digest before it.
struct Trail {
    folder: PathBuf,
    dice: Dice,
    files: Vec<File>,
    last_digest: Option<(String, String)>,
}

impl Trail {
    fn new(folder: &Path) -> Self {
        Trail { folder: folder.to_owned(), dice: Dice(7), files: vec![], last_digest: None }
    }

    fn write_hours(
        &mut self,
        below: &str,
        start: DateTime<Utc>,
        hours: i64,
        edit: &mut dyn FnMut(DateTime<Utc>, &mut Vec<Value>),
    ) -> Result<()> {
        for hour in (0..hours).map(|h| start + TimeDelta::hours(h)) {
            let mut listed = Vec::new();
            for slot in 0..60 / MINUTES_IN_A_FILE {
                let time = hour + TimeDelta::minutes(slot * MINUTES_IN_A_FILE);
                let mut events: Vec<Value> =
                    (0..EVENTS_IN_A_FILE).map(|_| ordinary_event(time, &mut self.dice)).collect();
                edit(time, &mut events);
                events.sort_by(|a, b| a["eventTime"].as_str().cmp(&b["eventTime"].as_str()));
                let at = |e: &Value| e["eventTime"].as_str().and_then(|t| t.parse().ok());
                let name = format!("{}_{:016x}", time.format("%Y%m%dT%H%MZ"), self.dice.next());
                let key = path_for("CloudTrail", time, &format!("{ACCOUNT}_CloudTrail_{REGION}_{name}"));
                let body = serde_json::to_vec(&json!({ "Records": events }))?;
                self.put(below, &key, &body)?;
                listed.push(File {
                    key,
                    sha256: crate::sha256(&body),
                    first: events.first().and_then(at).context("an event")?,
                    last: events.last().and_then(at).context("an event")?,
                });
            }
            self.write_digest(below, hour, &listed)?;
            self.files.extend(listed);
        }
        Ok(())
    }

    fn write_digest(&mut self, below: &str, start: DateTime<Utc>, files: &[File]) -> Result<()> {
        let end = start + TimeDelta::hours(1);
        let time = |t: DateTime<Utc>| t.format("%Y-%m-%dT%H:%M:%SZ").to_string();
        let name = format!(
            "{ACCOUNT}_CloudTrail-Digest_{REGION}_demo-trail_{REGION}_{}",
            end.format("%Y%m%dT%H%M%SZ")
        );
        let key = path_for("CloudTrail-Digest", end, &name);
        let previous = self.last_digest.take().unzip();
        let body = serde_json::to_vec(&json!({
            "awsAccountId": ACCOUNT,
            "digestStartTime": time(start),
            "digestEndTime": time(end),
            "digestS3Bucket": "demo-bucket",
            "digestS3Object": key,
            "previousDigestS3Object": previous.0,
            "previousDigestHashValue": previous.1,
            "logFiles": files.iter().map(|f| json!({
                "s3Bucket": "demo-bucket", "s3Object": f.key, "hashValue": f.sha256, "hashAlgorithm": "SHA-256",
                "oldestEventTime": time(f.first), "newestEventTime": time(f.last),
            })).collect::<Vec<_>>(),
        }))?;
        self.put(below, &key, &body)?;
        self.last_digest = Some((key, crate::sha256(&body)));
        Ok(())
    }

    fn put(&self, below: &str, key: &str, body: &[u8]) -> Result<()> {
        let path = self.folder.join(below).join(key);
        fs::create_dir_all(path.parent().context("a file in a folder")?)?;
        let mut gzip = GzEncoder::new(Vec::new(), Compression::fast());
        gzip.write_all(body)?;
        fs::write(path, gzip.finish()?)?;
        Ok(())
    }
}

fn path_for(kind: &str, time: DateTime<Utc>, name: &str) -> String {
    format!("AWSLogs/{ACCOUNT}/{kind}/{REGION}/{}/{name}.json.gz", time.format("%Y/%m/%d"))
}

/// Everyday calls: service, name, and a weight out of 100.
const EVERYDAY: [(&str, &str, u64); 12] = [
    ("ec2.amazonaws.com", "DescribeInstances", 20),
    ("s3.amazonaws.com", "ListBuckets", 6),
    ("s3.amazonaws.com", "GetBucketAcl", 9),
    ("sts.amazonaws.com", "AssumeRole", 16),
    ("sts.amazonaws.com", "GetCallerIdentity", 11),
    ("kms.amazonaws.com", "Decrypt", 14),
    ("logs.amazonaws.com", "DescribeLogStreams", 7),
    ("iam.amazonaws.com", "GetRole", 6),
    ("lambda.amazonaws.com", "GetFunction20150331v2", 4),
    ("ssm.amazonaws.com", "GetParameter", 3),
    ("cloudtrail.amazonaws.com", "DescribeTrails", 2),
    ("signin.amazonaws.com", "ConsoleLogin", 2),
];

fn ordinary_event(start: DateTime<Utc>, dice: &mut Dice) -> Value {
    let mut left = dice.roll(100);
    let (service, name, _) = EVERYDAY
        .into_iter()
        .find(|(_, _, weight)| {
            let found = left < *weight;
            left = left.saturating_sub(*weight);
            found
        })
        .unwrap_or(EVERYDAY[0]);
    let time = start + TimeDelta::seconds(dice.roll(MINUTES_IN_A_FILE as u64 * 60) as i64);
    let agent = [
        "aws-sdk-go-v2/1.41.0",
        "Boto3/1.42.9 md/Botocore#1.42.9",
        "aws-cli/2.33.1",
        "console.amazonaws.com",
    ][dice.roll(4) as usize];
    let role = ["app", "ci", "data", "ops"][dice.roll(4) as usize];
    let mut event = json!({
        "eventVersion": "1.11",
        "userIdentity": {
            "type": "AssumedRole",
            "arn": format!("arn:aws:sts::{ACCOUNT}:assumed-role/{role}/session-{}", dice.roll(40)),
            "accountId": ACCOUNT,
        },
        "eventTime": time.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        "eventSource": service,
        "eventName": name,
        "awsRegion": REGION,
        "sourceIPAddress": format!("10.0.{}.{}", dice.roll(8), 1 + dice.roll(250)),
        "userAgent": agent,
        "requestParameters": null,
        "responseElements": null,
        "eventID": format!("{:016x}{:016x}", dice.next(), dice.next()),
        "eventType": "AwsApiCall",
        "recipientAccountId": ACCOUNT,
    });
    if name == "ConsoleLogin" {
        event["responseElements"] = json!({ "ConsoleLogin": "Success" });
        event["additionalEventData"] = json!({ "MFAUsed": "Yes" });
        event["eventType"] = json!("AwsConsoleSignIn");
    }
    // CloudTrail leaves `errorCode` out of calls that worked.
    if dice.roll(40) == 0 {
        event["errorCode"] = json!("AccessDenied");
    }
    event
}

const SCAN_ID: &str = "demo-key-scan";

fn special_event(time: DateTime<Utc>, id: &str, service: &str, name: &str, user: &str, agent: &str) -> Value {
    let mut event = ordinary_event(time, &mut Dice(1));
    event["eventTime"] = json!(time.format("%Y-%m-%dT%H:%M:%SZ").to_string());
    event["eventSource"] = json!(service);
    event["eventName"] = json!(name);
    event["eventID"] = json!(id);
    event["userAgent"] = json!(agent);
    event["sourceIPAddress"] = json!("203.0.113.50");
    event["userIdentity"] = json!({ "type": "IAMUser", "arn": format!("arn:aws:iam::{ACCOUNT}:user/{user}"), "accountId": ACCOUNT });
    event.as_object_mut().expect("an event").shift_remove("errorCode");
    event
}

fn key_scan(time: DateTime<Utc>) -> Value {
    special_event(time, SCAN_ID, "sts.amazonaws.com", "GetCallerIdentity", "old-deploy-key", "TruffleHog")
}

fn bucket_deletion(time: DateTime<Utc>) -> Value {
    special_event(
        time,
        "demo-bucket-deletion",
        "s3.amazonaws.com",
        "DeleteBucket",
        "old-deploy-key",
        "aws-cli/2.33.1",
    )
}

fn rename(event: &mut Value, from: &str, to: &str) {
    let event = event.as_object_mut().expect("an event");
    if let Some(value) = event.shift_remove(from) {
        event.insert(to.to_owned(), value);
    }
}
