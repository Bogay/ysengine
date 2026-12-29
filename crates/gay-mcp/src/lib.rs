//! `gay mcp <game-dir>`: an agent plays a game and looks into it through the Model Context
//! Protocol (docs/mcp.md).
//!
//! The server is this process, not the game: the game runs in a child process ([`child`]), so an
//! endless loop or a crash in it leaves the agent connected, and a released game has no server in
//! it. [`session`] is what the tools do, on JSON; it knows no MCP. [`tools`] says what they take
//! and give, [`game_tools`] reads the ones the game adds, [`skills`] the instructions it comes
//! with, and [`server`] is the protocol around them. `gay mcp --edit` serves the scene editor's commands in the
//! same way ([`editor`]).
//!
//! The game only moves when a tool moves it, so an agent that thinks for ten seconds finds the
//! game where it left it, and the inputs of a session are a recording that plays back.

pub mod child;
pub mod editor;
pub mod game_tools;
pub mod server;
pub mod session;
pub mod skills;
pub mod tools;

use serde_json::{Map, Value};

/// What a tool gives back.
#[derive(Debug)]
pub struct Answer {
    pub data: Value,
    /// A PNG, in base64.
    pub picture: Option<String>,
}

/// The other side of a running call.
pub trait Caller {
    /// Did the agent give up on it?
    fn cancelled(&self) -> bool;
    /// It got this far, `done` of `all` updates or commands.
    fn at(&self, done: usize, all: usize);
}

/// For an update that has to run also when the agent gave up.
pub(crate) struct Nobody;

impl Caller for Nobody {
    fn cancelled(&self) -> bool {
        false
    }
    fn at(&self, _: usize, _: usize) {}
}

/// What the server's tools act on: a session of a game, or the editor.
pub trait Player: Send {
    fn tools(&self) -> Vec<&tools::Tool>;
    /// Call a tool. An error is about the call itself.
    fn call(&mut self, name: &str, args: &Map<String, Value>, caller: &dyn Caller) -> Result<Answer, String>;
    /// Did the tools change since this was last asked? Then what to tell the agent.
    fn tools_changed(&mut self) -> Option<Vec<String>>;
    /// What the agent reads before anything else.
    fn instructions(&self) -> String;
    /// The game's folder, when its skills are served here.
    fn skills_in(&self) -> Option<&std::path::Path>;
}

/// A running game that answers requests (crates/gay/src/mcp/play.rs lists them).
pub trait Link: Send {
    /// One request and its reply. An error means that the game is gone.
    fn ask(&mut self, req: &Value) -> Result<Value, String>;
    /// The requests from now on are of another tool call.
    fn begin(&mut self) {}
    /// After an error: did the game crash? False when a person closed its window.
    fn crashed(&self) -> bool {
        true
    }
}

/// Where a session's game runs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    /// In a process of its own without a window.
    Here,
    /// In a window on this machine.
    Window,
    /// On another device, which links to this one.
    Away,
}

/// Where games come from: a new one for each start of a session and each replay of a recording.
pub trait Host: Send {
    /// Start the game with this seed. `again`: to play a recording, which has every answer, so
    /// nothing the game asks for goes out.
    fn open(&mut self, seed: u64, again: bool) -> Result<Box<dyn Link>, String>;
    /// The game's folder, which recordings are written in.
    fn dir(&self) -> &std::path::Path;
    /// Where the game runs, which says what tools there are.
    fn place(&self) -> Place {
        Place::Here
    }
    /// For [`Place::Away`]: how a game reaches it and whether one has; with `qr` also as a QR code.
    fn address(&self, _qr: bool) -> Value {
        Value::Null
    }
}
