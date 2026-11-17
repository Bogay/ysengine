//! ysc spike: run the Clojure that YS compiles GAY Engine games to, with a
//! Rust compiler and runtime that build for desktop and for the browser.
//!
//! Spike scope: the YAML -> Clojure step still comes from upstream YS (the
//! `.clj` files are made by libys); everything after it is here.

pub mod core;
pub mod eval;
pub mod macros;
pub mod reader;
pub mod value;
#[cfg(feature = "web")]
pub mod web;

use eval::{call, find_var, flow_msg, Compiler};
use value::{canon, Value};

thread_local! {
    static LOG: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub fn log(s: &str) {
    LOG.with(|l| l.borrow_mut().push(s.to_string()));
}

pub struct Runtime {
    compiler: Compiler,
    pub forms: usize,
}

impl Default for Runtime {
    fn default() -> Self {
        Self::new()
    }
}

impl Runtime {
    pub fn new() -> Self {
        core::install();
        Runtime { compiler: Compiler::new(), forms: 0 }
    }

    /// Read, compile and run every top-level form of a Clojure program.
    pub fn load(&mut self, clj: &str) -> Result<(), String> {
        let forms = reader::read_all(clj)?;
        for f in &forms {
            self.forms += 1;
            match self.compiler.eval_top(f) {
                Err(e) => return Err(format!("compile error: {e}\n  in {}", short(f))),
                Ok(Err(e)) => return Err(format!("error: {}\n  in {}", flow_msg(&e), short(f))),
                Ok(Ok(_)) => {}
            }
        }
        Ok(())
    }

    pub fn call(&mut self, name: &str, args: &[Value]) -> Result<Value, String> {
        let v = find_var(name).ok_or_else(|| format!("no function {name}"))?;
        let f = v.value.borrow().clone();
        call(&f, args).map_err(|e| flow_msg(&e))
    }

    /// The driver's engine-start / engine-tick, with JSON in and out.
    pub fn start(&mut self, env: &serde_json::Value) -> Result<serde_json::Value, String> {
        let out = self.call("engine-start", &[value::from_json(env)])?;
        Ok(value::to_json(&out))
    }
    pub fn tick(&mut self, input: &serde_json::Value) -> Result<serde_json::Value, String> {
        let out = self.call("engine-tick", &[value::from_json(input)])?;
        Ok(value::to_json(&out))
    }
    /// engine-tick, returning the canonical text of {fx view} too.
    pub fn tick_canon(&mut self, input: &serde_json::Value) -> Result<(serde_json::Value, String), String> {
        let out = self.call("engine-tick", &[value::from_json(input)])?;
        let mut c = String::new();
        canon(&out, &mut c);
        Ok((value::to_json(&out), c))
    }
    /// The state as canonical text (see value::canon).
    pub fn state_canon(&mut self) -> Result<String, String> {
        let s = self.call("engine-get-state", &[])?;
        let mut out = String::new();
        canon(&s, &mut out);
        Ok(out)
    }
}

pub fn take_log() -> Vec<String> {
    LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

fn short(f: &Value) -> String {
    let s = value::pr_str(f);
    if s.len() > 160 {
        format!("{}...", &s[..s.char_indices().take_while(|(i, _)| *i < 160).last().map(|(i, _)| i).unwrap_or(0)])
    } else {
        s
    }
}

pub fn sha(s: &str) -> String {
    use sha2::{Digest, Sha256};
    let h = Sha256::digest(s.as_bytes());
    h.iter().take(8).map(|b| format!("{b:02x}")).collect()
}
