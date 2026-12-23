use crate::{
    Answer, Check, Expectations, Expr, Found, Rule, Test, event,
    sigma::{Compare, like},
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// How a source spells its fields.
#[derive(Debug, Clone, Default)]
pub struct Names {
    /// The field that says what kind of event this is. For CloudTrail: `eventName`.
    pub kind: String,
    /// The field that says which service wrote it. For CloudTrail: `eventSource`.
    pub service: String,
    /// Other spellings, tried in order when the usual one is absent.
    pub also_called: BTreeMap<String, Vec<String>>,
}

/// One rule's answer about one event. Rules that say no are not reported.
#[derive(Debug, Clone, PartialEq)]
pub struct Verdict<'a> {
    pub rule: usize,
    pub answer: Answer,
    /// For an unknown answer: the fields that should have been there.
    pub missing: BTreeSet<&'a str>,
}

/// A set of rules, ready to judge events.
pub struct Judge {
    rules: Vec<Rule>,
    names: Names,
    programs: Vec<Program>,
    fields: Vec<Field>,
    checks: Vec<(usize, Test, Option<usize>)>,
    kind: usize,
    service: usize,
    by_kind: HashMap<String, Vec<usize>>,
    by_service: HashMap<String, Vec<usize>>,
    everywhere: Vec<usize>,
    /// For each kind that was studied, whether each field is expected.
    expected: HashMap<String, Vec<bool>>,
    expected_rare: Vec<bool>,
    expected_no_kind: Vec<bool>,
}

struct Field {
    name: String,
    paths: Vec<String>,
}

enum Program {
    All(Vec<Program>),
    Any(Vec<Program>),
    Not(Box<Program>),
    Check(usize),
}

impl Judge {
    pub fn new(rules: Vec<Rule>, names: &Names, expect: &Expectations) -> Self {
        let (mut fields, mut checks, mut seen) = (Vec::new(), Vec::new(), HashMap::new());
        let kind = field_index(&names.kind, names, &mut fields);
        let service = field_index(&names.service, names, &mut fields);
        let programs =
            rules.iter().map(|r| compile(&r.expr, names, &mut fields, &mut checks, &mut seen)).collect();
        let (mut by_kind, mut by_service, mut everywhere) = (HashMap::new(), HashMap::new(), Vec::new());
        for (i, rule) in rules.iter().enumerate() {
            let (index, values) = match (rule.limited_to(&names.kind), rule.limited_to(&names.service)) {
                (Some(kinds), _) => (&mut by_kind, kinds),
                (None, Some(services)) => (&mut by_service, services),
                (None, None) => {
                    everywhere.push(i);
                    continue;
                }
            };
            for value in values {
                index.entry(value).or_insert_with(Vec::new).push(i);
            }
        }
        let wanted = |kind: Option<&str>| -> Vec<bool> {
            fields.iter().map(|f: &Field| expect.expects(kind, &f.name)).collect()
        };
        let expected = expect.by_kind.keys().map(|k| (k.to_lowercase(), wanted(Some(k)))).collect();
        // No real kind is called this, so it gets the answer for kinds that were too rare to study.
        let expected_rare = wanted(Some("\0rare"));
        let expected_no_kind = wanted(None);
        Judge {
            rules,
            names: names.clone(),
            programs,
            fields,
            checks,
            kind,
            service,
            by_kind,
            by_service,
            everywhere,
            expected,
            expected_rare,
            expected_no_kind,
        }
    }

    pub fn rules(&self) -> &[Rule] {
        &self.rules
    }

