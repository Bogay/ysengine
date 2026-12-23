//! `gay test <game> --web`: the game's browser build, opened in a real
//! browser, must play a recording to the state the desktop engine ends in
//! (docs/testing.md, "In a browser"). The test itself is YS (web-test.ys,
//! a `gay script` with the webdriver package over a remote link); this
//! finds what it runs on and starts it.

use crate::app::Args;
use anyhow::{Context, Result};

const WEB_TEST_YS: &str = include_str!("web-test.ys");

/// The updates an idle run plays when the game has no recording.
const IDLE_TICKS: u64 = 120;

/// Run the test and print its report. True when the browser agreed.
pub(crate) fn run(args: &Args) -> Result<bool> {
    let dir = &args.dir;
    anyhow::ensure!(dir.join("main.ys").is_file(), "test --web: {} has no main.ys", dir.display());
    // The recording: the one named, else the game's demo.jsonl, else an idle run.
    let demo = dir.join("demo.jsonl");
    let recording = match &args.input {
        Some(f) => f.display().to_string(),
        None if demo.is_file() && args.ticks.is_none() && args.seed.is_none() => demo.display().to_string(),
        None => "-".into(),
    };
    let name = dir.canonicalize().ok().and_then(|d| d.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_else(|| "game".into());
    let out = args.out.clone().unwrap_or_else(|| std::path::Path::new("out/web-test").join(name));
    let gay = std::env::current_exe().context("test --web: where this program is")?;
    let script_args = [
        dir.display().to_string(),
        gay.display().to_string(),
        recording,
        args.ticks.map_or(IDLE_TICKS, |t| t as u64).to_string(),
        args.seed.unwrap_or(1).to_string(),
        out.display().to_string(),
        args.renderer.clone().unwrap_or_else(|| "-".into()),
        args.settle.unwrap_or(0.0).to_string(),
    ];
    let env = std::env::vars().collect();
    let code = gay_devtools::script::run_builtin("web-test.ys", WEB_TEST_YS, &script_args, &env, &crate::remote::client::script_ask)?;
    Ok(code == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The script's own tests pass: the asks it makes and what it reports,
    /// with every answer scripted (web-test.test.yaml). No browser starts.
    #[test]
    fn the_script_reports_what_the_browser_did() {
        let file = concat!(env!("CARGO_MANIFEST_DIR"), "/src/tools/web-test.ys");
        assert_eq!(gay_devtools::script::test_file(file, WEB_TEST_YS, None), Ok(0));
    }

    #[test]
    fn test_takes_web_and_its_options() {
        let parse = |line: &str| crate::app::parse_args_from(line.split(' ').map(str::to_string)).unwrap();
        let a = parse("test games/pong --web --renderer webgpu --ticks 30 --seed 4 --settle 2.5");
        assert!(a.settle == Some(2.5));
        assert!(a.web && a.renderer.as_deref() == Some("webgpu") && a.ticks == Some(30) && a.seed == Some(4));
        let a = parse("test games/pong steer");
        assert!(!a.web && a.filter.as_deref() == Some("steer"));
    }
}
