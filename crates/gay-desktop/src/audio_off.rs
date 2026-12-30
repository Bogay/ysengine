//! The desktop's audio in a build without the `audio` feature: it never opens,
//! so crates/gay-desktop/src/audio.rs only logs.

use crate::audio_rules::SoundMake;
use gay_formats::audio_buses::Level;
use anyhow::{bail, Result};
use std::path::{Path, PathBuf};

pub enum What<'a> {
    File(PathBuf),
    Made(&'a str),
}

pub enum Out {}
pub enum Handle {}

impl Out {
    pub fn open() -> Result<Out> {
        bail!("built without the `audio` feature")
    }
    pub fn offline() -> Result<Out> {
        bail!("built without the `audio` feature")
    }
    pub fn rate_channels(&self) -> (u32, u16) {
        match *self {}
    }
    pub fn pull(&mut self, _: usize, _: &mut Vec<f32>) {
        match *self {}
    }
    pub fn clear_cache(&mut self) {}
    pub fn record(&self, _: &str, _: f64) -> Option<crate::audio_record::Recording> {
        match *self {}
    }
    pub fn level(&self, _: &str) -> Level {
        match *self {}
    }
    pub fn define_buses(&mut self, _: &[crate::audio_rules::BusDef]) {
        match *self {}
    }
    pub fn steer_bus(&mut self, _: &str, _: crate::audio_rules::BusSteer, _: f32, _: Option<f64>) {
        match *self {}
    }
    pub fn now(&self) -> f64 {
        match *self {}
    }
    pub fn make(&mut self, _: &SoundMake) {
        match *self {}
    }
    pub fn has_made(&self, _: &str) -> bool {
        match *self {}
    }
    #[allow(clippy::too_many_arguments, reason = "the same arguments as audio.rs's")]
    pub fn play(&mut self, _: What, _: &str, _: f32, _: f32, _: f32, _: Option<f64>, _: f32) -> Result<()> {
        match *self {}
    }
    #[allow(clippy::too_many_arguments, reason = "the same arguments as audio.rs's")]
    pub fn start(&mut self, _: What, _: &str, _: bool, _: f32, _: f32, _: f32, _: f32, _: Option<f64>, _: f32) -> Result<Handle> {
        match *self {}
    }
    pub fn start_music(&mut self, _: &Path, _: &str, _: f32, _: f32) -> Result<Handle> {
        match *self {}
    }
    pub fn start_made_music(&mut self, _: &str, _: &str, _: f32, _: f32) -> Result<Handle> {
        match *self {}
    }
}

impl Handle {
    pub fn set(&self, _: f32, _: f32, _: f32, _: f32, _: Option<f64>) {
        match *self {}
    }
    pub fn stop(&self, _: f32, _: Option<f64>) {
        match *self {}
    }
    pub fn ended(&self) -> bool {
        match *self {}
    }
    pub fn position(&self) -> Option<(f64, bool)> {
        match *self {}
    }
}
