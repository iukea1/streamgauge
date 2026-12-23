//! One kind of log: how its files look and what its fields are called.

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use flate2::read::MultiGzDecoder;
use judge::{Found, Names};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::BTreeMap, io::Read};

/// `sources/<name>.yaml`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub name: String,
    /// Rules are used when their `logsource` has this product and service.
    pub product: String,
    pub service: String,
    /// A file belongs to this source when its path contains this text.
    pub files: String,
    /// The key that holds the list of records. Without it, each line is one JSON record.
    #[serde(default)]
    pub records: Option<String>,
    pub fields: Fields,
    /// Other spellings of a field. This is where a broken field is repaired.
    #[serde(default)]
    pub also_called: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub delivery_list: Option<DeliveryList>,
}

/// Which field plays which part.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fields {
    pub kind: String,
    pub service: String,
    pub time: String,
    pub id: String,
    pub actor: String,
    pub address: String,
}

/// Where the source says which files it sent.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeliveryList {
    pub format: DeliveryFormat,
    /// A file is a delivery list when its path contains this text.
    pub files: String,
    /// How long after an event its file may still arrive.
    pub allow_minutes: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DeliveryFormat {
    CloudtrailDigest,
}

/// What a file in the bucket is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FileKind {
    Log,
    DeliveryList,
    Other,
}

/// A file's records. A record that cannot be read keeps its place, as `None`.
pub struct Records {
    pub sha256: String,
    pub records: Vec<Option<Value>>,
}

impl Source {
    pub fn parse(yaml: &str) -> Result<Self> {
        Ok(serde_saphyr::from_str(yaml)?)
    }

    pub fn names(&self) -> Names {
        Names {
            kind: self.fields.kind.clone(),
            service: self.fields.service.clone(),
            also_called: self.also_called.clone(),
        }
    }

    pub fn kind_of(&self, path: &str) -> FileKind {
        // Local paths are relative, so a leading slash is added before looking.
        let path = format!("/{path}");
        let list = self.delivery_list.as_ref();
        if list.is_some_and(|list| path.contains(&list.files)) {
            FileKind::DeliveryList
        } else if path.contains(&self.files) {
            FileKind::Log
        } else {
            FileKind::Other
        }
    }

    /// Reads the records of a file. An error here means the whole file could not be read.
    pub fn read(&self, bytes: &[u8]) -> Result<Records> {
        let text = unpack(bytes)?;
        let sha256 = crate::sha256(&text);
        let records = match &self.records {
            Some(key) => {
                let doc: Value = serde_json::from_slice(&text).context("not valid JSON")?;
                let Some(Value::Array(items)) = doc.get(key) else {
                    bail!("no list called `{key}`");
                };
                let is_record = |v: &Value| v.is_object().then(|| v.clone());
                items.iter().map(is_record).collect()
            }
            None => text
                .split(|b| *b == b'\n')
                .filter(|line| !line.trim_ascii().is_empty())
                .map(|line| serde_json::from_slice(line).ok().filter(Value::is_object))
                .collect(),
        };
        Ok(Records { sha256, records })
    }

    /// When the event happened, if it says so.
    pub fn time_of(&self, record: &Value) -> Option<DateTime<Utc>> {
        let Found::Values(values) = judge::find(record, &self.fields.time) else {
            return None;
        };
        values.first()?.as_str()?.parse().ok()
    }
}

/// Undoes gzip, if there is any.
pub fn unpack(bytes: &[u8]) -> Result<Vec<u8>> {
    if !bytes.starts_with(&[0x1f, 0x8b]) {
        return Ok(bytes.to_vec());
    }
    let mut out = Vec::new();
    MultiGzDecoder::new(bytes).read_to_end(&mut out).context("damaged gzip file")?;
    Ok(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn cloudtrail() -> Source {
        Source::parse(include_str!("../../../sources/cloudtrail.yaml")).unwrap()
    }

    #[test]
    fn sorts_files_by_path() {
        let s = cloudtrail();
        let kind = |p: &str| s.kind_of(p);
        assert_eq!(kind("AWSLogs/1/CloudTrail/us-east-1/a.json.gz"), FileKind::Log);
        assert_eq!(kind("AWSLogs/1/CloudTrail-Digest/us-east-1/a.json.gz"), FileKind::DeliveryList);
        assert_eq!(kind("AWSLogs/1/CloudTrail-Insight/us-east-1/a.json.gz"), FileKind::Other);
        assert_eq!(kind("CloudTrail/a.json.gz"), FileKind::Log);
    }

    #[test]
    fn a_bad_record_keeps_its_place_and_a_bad_file_is_an_error() {
        let s = cloudtrail();
        let file = s.read(br#"{"Records": [{"a": 1}, "junk", {"b": 2}]}"#).unwrap();
        assert_eq!(file.records.iter().map(Option::is_some).collect::<Vec<_>>(), [true, false, true]);
        assert!(s.read(br#"{"Records": ["#).is_err());
        assert!(s.read(br#"{"Other": []}"#).is_err());
        assert!(s.read(&[0x1f, 0x8b, 0, 0]).is_err());

        let lines = Source { records: None, ..s };
        let file = lines.read(b"{\"a\":1}\n{broken\n\n{\"b\":2}\n").unwrap();
        assert_eq!(file.records.iter().map(Option::is_some).collect::<Vec<_>>(), [true, false, true]);
    }
}
