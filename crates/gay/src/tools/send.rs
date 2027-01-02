//! `gay send <game-dir> NAME=VALUE...`: tell a running game something from outside. It writes the
//! game's `user://inbox.json`, which the inbox plugin watches (docs/plugins/inbox.md), so a game that
//! isn't running reads it when it starts.

use anyhow::{Context, Result, bail, ensure};
use gay_formats::load::{Json, load};
use serde_json::{Map, Value, json};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const USAGE: &str = "usage: gay send <game-dir> NAME=VALUE...";
/// What was sent last is kept in order, this many: a game that stood still reads what it missed.
const KEPT: usize = 32;
/// Names and values are for a line of text each, not for files.
const LONGEST: usize = 4096;
const MOST_NAMES: usize = 256;

pub(crate) fn run(args: impl Iterator<Item = String>) -> Result<()> {
    let mut args = args;
    let dir = PathBuf::from(args.next().context(USAGE)?);
    let sent = args.map(|a| pair(&a)).collect::<Result<Vec<_>>>()?;
    ensure!(!sent.is_empty(), USAGE);
    ensure!(dir.join("main.ys").is_file(), "{}: no game here (no main.ys)", dir.display());
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    send(&dir.join("user"), &sent, now)
}

fn pair(a: &str) -> Result<(String, String)> {
    let Some((name, value)) = a.split_once('=').filter(|(n, _)| !n.trim().is_empty()) else { bail!("{a}: not NAME=VALUE\n{USAGE}") };
    ensure!(name.len() + value.len() <= LONGEST, "{name}: longer than {LONGEST} bytes");
    Ok((name.to_string(), value.to_string()))
}

/// Add what was sent to `user`/inbox.json. Two that send at once wait for each other, and the game never
/// reads half a file.
fn send(user: &Path, sent: &[(String, String)], now: u64) -> Result<()> {
    fs::create_dir_all(user).with_context(|| user.display().to_string())?;
    let (path, lock) = (user.join("inbox.json"), user.join(".inbox.lock"));
    let lock = File::create(&lock).with_context(|| lock.display().to_string())?;
    lock.lock().context("waiting for another gay send")?;
    // A file that can't be read is replaced: it holds nothing that isn't sent again.
    let was = fs::read(&path).ok().and_then(|b| load::<Json>(&b).ok()).map_or(Value::Null, |j| j.0);
    let new = add(&was, sent, now)?;
    let part = user.join(".inbox.part");
    fs::write(&part, format!("{new:#}\n")).and_then(|()| fs::rename(&part, &path)).with_context(|| path.display().to_string())
}

fn add(was: &Value, sent: &[(String, String)], now: u64) -> Result<Value> {
    // A new file counts on from the time, so that a game that saw the old one takes none of it for seen.
    let mut count = was["count"].as_u64().unwrap_or(now);
    let mut values = was["values"].as_object().cloned().unwrap_or_else(Map::new);
    let mut recent = was["recent"].as_array().cloned().unwrap_or_default();
    for (name, value) in sent {
        count += 1;
        values.insert(name.clone(), json!(value));
        recent.push(json!({"n": count, "name": name, "value": value, "at": now}));
    }
    ensure!(values.len() <= MOST_NAMES, "more than {MOST_NAMES} names; delete the game's user/inbox.json to start again");
    while recent.len() > KEPT {
        recent.remove(one_too_many(&recent));
    }
    Ok(json!({"count": count, "values": values, "recent": recent}))
}

/// The oldest of the name sent most, so that a value sent every second doesn't push out a build that failed.
fn one_too_many(recent: &[Value]) -> usize {
    let times = |e: &Value| recent.iter().filter(|o| o["name"] == e["name"]).count();
    let most = recent.iter().map(times).max().unwrap_or(0);
    recent.iter().position(|e| times(e) == most).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_value_of_each_name_and_the_last_few_in_order() {
        let p = |a: &str| pair(a).unwrap();
        let a = add(&Value::Null, &[p("build=ok"), p("scene=night"), p("build=failed: 3 = 4")], 5).unwrap();
        assert_eq!(a["values"], json!({"build": "failed: 3 = 4", "scene": "night"}));
        assert_eq!(a["recent"][2], json!({"n": 8, "name": "build", "value": "failed: 3 = 4", "at": 5}));
        let many: Vec<_> = (0..40).map(|i| (String::from("tick"), i.to_string())).collect();
        let b = add(&a, &many, 6).unwrap();
        assert_eq!((b["count"].as_u64(), b["recent"].as_array().map(Vec::len)), (Some(48), Some(KEPT)));
        let names: Vec<_> = b["recent"].as_array().unwrap().iter().take(4).map(|e| (e["name"].as_str().unwrap(), e["n"].as_u64().unwrap())).collect();
        assert_eq!(names, [("build", 6), ("scene", 7), ("build", 8), ("tick", 20)], "one name sent often pushes out only its own");
        assert_eq!(b["values"]["scene"], json!("night"));
    }

    #[test]
    fn needs_a_name_and_a_game() {
        assert!(pair("build").is_err() && pair("=x").is_err());
        assert_eq!(pair("song=").unwrap(), ("song".into(), String::new()));
        assert!(pair(&format!("a={}", "x".repeat(LONGEST))).is_err());
        let here = gay_test_tmp::dir().join(format!("send-{}", std::process::id()));
        let args = |a: &[&str]| a.iter().map(ToString::to_string).collect::<Vec<_>>().into_iter();
        let dir = here.display().to_string();
        assert!(run(args(&[&dir, "a=b"])).unwrap_err().to_string().contains("no game here"));
        fs::create_dir_all(&here).unwrap();
        fs::write(here.join("main.ys"), "!ys-0\n").unwrap();
        assert!(run(args(&[&dir])).is_err());
        let all: Vec<_> = (0..8).map(|i| { let d = dir.clone(); std::thread::spawn(move || run(vec![d, format!("n{i}=1")].into_iter()).unwrap()) }).collect();
        all.into_iter().for_each(|t| t.join().unwrap());
        let j = load::<Json>(&fs::read(here.join("user/inbox.json")).unwrap()).unwrap().0;
        assert_eq!((j["recent"].as_array().map(Vec::len), j["values"].as_object().map(Map::len)), (Some(8), Some(8)), "nothing sent at once is lost");
        fs::remove_dir_all(&here).unwrap();
    }
}
