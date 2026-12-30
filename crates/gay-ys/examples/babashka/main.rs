//! Random programs, run by the VM and by Babashka, and their answers compared.
//!
//!     cargo run --release -p gay-ys --example babashka -- BB [--seconds 60] [--seed 1]
//!     cargo run --release -p gay-ys --example babashka -- BB --program '(defn f [a] (inc a)) || (f 1)'
//!
//! `BB` is Babashka's program; scripts/babashka-compare.sh fetches it. A program is a line: a function,
//! then calls of it, with ` || ` between them. An answer holds the call's value, or that it was an error, and what `tap` noted on
//! the way, which shows the order things ran in. Texts of errors aren't compared. Where we differ from
//! Clojure on purpose, write.rs doesn't go or other.clj puts it right: README.md here lists them.

mod write;

use gay_ys::mem::Counting;
use gay_ys::value::Value;
use gay_ys::{ErrorKind, Runtime};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

/// Text that is the same only for the same value: floats by their bits, maps and sets sorted.
fn show(v: &Value) -> String {
    let all = |xs: &mut dyn Iterator<Item = String>| xs.collect::<Vec<_>>().join(" ");
    let sorted = |xs: &mut dyn Iterator<Item = String>| {
        let mut xs: Vec<_> = xs.collect();
        xs.sort();
        xs.join(" ")
    };
    match v {
        Value::Nil => "nil".into(),
        Value::Bool(b) => b.to_string(),
        Value::Int(i) => i.to_string(),
        Value::Float(f) if f.is_nan() => "f:nan".into(),
        Value::Float(f) => format!("f:{:016x}", f.to_bits()),
        Value::Str(s) => {
            let odd = |c: char| (c < ' ') || c == '"' || c == '\\';
            let text: String =
                s.chars().map(|c| if odd(c) { format!("\\{:02x}", c as u32) } else { c.to_string() }).collect();
            format!("\"{text}\"")
        }
        Value::Kw(k) => format!(":{k}"),
        Value::Sym(s) => format!("'{s}"),
        Value::Vec(xs) => format!("[{}]", all(&mut xs.iter().map(show))),
        Value::List(xs) => format!("({})", all(&mut xs.as_slice().iter().map(show))),
        Value::Map(m) => format!("{{{}}}", sorted(&mut m.iter().map(|(k, v)| format!("{} {}", show(k), show(v))))),
        Value::Set(s) => format!("#{{{}}}", sorted(&mut s.iter().map(show))),
        Value::Atom(a) => format!("atom {}", show(&a.borrow())),
        _ => "fn".into(),
    }
}

/// Whether `v` can be written out: a list that holds one list twice, over and over, is small in memory only.
fn fits(v: &Value, left: &mut usize) -> bool {
    let here = if let Value::Str(s) = v { 1 + s.len() } else { 1 };
    if *left < here {
        return false;
    }
    *left -= here;
    match v {
        Value::Vec(xs) => xs.iter().all(|x| fits(x, left)),
        Value::List(xs) => xs.as_slice().iter().all(|x| fits(x, left)),
        Value::Map(m) => m.iter().all(|(k, v)| fits(k, left) && fits(v, left)),
        Value::Set(s) => s.iter().all(|x| fits(x, left)),
        _ => true,
    }
}

/// A program may make lists that double in every turn: more than this is too much, on both sides.
const MEMORY: usize = 256 << 20;

#[global_allocator]
static GLOBAL: Counting<std::alloc::System> = Counting(std::alloc::System);

/// A program's answers from the VM, as other.clj writes them; None when it takes too long or too much.
fn ours(rt: &mut Runtime, program: &str) -> Option<String> {
    let mut forms = program.split(" || ");
    if let Err(e) = rt.load(forms.next().unwrap_or_default()) {
        return Some(format!("doesn't compile: {}", e.message));
    }
    let mut answers = Vec::new();
    for call in forms {
        rt.load("(reset! log [])").ok()?;
        let got = match gay_ys::eval::with_time_limit(1000.0, || rt.load(call)) {
            Ok(v) if !fits(&v, &mut 1_000_000) => return None,
            Ok(v) => show(&v),
            Err(e) if matches!(e.kind, ErrorKind::Timeout | ErrorKind::OutOfMemory) => return None,
            Err(_) => "error".into(),
        };
        let log = rt.load("(deref log)").map(|v| show(&v)).unwrap_or_default();
        answers.push(format!("{got} {log}"));
    }
    Some(answers.join(" | "))
}

