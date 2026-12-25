//! Marks and changes in a game's code: which functions its tests call (`gay test --coverage`),
//! and what they make of a change (`gay mutate`).
//!
//! Both are made to the Clojure text a YS program compiles to, before macros expand. Each list
//! there stands for a call or condition the author wrote, and the span table says on which line.
//! [`arm`] a [`Plan`], and the next program this thread loads carries it out: it runs with marks
//! that record where it has been ([`take_reached`]), or with one change made.

use gay_ys::eval::R;
use gay_ys::value::Value;
use gay_ys::SpanEntry;
use std::cell::RefCell;

/// A change to the program.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    /// The place in the program's own YS source, from 1.
    pub line: u32,
    pub col: u32,
    /// The function it is in.
    pub function: String,
    /// What it does to the source, in the author's terms: "== becomes !=".
    pub what: String,
    /// The bytes of the Clojure text it replaces, and what with.
    start: usize,
    end: usize,
    new: String,
}

/// A function of the program.
#[derive(Clone, Debug, PartialEq)]
pub struct Function {
    pub name: String,
    /// The line of its `defn`, from 1.
    pub line: u32,
    /// Where its bodies start in the Clojure text (one for each number of arguments).
    bodies: Vec<usize>,
}

/// What to do with the next program that defines functions.
#[derive(Clone, Copy, Debug)]
pub enum Plan {
    /// Mark the start of every function. [`take_reached`] gives their numbers in
    /// [`take_functions`]'s list.
    MarkFunctions,
    /// Mark every place that can change, by its number in [`take_changes`]'s list.
    MarkChanges,
    /// Make the change with this number.
    Make(usize),
}

thread_local! {
    static PLAN: RefCell<Option<Plan>> = const { RefCell::new(None) };
    static CHANGES: RefCell<Vec<Change>> = const { RefCell::new(Vec::new()) };
    static FUNCTIONS: RefCell<Vec<Function>> = const { RefCell::new(Vec::new()) };
    /// By number: did the mark run?
    static REACHED: RefCell<Vec<bool>> = const { RefCell::new(Vec::new()) };
}

/// Carry PLAN out on the next program this thread loads: a game's own code (its prelude loads
/// as a file, which is left alone).
pub fn arm(plan: Plan) {
    PLAN.with_borrow_mut(|p| *p = Some(plan));
}

/// The changes the last program loaded with [`Plan::MarkChanges`] has room for.
pub fn take_changes() -> Vec<Change> {
    CHANGES.take()
}

/// The functions of the last program loaded with [`Plan::MarkFunctions`].
pub fn take_functions() -> Vec<Function> {
    FUNCTIONS.take()
}

/// The numbers of the marks that ran since the last call.
pub fn take_reached() -> Vec<usize> {
    let ran = REACHED.take();
    ran.iter().enumerate().filter(|(_, r)| **r).map(|(i, _)| i).collect()
}

const MARK: &str = "engine-probe-reached";

fn reached(a: &[Value]) -> R<Value> {
    if let Some(Value::Int(i)) = a.first() {
        let i = *i as usize;
        REACHED.with_borrow_mut(|r| {
            if r.len() <= i {
                r.resize(i + 1, false);
            }
            r[i] = true;
        });
    }
    Ok(Value::Nil)
}

/// The function the marks call: its full name and code.
pub(crate) const REACHED_FN: (&str, gay_ys::eval::NativeFn) = ("clojure.core/engine-probe-reached", reached);

/// Carry out the armed plan on a compiled program; false when there is none.
pub(crate) fn apply(clj: &mut String, spans: &mut [SpanEntry]) -> bool {
    let Some(plan) = PLAN.take() else { return false };
    let (functions, changes) = read(clj, spans);
    match plan {
        Plan::MarkFunctions => {
            let marks = functions.iter().enumerate().flat_map(|(i, f)| f.bodies.iter().map(move |&at| (at, at, format!(" ({MARK} {i}) "))));
            edit(clj, spans, marks.collect());
            FUNCTIONS.with_borrow_mut(|f| *f = functions);
        }
        Plan::Make(i) => {
            if let Some(c) = changes.get(i) {
                edit(clj, spans, vec![(c.start, c.end, c.new.clone())]);
            }
        }
        Plan::MarkChanges => {
            let mut edits = Vec::new();
            for (i, c) in changes.iter().enumerate() {
                edits.push((c.start, c.start, format!("(do ({MARK} {i}) ")));
                edits.push((c.end, c.end, ")".to_string()));
            }
            edit(clj, spans, edits);
            CHANGES.with_borrow_mut(|c| *c = changes);
        }
    }
    true
}

