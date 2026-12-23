//! Reads Sigma rules. Anything this reader does not understand is an error, never a silent skip:
//! a rule that loads but cannot match is the kind of blindness this project exists to remove.

use regex::{Regex, RegexBuilder};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, fmt, net::IpAddr};

#[derive(Debug, Clone)]
pub struct Rule {
    /// The file name without `.yml`. This is the name people use.
    pub name: String,
    pub id: Option<String>,
    pub title: String,
    pub level: String,
    pub product: Option<String>,
    pub service: Option<String>,
    /// A short hash of what the rule looks for. A new title or description does not change it.
    pub hash: String,
    pub expr: Expr,
}

#[derive(Debug, Clone)]
pub enum Expr {
    All(Vec<Expr>),
    Any(Vec<Expr>),
    Not(Box<Expr>),
    Check(Check),
}

#[derive(Debug, Clone)]
pub struct Check {
    pub field: String,
    pub test: Test,
}

#[derive(Debug, Clone)]
pub enum Test {
    Is(String),
    Contains(String),
    StartsWith(String),
    EndsWith(String),
    /// Text with `*` and `?` in places the simpler tests cannot cover.
    Like(Vec<Glob>),
    /// The same tests, but upper and lower case differ.
    Cased(Vec<Glob>),
    Matches(Regex),
    Null,
    Exists(bool),
    SameAs {
        field: String,
        starts: bool,
        ends: bool,
    },
    Number(Compare, f64),
    InNetwork(IpAddr, u8),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Compare {
    Less,
    AtMost,
    More,
    AtLeast,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Glob {
    Text(String),
    One,
    Many,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RuleError(pub String);

impl fmt::Display for RuleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for RuleError {}

fn err<T>(message: impl Into<String>) -> Result<T, RuleError> {
    Err(RuleError(message.into()))
}

impl Rule {
    pub fn parse(name: &str, yaml: &str) -> Result<Self, RuleError> {
        // A bare `Yes` stays text, which is how AWS writes `MFAUsed`, and `00050429` keeps its zeros.
        let options = serde_saphyr::options! {
            strict_booleans: true,
            leading_zero_numbers_as_strings: true,
        };
        let doc: Value = serde_saphyr::from_str_with_options(yaml, options)
            .map_err(|e| RuleError(format!("not valid YAML: {e}")))?;
        let text = |key: &str| doc.get(key).and_then(Value::as_str).map(str::to_owned);
        if doc.get("correlation").is_some() {
            return err("correlation rules are not supported yet");
        }
        let Some(detection) = doc.get("detection").and_then(Value::as_object) else {
            return err("no `detection` section");
        };
        let condition = match detection.get("condition") {
            Some(Value::String(one)) => one.clone(),
            Some(_) => return err("`condition` must be one line of text"),
            None => return err("no `condition`"),
        };
        if detection.contains_key("timeframe") {
            return err("`timeframe` is not supported");
        }
        let mut parts = Map::new();
        for (key, value) in detection.iter().filter(|(key, _)| *key != "condition") {
            parts.insert(key.clone(), value.clone());
        }
        for value in parts.values() {
            keeps_its_spelling(value, yaml)?;
        }
        let expr = Condition::parse(&condition, &parts)?;
        let looks_for = json!([doc.get("logsource"), detection]).to_string();
        let hash = hex(&Sha256::digest(looks_for))[..12].to_owned();
        let logsource = |key: &str| Some(doc.get("logsource")?.get(key)?.as_str()?.to_lowercase());
        Ok(Rule {
            name: name.to_owned(),
            id: text("id"),
            title: text("title").unwrap_or_else(|| name.to_owned()),
            level: text("level").unwrap_or_else(|| "medium".into()),
            product: logsource("product"),
            service: logsource("service"),
            hash,
            expr,
        })
    }

    /// Every check in the rule, in order.
    pub fn checks(&self) -> Vec<&Check> {
        let mut out = Vec::new();
        self.expr.each(&mut |check| out.push(check));
        out
    }

    /// Every field the rule reads.
    pub fn fields(&self) -> BTreeSet<&str> {
        let mut out = BTreeSet::new();
        self.expr.each(&mut |check| {
            out.insert(check.field.as_str());
            if let Test::SameAs { field, .. } = &check.test {
                out.insert(field);
            }
        });
        out
    }

    /// The only values of `field` with which the rule can say yes, if it is limited to some.
    /// A rule for `eventName: StopLogging` never needs to run on any other event.
    pub fn limited_to(&self, field: &str) -> Option<BTreeSet<String>> {
        self.expr.limited_to(field)
    }
}

/// YAML turns a bare `0x1410` into 5136 and `1.10` into 1.1. The log holds what the author typed,
/// so such a rule would load and never match.
fn keeps_its_spelling(value: &Value, yaml: &str) -> Result<(), RuleError> {
    match value {
        Value::Object(map) => map.values().try_for_each(|v| keeps_its_spelling(v, yaml)),
        Value::Array(items) => items.iter().try_for_each(|v| keeps_its_spelling(v, yaml)),
        Value::Number(n) if !yaml.contains(&n.to_string()) => {
            err(format!("YAML reads a number as {n}, which is not how it is written. Put it in quotes"))
        }
        _ => Ok(()),
    }
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

impl Expr {
    pub(crate) fn each<'a>(&'a self, visit: &mut impl FnMut(&'a Check)) {
        match self {
            Expr::All(items) | Expr::Any(items) => items.iter().for_each(|i| i.each(visit)),
            Expr::Not(item) => item.each(visit),
            Expr::Check(check) => visit(check),
        }
    }

    fn limited_to(&self, field: &str) -> Option<BTreeSet<String>> {
        match self {
            Expr::Check(Check { field: f, test: Test::Is(value) }) if f == field => {
                Some([value.clone()].into())
            }
            Expr::Check(_) | Expr::Not(_) => None,
            Expr::All(items) => {
                items.iter().filter_map(|item| item.limited_to(field)).min_by_key(BTreeSet::len)
            }
            Expr::Any(items) => items.iter().try_fold(BTreeSet::new(), |mut all, item| {
                all.extend(item.limited_to(field)?);
                Some(all)
            }),
        }
    }
}

// ---- selections -------------------------------------------------------------------------------

fn selection(name: &str, value: &Value) -> Result<Expr, RuleError> {
    match value {
        Value::Object(map) if !map.is_empty() => {
            Ok(all(map.iter().map(|(key, value)| item(key, value)).collect::<Result<_, _>>()?))
        }
        Value::Array(items) if !items.is_empty() => Ok(any(items
            .iter()
            .map(|part| match part {
                Value::Object(_) => selection(name, part),
                _ => err(format!("`{name}` lists bare words. Name the field to search instead")),
            })
            .collect::<Result<_, _>>()?)),
        _ => err(format!("`{name}` is empty or has an unknown shape")),
    }
}

fn all(mut items: Vec<Expr>) -> Expr {
    if items.len() == 1 { items.remove(0) } else { Expr::All(items) }
}

fn any(mut items: Vec<Expr>) -> Expr {
    if items.len() == 1 { items.remove(0) } else { Expr::Any(items) }
}

#[derive(Default)]
struct Modifiers {
    starts: bool,
    ends: bool,
    all: bool,
    cased: bool,
    regex: bool,
    flags: String,
    fieldref: bool,
    exists: bool,
    network: bool,
    compare: Option<Compare>,
}

fn item(key: &str, value: &Value) -> Result<Expr, RuleError> {
    let mut words = key.split('|');
    let field = words.next().unwrap_or_default();
    if field.is_empty() {
        return err(format!("`{key}` names no field"));
    }
    let mut m = Modifiers::default();
    for word in words {
        match word {
            // `contains` allows anything on both sides, `startswith` only after, `endswith` only before.
            "contains" => (m.starts, m.ends) = (true, true),
            "startswith" => m.starts = true,
            "endswith" => m.ends = true,
            "all" => m.all = true,
            "cased" => m.cased = true,
            "re" => m.regex = true,
            "i" | "m" | "s" if m.regex => m.flags.push_str(word),
            "fieldref" => m.fieldref = true,
            "exists" => m.exists = true,
            "cidr" => m.network = true,
            "lt" => m.compare = Some(Compare::Less),
            "lte" => m.compare = Some(Compare::AtMost),
            "gt" => m.compare = Some(Compare::More),
            "gte" => m.compare = Some(Compare::AtLeast),
            other => return err(format!("modifier `{other}` on `{field}` is not supported")),
        }
    }
    let one =
        |value: &Value| Ok(Expr::Check(Check { field: field.to_owned(), test: test(field, value, &m)? }));
    match value {
        Value::Array(values) if values.is_empty() => err(format!("`{field}` has no values")),
        Value::Array(values) => {
            let items = values.iter().map(one).collect::<Result<Vec<_>, _>>()?;
            Ok(if m.all { all(items) } else { any(items) })
        }
        value => one(value),
    }
}

fn test(field: &str, value: &Value, m: &Modifiers) -> Result<Test, RuleError> {
    let text = match value {
        Value::Null if !(m.starts || m.ends || m.regex || m.exists || m.fieldref) => {
            return Ok(Test::Null);
        }
        Value::Bool(yes) if m.exists => return Ok(Test::Exists(*yes)),
        _ if m.exists => return err(format!("`{field}|exists` needs true or false")),
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => return err(format!("`{field}` has a value of an unknown shape")),
    };
    if m.fieldref {
        return Ok(Test::SameAs { field: text, starts: m.starts, ends: m.ends });
    }
    if m.regex {
        let mut regex = RegexBuilder::new(&text);
        regex.case_insensitive(m.flags.contains('i'));
        regex.multi_line(m.flags.contains('m'));
        regex.dot_matches_new_line(m.flags.contains('s'));
        return match regex.build() {
            Ok(regex) => Ok(Test::Matches(regex)),
            Err(e) => err(format!("regular expression on `{field}`: {e}")),
        };
    }
    if m.network {
        let (address, bits) = text.split_once('/').unwrap_or((&text, ""));
        let Ok(address) = address.parse::<IpAddr>() else {
            return err(format!("`{text}` is not a network"));
        };
        let most = if address.is_ipv4() { 32 } else { 128 };
        return match (bits, bits.parse::<u8>()) {
            ("", _) => Ok(Test::InNetwork(address, most)),
            (_, Ok(bits)) if bits <= most => Ok(Test::InNetwork(address, bits)),
            _ => err(format!("`{text}` is not a network")),
        };
    }
    if let Some(compare) = m.compare {
        return match text.parse() {
            Ok(number) => Ok(Test::Number(compare, number)),
            Err(_) => err(format!("`{field}` is compared with `{text}`, not a number")),
        };
    }
    let mut glob = parse_glob(&text);
    if m.ends {
        glob.insert(0, Glob::Many);
    }
    if m.starts {
        glob.push(Glob::Many);
    }
    glob.dedup_by(|a, b| *a == Glob::Many && *b == Glob::Many);
    if m.cased {
        return Ok(Test::Cased(glob));
    }
    for part in &mut glob {
        if let Glob::Text(text) = part {
            *text = text.to_lowercase();
        }
    }
    Ok(match glob.as_slice() {
        [] => Test::Is(String::new()),
        [Glob::Text(t)] => Test::Is(t.clone()),
        [Glob::Many, Glob::Text(t), Glob::Many] => Test::Contains(t.clone()),
        [Glob::Text(t), Glob::Many] => Test::StartsWith(t.clone()),
        [Glob::Many, Glob::Text(t)] => Test::EndsWith(t.clone()),
        _ => Test::Like(glob),
    })
}

/// `*` and `?` are wildcards. A backslash before `*`, `?` or another backslash makes it plain text.
fn parse_glob(text: &str) -> Vec<Glob> {
    let (mut out, mut plain) = (Vec::new(), String::new());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let wild = match (c, chars.peek()) {
            ('\\', Some('*' | '?' | '\\')) => {
                plain.extend(chars.next());
                continue;
            }
            ('*', _) => Glob::Many,
            ('?', _) => Glob::One,
            _ => {
                plain.push(c);
                continue;
            }
        };
        if !plain.is_empty() {
            out.push(Glob::Text(std::mem::take(&mut plain)));
        }
        out.push(wild);
    }
    if !plain.is_empty() {
        out.push(Glob::Text(plain));
    }
    out
}

// ---- conditions -------------------------------------------------------------------------------

struct Condition<'a> {
    words: Vec<String>,
    at: usize,
    parts: &'a Map<String, Value>,
}

impl<'a> Condition<'a> {
    fn parse(text: &str, parts: &'a Map<String, Value>) -> Result<Expr, RuleError> {
        if text.contains('|') {
            return err("counting in a condition is not supported");
        }
        let words =
            text.replace('(', " ( ").replace(')', " ) ").split_whitespace().map(str::to_owned).collect();
        let mut this = Condition { words, at: 0, parts };
        let expr = this.either()?;
        match this.words.get(this.at) {
            Some(word) => err(format!("unexpected `{word}` in the condition")),
            None => Ok(expr),
        }
    }

    fn take(&mut self, word: &str) -> bool {
        let found = self.words.get(self.at).is_some_and(|w| w.eq_ignore_ascii_case(word));
        self.at += usize::from(found);
        found
    }

    fn either(&mut self) -> Result<Expr, RuleError> {
        let mut items = vec![self.both()?];
        while self.take("or") {
            items.push(self.both()?);
        }
        Ok(any(items))
    }

    fn both(&mut self) -> Result<Expr, RuleError> {
        let mut items = vec![self.single()?];
        while self.take("and") {
            items.push(self.single()?);
        }
        Ok(all(items))
    }

    fn single(&mut self) -> Result<Expr, RuleError> {
        if self.take("not") {
            return Ok(Expr::Not(Box::new(self.single()?)));
        }
        if self.take("(") {
            let inner = self.either()?;
            return if self.take(")") { Ok(inner) } else { err("a bracket is not closed in the condition") };
        }
        let quantity = [("1", false), ("any", false), ("all", true)];
        for (word, every) in quantity {
            let is_of = self.words.get(self.at + 1).is_some_and(|w| w.eq_ignore_ascii_case("of"));
            if is_of && self.take(word) {
                self.at += 1;
                return self.of(every);
            }
        }
        let Some(name) = self.words.get(self.at).cloned() else {
            return err("the condition ends too early");
        };
        self.at += 1;
        match self.parts.get(&name) {
            Some(value) => selection(&name, value),
            None => err(format!("the condition uses `{name}`, which is not defined or not supported")),
        }
    }

    fn of(&mut self, every: bool) -> Result<Expr, RuleError> {
        let Some(pattern) = self.words.get(self.at).cloned() else {
            return err("`of` needs a name");
        };
        self.at += 1;
        // `them` skips names that start with an underscore, as the Sigma specification says.
        let matches = |name: &str| match pattern.as_str() {
            "them" => !name.starts_with('_'),
            pattern => like(&parse_glob(pattern), name),
        };
        let items = self
            .parts
            .iter()
            .filter(|(name, _)| matches(name))
            .map(|(name, value)| selection(name, value))
            .collect::<Result<Vec<_>, _>>()?;
        match items.is_empty() {
            true => err(format!("nothing is named `{pattern}`")),
            false if every => Ok(all(items)),
            false => Ok(any(items)),
        }
    }
}

/// Matches the whole text. `Many` also matches nothing at all.
pub(crate) fn like(glob: &[Glob], text: &str) -> bool {
    match glob {
        [] => text.is_empty(),
        [Glob::Many] => true,
        [Glob::Text(t), rest @ ..] => text.strip_prefix(t.as_str()).is_some_and(|r| like(rest, r)),
        [Glob::One, rest @ ..] => {
            let mut chars = text.chars();
            chars.next().is_some() && like(rest, chars.as_str())
        }
        [Glob::Many, rest @ ..] => {
            // Jump straight to each place the next piece of text occurs.
            if let [Glob::Text(t), after @ ..] = rest {
                if after.is_empty() {
                    return text.ends_with(t.as_str());
                }
                return text.match_indices(t.as_str()).any(|(at, _)| like(after, &text[at + t.len()..]));
            }
            text.char_indices().map(|(at, _)| at).chain([text.len()]).any(|at| like(rest, &text[at..]))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(detection: &str) -> Result<Rule, RuleError> {
        Rule::parse("test", &format!("title: t\ndetection:\n{detection}"))
    }

    #[test]
    fn globs() {
        let is = |pattern: &str, text: &str| like(&parse_glob(pattern), text);
        assert!(is("a*c", "abbc") && is("a*c", "ac") && !is("a*c", "abcd"));
        assert!(is("a?c", "abc") && !is("a?c", "ac"));
        assert!(is(r"a\*c", "a*c") && !is(r"a\*c", "abc"));
        assert!(is(r"C:\dir\*", r"C:\dir*"));
        assert!(is(r"C:\dir\\*", r"C:\dir\file"));
        assert!(is("*a*b*", "xxaxxbxx") && !is("*a*b*", "xxbxxaxx"));
        assert!(is("*", "") && is("", "") && !is("", "x"));
        assert!(is("*é?", "caféx"));
    }

    #[test]
    fn refuses_what_it_cannot_do() {
        let says = |detection: &str, words: &str| {
            let message = rule(detection).unwrap_err().0;
            assert!(message.contains(words), "{message}");
        };
        says("  a: {x: 1}\n  condition: b", "`b`, which is not defined");
        says("  a: {x|base64offset: 1}\n  condition: a", "`base64offset` on `x` is not supported");
        says("  a: [word]\n  condition: a", "bare words");
        says("  a: {x: 1}\n  condition: a | count() > 5", "counting");
        says("  a: {x: 1}\n  condition: (a", "not closed");
        says("  a: {x: 1}\n  condition: a a", "unexpected `a`");
        says("  a: {x|re: '(?=b)'}\n  condition: a", "regular expression");
        says("  a: {x: 1}\n  condition: 1 of b*", "nothing is named");
        says("  a: {x|cidr: nope}\n  condition: a", "not a network");
        says("  a: {x: 0x1410}\n  condition: a", "Put it in quotes");
    }

    #[test]
    fn finds_the_events_a_rule_is_limited_to() {
        let r = rule("  a: {n: [Get, PUT], s: x}\n  f: {n: Get}\n  condition: a and not f").unwrap();
        assert_eq!(r.limited_to("n"), Some(["get".to_owned(), "put".into()].into()));
        assert_eq!(r.limited_to("s"), Some(["x".to_owned()].into()));
        let r = rule("  a: {n: Get}\n  b: {s: x}\n  condition: a or b").unwrap();
        assert_eq!(r.limited_to("n"), None);
    }

    #[test]
    fn keeps_yes_as_text() {
        let r = rule("  a: {MFAUsed: Yes}\n  condition: a").unwrap();
        assert!(matches!(&r.expr, Expr::Check(Check { test: Test::Is(t), .. }) if t == "yes"));
        let r = rule("  a: {x: 00050429}\n  condition: a").unwrap();
        assert!(matches!(&r.expr, Expr::Check(Check { test: Test::Is(t), .. }) if t == "00050429"));
    }
}
