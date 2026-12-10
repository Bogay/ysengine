//! A script's test file (`levels.test.yaml` beside `levels.ys`, docs/scripts.md),
//! read and checked. Only serde_json here: crates/fuzz-cases reads this file
//! too (the script-test input kind).

use serde_json::Value as Json;
use std::collections::BTreeMap;

/// One test of a script's test file (`levels.test.yaml` beside
/// `levels.ys`): the command line, the answers its asks get in order, and
/// how it must end.
#[derive(Debug, Clone, PartialEq)]
pub struct ScriptTest {
    pub name: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub cwd: String,
    pub answers: Vec<TestAnswer>,
    /// The exit status (0 when left out).
    pub exit: i32,
    /// What stdout and stderr must be, when given.
    pub out: Option<String>,
    pub err: Option<String>,
}

/// An ask's answer in a test, and what the ask must have.
#[derive(Debug, Clone, PartialEq)]
pub struct TestAnswer {
    /// The keys the ask must have ([`crate::config::partial`]).
    pub ask: Option<Json>,
    /// Ok: the answer. Err: the ask fails and stops the script (a missing
    /// file, a program that exits 1), with this message.
    pub answer: Result<Json, String>,
}

const TEST_KEYS: &[&str] = &["name", "args", "env", "cwd", "answers", "exit", "out", "err"];

/// Read a script's test file (a list of tests).
pub fn check_tests(file: &str, v: &Json) -> Result<Vec<ScriptTest>, String> {
    let Json::Array(items) = v else { return Err(format!("{file}: wants a list of tests")) };
    items.iter().enumerate().map(|(i, t)| check_test(file, i, t)).collect()
}

fn text(v: &Json) -> Option<String> {
    match v {
        Json::String(s) => Some(s.clone()),
        Json::Number(n) => Some(n.to_string()),
        Json::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn check_test(file: &str, i: usize, t: &Json) -> Result<ScriptTest, String> {
    let at = format!("{file} test {}", i + 1);
    let Json::Object(m) = t else { return Err(format!("{at}: wants a map")) };
    if let Some(k) = m.keys().find(|k| !TEST_KEYS.contains(&k.as_str())) {
        return Err(format!("{at}: unknown key {k:?} (known: {})", TEST_KEYS.join(", ")));
    }
    let name = match m.get("name") {
        None => format!("test {}", i + 1),
        Some(Json::String(s)) => s.clone(),
        Some(other) => return Err(format!("{at}: name wants text, not {other}")),
    };
    let at = format!("{file}: {name}");
    let args = match m.get("args") {
        None | Some(Json::Null) => Vec::new(),
        Some(Json::Array(a)) => a.iter().map(|x| text(x).ok_or(format!("{at}: args wants text, not {x}"))).collect::<Result<_, _>>()?,
        Some(other) => return Err(format!("{at}: args wants a list, not {other}")),
    };
    let env = match m.get("env") {
        None | Some(Json::Null) => BTreeMap::new(),
        Some(Json::Object(e)) => e
            .iter()
            .map(|(k, v)| text(v).map(|v| (k.clone(), v)).ok_or(format!("{at}: env {k} wants text, not {v}")))
            .collect::<Result<_, _>>()?,
        Some(other) => return Err(format!("{at}: env wants a map, not {other}")),
    };
    let cwd = match m.get("cwd") {
        None => ".".to_string(),
        Some(Json::String(s)) => s.clone(),
        Some(other) => return Err(format!("{at}: cwd wants text, not {other}")),
    };
    let mut answers = Vec::new();
    match m.get("answers") {
        None | Some(Json::Null) => {}
        Some(Json::Array(a)) => {
            for (j, x) in a.iter().enumerate() {
                let o = x.as_object().filter(|o| o.keys().all(|k| matches!(k.as_str(), "ask" | "answer" | "fail")));
                let answer = match o.map(|o| (o.get("answer"), o.get("fail"))) {
                    Some((Some(a), None)) => Ok(a.clone()),
                    Some((None, Some(Json::String(why)))) => Err(why.clone()),
                    _ => return Err(format!("{at}: answer {} wants {{answer: ..}} or {{fail: why}}, with ask: {{..}} to check the ask", j + 1)),
                };
                answers.push(TestAnswer { ask: o.and_then(|o| o.get("ask")).cloned(), answer });
            }
        }
        Some(other) => return Err(format!("{at}: answers wants a list, not {other}")),
    }
    let exit = match m.get("exit") {
        None => 0,
        Some(v) => v.as_i64().and_then(|n| i32::try_from(n).ok()).ok_or(format!("{at}: exit wants a whole number, not {v}"))?,
    };
    let out_err = |k: &str| match m.get(k) {
        None => Ok(None),
        Some(Json::String(s)) => Ok(Some(s.clone())),
        Some(other) => Err(format!("{at}: {k} wants text, not {other}")),
    };
    Ok(ScriptTest { name, args, env, cwd, answers, exit, out: out_err("out")?, err: out_err("err")? })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_files_are_checked() {
        let t: Json = serde_json::json!([
            {"name": "one", "args": ["a", 2], "answers": [{"ask": {"file": {"op": "read"}}, "answer": "x"}, {"fail": "gone"}], "exit": 1, "out": "hi\n"},
            {"args": []}
        ]);
        let tests = check_tests("t.test.yaml", &t).unwrap();
        assert_eq!(tests[0].args, ["a", "2"]);
        assert_eq!(tests[0].answers[1].answer, Err("gone".to_string()));
        assert_eq!((tests[1].name.as_str(), tests[1].cwd.as_str(), tests[1].exit), ("test 2", ".", 0));
        for bad in [serde_json::json!({}), serde_json::json!([{"argz": []}]), serde_json::json!([{"answers": [{"ask": {}}]}])] {
            assert!(check_tests("t", &bad).is_err(), "{bad}");
        }
    }
}
