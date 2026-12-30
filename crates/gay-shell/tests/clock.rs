//! The cases of tests/input/clock.json on the loop of the window
//! (crates/gay/src/app/tick.rs step), with a time of the test's own. The browser
//! runs the same cases on its page's loop (web/clock.test.mjs, which says
//! what a case may have). A window doesn't know the screen's refreshes, but
//! the rule for them runs here too.

use gay_shell::clock::{Clock, Woke};
use gay_shell::refresh::Refresh;
use serde_json::{Value, json};
use std::time::Duration;

fn at(ms: f64) -> Duration {
    Duration::from_secs_f64(ms / 1000.0)
}

struct Loop<'a> {
    case: &'a Value,
    now: f64,
    /// The screen's next refresh.
    refresh: f64,
    updates: Vec<Value>,
    clock: Clock,
    screen: Refresh,
}

/// When every case begins.
const START: f64 = 1000.0;

impl Loop<'_> {
    fn number(&self, key: &str) -> Option<f64> {
        self.case[key].as_f64()
    }

    /// What the update (or, before the first, init) returned.
    fn effects(&mut self) {
        if let Some(e) = self.case["effects"].get(self.updates.len().to_string()) {
            self.clock.schedule(e, at(self.now)).unwrap();
        }
    }

    fn update(&mut self, woke: Option<&str>) {
        let t = json!((self.now - START).round() as i64);
        self.updates.push(woke.map_or(t.clone(), |w| json!([t, w])));
        let slow = &self.case["slow"];
        let took = slow[self.updates.len().to_string()].as_f64().or(slow["all"].as_f64()).unwrap_or(0.0);
        self.now += took;
        self.clock.took(at(took));
        self.effects();
    }

    /// The screen refreshes until `end`.
    fn refreshes(&mut self, end: f64) {
        while self.refresh <= end {
            self.screen.came(at(self.refresh));
            self.refresh += self.case["refresh"].as_f64().unwrap();
        }
    }

    /// A timer of `ms` runs, as late as the case says.
    fn sleep(&mut self, ms: f64) {
        let mut end = self.now + ms.max(0.1) + self.number("late").unwrap_or(0.0);
        if let Some(hold) = self.number("hold") {
            end = (end / hold).ceil() * hold;
        }
        self.refreshes(end);
        self.now = end;
    }
}

fn run(case: &Value) -> Value {
    let mut l = Loop { case, now: START, refresh: f64::INFINITY, updates: Vec::new(), clock: Clock::default(), screen: Refresh::default() };
    if let Some(period) = l.number("refresh") {
        l.refresh = START + l.number("phase").unwrap_or(period);
    }
    let rate = l.number("tick-rate").unwrap();
    let ends = START + l.number("until").unwrap();
    l.effects();
    while l.now <= ends {
        l.clock.behind += l.clock.look(at(l.now));
        if rate == 0.0 {
            if let Some(woke) = l.clock.turn(false) {
                assert_ne!(woke, Woke::Event);
                l.update(woke.name());
            }
            l.sleep(l.clock.wait_turn(at(l.now)).as_secs_f64() * 1000.0);
            continue;
        }
        let dt = 1.0 / rate;
        while l.clock.tick(dt).is_some() {
            l.update(None);
        }
        l.sleep(l.clock.wait(dt, at(l.now)).as_secs_f64() * 1000.0);
        if let Some(next) = l.screen.near(l.clock.due(dt), dt) {
            let next = next.as_secs_f64() * 1000.0;
            l.refreshes(next + 1e-6);
            l.now = l.now.max(next);
        }
    }
    let last = case["last"].as_u64().map_or(0, |n| l.updates.len() - n as usize);
    Value::Array(l.updates.split_off(last))
}

#[test]
#[allow(clippy::disallowed_methods, reason = "this repo's own case file")]
fn the_loop_updates_when_the_cases_say() {
    let cases: Value = serde_json::from_str(include_str!("../../../tests/input/clock.json")).unwrap();
    let wrong: Vec<String> = cases
        .as_array()
        .unwrap()
        .iter()
        .map(|c| (c, run(c)))
        .filter(|(c, got)| *got != c["updates"])
        .map(|(c, got)| format!("{}\n  got  {got}\n  want {}", c["name"], c["updates"]))
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
