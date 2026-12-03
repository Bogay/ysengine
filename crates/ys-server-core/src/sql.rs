//! SQL text as statements, for the Workers target: D1 runs a migration as
//! a batch of statements, and its `prepare` runs every statement in a query,
//! where SQLite (gay-server) refuses a second one.

/// Split SQL text into statements: at `;` outside quotes and comments, and
/// not inside a CREATE TRIGGER's BEGIN ... END. Comments are dropped.
pub fn split_sql(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    // The statement so far, and the same without its quoted parts (for
    // finding a trigger's END: not one in a string or a name).
    let mut cur = String::new();
    let mut bare = String::new();
    let mut chars = text.chars().peekable();
    let flush = |cur: &mut String, bare: &mut String, out: &mut Vec<String>| {
        let s = cur.trim();
        if !s.is_empty() {
            out.push(s.to_string());
        }
        cur.clear();
        bare.clear();
    };
    while let Some(c) = chars.next() {
        match c {
            '\'' | '"' | '`' | '[' => {
                let close = if c == '[' { ']' } else { c };
                cur.push(c);
                bare.push(' ');
                while let Some(d) = chars.next() {
                    cur.push(d);
                    if d == close {
                        // '' inside a string is a quote, not the end.
                        if close != ']' && chars.peek() == Some(&close) {
                            cur.push(chars.next().unwrap_or(close));
                            continue;
                        }
                        break;
                    }
                }
            }
            '-' if chars.peek() == Some(&'-') => {
                for d in chars.by_ref() {
                    if d == '\n' {
                        cur.push('\n');
                        bare.push(' ');
                        break;
                    }
                }
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut last = ' ';
                for d in chars.by_ref() {
                    if last == '*' && d == '/' {
                        break;
                    }
                    last = d;
                }
                cur.push(' ');
                bare.push(' ');
            }
            ';' => {
                if in_trigger(&bare) {
                    cur.push(';');
                    bare.push(';');
                } else {
                    flush(&mut cur, &mut bare, &mut out);
                }
            }
            c => {
                cur.push(c);
                bare.push(c);
            }
        }
    }
    flush(&mut cur, &mut bare, &mut out);
    out
}

/// A CREATE TRIGGER whose body hasn't reached its END yet: its BEGIN and
/// each CASE inside it take an END. `stmt` has no quoted parts.
fn in_trigger(stmt: &str) -> bool {
    let words: Vec<String> = stmt
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|w| !w.is_empty())
        .map(str::to_ascii_uppercase)
        .collect();
    let trigger = match words.as_slice() {
        [a, b, ..] if a == "CREATE" && b == "TRIGGER" => true,
        [a, b, c, ..] if a == "CREATE" && (b == "TEMP" || b == "TEMPORARY") && c == "TRIGGER" => {
            true
        }
        _ => false,
    };
    if !trigger {
        return false;
    }
    let count = |w: &str| words.iter().filter(|x| *x == w).count();
    count("BEGIN") == 0 || count("END") < count("BEGIN") + count("CASE")
}

/// The `sql` and `sql-batch` asks' statements as one each, as SQLite takes
/// them: an error (and for a batch, the index of the statement) when a
/// query holds more than one. None when they are fine.
pub fn more_than_one(effect: &serde_json::Value) -> Option<serde_json::Value> {
    use serde_json::{Value, json};
    let query = |s: &Value| -> Option<String> {
        match s {
            Value::String(q) => Some(q.clone()),
            Value::Object(m) => m.get("query").and_then(Value::as_str).map(str::to_string),
            _ => None,
        }
    };
    let many = |s: &Value| query(s).is_some_and(|q| split_sql(&q).len() > 1);
    const WHY: &str = "Multiple statements provided"; // rusqlite's words, as gay-server answers
    if let Some(s) = effect.get("sql") {
        return many(s).then(|| json!({"ok": false, "error": WHY}));
    }
    let list = effect.get("sql-batch")?.as_array()?;
    let at = list.iter().position(many)?;
    Some(json!({"ok": false, "error": WHY, "at": at}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_sql() {
        let sql = "-- a table; with a comment\nCREATE TABLE a (x TEXT DEFAULT 'a;b', \"c;d\" INT);\n/* ; */ INSERT INTO a VALUES ('it''s; ok', 1);\n\
                   CREATE TRIGGER t AFTER INSERT ON a BEGIN UPDATE a SET x = 'y'; DELETE FROM a WHERE 0; END;\nSELECT 1";
        assert_eq!(
            split_sql(sql),
            vec![
                "CREATE TABLE a (x TEXT DEFAULT 'a;b', \"c;d\" INT)",
                "INSERT INTO a VALUES ('it''s; ok', 1)",
                "CREATE TRIGGER t AFTER INSERT ON a BEGIN UPDATE a SET x = 'y'; DELETE FROM a WHERE 0; END",
                "SELECT 1",
            ]
        );
        assert!(split_sql("-- nothing\n;;").is_empty());
        // An END in a CASE, a string or a name doesn't end the trigger.
        let t = "CREATE TRIGGER t AFTER INSERT ON a BEGIN UPDATE a SET x = CASE WHEN 1 THEN 'end' ELSE \"end\" END; DELETE FROM a; END";
        assert_eq!(
            split_sql(&format!("{t};SELECT 2;")),
            vec![t.to_string(), "SELECT 2".to_string()]
        );
    }

    #[test]
    fn one_statement_each() {
        use serde_json::json;
        assert!(more_than_one(&json!({"sql": {"query": "SELECT ';'; -- x"}})).is_none());
        assert_eq!(
            more_than_one(&json!({"sql": "SELECT 1; DROP TABLE t"})).unwrap()["ok"],
            json!(false)
        );
        let b = more_than_one(
            &json!({"sql-batch": [{"query": "SELECT 1"}, {"query": "SELECT 1; SELECT 2"}]}),
        )
        .unwrap();
        assert_eq!(b["at"], json!(1));
        assert!(more_than_one(&json!({"kv": {"get": "a;b"}})).is_none());
    }
}