    /// Judges one event against every rule.
    pub fn judge(&self, event: &Value) -> Vec<Verdict<'_>> {
        self.run(event, None, true)
    }

    /// Judges one event against some rules, by index.
    pub fn judge_only(&self, event: &Value, rules: &[usize]) -> Vec<Verdict<'_>> {
        self.run(event, Some(rules), true)
    }

    /// What a tool without a third answer would say: a missing field simply does not match.
    pub fn judge_without_unknown(&self, event: &Value) -> Vec<Verdict<'_>> {
        self.run(event, None, false)
    }

    /// Looks up a field, using every known spelling.
    pub fn find<'a>(&self, event: &'a Value, field: &str) -> Found<'a> {
        lookup(event, &spellings(field, &self.names))
    }

    /// The first value of a field as text, using every known spelling.
    pub fn text(&self, event: &Value, field: &str) -> Option<String> {
        match self.find(event, field) {
            Found::Values(values) => values.first().map(|v| event::text(v)),
            _ => None,
        }
    }

    fn run(&self, event: &Value, only: Option<&[usize]>, unknown: bool) -> Vec<Verdict<'_>> {
        let mut view = View {
            judge: self,
            event,
            values: (0..self.fields.len()).map(|_| None).collect(),
            answers: vec![None; self.checks.len()],
            expected: &self.expected_no_kind,
            unknown,
        };
        let kind = view.first(self.kind);
        if let Some(kind) = &kind {
            view.expected = self.expected.get(kind).unwrap_or(&self.expected_rare);
        }
        let all: Vec<usize>;
        let candidates: Vec<&[usize]> = match only {
            Some(rules) => vec![rules],
            None => match (&kind, view.first(self.service)) {
                (Some(kind), Some(service)) => vec![
                    &self.everywhere,
                    self.by_kind.get(kind).map_or(&[], Vec::as_slice),
                    self.by_service.get(&service).map_or(&[], Vec::as_slice),
                ],
                // Without a kind or a service, any rule could apply.
                _ => {
                    all = (0..self.rules.len()).collect();
                    vec![&all]
                }
            },
        };
        let mut out = Vec::new();
        for &rule in candidates.into_iter().flatten() {
            let answer = view.answer(&self.programs[rule]);
            if answer != Answer::No {
                let mut missing = BTreeSet::new();
                if answer == Answer::Unknown {
                    view.missing(self, &self.programs[rule], &mut missing);
                }
                out.push(Verdict { rule, answer, missing });
            }
        }
        out.sort_by_key(|v| v.rule);
        out
    }
}

fn field_index(name: &str, names: &Names, fields: &mut Vec<Field>) -> usize {
    if let Some(at) = fields.iter().position(|f| f.name == name) {
        return at;
    }
    fields.push(Field { name: name.to_owned(), paths: spellings(name, names) });
    fields.len() - 1
}

fn spellings(field: &str, names: &Names) -> Vec<String> {
    let mut paths = vec![field.to_owned()];
    for (usual, others) in &names.also_called {
        // A new spelling of a parent also applies to everything below it.
        let Some(rest) = field.strip_prefix(usual.as_str()) else {
            continue;
        };
        if rest.is_empty() || rest.starts_with('.') {
            paths.extend(others.iter().map(|other| format!("{other}{rest}")));
        }
    }
    paths
}

fn compile(
    expr: &Expr,
    names: &Names,
    fields: &mut Vec<Field>,
    checks: &mut Vec<(usize, Test, Option<usize>)>,
    seen: &mut HashMap<String, usize>,
) -> Program {
    let mut each =
        |items: &[Expr]| items.iter().map(|item| compile(item, names, fields, checks, seen)).collect();
    match expr {
        Expr::All(items) => Program::All(each(items)),
        Expr::Any(items) => Program::Any(each(items)),
        Expr::Not(item) => Program::Not(Box::new(compile(item, names, fields, checks, seen))),
        Expr::Check(check @ Check { field, test }) => {
            // Rules share checks. The same check on the same field runs once for each event.
            let next = checks.len();
            let at = *seen.entry(format!("{check:?}")).or_insert(next);
            if at == next {
                let field = field_index(field, names, fields);
                let other = match test {
                    Test::SameAs { field, .. } => Some(field_index(field, names, fields)),
                    _ => None,
                };
                checks.push((field, test.clone(), other));
            }
            Program::Check(at)
        }
    }
}

fn lookup<'a>(event: &'a Value, paths: &[String]) -> Found<'a> {
    paths
        .iter()
        .map(|path| event::find(event, path))
        .find(|found| *found != Found::Absent)
        .unwrap_or(Found::Absent)
}

