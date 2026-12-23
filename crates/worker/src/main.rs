//! The AWS Lambda worker. Each message says that an object has landed. The worker judges it, or
//! reads it if it is a delivery list. It keeps no state of its own.

use anyhow::{Context, Result, bail};
use gauge::{
    config::Config,
    engine::{Engine, Totals},
    store::Store,
};
use lambda_runtime::{LambdaEvent, service_fn};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{env, path::PathBuf};

#[tokio::main]
async fn main() -> Result<(), lambda_runtime::Error> {
    let engine = open()?;
    let bucket = setting("GAUGE_LOGS")?;
    let bucket = bucket.trim_start_matches("s3://").split('/').next().unwrap_or_default();
    let (engine, bucket) = (&engine, &bucket);
    lambda_runtime::run(service_fn(async move |event: LambdaEvent<Value>| {
        handle(engine, bucket, event.payload).await.map_err(lambda_runtime::Error::from)
    }))
    .await
}

fn setting(name: &str) -> Result<String> {
    env::var(name).with_context(|| format!("{name} is not set"))
}

fn open() -> Result<Engine> {
    let folder = env::var("GAUGE_CONFIG").or_else(|_| env::var("LAMBDA_TASK_ROOT"));
    let folder = PathBuf::from(folder.unwrap_or_else(|_| ".".into()));
    let source = env::var("GAUGE_SOURCE").unwrap_or_else(|_| "cloudtrail".into());
    let config = Config::load(&folder, &source, None)?;
    // A rule that silently fails to load is a blind spot, so the worker refuses to start.
    if let Some((file, reason)) = config.refused.first() {
        bail!("{}: {reason}", file.display());
    }
    Engine::open(config, Store::open(&setting("GAUGE_LOGS")?)?, Store::open(&setting("GAUGE_LEDGER")?)?)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rejudge {
    from: String,
    #[serde(default)]
    everything: bool,
}

async fn handle(engine: &Engine, bucket: &str, event: Value) -> Result<Value> {
    // Sent by a person after a repair: {"rejudge": {"from": "2026-12-14T00:00:00Z"}}
    if let Some(ask) = event.get("rejudge") {
        let ask: Rejudge = serde_json::from_value(ask.clone())?;
        let done = engine.rejudge(ask.from.parse().context("`from` is not a time")?, ask.everything).await?;
        metrics(&Totals { alerts: done.new_alerts.len(), ..Default::default() });
        return Ok(serde_json::to_value(done)?);
    }
    let messages = event.get("Records").and_then(Value::as_array).context("not a queue event")?;
    let mut totals = Totals::default();
    let mut failed = Vec::new();
    for message in messages {
        match one(engine, bucket, message).await {
            Ok(more) => totals.add(&more),
            Err(e) => {
                let id = &message["messageId"];
                println!("{}", json!({ "level": "error", "message_id": id, "error": format!("{e:#}") }));
                failed.push(json!({ "itemIdentifier": id }));
            }
        }
    }
    metrics(&totals);
    // Only the messages that failed go back to the queue.
    Ok(json!({ "batchItemFailures": failed }))
}

async fn one(engine: &Engine, bucket: &str, message: &Value) -> Result<Totals> {
    let body = message["body"].as_str().context("a message without a body")?;
    let body: Value = serde_json::from_str(body).context("a message that is not JSON")?;
    let mut totals = Totals::default();
    for (from, key) in objects(&body)? {
        if from != bucket {
            bail!("{key} is in the bucket {from}, but this worker reads {bucket}");
        }
        totals.add(&engine.handle(&key).await?);
    }
    Ok(totals)
}

/// The objects a message speaks of. Reads messages from EventBridge and straight from S3.
fn objects(body: &Value) -> Result<Vec<(String, String)>> {
    let text = |value: &Value| value.as_str().map(str::to_owned);
    if let Some(detail) = body.get("detail") {
        let bucket = text(&detail["bucket"]["name"]).context("no bucket in the message")?;
        return Ok(vec![(bucket, text(&detail["object"]["key"]).context("no key in the message")?)]);
    }
    // S3 sends this once, when notifications are set up.
    if body.get("Event").is_some_and(|e| e == "s3:TestEvent") {
        return Ok(vec![]);
    }
    let records = body.get("Records").and_then(Value::as_array).context("not a message about an object")?;
    records
        .iter()
        .map(|record| {
            let bucket = text(&record["s3"]["bucket"]["name"]).context("no bucket in the message")?;
            let key = text(&record["s3"]["object"]["key"]).context("no key in the message")?;
            Ok((bucket, decode(&key)))
        })
        .collect()
}

/// S3 writes keys the way web forms do: `+` for a space and `%2B` for a plus.
fn decode(key: &str) -> String {
    let mut out = Vec::new();
    let mut bytes = key.bytes();
    while let Some(b) = bytes.next() {
        let hex = |bytes: &mut std::str::Bytes| {
            let pair = [bytes.next()?, bytes.next()?];
            u8::from_str_radix(std::str::from_utf8(&pair).ok()?, 16).ok()
        };
        out.push(match b {
            b'+' => b' ',
            b'%' => hex(&mut bytes).unwrap_or(b'%'),
            other => other,
        });
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Prints totals in the format that CloudWatch turns into metrics.
fn metrics(totals: &Totals) {
    let values = [
        ("FilesJudged", totals.files),
        ("EventsJudged", totals.events),
        ("Alerts", totals.alerts),
        ("EventsHeld", totals.held),
        ("FilesUnreadable", totals.unreadable),
        ("FilesMissing", totals.missing),
        // CloudTrail sends a list every hour, even when nothing happened. None at all means the
        // pipe is broken, which is what the "silence" alarm watches for.
        ("DeliveryListsRead", totals.delivery_lists),
    ];
    let mut line = json!({
        "Deployment": env::var("GAUGE_DEPLOYMENT").unwrap_or_else(|_| "local".into()),
        "_aws": {
            "Timestamp": std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_millis() as u64),
            "CloudWatchMetrics": [{
                "Namespace": "Streamgauge",
                "Dimensions": [["Deployment"]],
                "Metrics": values.map(|(name, _)| json!({ "Name": name, "Unit": "Count" })),
            }],
        },
    });
    for (name, value) in values {
        line[name] = json!(value);
    }
    println!("{line}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_both_kinds_of_message() {
        let bridge = json!({ "detail-type": "Object Created", "detail": { "bucket": { "name": "b" }, "object": { "key": "a b+c" } } });
        assert_eq!(objects(&bridge).unwrap(), [("b".into(), "a b+c".into())]);
        let s3 = json!({ "Records": [{ "s3": { "bucket": { "name": "b" }, "object": { "key": "a+b%2Bc/%C3%A9" } } }] });
        assert_eq!(objects(&s3).unwrap(), [("b".into(), "a b+c/é".into())]);
        assert!(objects(&json!({ "Event": "s3:TestEvent" })).unwrap().is_empty());
        assert!(objects(&json!({ "hello": 1 })).is_err());
    }
}
