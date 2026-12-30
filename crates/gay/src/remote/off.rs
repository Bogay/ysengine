//! Without the `remote` cargo feature: the same names as src/remote/link.rs and
//! src/remote/listen.rs, which can never be made.

use anyhow::{bail, Result};
use serde_json::Value;
use std::sync::mpsc::{Receiver, Sender};

const OFF: &str = "this engine was built without remote debugging (the `remote` cargo feature)";

pub(crate) enum Remote {}

impl Remote {
    pub(crate) fn connect(_url: &str) -> Result<Remote> {
        bail!("--remote: {OFF}")
    }
    pub(crate) fn poll(&mut self) -> Vec<Value> {
        match *self {}
    }
    pub(crate) fn reply(&self, _reply: Value) {
        match *self {}
    }
    pub(crate) fn link(&self) -> Option<u64> {
        match *self {}
    }
    pub(crate) fn held(&self) -> bool {
        match *self {}
    }
    pub(crate) fn set_held(&mut self, _held: bool) {
        match *self {}
    }
    pub(crate) fn note(&mut self, _fx: &[Value], _tick: u64) {
        match *self {}
    }
    pub(crate) fn take_logs(&mut self) -> Vec<Value> {
        match *self {}
    }
    pub(crate) fn merge_files(&mut self, _files: &Value) -> Result<Value, String> {
        match *self {}
    }
}

pub(crate) enum Listener {}

impl Listener {
    pub(crate) fn start(_port: u16, _dir: Option<std::path::PathBuf>, _web: bool) -> Result<Listener> {
        bail!("game listen: {OFF}")
    }
    pub(crate) fn start_as(_address: &str, _port: u16, _dir: Option<std::path::PathBuf>) -> Result<Listener> {
        bail!("listening for a game: {OFF}")
    }
    pub(crate) fn start_here() -> Result<Listener> {
        bail!("listening for a game: {OFF}")
    }
    pub(crate) fn key(&self) -> (u16, &str) {
        match *self {}
    }
    pub(crate) fn take(&mut self) -> Option<(Sender<String>, Receiver<Option<String>>)> {
        match *self {}
    }
    pub(crate) fn status(&self) -> Value {
        match *self {}
    }
    pub(crate) fn changed_files(&mut self) -> Option<Value> {
        match *self {}
    }
}

pub(crate) enum Join {
    #[allow(dead_code, reason = "never made without the remote feature")]
    Linked(Sender<String>, Receiver<Option<String>>),
    #[allow(dead_code, reason = "never made without the remote feature")]
    Gone,
    Refused(String),
}

pub(crate) fn join(_port: u16, _token: &str) -> Join {
    Join::Refused(OFF.into())
}