/// Replace byte ranges of `clj` that don't overlap, and move the spans after them.
fn edit(clj: &mut String, spans: &mut [SpanEntry], mut edits: Vec<(usize, usize, String)>) {
    edits.sort_by_key(|e| e.0);
    let mut out = String::with_capacity(clj.len());
    let mut at = 0;
    let mut next = 0;
    let mut order: Vec<usize> = (0..spans.len()).collect();
    order.sort_by_key(|&i| spans[i].clj_offset);
    for (start, end, new) in edits {
        while let Some(&i) = order.get(next).filter(|&&i| (spans[i].clj_offset as usize) < start) {
            spans[i].clj_offset = (out.len() + spans[i].clj_offset as usize - at) as u32;
            next += 1;
        }
        out.push_str(&clj[at..start]);
        out.push_str(&new);
        // Lists inside what was replaced keep the place of the whole.
        while let Some(&i) = order.get(next).filter(|&&i| (spans[i].clj_offset as usize) < end) {
            spans[i].clj_offset = (out.len() - new.len()) as u32;
            next += 1;
        }
        at = end;
    }
    for &i in &order[next..] {
        spans[i].clj_offset = (out.len() + spans[i].clj_offset as usize - at) as u32;
    }
    out.push_str(&clj[at..]);
    *clj = out;
}

//--------------------------------------------------------------------- the forms

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    List,
    /// A vector, map or set.
    Data,
    Atom,
    /// `'x`, `` `x ``: not code.
    Quoted,
}

struct Form {
    kind: Kind,
    start: usize,
    end: usize,
    items: Vec<Form>,
}

struct Scan<'a> {
    src: &'a [u8],
    at: usize,
}

impl Scan<'_> {
    fn space(&mut self) {
        while let Some(&c) = self.src.get(self.at) {
            if c == b';' {
                while self.src.get(self.at).is_some_and(|c| *c != b'\n') {
                    self.at += 1;
                }
            } else if c == b',' || c.is_ascii_whitespace() {
                self.at += 1;
            } else {
                break;
            }
        }
    }

    fn items(&mut self) -> Vec<Form> {
        let mut out = Vec::new();
        loop {
            self.space();
            match self.src.get(self.at) {
                None => return out,
                Some(b')' | b']' | b'}') => {
                    self.at += 1;
                    return out;
                }
                Some(_) => out.push(self.form()),
            }
        }
    }

    fn string(&mut self) {
        self.at += 1;
        while let Some(&c) = self.src.get(self.at) {
            self.at += if c == b'\\' { 2 } else { 1 };
            if c == b'"' {
                break;
            }
        }
    }

    /// The form at `at`, which is not a space or a closing bracket.
    fn form(&mut self) -> Form {
        let start = self.at;
        let c = self.src[start];
        let next = self.src.get(start + 1).copied().unwrap_or(b' ');
        let (kind, items) = match c {
            b'(' => {
                self.at += 1;
                (Kind::List, self.items())
            }
            b'[' | b'{' => {
                self.at += 1;
                (Kind::Data, self.items())
            }
            b'"' => {
                self.string();
                (Kind::Atom, vec![])
            }
            b'#' if next == b'"' => {
                self.at += 1;
                self.string();
                (Kind::Atom, vec![])
            }
            // `#(..)` is a function: its body is one call.
            b'#' if next == b'(' => {
                self.at += 1;
                let body = self.form();
                (Kind::Data, vec![body])
            }
            b'#' if next == b'{' => {
                self.at += 2;
                (Kind::Data, self.items())
            }
            b'\'' | b'`' | b'~' | b'@' | b'^' => {
                self.at += 1;
                self.space();
                let inner = if self.at < self.src.len() { vec![self.form()] } else { vec![] };
                if c == b'@' { (Kind::Data, inner) } else { (Kind::Quoted, vec![]) }
            }
            _ => {
                // A character (`\(`) takes the byte after it whatever it is.
                self.at += if c == b'\\' { 2 } else { 1 };
                while self.src.get(self.at).is_some_and(|c| !c.is_ascii_whitespace() && !b"()[]{}\",;".contains(c)) {
                    self.at += 1;
                }
                (Kind::Atom, vec![])
            }
        };
        self.at = self.at.min(self.src.len());
        Form { kind, start, end: self.at, items }
    }
}

//--------------------------------------------------------------------- the changes

/// Comparisons, each with its opposite, and how the author writes them.
const COMPARE: &[(&str, &str, &str, &str)] = &[
    ("=", "not=", "==", "!="),
    ("not=", "=", "!=", "=="),
    ("lt", "ge", "<", ">="),
    ("ge", "lt", ">=", "<"),
    ("gt", "le", ">", "<="),
    ("le", "gt", "<=", ">"),
    ("and", "or", "&&", "||"),
    ("or", "and", "||", "&&"),
];

/// Functions that give their first argument with something changed in it.
const WRITES: &[&str] = &["assoc", "assoc-in", "dissoc", "conj", "disj", "update", "update-in", "merge"];

