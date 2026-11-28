//! A small JSON Schema validator: the subset docs/tools/describe.schema.json uses (type, const,
//! enum, required, properties, additionalProperties, items, minItems, minLength, minimum, maximum,
//! pattern as a plain-character-class check, and local `$ref`s). Enough to check a tool's `describe`
//! against the schema file itself, without a schema crate.

use serde_json::Value;

/// The schema `describe --json` must satisfy (the file in docs/, built in).
pub const DESCRIBE_SCHEMA: &str = include_str!("../../docs/tools/describe.schema.json");

/// Every way `doc` breaks `DESCRIBE_SCHEMA`, as "path: problem" lines (empty: valid).
pub fn validate_describe(doc: &Value) -> Vec<String> {
    match serde_json::from_str::<Value>(DESCRIBE_SCHEMA) {
        Ok(schema) => validate(&schema, doc),
        Err(e) => vec![format!("the built-in schema isn't JSON: {e}")],
    }
}

/// Every way `doc` breaks `schema`.
pub fn validate(schema: &Value, doc: &Value) -> Vec<String> {
    let mut out = vec![];
    check(schema, schema, doc, "$", &mut out);
    out
}

fn type_name(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(n) if n.is_i64() || n.is_u64() || n.as_f64().is_some_and(|f| f.fract() == 0.0) => "integer",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn is_type(v: &Value, t: &str) -> bool {
    let n = type_name(v);
    n == t || (t == "number" && n == "integer")
}

fn resolve<'a>(root: &'a Value, r: &str) -> Option<&'a Value> {
    let path = r.strip_prefix("#/")?;
    path.split('/').try_fold(root, |v, k| v.get(k))
}

/// `^[a-z0-9][a-z0-9-]*$`-style patterns: anchored sequences of character classes with an
/// optional `*`/`+`. Anything fancier is accepted unchecked.
fn pattern_ok(pat: &str, s: &str) -> bool {
    let Some(body) = pat.strip_prefix('^').and_then(|p| p.strip_suffix('$')) else { return true };
    let mut parts: Vec<(Vec<(char, char)>, char)> = vec![];
    let mut it = body.chars().peekable();
    while let Some(c) = it.next() {
        if c != '[' {
            return true;
        }
        let mut set = vec![];
        let mut prev: Option<char> = None;
        loop {
            match it.next() {
                None => return true,
                Some(']') => break,
                Some('-') if prev.is_some() && it.peek().is_some_and(|n| *n != ']') => {
                    let a = prev.take().unwrap_or('-');
                    let b = it.next().unwrap_or('-');
                    set.pop();
                    set.push((a, b));
                }
                Some(ch) => {
                    set.push((ch, ch));
                    prev = Some(ch);
                }
            }
        }
        let q = match it.peek() {
            Some('*') | Some('+') => it.next().unwrap_or('1'),
            _ => '1',
        };
        parts.push((set, q));
    }
    let in_set = |set: &[(char, char)], ch: char| set.iter().any(|(a, b)| *a <= ch && ch <= *b);
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    for (set, q) in &parts {
        match q {
            '1' => {
                if i >= chars.len() || !in_set(set, chars[i]) {
                    return false;
                }
                i += 1;
            }
            _ => {
                let start = i;
                while i < chars.len() && in_set(set, chars[i]) {
                    i += 1;
                }
                if *q == '+' && i == start {
                    return false;
                }
            }
        }
    }
    i == chars.len()
}

