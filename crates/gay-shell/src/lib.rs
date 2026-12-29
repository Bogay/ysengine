//! The parts around the game core that decide something, shared by the window
//! (crates/gay/src/app/) and the browser's page (web/engine.js, through
//! web/engine/src/shell.rs), so a rule is written once:
//!
//! - [`clock`]: when the game updates;
//! - [`refresh`]: which updates wait for the screen's refresh;
//! - [`effects`]: what an effect asks for, and when rollback carries it out.
//!
//! Nothing here waits, draws or reads a clock. Each is told the time and what
//! happened, and says what to do; the loop that waits stays with the window
//! and the page. Times are [`Duration`]s on any clock that only goes forward.
//!
//! [`Duration`]: std::time::Duration

pub mod clock;
pub mod effects;
pub mod refresh;