/// Macros that put a value into the calls after it, so those calls miss an argument.
const THREADS: &[&str] = &["->", "->>", "some->", "some->>", "cond->", "cond->>", "as->", "doto", ".."];

struct Finder<'a> {
    src: &'a str,
    /// (offset, line, column), by offset.
    places: Vec<(usize, u32, u32)>,
    /// The function being walked.
    function: String,
    functions: Vec<Function>,
    out: Vec<Change>,
}

impl Finder<'_> {
    fn text(&self, f: &Form) -> &str {
        &self.src[f.start..f.end]
    }

    fn head(&self, f: &Form) -> &str {
        f.items.first().filter(|h| f.kind == Kind::List && h.kind == Kind::Atom).map_or("", |h| self.text(h))
    }

    /// The place the list at `f` came from, else `near`, the place of the list around it.
    fn place(&self, f: &Form, near: (u32, u32)) -> (u32, u32) {
        match self.places.binary_search_by_key(&f.start, |p| p.0) {
            Ok(i) => (self.places[i].1, self.places[i].2),
            Err(_) => near,
        }
    }

    fn add(&mut self, f: &Form, (line, col): (u32, u32), what: String, new: String) {
        self.out.push(Change { line, col, function: self.function.clone(), what, start: f.start, end: f.end, new });
    }

    /// The program's top: only what is inside a function counts. `config` is read once, when
    /// the game loads.
    fn top(&mut self, forms: &[Form]) {
        for f in forms {
            match self.head(f) {
                "+++" | "do" => self.top(&f.items[1..]),
                "defn" | "defn-" if f.items.get(1).is_some_and(|n| self.text(n) != "config") => {
                    self.function = self.text(&f.items[1]).to_string();
                    let at = self.place(f, (0, 0));
                    let bodies = f.items[2..]
                        .iter()
                        .find(|i| self.is_params(i))
                        .into_iter()
                        .chain(f.items[2..].iter().filter(|i| i.kind == Kind::List).filter_map(|i| i.items.first().filter(|p| self.is_params(p))))
                        .map(|p| p.end)
                        .collect();
                    self.functions.push(Function { name: self.function.clone(), line: at.0, bodies });
                    for item in &f.items[2..] {
                        self.walk(item, at);
                    }
                }
                _ => {}
            }
        }
    }

    fn is_params(&self, f: &Form) -> bool {
        f.kind == Kind::Data && self.text(f).starts_with('[')
    }

    fn walk(&mut self, f: &Form, near: (u32, u32)) {
        if matches!(f.kind, Kind::Atom | Kind::Quoted) {
            return;
        }
        let at = self.place(f, near);
        let head = self.head(f).to_string();
        if matches!(head.as_str(), "quote" | "q" | "qw") {
            return;
        }
        if f.kind == Kind::List {
            self.changes_of(f, &head, at);
        }
        let threads = THREADS.contains(&head.as_str());
        for (i, item) in f.items.iter().enumerate() {
            if threads && i > 1 {
                // The call itself misses an argument; what is written in it is whole.
                let near = self.place(item, at);
                for inner in &item.items {
                    self.walk(inner, near);
                }
            } else {
                self.walk(item, at);
            }
        }
    }

    fn changes_of(&mut self, f: &Form, head: &str, at: (u32, u32)) {
        if let Some((_, other, from, to)) = COMPARE.iter().find(|c| c.0 == head)
            && f.items.len() > 2
        {
            let new = format!("({other}{}", &self.src[f.items[0].end..f.end]);
            self.add(f, at, format!("{from} becomes {to}"), new);
        }
        if head == "not" && f.items.len() == 2 {
            let new = self.text(&f.items[1]).to_string();
            self.add(f, at, "not(..) goes".to_string(), new);
        }
        if WRITES.contains(&head) && f.items.len() > 2 {
            let new = self.text(&f.items[1]).to_string();
            self.add(f, at, format!("{head}(..) does nothing"), new);
        }
        let tests: Vec<&Form> = match head {
            "if" | "when" | "if-not" | "when-not" | "while" => f.items.get(1).into_iter().collect(),
            "cond" => f.items[1..].iter().step_by(2).collect(),
            _ => vec![],
        };
        for test in tests {
            let text = self.text(test);
            // A comparison or a `not` turns around by itself, and `else` is no question.
            let turns = matches!(self.head(test), "=" | "not=" | "lt" | "ge" | "gt" | "le" | "not");
            if turns || text.starts_with(':') || matches!(text, "true" | "false" | "nil") || test.kind == Kind::Data {
                continue;
            }
            let new = format!("(not {text})");
            let at = self.place(test, at);
            self.add(test, at, format!("the condition of {head} turns around"), new);
        }
    }
}

