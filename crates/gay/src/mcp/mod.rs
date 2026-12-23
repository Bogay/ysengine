//! `gay mcp <game-dir>`: an agent's tools for a game, over MCP on stdin and stdout (docs/mcp.md).
//! The server and its tools are crates/gay-mcp; the game they play runs in a process of its own,
//! `gay mcp --game <game-dir>` ([`play`]).

mod play;

use anyhow::{Context, Result, bail};
use std::path::PathBuf;

const USAGE: &str = "usage: gay mcp [<game-dir>] [--seed N] [--read-only] [--live]
An MCP server on stdin and stdout, which an agent starts by itself. In its settings (.mcp.json):
  ";

pub(crate) fn run(mut args: impl Iterator<Item = String>) -> Result<()> {
    let (mut dir, mut seed, mut read_only, mut live, mut game) = (None, 1, false, false, false);
    let usage = || format!("{USAGE}{}", gay_mcp::server::example("path/to/the/game"));
    while let Some(a) = args.next() {
        match a.as_str() {
            "--seed" => seed = args.next().and_then(|s| s.parse().ok()).with_context(|| format!("--seed wants a whole number\n{}", usage()))?,
            "--read-only" => read_only = true,
            "--live" => live = true,
            "--game" => game = true,
            "--help" | "-h" => {
                println!("{}", usage());
                return Ok(());
            }
            flag if flag.starts_with("--") => bail!("unknown option {flag}\n{}", usage()),
            _ if dir.is_none() => dir = Some(PathBuf::from(a)),
            other => bail!("unexpected argument {other}\n{}", usage()),
        }
    }
    let dir = dir.unwrap_or_else(|| PathBuf::from("."));
    if game {
        return play::serve(dir, seed, live);
    }
    anyhow::ensure!(dir.is_dir(), "there is no folder {}", dir.display());
    let args = vec!["mcp".to_string(), "--game".into(), dir.display().to_string()];
    let host = gay_mcp::child::Processes { program: std::env::current_exe().context("finding this program")?, args, live, dir };
    let session = gay_mcp::session::Session::new(Box::new(host), seed, read_only);
    gay_mcp::server::serve(session, read_only).context("serving MCP")
}