/// Babashka, which reads programs and answers them for as long as it lives.
struct Other {
    child: Child,
    answers: Receiver<String>,
}

impl Other {
    fn start(bb: &str) -> Other {
        let script = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/babashka/other.clj");
        let both = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/babashka/both.clj");
        let child = Command::new(bb).arg("-Xmx1g").arg("--init").arg(both).arg(script).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn();
        let mut child = child.unwrap_or_else(|e| panic!("can't start Babashka ({bb}): {e}"));
        let out = BufReader::new(child.stdout.take().expect("its output is a pipe"));
        let (tell, answers) = channel();
        std::thread::spawn(move || out.lines().map_while(Result::ok).all(|line| tell.send(line).is_ok()));
        Other { child, answers }
    }

    /// None when it takes longer than 5 seconds or stops.
    fn run(&mut self, program: &str) -> Option<String> {
        let mut to = self.child.stdin.as_ref()?;
        writeln!(to, "{program}").ok()?;
        self.answers.recv_timeout(Duration::from_secs(5)).ok()
    }
}

impl Drop for Other {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The function, and the first call of it that they answer differently.
fn first_difference(program: &str, a: &str, b: &str) -> String {
    let forms: Vec<&str> = program.split(" || ").collect();
    let mut calls = forms.iter().skip(1).zip(a.split(" | ").zip(b.split(" | ")));
    match calls.find(|(_, (a, b))| a != b) {
        Some((call, (a, b))) => format!("{} || {call}\n  ours     {a}\n  Babashka {b}", forms[0]),
        None => format!("{program}\n  ours     {a}\n  Babashka {b}"),
    }
}

fn main() {
    // Deep calls need the stack that a program's main thread has.
    let run = std::thread::Builder::new().stack_size(64 << 20).spawn(compare);
    let same = run.expect("a thread").join().unwrap_or(false);
    std::process::exit(if same { 0 } else { 1 });
}

fn compare() -> bool {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let option = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    let number = |name: &str, or: u64| option(name).map_or(or, |n| n.parse().unwrap_or_else(|_| panic!("{name} {n}?")));
    let bb = args.first().expect("give the path of Babashka's program");
    let mut other = Other::start(bb);
    gay_ys::mem::set_limit(Some(MEMORY));
    let mut rt = Runtime::new();
    rt.load(include_str!("both.clj")).unwrap_or_else(|e| panic!("both.clj: {}", e.message));

    if let Some(program) = option("--program") {
        let (a, b) = (ours(&mut rt, &program), other.run(&program));
        let [a, b] = [a, b].map(|x| x.unwrap_or("too long or too much".into()));
        println!("ours     {a}\nBabashka {b}");
        return a == b;
    }

    let (seconds, seed) = (number("--seconds", 60), number("--seed", 1));
    let until = Instant::now() + Duration::from_secs(seconds);
    let mut writer = write::Writer::new(seed);
    let mut differ: Vec<String> = Vec::new();
    let (mut programs, mut calls, mut errors) = (0, 0, 0);
    let mut slow = 0;
    // The seed comes first: it finds the program again when the whole process dies.
    println!("seed {seed}, {seconds} seconds");
    while Instant::now() < until {
        let program = writer.program();
        programs += 1;
        // A runtime isn't to be trusted after a panic, so that ends the run.
        let a = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| ours(&mut rt, &program)));
        let Ok(a) = a else {
            differ.push(format!("{program}\n  ours     a panic: its message is on stderr"));
            break;
        };
        let Some(a) = a else {
            slow += 1;
            continue;
        };
        let Some(b) = other.run(&program) else {
            slow += 1;
            other = Other::start(bb);
            continue;
        };
        calls += a.split(" | ").count();
        errors += a.split(" | ").filter(|x| x.starts_with("error")).count();
        if a != b {
            differ.push(first_difference(&program, &a, &b));
        }
    }
    println!("{programs} programs, {calls} calls, {errors} of them errors; {} programs differ, {slow} took too long", differ.len());
    // The shortest say most.
    differ.sort_by_key(String::len);
    for d in differ.iter().take(10) {
        println!("\n{d}");
    }
    differ.is_empty() && slow * 100 <= programs
}
