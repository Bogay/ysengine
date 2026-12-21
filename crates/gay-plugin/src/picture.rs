//! Pictures a native plugin makes for the renderer (#908): a video's frames.
//!
//! A game plays a video with the engine's `video` effect
//! (crates/gay-core/src/videos.rs), which keeps the play state (the time, paused,
//! looping) on the game's tick clock. The engine hands the file to a plugin's
//! [`PictureBackend`] ([`crate::NativePlugin::pictures`]) when the video
//! starts, and before each frame it draws asks for the picture at the
//! video's time, which the renderer then draws under the video's id, as a
//! sprite, a texture or anything else drawn by name. The backend only turns
//! a time into a picture: it keeps no clock of its own, so a replay, a
//! `shot` and a `movie` show the same frames as the run they came from.

/// What an opened file is: its picture's size and its length in seconds,
/// and whether it has a sound track the engine's mixer can play (Opus in a
/// WebM file), which then plays with it when no sound file is beside it.
/// `Opened { width, height, length, ..Default::default() }` keeps a plugin
/// building when a field is added.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Opened {
    pub width: u32,
    pub height: u32,
    pub length: f64,
    pub sound: bool,
}

/// One picture, as RGBA rows (4 bytes a pixel, `width` pixels a row).
#[derive(Clone, PartialEq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Picture({}x{})", self.width, self.height)
    }
}

/// A plugin's maker of pictures, one for each game that uses it.
pub trait PictureBackend: Send {
    /// Open `bytes`, the file a game named, under `id`, in place of any
    /// open under that id. An error says what is wrong with the file.
    fn open(&mut self, id: &str, bytes: Vec<u8>) -> Result<Opened, String>;

    /// Forget `id` (the video stopped).
    fn close(&mut self, id: &str);

    /// The picture to show for `id` at `time` seconds, or None when it is
    /// the one given last (or there is none yet). `exact`: the one for
    /// that time, waiting for it to be made (`shot`, `movie`); else the
    /// newest one ready at or before it, so a slow machine drops frames
    /// instead of holding the game back.
    fn picture(&mut self, id: &str, time: f64, exact: bool) -> Option<Picture>;
}