/// A field's values on one event, as text.
enum Seen {
    Absent,
    Null,
    Values(Vec<(String, String)>),
}

/// One event, with every lookup and check done at most once.
struct View<'a> {
    judge: &'a Judge,
    event: &'a Value,
    values: Vec<Option<Seen>>,
    answers: Vec<Option<Answer>>,
    expected: &'a [bool],
    unknown: bool,
}

impl View<'_> {
    fn load(&mut self, field: usize) {
        if self.values[field].is_none() {
            let paths = &self.judge.fields[field].paths;
            self.values[field] = Some(match lookup(self.event, paths) {
                Found::Absent => Seen::Absent,
                Found::Null => Seen::Null,
                Found::Values(values) => Seen::Values(
                    values
                        .into_iter()
                        .map(|v| {
                            let text = event::text(v);
                            (text.to_lowercase(), text)
                        })
                        .collect(),
                ),
            });
        }
    }

    fn first(&mut self, field: usize) -> Option<String> {
        self.load(field);
        match &self.values[field] {
            Some(Seen::Values(values)) => values.first().map(|(lower, _)| lower.clone()),
            _ => None,
        }
    }

    fn answer(&mut self, program: &Program) -> Answer {
        match program {
            Program::All(items) => {
                let mut answer = Answer::Yes;
                for item in items {
                    answer = answer.and(self.answer(item));
                    if answer == Answer::No {
                        break;
                    }
                }
                answer
            }
            Program::Any(items) => {
                let mut answer = Answer::No;
                for item in items {
                    answer = answer.or(self.answer(item));
                    if answer == Answer::Yes {
                        break;
                    }
                }
                answer
            }
            Program::Not(item) => !self.answer(item),
            Program::Check(at) => match self.answers[*at] {
                Some(answer) => answer,
                None => {
                    let answer = self.check(*at);
                    self.answers[*at] = Some(answer);
                    answer
                }
            },
        }
    }

    fn check(&mut self, at: usize) -> Answer {
        let (field, test, other) = &self.judge.checks[at];
        self.load(*field);
        if let Some(other) = other {
            self.load(*other);
        }
        let lost = |field: usize| {
            self.unknown && self.expected[field] && matches!(self.values[field], Some(Seen::Absent))
        };
        if lost(*field) || other.is_some_and(lost) {
            return Answer::Unknown;
        }
        let values = match &self.values[*field] {
            Some(Seen::Values(values)) => values.as_slice(),
            _ => &[],
        };
        let any = |test: &dyn Fn(&str, &str) -> bool| values.iter().any(|(l, t)| test(l, t)).into();
        match test {
            Test::Null => values.is_empty().into(),
            Test::Exists(wanted) => (values.is_empty() != *wanted).into(),
            Test::Is(want) => any(&|lower, _| lower == want),
            Test::Contains(want) => any(&|lower, _| lower.contains(want)),
            Test::StartsWith(want) => any(&|lower, _| lower.starts_with(want)),
            Test::EndsWith(want) => any(&|lower, _| lower.ends_with(want)),
            Test::Like(glob) => any(&|lower, _| like(glob, lower)),
            Test::Cased(glob) => any(&|_, text| like(glob, text)),
            Test::Matches(regex) => any(&|_, text| regex.is_match(text)),
            Test::Number(compare, want) => any(&|_, text| {
                text.parse::<f64>().is_ok_and(|have| match compare {
                    Compare::Less => have < *want,
                    Compare::AtMost => have <= *want,
                    Compare::More => have > *want,
                    Compare::AtLeast => have >= *want,
                })
            }),
            Test::InNetwork(network, bits) => {
                any(&|_, text| text.parse().is_ok_and(|address| in_network(address, *network, *bits)))
            }
            Test::SameAs { starts, ends, .. } => {
                let others = match other.and_then(|o| self.values[o].as_ref()) {
                    Some(Seen::Values(values)) => values.as_slice(),
                    _ => &[],
                };
                any(&|lower, _| {
                    others.iter().any(|(want, _)| match (starts, ends) {
                        (true, true) => lower.contains(want),
                        (true, false) => lower.starts_with(want),
                        (false, true) => lower.ends_with(want),
                        (false, false) => lower == want,
                    })
                })
            }
        }
    }

    /// The fields behind an unknown answer.
    fn missing<'r>(&mut self, judge: &'r Judge, program: &'r Program, out: &mut BTreeSet<&'r str>) {
        if self.answer(program) != Answer::Unknown {
            return;
        }
        match program {
            Program::All(items) | Program::Any(items) => {
                items.iter().for_each(|item| self.missing(judge, item, out));
            }
            Program::Not(item) => self.missing(judge, item, out),
            Program::Check(at) => {
                let (field, _, other) = &judge.checks[*at];
                for field in [Some(field), other.as_ref()].into_iter().flatten() {
                    if self.expected[*field] && matches!(self.values[*field], Some(Seen::Absent)) {
                        out.insert(&judge.fields[*field].name);
                    }
                }
            }
        }
    }
}

