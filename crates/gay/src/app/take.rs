//! The take: with `take: true` in config(), a run keeps every input since
//! the game started, and the `take` effect saves them as a recording
//! (`{"take" "save" "out" "user://bug.jsonl.gz"}`; docs/takes.md). The answer
//! is part of the next input (`input.take`), so a replay of the recording
//! gets it too, without saving again.

use super::*;
use gay_formats::load_archive::{gunzip_own, gzip, MAX_RECORDING};

/// The most updates a take holds: an hour at 60 a second.
const MAX_UPDATES: usize = 60 * 60 * 60;
/// The most memory it takes, packed (inputs that hold files and http
/// answers can be large).
const MAX_BYTES: usize = 256 << 20;
/// The most it may unpack to: what reads it stops there.
const MAX_PLAIN: usize = MAX_RECORDING as usize;
/// Input lines are packed when this many bytes of them wait.
const PACK_AT: usize = 64 << 10;

/// The inputs of a run, as a recording's lines: packed in parts, each a gzip
/// member, so saving joins them and stepping back drops the last ones.
struct Take {
    /// The recording's header line, packed.
    head: Vec<u8>,
    /// Packed lines, and how many of them.
    parts: Vec<(Vec<u8>, usize)>,
    /// The bytes of the header and every line, unpacked.
    plain_bytes: usize,
    packed_bytes: usize,
    packed_lines: usize,
    /// The lines since, and where each ends.
    plain: Vec<u8>,
    ends: Vec<usize>,
}

impl Take {
    fn new(head: &Value) -> Take {
        let head = format!("{head}\n");
        Take { head: gzip(head.as_bytes()), parts: Vec::new(), plain_bytes: head.len(), packed_bytes: 0, packed_lines: 0, plain: Vec::new(), ends: Vec::new() }
    }

    fn len(&self) -> usize {
        self.packed_lines + self.ends.len()
    }

    fn push(&mut self, input: &Value) {
        let before = self.plain.len();
        let _ = writeln!(self.plain, "{input}");
        self.plain_bytes += self.plain.len() - before;
        self.ends.push(self.plain.len());
        if self.plain.len() >= PACK_AT {
            let gz = gzip(&self.plain);
            self.packed_bytes += gz.len();
            self.packed_lines += self.ends.len();
            self.parts.push((gz, self.ends.len()));
            self.plain.clear();
            self.ends.clear();
        }
    }

    /// Keep only the first `n` inputs.
    fn truncate(&mut self, n: usize) {
        while self.packed_lines > n {
            let Some((gz, lines)) = self.parts.pop() else { break };
            self.packed_bytes -= gz.len();
            self.packed_lines -= lines;
            self.plain_bytes -= self.plain.len();
            self.plain = gunzip_own(&gz);
            self.ends = self.plain.iter().enumerate().filter(|(_, b)| **b == b'\n').map(|(i, _)| i + 1).collect();
        }
        self.ends.truncate(n - self.packed_lines);
        let end = self.ends.last().copied().unwrap_or(0);
        self.plain_bytes -= self.plain.len() - end;
        self.plain.truncate(end);
    }

    /// The whole recording, a `.jsonl.gz`.
    fn file(&self) -> Vec<u8> {
        let mut out = self.head.clone();
        out.extend(self.parts.iter().flat_map(|(gz, _)| gz));
        if !self.plain.is_empty() {
            out.extend(gzip(&self.plain));
        }
        out
    }
}

/// A run's take, or why there is none, and the answers the next input gets.
pub(crate) struct TakeKeeper {
    take: Result<Take, String>,
    answers: serde_json::Map<String, Value>,
}

impl TakeKeeper {
    /// For a game that just started from the save slots `saves`. `why_not`:
    /// this kind of run can't be replayed from its inputs alone.
    pub fn new(game: &Game, saves: &Value, why_not: Option<&str>) -> TakeKeeper {
        let take = match why_not {
            _ if !game.config.take => Err("wants take: true in config(), when the game starts".to_string()),
            Some(w) => Err(w.to_string()),
            None => Ok(Take::new(&recording_head(game, saves))),
        };
        TakeKeeper { take, answers: Default::default() }
    }