/// A compiled program's functions and the changes it has room for, in its order.
fn read(clj: &str, spans: &[SpanEntry]) -> (Vec<Function>, Vec<Change>) {
    let mut places: Vec<_> = spans.iter().map(|s| (s.clj_offset as usize, s.line, s.col)).collect();
    places.sort_unstable();
    places.dedup_by_key(|p| p.0);
    let mut scan = Scan { src: clj.as_bytes(), at: 0 };
    let mut forms = Vec::new();
    while scan.at < scan.src.len() {
        forms.append(&mut scan.items());
    }
    let mut finder = Finder { src: clj, places, function: String::new(), functions: Vec::new(), out: Vec::new() };
    finder.top(&forms);
    (finder.functions, finder.out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(src: &str) -> (String, Vec<SpanEntry>, Vec<Change>) {
        let (clj, spans) = crate::compile_spanned(src, "ys").unwrap();
        let found = read(&clj, &spans).1;
        (clj, spans, found)
    }

    #[test]
    fn finds_the_changes_and_their_lines() {
        let src = "!ys-0\ndefn f(s k):\n  a =: ((s.x == 1) && (k < 2) && not(k))\n  when a:\n    say: \"(not) ; x\"\n  cond:\n    (a > 2): s.assoc('x' 1)\n    else: s\nk =: (1 == 2)\ndefn config():\n  =>: hash-map('a' (1 == 2))\n";
        let (_, _, found) = of(src);
        let got: Vec<(u32, &str)> = found.iter().map(|c| (c.line, c.what.as_str())).collect();
        assert_eq!(
            got,
            [
                (3, "&& becomes ||"),
                (3, "== becomes !="),
                (3, "< becomes >="),
                (3, "not(..) goes"),
                (4, "the condition of when turns around"),
                (7, "> becomes <="),
                (7, "assoc(..) does nothing"),
            ]
        );
    }

    #[test]
    fn leaves_quoted_and_threaded_calls_whole() {
        let clj = "(defn f [s] (-> s (assoc 'a (if b 1 2)) (dissoc \\( (quote (= 1 2)))) '(= 1 2) #\"(= \\\" \" #(conj % 1))";
        let what: Vec<String> = read(clj, &[]).1.into_iter().map(|c| c.what).collect();
        assert_eq!(what, ["the condition of if turns around", "conj(..) does nothing"]);
    }

    #[test]
    fn makes_one_change_or_marks_them_all() {
        let src = "!ys-0\ndefn f(a b):\n  if (a == b):\n    then: conj(vector(a) b)\n    else: vector()\n=>: f(1 1)\n";
        let mut ys = crate::Instance::new();
        arm(Plan::MarkChanges);
        assert_eq!(ys.eval(src).unwrap(), serde_json::json!([1, 1]));
        assert_eq!(take_changes().iter().map(|c| c.what.as_str()).collect::<Vec<_>>(), ["== becomes !=", "conj(..) does nothing"]);
        assert_eq!(take_reached(), [0, 1]);
        ys.call("f", &[1.into(), 2.into()]).unwrap();
        assert_eq!(take_reached(), [0]);
        for (i, want) in [(0, serde_json::json!([])), (1, serde_json::json!([1]))] {
            let mut ys = crate::Instance::new();
            arm(Plan::Make(i));
            assert_eq!(ys.eval(src).unwrap(), want);
        }
        assert_eq!(crate::Instance::new().eval(src).unwrap(), serde_json::json!([1, 1]), "nothing armed");
    }

    #[test]
    fn marks_the_functions_that_run() {
        let src = "!ys-0\ndefn one(a):\n  =>: a\ndefn many:\n  (a): one(a)\n  (a b): b\ndefn never(a b=1): a\n=>: many(1 2)\n";
        let mut ys = crate::Instance::new();
        arm(Plan::MarkFunctions);
        assert_eq!(ys.eval(src).unwrap(), serde_json::json!(2));
        assert_eq!(take_functions().iter().map(|f| (f.line, f.name.as_str())).collect::<Vec<_>>(), [(2, "one"), (4, "many"), (7, "never")]);
        assert_eq!(take_reached(), [1]);
        ys.call("many", &[1.into()]).unwrap();
        assert_eq!(take_reached(), [0, 1]);
    }

    #[test]
    fn errors_keep_their_places() {
        let src = "!ys-0\ndefn f(a):\n  b =: (a == 1)\n  =>: nth([1] 9)\n=>: f(1)\n";
        let src = src.replace("[1]", "vector(1)");
        let plain = crate::Instance::new().eval(&src).unwrap_err().to_string();
        assert!(plain.contains("ys:4:"), "{plain}");
        for plan in [Plan::MarkFunctions, Plan::MarkChanges, Plan::Make(0)] {
            arm(plan);
            assert_eq!(crate::Instance::new().eval(&src).unwrap_err().to_string(), plain);
        }
    }
}