fn in_network(address: std::net::IpAddr, network: std::net::IpAddr, bits: u8) -> bool {
    use std::net::IpAddr::{V4, V6};
    let (a, b, width) = match (address, network) {
        (V4(a), V4(b)) => (u32::from(a).into(), u32::from(b).into(), 32),
        (V6(a), V6(b)) => (u128::from(a), u128::from(b), 128),
        _ => return false,
    };
    bits == 0 || (a ^ b) >> (width - u32::from(bits)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use serde_json::{Map, json};

    fn set(items: &[&str]) -> BTreeSet<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    fn names() -> Names {
        Names { kind: "eventName".into(), service: "eventSource".into(), also_called: BTreeMap::new() }
    }

    fn rule(name: &str, detection: &str) -> Rule {
        Rule::parse(name, &format!("title: t\ndetection:\n{detection}")).unwrap()
    }

    const SCAN: &str = "  a: {eventSource: sts.amazonaws.com, eventName: GetCallerIdentity, userAgent|contains: TruffleHog}\n  condition: a";

    fn expect() -> Expectations {
        Expectations {
            covered: set(&["eventSource", "eventName", "userAgent", "errorCode"]),
            always: set(&["eventSource", "eventName"]),
            by_kind: [("GetCallerIdentity".to_owned(), set(&["eventSource", "eventName", "userAgent"]))]
                .into(),
            sources_seen: set(&["sts.amazonaws.com"]),
        }
    }

    fn one(judge: &Judge, event: Value) -> Answer {
        judge.judge(&event).first().map_or(Answer::No, |v| v.answer)
    }

    #[test]
    fn a_missing_expected_field_is_unknown() {
        let judge = Judge::new(vec![rule("scan", SCAN)], &names(), &expect());
        let event = |agent: Value| {
            let mut e = json!({"eventSource": "sts.amazonaws.com", "eventName": "GetCallerIdentity"});
            if agent != json!("(absent)") {
                e["userAgent"] = agent;
            }
            e
        };
        assert_eq!(one(&judge, event(json!("trufflehog/3"))), Answer::Yes);
        assert_eq!(one(&judge, event(json!("aws-cli"))), Answer::No);
        // The source said "nothing here", which is an answer.
        assert_eq!(one(&judge, event(json!(null))), Answer::No);
        assert_eq!(one(&judge, event(json!("(absent)"))), Answer::Unknown);
        let lost = event(json!("(absent)"));
        assert_eq!(judge.judge(&lost)[0].missing, ["userAgent"].into());
        assert_eq!(judge.judge_without_unknown(&lost), []);
        // Another kind of event settles it: the rest of the rule already says no.
        assert_eq!(
            one(&judge, json!({"eventSource": "sts.amazonaws.com", "eventName": "AssumeRole"})),
            Answer::No
        );
    }

    #[test]
    fn a_missing_event_name_reaches_every_rule() {
        let judge = Judge::new(vec![rule("scan", SCAN)], &names(), &expect());
        let e = json!({"eventSource": "sts.amazonaws.com", "userAgent": "TruffleHog"});
        assert_eq!(one(&judge, e), Answer::Unknown);
        let e = json!({"eventSource": "sts.amazonaws.com", "userAgent": "curl"});
        assert_eq!(one(&judge, e), Answer::No);
    }

    #[test]
    fn an_optional_field_may_be_missing() {
        let r = rule(
            "quiet",
            "  a: {eventName: GetCallerIdentity}\n  f: {errorCode: '*'}\n  condition: a and not f",
        );
        let judge = Judge::new(vec![r], &names(), &expect());
        let e =
            json!({"eventSource": "sts.amazonaws.com", "eventName": "GetCallerIdentity", "userAgent": "x"});
        assert_eq!(one(&judge, e), Answer::Yes);
    }

    #[test]
    fn an_unstudied_field_is_unknown() {
        let r =
            rule("new", "  a: {eventName: GetCallerIdentity, tlsDetails.tlsVersion: TLSv1}\n  condition: a");
        let judge = Judge::new(vec![r], &names(), &expect());
        let e = json!({"eventSource": "sts.amazonaws.com", "eventName": "GetCallerIdentity"});
        assert_eq!(one(&judge, e), Answer::Unknown);
    }

    #[test]
    fn another_spelling_repairs_a_field_and_everything_below_it() {
        let r = rule("root", "  a: {eventName: GetCallerIdentity, userIdentity.type: Root}\n  condition: a");
        let e = json!({"eventSource": "sts.amazonaws.com", "eventName": "GetCallerIdentity", "user_identity": {"type": "Root"}});
        let mut names = names();
        assert_eq!(one(&Judge::new(vec![r.clone()], &names, &expect()), e.clone()), Answer::Unknown);
        names.also_called = [("userIdentity".to_owned(), vec!["user_identity".to_owned()])].into();
        assert_eq!(one(&Judge::new(vec![r], &names, &expect()), e), Answer::Yes);
    }

    #[test]
    fn every_kind_of_test() {
        let e = json!({"eventName": "X", "eventSource": "s", "ip": "10.1.2.3", "n": 7, "ok": true, "path": "/Admin/x", "same": "/admin/X", "part": "min/", "layers": ["arn:a", "arn:b"], "obj": {"k": "v"}, "none": null});
        let yes = [
            "ip|cidr: 10.0.0.0/8",
            "n|gte: 7",
            "n|lt: 7.5",
            "n: 7",
            "ok: true",
            "path|startswith: /admin",
            "path|endswith: /X",
            "path|contains|all: [adm, /x]",
            "path|re: '^/Admin'",
            "path|re|i: '^/admin'",
            "path|cased: /Admin/x",
            "path|fieldref: same",
            "path|fieldref|contains: part",
            "path|fieldref|endswith: gone",
            "layers: '*:b'",
            "obj|contains: '\"k\"'",
            "none: null",
            "none|exists: false",
            "ok|exists: true",
            "path: /a*n/?",
        ];
        let no = [
            "ip|cidr: 10.2.0.0/16",
            "n|gt: 7",
            "path|cased: /admin/x",
            "path|re: '^/admin'",
            "path|contains|all: [adm, zzz]",
            "none: '*'",
            "path|cased|contains: ADMIN",
            "ip|cidr: '::/0'",
            "none|exists: true",
        ];
        let all = Expectations { covered: set(&["gone"]), ..Default::default() };
        let check = |test: &str| {
            let r = rule("t", &format!("  a: {{{test}}}\n  condition: a"));
            one(&Judge::new(vec![r], &names(), &all), e.clone())
        };
        for test in yes {
            let want = if test.contains("gone") { Answer::No } else { Answer::Yes };
            assert_eq!(check(test), want, "{test}");
        }
        for test in no {
            assert_eq!(check(test), Answer::No, "{test}");
        }
    }

    #[test]
    fn conditions() {
        let base = "  s1: {x: 1}\n  s2: {y: 1}\n  _skip: {z: 1}\n  f: {w: 1}\n";
        let known = Expectations { covered: set(&["x", "y", "z", "w"]), ..Default::default() };
        let says = |condition: &str, event: Value| {
            let r = rule("t", &format!("{base}  condition: {condition}"));
            one(&Judge::new(vec![r], &names(), &known), event) == Answer::Yes
        };
        assert!(says("1 of s*", json!({"y": 1})));
        assert!(!says("all of s*", json!({"y": 1})));
        assert!(says("all of s* and not f", json!({"x": 1, "y": 1})));
        assert!(!says("1 of them", json!({"z": 1})));
        // "and" binds tighter than "or", and "not" tighter than both.
        assert!(says("s1 or s2 and f", json!({"x": 1})));
        assert!(!says("(s1 or s2) and f", json!({"x": 1})));
        assert!(says("not s1 and s2", json!({"y": 1})));
    }

    // ---- properties: random rules, random events, random missing fields ----------------------

    const FIELDS: [&str; 5] = ["eventName", "eventSource", "a", "b", "c"];

    fn condition() -> impl Strategy<Value = String> {
        let leaf = (0..FIELDS.len() * 2).prop_map(|i| format!("p{i}"));
        leaf.prop_recursive(4, 24, 3, |inner| {
            prop_oneof![
                (inner.clone(), inner.clone()).prop_map(|(a, b)| format!("({a} and {b})")),
                (inner.clone(), inner.clone()).prop_map(|(a, b)| format!("({a} or {b})")),
                inner.prop_map(|a| format!("not {a}")),
            ]
        })
    }

    fn random_rule(name: &str, condition: &str) -> Rule {
        let parts: String =
            (0..FIELDS.len() * 2).map(|i| format!("  p{i}: {{{}: v{}}}\n", FIELDS[i / 2], i % 2)).collect();
        rule(name, &format!("{parts}  condition: {condition}"))
    }

    fn event_of(values: &[u8], lost: &[bool]) -> Value {
        let mut map = Map::new();
        for (i, field) in FIELDS.iter().enumerate() {
            if !lost[i] {
                map.insert(field.to_string(), json!(format!("v{}", values[i])));
            }
        }
        Value::Object(map)
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(4000))]

        /// The promise behind held events. A yes or a no never changes when a lost field comes back,
        /// so only the unknown answers have to be judged again.
        #[test]
        fn a_definite_answer_survives_a_repair(
            conditions in prop::collection::vec(condition(), 1..6),
            values in prop::collection::vec(0u8..3, 5),
            lost in prop::collection::vec(any::<bool>(), 5),
        ) {
            let rules: Vec<Rule> = conditions.iter().enumerate().map(|(i, c)| random_rule(&format!("r{i}"), c)).collect();
            let expect = Expectations { covered: set(&FIELDS), always: set(&FIELDS), ..Default::default() };
            let judge = Judge::new(rules, &names(), &expect);
            let answers = |event: &Value| {
                let mut out = vec![Answer::No; conditions.len()];
                for v in judge.judge(event) { out[v.rule] = v.answer; }
                out
            };
            let broken = answers(&event_of(&values, &lost));
            let whole = answers(&event_of(&values, &[false; 5]));
            for (before, after) in broken.iter().zip(&whole) {
                prop_assert_ne!(*after, Answer::Unknown);
                if *before != Answer::Unknown { prop_assert_eq!(before, after); }
            }
        }

        /// Skipping rules by event name or service never changes an answer.
        #[test]
        fn the_index_changes_nothing(
            conditions in prop::collection::vec(condition(), 1..6),
            values in prop::collection::vec(0u8..3, 5),
            lost in prop::collection::vec(any::<bool>(), 5),
        ) {
            let rules: Vec<Rule> = conditions.iter().enumerate().map(|(i, c)| random_rule(&format!("r{i}"), c)).collect();
            let expect = Expectations { covered: set(&FIELDS), always: set(&["eventName", "a"]), ..Default::default() };
            let judge = Judge::new(rules, &names(), &expect);
            let event = event_of(&values, &lost);
            let every: Vec<usize> = (0..conditions.len()).collect();
            prop_assert_eq!(judge.judge(&event), judge.judge_only(&event, &every));
        }
    }
}
