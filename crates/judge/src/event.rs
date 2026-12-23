use serde_json::Value;

/// What a lookup found.
///
/// `Null` and `Absent` are different on purpose. CloudTrail writes `"responseElements": null` when a
/// call returned nothing. That is a statement by the source, so a rule can say no. A key that is not
/// there at all may be a fault, so a rule may have to say unknown.
#[derive(Debug, Clone, PartialEq)]
pub enum Found<'a> {
    /// No such key.
    Absent,
    /// The key, or something above it, is null or an empty list.
    Null,
    /// One value, or every item of a list.
    Values(Vec<&'a Value>),
}

/// Looks up a dotted path such as `userIdentity.sessionContext.sessionIssuer.type`.
/// Lists on the way are searched item by item.
pub fn find<'a>(value: &'a Value, path: &str) -> Found<'a> {
    match value {
        Value::Null => Found::Null,
        Value::Array(items) if items.is_empty() => Found::Null,
        Value::Array(items) => merge(items.iter().map(|item| find(item, path))),
        _ if path.is_empty() => Found::Values(vec![value]),
        Value::Object(map) => {
            // A key may itself hold dots, so the whole remaining path is tried first.
            if let Some(next) = map.get(path) {
                return find(next, "");
            }
            for (dot, _) in path.match_indices('.') {
                if let Some(next) = map.get(&path[..dot]) {
                    let found = find(next, &path[dot + 1..]);
                    if found != Found::Absent {
                        return found;
                    }
                }
            }
            Found::Absent
        }
        _ => Found::Absent,
    }
}

fn merge<'a>(items: impl Iterator<Item = Found<'a>>) -> Found<'a> {
    let (mut values, mut null) = (Vec::new(), false);
    for item in items {
        match item {
            Found::Values(more) => values.extend(more),
            Found::Null => null = true,
            Found::Absent => {}
        }
    }
    match (values.is_empty(), null) {
        (false, _) => Found::Values(values),
        (true, true) => Found::Null,
        (true, false) => Found::Absent,
    }
}

/// The text a rule compares with. Objects are compared as compact JSON.
pub(crate) fn text(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn tells_null_from_absent() {
        let event = json!({"a": {"b": 1}, "none": null, "list": [{"x": 1}, {"x": 2}, {"y": 3}], "empty": [], "k.v": 7});
        assert_eq!(find(&event, "a.b"), Found::Values(vec![&json!(1)]));
        assert_eq!(find(&event, "a.c"), Found::Absent);
        assert_eq!(find(&event, "none"), Found::Null);
        assert_eq!(find(&event, "none.deeper"), Found::Null);
        assert_eq!(find(&event, "list.x"), Found::Values(vec![&json!(1), &json!(2)]));
        assert_eq!(find(&event, "empty"), Found::Null);
        assert_eq!(find(&event, "k.v"), Found::Values(vec![&json!(7)]));
        assert_eq!(find(&event, "gone"), Found::Absent);
    }
}