    /// Nothing to keep or to answer: the game may tick without a JSON input.
    pub fn idle(&self) -> bool {
        self.take.is_err() && self.answers.is_empty()
    }

    /// Is an answer waiting for the next update?
    pub fn answered(&self) -> bool {
        !self.answers.is_empty()
    }

    /// The input of the update about to run: it gets the answers, and joins the take.
    pub fn input(&mut self, input: &mut Value) {
        if !self.answers.is_empty() && input.is_object() {
            input["take"] = Value::Object(std::mem::take(&mut self.answers));
        }
        let Ok(t) = &mut self.take else { return };
        t.push(input);
        if t.len() > MAX_UPDATES {
            self.end(&format!("the game ran for more than {MAX_UPDATES} updates, too long to keep"));
        } else if t.packed_bytes > MAX_BYTES {
            self.end(&format!("its inputs take more than {} MB", MAX_BYTES >> 20));
        } else if t.plain_bytes > MAX_PLAIN {
            self.end(&format!("its inputs take more than {} MB unpacked", MAX_PLAIN >> 20));
        }
    }

    /// The take can't be replayed any more: forget it, and say why when asked.
    pub fn end(&mut self, why: &str) {
        if self.take.is_ok() {
            self.take = Err(why.to_string());
        }
    }

    /// F2 stepped back to `tick` and goes on from there.
    pub fn rewind(&mut self, tick: u64) {
        if let Ok(t) = &mut self.take {
            t.truncate(tick as usize);
        }
    }

    /// A `take` effect, answered in the next update's `input.take` under its `"id"`.
    pub fn effect(&mut self, e: &Value, files: &gay_core::files::Files) {
        let id = e.get("id").and_then(Value::as_str).unwrap_or("take").to_string();
        let answer = self.save(e, files).unwrap_or_else(|m| json!({"status": "error", "error": format!("take: {m}")}));
        self.answers.insert(id, answer);
    }

    fn save(&self, e: &Value, files: &gay_core::files::Files) -> Result<Value, String> {
        if e.get("take").and_then(Value::as_str) != Some("save") {
            return Err(format!("wants \"save\", not {}", e["take"]));
        }
        let out = e.get("out").and_then(Value::as_str).filter(|o| o.ends_with(".jsonl.gz")).ok_or("save wants an \"out\" that ends in .jsonl.gz")?;
        let t = self.take.as_ref().map_err(Clone::clone)?;
        let bytes = t.file();
        files.write_user(out, &bytes)?;
        Ok(json!({"status": "done", "out": out, "updates": t.len(), "size": bytes.len()}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(t: &Take) -> Vec<u64> {
        let p = std::env::temp_dir().join(format!("gay-take-{}-{:?}.jsonl.gz", std::process::id(), std::thread::current().id()));
        std::fs::write(&p, t.file()).unwrap();
        let r = read_recording(&p).unwrap();
        assert_eq!(gunzip_own(&t.file()).len(), t.plain_bytes);
        std::fs::remove_file(&p).unwrap();
        assert_eq!(r.seed, 7);
        r.inputs.iter().map(|i| i["tick"].as_u64().unwrap()).collect()
    }

    #[test]
    fn a_take_packs_steps_back_and_reads_as_a_recording() {
        let mut t = Take::new(&json!({"format": 1, "seed": 7}));
        assert!(read(&t).is_empty());
        let input = |i: u64| json!({"tick": i, "text": "a\nb", "pad": "x".repeat(400)});
        (0..1000).for_each(|i| t.push(&input(i)));
        assert!(t.parts.len() > 3 && !t.plain.is_empty() && t.packed_bytes < 100_000);
        assert_eq!(read(&t), (0..1000).collect::<Vec<_>>());
        for n in [990, 400, 399, t.parts[0].1, 3] {
            t.truncate(n);
            assert_eq!((t.len(), read(&t)), (n, (0..n as u64).collect::<Vec<_>>()));
        }
        t.truncate(50); // more than there are: nothing changes
        t.push(&input(3));
        assert_eq!(read(&t), [0, 1, 2, 3]);
        t.truncate(0);
        assert!(read(&t).is_empty());
    }
}