fn check(root: &Value, s: &Value, v: &Value, at: &str, out: &mut Vec<String>) {
    if let Some(r) = s.get("$ref").and_then(Value::as_str) {
        match resolve(root, r) {
            Some(t) => check(root, t, v, at, out),
            None => out.push(format!("{at}: schema has an unknown $ref {r}")),
        }
        return;
    }
    if let Some(t) = s.get("type") {
        let ok = match t {
            Value::String(t) => is_type(v, t),
            Value::Array(ts) => ts.iter().filter_map(Value::as_str).any(|t| is_type(v, t)),
            _ => true,
        };
        if !ok {
            out.push(format!("{at}: should be {}, is {}", t.as_str().map(str::to_string).unwrap_or_else(|| t.to_string()), type_name(v)));
            return;
        }
    }
    if let Some(c) = s.get("const")
        && c != v
    {
        out.push(format!("{at}: should be {c}"));
    }
    if let Some(e) = s.get("enum").and_then(Value::as_array)
        && !e.contains(v)
    {
        out.push(format!("{at}: {v} isn't one of {}", Value::Array(e.clone())));
    }
    if let (Some(m), Some(x)) = (s.get("minimum").and_then(Value::as_f64), v.as_f64())
        && x < m
    {
        out.push(format!("{at}: {x} is below {m}"));
    }
    if let (Some(m), Some(x)) = (s.get("maximum").and_then(Value::as_f64), v.as_f64())
        && x > m
    {
        out.push(format!("{at}: {x} is above {m}"));
    }
    if let Some(st) = v.as_str() {
        if let Some(n) = s.get("minLength").and_then(Value::as_u64)
            && (st.chars().count() as u64) < n
        {
            out.push(format!("{at}: shorter than {n}"));
        }
        if let Some(p) = s.get("pattern").and_then(Value::as_str)
            && !pattern_ok(p, st)
        {
            out.push(format!("{at}: {st:?} doesn't match {p}"));
        }
    }
    if let Some(a) = v.as_array() {
        if let Some(n) = s.get("minItems").and_then(Value::as_u64)
            && (a.len() as u64) < n
        {
            out.push(format!("{at}: needs at least {n} items"));
        }
        if let Some(items) = s.get("items") {
            for (i, x) in a.iter().enumerate() {
                check(root, items, x, &format!("{at}[{i}]"), out);
            }
        }
    }
    if let Some(o) = v.as_object() {
        for k in s.get("required").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
            if !o.contains_key(k) {
                out.push(format!("{at}: missing \"{k}\""));
            }
        }
        let props = s.get("properties").and_then(Value::as_object);
        for (k, x) in o {
            let sub = format!("{at}.{k}");
            if let Some(ps) = props.and_then(|p| p.get(k)) {
                check(root, ps, x, &sub, out);
            } else {
                match s.get("additionalProperties") {
                    Some(Value::Bool(false)) => out.push(format!("{sub}: not allowed")),
                    Some(ap @ Value::Object(_)) => check(root, ap, x, &sub, out),
                    _ => {}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn patterns() {
        let p = "^[a-z0-9][a-z0-9-]*$";
        assert!(pattern_ok(p, "clean-backdrop"));
        assert!(pattern_ok(p, "a"));
        assert!(!pattern_ok(p, "-x"));
        assert!(!pattern_ok(p, "Clean"));
        assert!(!pattern_ok(p, ""));
        assert!(pattern_ok("^[a-z0-9]+$", "jpg"));
        assert!(!pattern_ok("^[a-z0-9]+$", ".jpg"));
    }

    #[test]
    fn the_contract_example_is_valid_and_breakage_is_named() {
        let mut d = json!({
            "contract": 1, "id": "clean-backdrop", "name": "Clean backdrop", "version": "1.4.0",
            "inputs": { "kinds": ["photo"], "formats": ["jpg"], "min": 1, "max": null },
            "outputs": { "kind": "photo", "suffix": "_clean", "format": "same" },
            "params": { "type": "object", "properties": {
                "lift": { "type": "integer", "title": "Shadow lift", "minimum": 0, "maximum": 100, "default": 70, "unit": "%" },
                "floor": { "type": "boolean", "title": "Keep real floors", "default": true } },
                "x-order": ["lift", "floor"] },
            "presets": [ { "name": "Seamless paper", "params": { "lift": 80 } } ],
            "preview": { "supported": true, "max_edge": 1600 },
            "hardware": { "uses": ["cuda", "cpu"], "available": ["cpu"], "note": "" },
            "models": [ { "name": "birefnet-portrait", "bytes": 973000000, "present": false } ],
            "something_new": { "later": true }
        });
        assert_eq!(validate_describe(&d), Vec::<String>::new());
        d["contract"] = json!(2);
        d["id"] = json!("Clean Backdrop");
        d["inputs"]["kinds"] = json!(["image"]);
        d["params"]["properties"]["lift"].as_object_mut().map(|o| o.remove("title"));
        d.as_object_mut().map(|o| o.remove("version"));
        let errs = validate_describe(&d);
        for want in ["$.contract", "$.id", "$.inputs.kinds[0]", "$.params.properties.lift: missing \"title\"", "missing \"version\""] {
            assert!(errs.iter().any(|e| e.contains(want)), "{want} not in {errs:?}");
        }
    }
}
