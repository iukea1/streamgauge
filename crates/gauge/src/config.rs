//! A folder with `rules/`, `sources/` and `expect/`.

use crate::source::Source;
use anyhow::{Context, Result, bail};
use judge::{Expectations, Rule};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub struct Config {
    pub source: Source,
    pub expect: Expectations,
    /// Has anyone run `gauge learn` yet?
    pub learned: bool,
    pub rules: Vec<Rule>,
    /// Rules for other kinds of log.
    pub skipped: usize,
    /// Rules that could not be loaded, and why. Callers must show these.
    pub refused: Vec<(PathBuf, String)>,
    pub versions: crate::ledger::Versions,
}

impl Config {
    pub fn load(folder: &Path, source: &str, rules: Option<&Path>) -> Result<Self> {
        let source_file = folder.join("sources").join(format!("{source}.yaml"));
        let source_text = read(&source_file)?;
        let source = Source::parse(&source_text).with_context(|| format!("in {}", source_file.display()))?;

        let expect_file = expect_file(folder, &source.name);
        let learned = expect_file.exists();
        let expect_text = if learned { read(&expect_file)? } else { String::new() };
        let expect = match learned {
            true => serde_saphyr::from_str(&expect_text)
                .with_context(|| format!("in {}", expect_file.display()))?,
            false => Expectations::default(),
        };

        let mut files = Vec::new();
        let rules_folder = rules.map_or_else(|| folder.join("rules"), Path::to_owned);
        find_rules(&rules_folder, &mut files)?;
        let (mut rules, mut skipped, mut refused) = (Vec::new(), 0, Vec::new());
        for file in files {
            let name = file.file_stem().unwrap_or_default().to_string_lossy();
            match Rule::parse(&name, &read(&file)?) {
                Ok(rule) if !belongs(&rule, &source) => skipped += 1,
                Ok(rule) => rules.push(rule),
                Err(e) => refused.push((file, e.to_string())),
            }
        }
        rules.sort_by(|a: &Rule, b| a.name.cmp(&b.name));
        if let Some(pair) = rules.windows(2).find(|pair| pair[0].name == pair[1].name) {
            bail!("two rule files are called {}.yml", pair[0].name);
        }
        if rules.is_empty() {
            bail!("no {} rules in {}", source.name, rules_folder.display());
        }

        let all: String = rules.iter().map(|r| format!("{}:{}\n", r.name, r.hash)).collect();
        let versions = crate::ledger::Versions {
            rules: crate::short_id(&all),
            source: crate::short_id(&source_text),
            expect: crate::short_id(&expect_text),
        };
        Ok(Config { source, expect, learned, rules, skipped, refused, versions })
    }
}

pub fn expect_file(folder: &Path, source: &str) -> PathBuf {
    folder.join("expect").join(format!("{source}.yaml"))
}

fn belongs(rule: &Rule, source: &Source) -> bool {
    rule.product.as_deref() == Some(source.product.as_str())
        && rule.service.as_deref() == Some(source.service.as_str())
}

fn read(file: &Path) -> Result<String> {
    fs::read_to_string(file).with_context(|| format!("cannot read {}", file.display()))
}

fn find_rules(folder: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    let entries =
        fs::read_dir(folder).with_context(|| format!("cannot read the rules folder {}", folder.display()))?;
    for entry in entries {
        let path = entry?.path();
        if path.is_dir() {
            find_rules(&path, out)?;
        } else if path.extension().is_some_and(|e| e == "yml" || e == "yaml") {
            out.push(path);
        }
    }
    Ok(())
}
