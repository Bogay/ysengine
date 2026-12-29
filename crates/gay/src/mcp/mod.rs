//! `gay mcp <game-dir>`: an agent's tools for a game, over MCP on stdin and stdout (docs/mcp.md).
//! The server and its tools are crates/gay-mcp; the game they play runs in a process of its own,
//! `gay mcp --game <game-dir>` ([`play`]). `gay mcp --edit <game-dir>` serves the scene editor, which
//! runs as `gay edit <game-dir> --cmd -`. With `--window` and `--listen` the game is one that links to
//! this process instead, in a window here or on another device ([`remote`]).

mod play;
mod remote;
mod window;

use anyhow::{Context, Result, bail};
use gay_mcp::child::Processes;
use std::path::PathBuf;
use std::time::Duration;

const USAGE: &str = "usage: gay mcp [<game-dir>] [--seed N] [--read-only] [--live] [--window | --listen [PORT] [--address HOST]]
       gay mcp --edit [<game-dir>] [--live] [--window | --editor DIR]
An MCP server on stdin and stdout, which an agent starts by itself. In its settings (.mcp.json):
  ";

pub(crate) fn run(args: impl Iterator<Item = String>) -> Result<()> {
    let mut args = args.peekable();
    let mut place = gay_mcp::Place::Here;
    let mut port = crate::remote::DEFAULT_PORT;
    let (mut dir, mut seed, mut read_only, mut live, mut game, mut edit, mut editor, mut address) = (None, None, false, false, false, false, None, None);
    let usage = || format!("{USAGE}{}", gay_mcp::server::example("path/to/the/game"));
    while let Some(a) = args.next() {
        match a.as_str() {
            "--seed" => seed = Some(args.next().and_then(|s| s.parse().ok()).with_context(|| format!("--seed wants a whole number\n{}", usage()))?),
            "--read-only" => read_only = true,
            "--live" => live = true,
            "--edit" => edit = true,
            "--window" | "--listen" => {
                anyhow::ensure!(place == gay_mcp::Place::Here, "--window and --listen are two places to play: name one\n{}", usage());
                place = if a == "--window" { gay_mcp::Place::Window } else { gay_mcp::Place::Away };
                if let Some(p) = args.next_if(|p| a == "--listen" && p.bytes().all(|b| b.is_ascii_digit())) {
                    port = p.parse().with_context(|| format!("--listen wants a port up to 65535, not {p}"))?;
                }
            }
            "--address" => address = Some(args.next().with_context(|| format!("--address wants this machine's address\n{}", usage()))?),
            "--editor" => editor = Some(args.next().with_context(|| format!("--editor wants a folder\n{}", usage()))?),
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
        return play::serve(dir, seed.unwrap_or(1), live);
    }
    anyhow::ensure!(dir.is_dir(), "there is no folder {}", dir.display());
    anyhow::ensure!(!edit || (seed.is_none() && !read_only && place != gay_mcp::Place::Away), "--seed, --read-only and --listen are for playing the game, not for --edit");
    anyhow::ensure!(!edit || place == gay_mcp::Place::Here || editor.is_none(), "--editor goes with the editor that --edit starts: a window has its own (`gay edit --editor`)");
    anyhow::ensure!(address.is_none() || place == gay_mcp::Place::Away, "--address goes with --listen");
    let folder = dir.display().to_string();
    let program = std::env::current_exe().context("finding this program")?;
    let player: Box<dyn gay_mcp::Player> = if edit && place == gay_mcp::Place::Window {
        Box::new(gay_mcp::editor::Editor::new(Box::new(window::Windows { dir }), live))
    } else if edit {
        // A Blender import can take minutes (tools/editcmd.rs waits for one as long).
        let mut args = vec!["edit".to_string(), folder, "--cmd".into(), "-".into()];
        args.extend(editor.into_iter().flat_map(|e| ["--editor".into(), e]));
        let host = Processes { program, args, live: false, dir, what: "editor", patience: Duration::from_secs(360) };
        Box::new(gay_mcp::editor::Editor::new(Box::new(host), live))
    } else {
        let args = vec!["mcp".to_string(), "--game".into(), folder];
        let here = Processes { program, args, live, dir, what: "game", patience: Duration::from_secs(120) };
        let host: Box<dyn gay_mcp::Host> = if place == gay_mcp::Place::Here { Box::new(here) } else { Box::new(remote::Linked::new(here, place, port, address.as_deref()).map_err(anyhow::Error::msg)?) };
        Box::new(gay_mcp::session::Session::new(host, seed.unwrap_or(1), read_only))
    };
    gay_mcp::server::serve(player).context("serving MCP")
}
