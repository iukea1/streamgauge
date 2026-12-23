//! The source's own list of the files it sent.
//!
//! CloudTrail writes a digest every hour that names each log file it delivered, with a hash. Most
//! people use digests to show that nobody changed the logs. Here they answer a second question: did
//! every file arrive? Only when the answer is yes does a quiet rule count as confirmed.
//!
//! This reads digests. It does not check their RSA signatures: `aws cloudtrail validate-logs` does.

use crate::{
    ledger::{Commit, Ledger},
    source::{DeliveryFormat, Source, unpack},
};
use anyhow::{Context, Result};
use chrono::{DateTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Delivery {
    pub key: String,
    pub sha256: String,
    /// Lists that follow each other, such as one trail in one account and region.
    pub chain: String,
    /// The list names every file delivered between these two times.
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    /// CloudTrail adds a backfill digest when the first one for an hour left something out.
    pub backfill: bool,
    pub previous: Option<Previous>,
    pub files: Vec<Listed>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Previous {
    pub key: String,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Listed {
    pub key: String,
    pub sha256: String,
    pub first: Option<DateTime<Utc>>,
    pub last: Option<DateTime<Utc>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Digest {
    digest_start_time: DateTime<Utc>,
    digest_end_time: DateTime<Utc>,
    previous_digest_s3_object: Option<String>,
    previous_digest_hash_value: Option<String>,
    log_files: Vec<DigestFile>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DigestFile {
    s3_object: String,
    hash_value: String,
    newest_event_time: Option<DateTime<Utc>>,
    oldest_event_time: Option<DateTime<Utc>>,
}

pub fn parse(format: DeliveryFormat, key: &str, bytes: &[u8]) -> Result<Delivery> {
    let DeliveryFormat::CloudtrailDigest = format;
    let text = unpack(bytes)?;
    let digest: Digest = serde_json::from_slice(&text).with_context(|| format!("{key} is not a digest"))?;
    // 111122223333_CloudTrail-Digest_us-east-1_my-trail_us-east-1_20261214T010000Z[_backfill].json.gz
    let name = key.rsplit('/').next().unwrap_or(key);
    let name = name.split(".json").next().unwrap_or(name);
    let (name, backfill) = match name.strip_suffix("_backfill") {
        Some(name) => (name, true),
        None => (name, false),
    };
    let previous = digest.previous_digest_s3_object.zip(digest.previous_digest_hash_value);
    Ok(Delivery {
        key: key.to_owned(),
        sha256: crate::sha256(&text),
        chain: name.rsplit_once('_').map_or(name, |(chain, _)| chain).to_owned(),
        from: digest.digest_start_time,
        to: digest.digest_end_time,
        backfill,
        previous: previous.map(|(key, sha256)| Previous { key, sha256 }),
        files: digest
            .log_files
            .into_iter()
            .map(|f| Listed {
                key: f.s3_object,
                sha256: f.hash_value,
                first: f.oldest_event_time,
                last: f.newest_event_time,
            })
            .collect(),
    })
}

/// Does what arrived match what was sent, for events between two times?
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Coverage {
    /// Every list for the period has been read, and every file on them was judged.
    pub confirmed: bool,
    /// Files the source sent that never arrived, or whose content is not what was sent.
    pub missing: Vec<String>,
    /// Why the period is not confirmed yet.
    pub waiting_for: Vec<String>,
}

pub async fn coverage(
    ledger: &Ledger,
    source: &Source,
    commits: &[Commit],
    from: DateTime<Utc>,
    to: DateTime<Utc>,
) -> Result<Coverage> {
    let mut out = Coverage::default();
    let Some(list) = &source.delivery_list else {
        out.waiting_for.push(format!("{} keeps no delivery list", source.name));
        return Ok(out);
    };
    let deliveries = ledger.deliveries_since(&source.name, from).await?;
    let judged: HashMap<&str, &Commit> = commits.iter().map(|c| (c.file.key.as_str(), c)).collect();

    let mut chains: BTreeMap<&str, Vec<&Delivery>> = BTreeMap::new();
    for delivery in &deliveries {
        chains.entry(&delivery.chain).or_default().push(delivery);
        for file in &delivery.files {
            if file.last.is_some_and(|t| t < from) || file.first.is_some_and(|t| t > to) {
                continue;
            }
            let same = |c: &Commit| c.file.sha256 == file.sha256;
            let arrived = match judged.get(file.key.as_str()) {
                Some(commit) => same(commit),
                None => ledger.latest(&source.name, &file.key).await?.is_some_and(|c| same(&c)),
            };
            if !arrived && !out.missing.contains(&file.key) {
                out.missing.push(file.key.clone());
            }
        }
    }

    // A file can arrive a while after its events, so the lists must reach past the end.
    let until = to + TimeDelta::minutes(list.allow_minutes);
    if chains.is_empty() {
        out.waiting_for.push("no delivery list has been read for this period".into());
    }
    for (chain, lists) in chains {
        let mut reached = from;
        for list in lists.iter().filter(|l| !l.backfill) {
            if list.from <= reached {
                reached = reached.max(list.to);
            }
            let named = list.previous.as_ref();
            let before = named.and_then(|p| lists.iter().find(|l| l.key == p.key).map(|l| (p, l)));
            if before.is_some_and(|(named, found)| named.sha256 != found.sha256) {
                out.waiting_for.push(format!("{} does not fit the list before it", list.key));
            }
        }
        if reached < until {
            out.waiting_for.push(format!("the lists of {chain} reach {reached:?}, not yet {until:?}"));
        }
    }
    out.confirmed = out.missing.is_empty() && out.waiting_for.is_empty();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sample from the AWS documentation, shortened. It must keep parsing.
    #[test]
    fn reads_the_documented_digest() {
        let key = "AWSLogs/111122223333/CloudTrail-Digest/us-east-2/2015/08/17/111122223333_CloudTrail-Digest_us-east-2_your-trail-name_us-east-2_20150817T150131Z.json.gz";
        let digest = include_bytes!("../tests/data/digest-from-aws-docs.json");
        let d = parse(DeliveryFormat::CloudtrailDigest, key, digest).unwrap();
        assert_eq!(d.chain, "111122223333_CloudTrail-Digest_us-east-2_your-trail-name_us-east-2");
        assert_eq!((d.files.len(), d.backfill), (1, false));
        assert!(d.previous.unwrap().key.ends_with("20150817T140131Z.json.gz"));
        assert!(d.files[0].key.ends_with("20150817T1445Z_9nYN7gp2eWAJHIfT.json.gz"));

        let late = key.replace(".json.gz", "_backfill.json.gz");
        let b = parse(DeliveryFormat::CloudtrailDigest, &late, digest).unwrap();
        assert_eq!((b.chain, b.backfill), (d.chain, true));
    }

    #[test]
    fn reads_a_first_and_empty_digest() {
        let digest = br#"{"digestStartTime": "2015-08-20T17:01:31Z", "digestEndTime": "2015-08-20T18:01:31Z",
            "newestEventTime": null, "previousDigestS3Object": null, "previousDigestHashValue": null, "logFiles": []}"#;
        let d = parse(DeliveryFormat::CloudtrailDigest, "a_b_20150820T180131Z.json.gz", digest).unwrap();
        assert_eq!((d.previous, d.files), (None, vec![]));
    }
}
