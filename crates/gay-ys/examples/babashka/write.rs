//! Random programs in the Clojure that YS compiles to.

/// What an expression gives.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Num,
    Truth,
    Str,
    /// A vector or a list of numbers.
    Nums,
    Strs,
    /// Strings to numbers, in the order the keys came in: `KEYS` are few enough for Clojure to keep it.
    Map,
    /// A set of numbers.
    Set,
}
use Kind::*;

const KEYS: &[&str] = &["\"a\"", "\"b\"", "\"c\"", "\"x\"", "\"y\""];

/// Places in a list. Clojure cuts a bigger one to 32 bits, and takes no float in `assoc`.
const PLACES: &[&str] = &["0", "1", "2", "3", "-1", "50"];

/// Arguments for a function of [a b s v t m].
const ARGS: [&[&str]; 6] = [
    &["0", "1", "2", "-3", "7", "0.0", "-0.0", "0.5", "-1.5", "3.0", "9223372036854775807", "-9223372036854775808", "1e18"],
    &["0", "1", "2", "3", "-1", "5", "9007199254740993"],
    &["\"\"", "\"ab\"", "\"a b c\"", "\"héé\"", "\"12\"", "\"aXa\""],
    &["[]", "[1 2 3]", "[0.5 1.5 -2.0]", "[3 1 2 1]", "(range 40)", "'(4 5)", "[7]", "(mapv dec (range 70))"],
    &["[]", "[\"b\" \"a\"]", "[\"x\" \"y\" \"x\" \"\"]", "'(\"q\")"],
    &["{}", "{\"x\" 1 \"y\" 2}", "{\"y\" 0.5 \"a\" -1}", "{\"a\" 1 \"b\" 2 \"c\" 3 \"x\" 4 \"y\" 5}", "{\"x\" nil}"],
];

pub struct Writer {
    seed: u64,
    names: Vec<(String, Kind)>,
    count: usize,
}

impl Writer {
    pub fn new(seed: u64) -> Writer {
        Writer { seed: seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1, names: Vec::new(), count: 0 }
    }

    fn below(&mut self, n: usize) -> usize {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        (self.seed >> 20) as usize % n
    }

    fn pick(&mut self, xs: &[&str]) -> String {
        xs[self.below(xs.len())].to_string()
    }

    /// A function `f`, and calls of it.
    pub fn program(&mut self) -> String {
        let args = [("a", Num), ("b", Num), ("s", Str), ("v", Nums), ("t", Strs), ("m", Map)];
        self.names = args.map(|(n, k)| (n.to_string(), k)).to_vec();
        self.count = 0;
        let deep = 1 + self.below(5);
        let body = if self.below(3) == 0 {
            format!("[{} {}]", self.any(deep), self.any(deep))
        } else {
            self.any(deep)
        };
        let calls: Vec<String> = (0..6)
            .map(|_| format!("(f {})", ARGS.map(|xs| self.pick(xs)).join(" ")))
            .collect();
        format!("(defn f [a b s v t m] {body}) || {}", calls.join(" || "))
    }

    fn any(&mut self, deep: usize) -> String {
        let kind = [Num, Num, Truth, Str, Nums, Nums, Strs, Map, Set][self.below(9)];
        self.of(kind, deep)
    }

    /// A new name for a value of `kind`, known while `inside` writes.
    fn with<T>(&mut self, kinds: &[Kind], inside: impl FnOnce(&mut Self, &[String]) -> T) -> T {
        let was = self.names.len();
        let mut new = Vec::new();
        for k in kinds {
            // Now and then a name that is taken, so that one hides the other.
            let name = if self.below(6) == 0 { self.pick(&["a", "v", "x"]) } else { format!("x{}", self.count) };
            let name = if new.contains(&name) { format!("x{}", self.count) } else { name };
            self.count += 1;
            new.push(name);
            let _ = k;
        }
        for (n, k) in new.iter().zip(kinds) {
            self.names.push((n.clone(), *k));
        }
        let out = inside(self, &new);
        self.names.truncate(was);
        out
    }

    /// A name whose value is of `kind`, if there is one.
    fn name(&mut self, kind: Kind) -> Option<String> {
        let seen: Vec<String> = (0..self.names.len())
            .filter(|&i| self.names[i].1 == kind && !self.names[i + 1..].iter().any(|n| n.0 == self.names[i].0))
            .map(|i| self.names[i].0.clone())
            .collect();
        if seen.is_empty() { None } else { Some(seen[self.below(seen.len())].clone()) }
    }

    fn leaf(&mut self, kind: Kind) -> String {
        if self.below(4) > 0
            && let Some(n) = self.name(kind)
        {
            return n;
        }
        match kind {
            Num => self.pick(&["0", "1", "2", "-3", "10", "0.0", "0.5", "-1.5", "3.0"]),
            Truth => self.pick(&["true", "false", "nil"]),
            Str => self.pick(&["\"\"", "\"a\"", "\"xyz\"", "\"a,b\"", "\"Ab \"", "\"é\""]),
            Nums => self.pick(&["[]", "[1 2 3]", "[2.5 0 -1]", "(range 5)", "(list 3 4)", "(range 2 40 3)"]),
            Strs => self.pick(&["[]", "[\"a\" \"b\"]", "(list \"z\" \"\" \"a\")"]),
            Map => self.pick(&["{}", "{\"x\" 1}", "{\"b\" 2.5 \"a\" 1}"]),
            Set => self.pick(&["#{}", "#{1 2 3}", "#{0.5 7}"]),
        }
    }

    fn of(&mut self, kind: Kind, deep: usize) -> String {
        if deep == 0 {
            return self.leaf(kind);
        }
        let d = deep - 1;
        match self.below(26) {
            0..=3 => return self.form(kind, d),
            4 => {
                self.count += 1;
                return format!("(tap {} {})", self.of(kind, d), self.count);
            }
            5 | 6 => return self.leaf(kind),
            _ => {}
        }
        match kind {
            Num => self.num(d),
            Truth => self.truth(d),
            Str => self.str(d),
            Nums => self.nums(d),
            Strs => self.strs(d),
            Map => self.map(d),
            Set => match self.below(5) {
                0 => format!("(set {})", self.of(Nums, d)),
                1 => format!("(conj {} {})", self.of(Set, d), self.of(Num, d)),
                2 => format!("(disj {} {})", self.of(Set, d), self.of(Num, d)),
                3 => format!("(into {} {})", self.of(Set, d), self.of(Nums, d)),
                _ => format!("(hash-set {})", self.of(Num, d)),
            },
        }
    }

    /// The special forms and macros, which may give any kind.
    fn form(&mut self, kind: Kind, d: usize) -> String {
        match self.below(23) {
            0 | 1 => format!("(if {} {} {})", self.of(Truth, d), self.of(kind, d), self.of(kind, d)),
            2 => {
                let k = [Num, Str, Nums, Map][self.below(4)];
                let x = self.of(k, d);
                self.with(&[k], |w, n| format!("(let [{} {x}] {})", n[0], w.of(kind, d)))
            }
            3 => {
                let x = self.of(Nums, d);
                self.with(&[Num, Nums], |w, n| {
                    // An element that isn't there is nil. Both answers are written with the new names known:
                    // `mul+` of a list takes its length, which isn't Clojure's to compare.
                    format!("(let [[{} & {}] {x}] (if {} {} {}))", n[0], n[1], n[0], w.of(kind, d), w.of(kind, d))
                })
            }
            4 => {
                let x = self.of(Map, d);
                self.with(&[Num, Num], |w, n| {
                    format!("(let [{{{} \"x\" {} \"y\" :or {{{} 5}}}} {x}] {})", n[0], n[1], n[1], w.of(kind, d))
                })
            }
            20 => {
                let x = self.of(Nums, d);
                self.with(&[Num, Num], |w, n| format!("(let [[{} {}] {x}] {})", n[0], n[1], w.of(kind, d)))
            }
            21 => {
                let k = [Num, Str, Nums, Strs, Map, Set][self.below(6)];
                format!("(if (= {} {}) {} {})", self.of(k, d), self.of(k, d), self.of(kind, d), self.of(kind, d))
            }
            5 => format!("(do (tap 0 {}) {})", self.below(90) + 100, self.of(kind, d)),
            6 | 7 => {
                let (from, turns) = (self.of(kind, d), 1 + self.below(4));
                self.with(&[Num, kind], |w, n| {
                    let (stop, next) = (w.of(Truth, d / 2), w.of(kind, d));
                    let (i, x) = (&n[0], &n[1]);
                    // `from` comes first: `i` may be a name that it reads.
                    format!("(loop [{x} {from} {i} 0] (if (or (>= {i} {turns}) {stop}) {x} (recur {next} (inc {i}))))")
                })
            }
            8 => format!("(try {} (catch Exception e {}))", self.of(kind, d), self.of(kind, d)),
            9 => {
                self.count += 1;
                let n = self.count;
                format!("(try {} (finally (tap 0 {n})))", self.of(kind, d))
            }
            10 => format!(
                "(try (if {} (throw (ex-info \"no\" {{\"k\" {}}})) {}) (catch Exception e (if (ex-data e) {} {})))",
                self.of(Truth, d),
                self.of(Num, d),
                self.of(kind, d),
                self.of(kind, d),
                self.of(kind, d)
            ),
            11 => format!("(throw (ex-info \"no\" {{\"k\" {}}}))", self.of(Num, d)),
            12 => {
                let x = self.of(Num, d);
                self.with(&[Num], |w, n| format!("((fn [{}] {}) {x})", n[0], w.of(kind, d)))
            }
            13 => {
                let (x, y) = (self.of(Num, d), self.of(Num, d));
                self.with(&[Num, Nums], |w, n| format!("((fn [{} & {}] {}) {x} {y} 1)", n[0], n[1], w.of(kind, d)))
            }
            18 => format!("(when {} {})", self.of(Truth, d), self.of(kind, d)),
            19 => {
                let x = self.of(kind, d);
                self.with(&[kind], |w, n| format!("(when-let [{} {x}] {})", n[0], w.of(kind, d)))
            }
            14 => format!(
                "(cond {} {} {} {} :else {})",
                self.of(Truth, d),
                self.of(kind, d),
                self.of(Truth, d),
                self.of(kind, d),
                self.of(kind, d)
            ),
            15 => format!("(case {} 1 {} (2 3) {} {})", self.of(Num, d), self.of(kind, d), self.of(kind, d), self.of(kind, d)),
            16 => {
                let x = self.of(Num, d);
                let other = self.of(kind, d);
                self.with(&[Num], |w, n| format!("(if-let [{} (first (filter pos? [{x}]))] {} {other})", n[0], w.of(kind, d)))
            }
            17 => {
                let x = self.of(kind, d);
                self.with(&[kind], |w, n| {
                    let (l, y) = (&n[0], w.of(kind, d));
                    format!("(let [q (atom {x})] (swap! q (fn [{l}] {y})) (dotimes [i 2] (swap! q (fn [{l}] {l}))) (deref q))")
                })
            }
            _ => {
                // A function that calls itself, and one that keeps what is around it.
                let (stop, x) = (self.of(kind, d), self.of(Num, d));
                self.with(&[Num], |w, n| {
                    let y = w.of(kind, d);
                    format!("(letfn [(g [i {}] (if (> i 2) {stop} (if (= i 1) (g (+ i 2) i) (do {y} (g (inc i) {})))))] (g 0 {x}))", n[0], n[0])
                })
            }
        }
    }

    /// A function of `from` that gives `to`.
    fn func(&mut self, from: &[Kind], to: Kind, d: usize) -> String {
        self.with(from, |w, n| format!("(fn [{}] {})", n.join(" "), w.of(to, d)))
    }

    fn num(&mut self, d: usize) -> String {
        match self.below(35) {
            0..=5 => {
                let op = self.pick(&["+", "add+", "-", "sub+", "*", "mul+", "max", "min", "quot", "rem", "mod"]);
                match op.as_str() {
                    "*" | "mul+" => format!("(small ({op} {} {}))", self.of(Num, d), self.of(Num, d)),
                    _ => format!("({op} {} {})", self.of(Num, d), self.of(Num, d)),
                }
            }
            // Two whole numbers would give a fraction there.
            6 => format!("(small ({} (double {}) {}))", self.pick(&["/", "div+"]), self.of(Num, d), self.of(Num, d)),
            7 | 8 => {
                let op = self.pick(&["-", "abs", "inc", "dec", "long", "double", "clojure.math/floor", "clojure.math/ceil"]);
                format!("({op} {})", self.of(Num, d))
            }
            24 => {
                let op = self.pick(&["bit-and", "bit-or", "bit-xor"]);
                format!("({op} (long {}) (long {}))", self.of(Num, d), self.of(Num, d))
            }
            25 => format!("({} (long {}) {})", self.pick(&["bit-shift-left", "bit-shift-right"]), self.of(Num, d), self.below(9)),
            23 => format!("(clojure.math/sqrt (abs (double {})))", self.of(Num, d)),
            9 => {
                let k = [Str, Nums, Strs, Map, Set][self.below(5)];
                format!("(count {})", self.of(k, d))
            }
            10 | 11 => {
                let (f, x) = (self.func(&[Num, Num], Num, d), self.of(Num, d));
                format!("(reduce {f} {x} {})", self.of(Nums, d))
            }
            12 => format!("({} {})", self.pick(&["first", "last", "second", "peek"]), self.of(Nums, d)),
            13 => format!("(nth {} {} {})", self.of(Nums, d), self.pick(PLACES), self.of(Num, d)),
            14 => format!("(get {} {} {})", self.of(Map, d), self.pick(KEYS), self.of(Num, d)),
            15 => format!("(get+ {} '{})", self.of(Map, d), self.pick(&["a", "x", "y"])),
            16 => format!("(or {} {})", self.of(Num, d), self.of(Num, d)),
            17 => format!("(small (apply {} {} {}))", self.pick(&["+", "*", "max", "min"]), self.of(Num, d), self.of(Nums, d)),
            18 => format!("(reduce-kv {} {} {})", self.func(&[Num, Str, Num], Num, d), self.of(Num, d), self.of(Map, d)),
            19 => format!("(small (-> {} (+ {}) (* 2)))", self.of(Num, d), self.of(Num, d)),
            20 => format!("((comp inc {}) {})", self.func(&[Num], Num, d), self.of(Num, d)),
            21 => format!("((partial + {}) {})", self.of(Num, d), self.of(Num, d)),
            22 => format!("(compare {} {})", self.of(Num, d), self.of(Num, d)),
            27 | 28 => format!("(nth {} {})", self.of(Nums, d), self.pick(PLACES)),
            // The list's name is read again for the place.
            29 => match self.name(Nums) {
                Some(v) => format!("(nth {v} (dec (count {v})))"),
                None => format!("(nth {} 0 nil)", self.of(Nums, d)),
            },
            30 => format!("(get {} {})", self.of(Map, d), self.pick(KEYS)),
            31 => format!("(get {} {})", self.of(Nums, d), self.pick(PLACES)),
            33 => format!("(get+ {} {})", self.of(Nums, d), self.pick(PLACES)),
            34 => format!("(get+ {} {})", self.of(Map, d), self.pick(KEYS)),
            32 => format!("(get {} {})", self.of(Set, d), self.of(Num, d)),
            _ => format!("(reduce {} {})", self.func(&[Num, Num], Num, d), self.of(Nums, d)),
        }
    }

    fn truth(&mut self, d: usize) -> String {
        match self.below(14) {
            // A comparison with a NaN; `long` lets no nil by, which only Clojure's `max` takes.
            13 => {
                let mut two = [format!("(long {})", self.of(Num, d)), "nan".into()];
                two.rotate_left(self.below(2));
                let [x, y] = two;
                match self.pick(&["<", ">", "<=", ">=", "==", "=", "compare", "max", "min"]).as_str() {
                    "compare" => format!("(zero? (compare {x} {y}))"),
                    op @ ("max" | "min") => format!("(let [q ({op} {x} {y} 1)] (== q q))"),
                    op => format!("({op} {x} {y})"),
                }
            }
            12 => format!("(= {} {})", self.of(Num, d), self.of(Num, d)),
            0..=2 => {
                let op = self.pick(&["<", ">", "<=", ">=", "==", "=", "not="]);
                format!("({op} {} {})", self.of(Num, d), self.of(Num, d))
            }
            3 => {
                let k = [Str, Nums, Strs, Map, Set][self.below(5)];
                format!("(= {} {})", self.of(k, d), self.of(k, d))
            }
            4 => format!("({} {} {})", self.pick(&["and", "or"]), self.of(Truth, d), self.of(Truth, d)),
            5 => format!("(not {})", self.of(Truth, d)),
            6 => {
                let k = [Num, Str, Nums, Strs, Map, Set][self.below(6)];
                let is = self.pick(&[
                    "nil?", "number?", "int?", "float?", "string?", "vector?", "map?", "set?", "coll?", "sequential?", "some?",
                ]);
                format!("({is} {})", self.of(k, d))
            }
            7 => format!("({} {})", self.pick(&["zero?", "pos?", "neg?"]), self.of(Num, d)),
            8 => format!("({} {} {})", self.pick(&["some", "every?", "not-any?"]), self.func(&[Num], Truth, d), self.of(Nums, d)),
            9 => format!("(contains? {} {})", self.of(Map, d), self.pick(KEYS)),
            10 => format!("(contains? {} {})", self.of(Set, d), self.of(Num, d)),
            _ => {
                let k = [Str, Nums, Strs, Map, Set][self.below(5)];
                format!("(empty? {})", self.of(k, d))
            }
        }
    }

    fn str(&mut self, d: usize) -> String {
        match self.below(15) {
            14 => format!("(str (get+ {} {}))", self.of(Strs, d), self.pick(PLACES)),
            12 => format!("(str (nth {} {}))", self.of(Str, d), self.pick(PLACES)),
            13 => format!("(str (get {} {}))", self.of(Str, d), self.pick(PLACES)),
            0 | 1 => format!("(str {} {})", self.of(Str, d), self.of(Str, d)),
            2 => format!("(str (long {}))", self.of(Num, d)),
            3 => format!("(clojure.string/{} {})", self.pick(&["upper-case", "lower-case", "trim", "capitalize"]), self.of(Str, d)),
            4 => format!("(clojure.string/join {} {})", self.of(Str, d), self.of(Strs, d)),
            5 => format!("(subs {} {})", self.of(Str, d), self.pick(&["0", "1", "2"])),
            6 => format!("(clojure.string/replace {} {} {})", self.of(Str, d), self.pick(&["\"a\"", "\"b c\""]), self.of(Str, d)),
            7 => format!("(first {})", self.of(Strs, d)),
            8 => format!("(reduce str {})", self.of(Strs, d)),
            9 => format!("(apply str (reverse {}))", self.of(Str, d)),
            10 => format!("(str (nth {} 1 nil))", self.of(Str, d)),
            _ => format!("(str {})", self.of(Truth, d)),
        }
    }

    fn nums(&mut self, d: usize) -> String {
        match self.below(36) {
            0..=3 => format!("({} {} {})", self.pick(&["map", "mapv"]), self.func(&[Num], Num, d), self.of(Nums, d)),
            4 | 5 => {
                let f = self.pick(&["filter", "filterv", "remove", "take-while", "drop-while"]);
                format!("({f} {} {})", self.func(&[Num], Truth, d), self.of(Nums, d))
            }
            6 => {
                let xs = self.of(Nums, d);
                self.with(&[Num], |w, n| format!("(doall (for [{} {xs} :when {}] {}))", n[0], w.of(Truth, d), w.of(Num, d)))
            }
            7 => {
                let xs = self.of(Nums, d);
                self.with(&[Num], |w, n| {
                    let ys = w.of(Nums, d);
                    let x = n[0].clone();
                    w.with(&[Num], |w, n| format!("(doall (for [{x} (take 4 {xs}) {} {ys}] {}))", n[0], w.of(Num, d)))
                })
            }
            8 => format!("[{} {}]", self.of(Num, d), self.of(Num, d)),
            9 | 10 => format!("(conj {} {})", self.of(Nums, d), self.of(Num, d)),
            11 => format!("(concat {} {})", self.of(Nums, d), self.of(Nums, d)),
            12 => format!("(vec {})", self.of(Nums, d)),
            13 => format!("({} {} {})", self.pick(&["take", "drop", "take-last", "drop-last"]), self.below(4), self.of(Nums, d)),
            14 => format!("({} {})", self.pick(&["rest", "reverse", "distinct", "butlast", "next", "seq"]), self.of(Nums, d)),
            15 => format!("({} {})", self.pick(&["sort", "sort >"]), self.of(Nums, d)),
            // Clojure works a key out again for each comparison, so these have no `tap`.
            16 => {
                let by = self.pick(&["-", "abs", "(fn [i] (mod i 3))", "(fn [i] (* i i))", "(fn [i] (< i 1))"]);
                format!("(sort-by {by} {})", self.of(Nums, d))
            }
            17 => format!("(assoc (vec {}) {} {})", self.of(Nums, d), self.below(3), self.of(Num, d)),
            18 => format!("(update (vec {}) {} {})", self.of(Nums, d), self.below(3), self.func(&[Num], Num, d)),
            // Clojure lets `assoc` write before the start of a `subvec`.
            19 => format!("(into [] (subvec (vec {}) {}))", self.of(Nums, d), self.below(4)),
            20 => format!("(map-indexed {} {})", self.func(&[Num, Num], Num, d), self.of(Nums, d)),
            21 => format!("(mapcat {} (take 4 {}))", self.func(&[Num], Nums, d), self.of(Nums, d)),
            22 => format!("(keep {} {})", self.func(&[Num], Num, d), self.of(Nums, d)),
            23 => format!("(vals {})", self.of(Map, d)),
            24 => format!("(into {} {})", self.of(Nums, d), self.of(Nums, d)),
            25 => format!("(map {} {} {})", self.func(&[Num, Num], Num, d), self.of(Nums, d), self.of(Nums, d)),
            // A set may hold both 2 and 2.0, which sort as equal: the order it had decides, and ours is another.
            26 => format!("(sort (mapv double {}))", self.of(Set, d)),
            27 => format!("(take {} (iterate inc {}))", self.below(5), self.of(Num, d)),
            28 => format!("(reductions {} {} {})", self.func(&[Num, Num], Num, d), self.of(Num, d), self.of(Nums, d)),
            29 => format!("(flatten (partition-all 2 {}))", self.of(Nums, d)),
            30 => format!("(mapcat identity (partition 2 1 {}))", self.of(Nums, d)),
            31 | 32 => format!("(flatten (interpose 0 (partition-by {} {})))", self.func(&[Num], Truth, d), self.of(Nums, d)),
            33 => format!("(get (group-by {} {}) true)", self.func(&[Num], Truth, d), self.of(Nums, d)),
            34 => format!("(assoc (vec {}) {} {})", self.of(Nums, d), self.pick(PLACES), self.of(Num, d)),
            _ => format!("(let [q (atom [])] (doseq [i {}] (swap! q conj i)) (deref q))", self.of(Nums, d)),
        }
    }

    fn strs(&mut self, d: usize) -> String {
        match self.below(9) {
            0 => format!("(mapv {} {})", self.func(&[Str], Str, d), self.of(Strs, d)),
            1 => format!("(mapv str {})", self.of(Str, d)),
            2 => format!("(keys {})", self.of(Map, d)),
            3 => format!("(sort {})", self.of(Strs, d)),
            4 => format!("(conj {} {})", self.of(Strs, d), self.of(Str, d)),
            5 => format!("[{} {}]", self.of(Str, d), self.of(Str, d)),
            6 => format!("(filterv {} {})", self.func(&[Str], Truth, d), self.of(Strs, d)),
            7 => format!("(reverse {})", self.of(Strs, d)),
            _ => format!("(map {} {})", self.func(&[Num], Str, d), self.of(Nums, d)),
        }
    }

    fn map(&mut self, d: usize) -> String {
        match self.below(15) {
            0..=2 => format!("(assoc {} {} {})", self.of(Map, d), self.pick(KEYS), self.of(Num, d)),
            3 => format!("(dissoc {} {})", self.of(Map, d), self.pick(KEYS)),
            4 => format!("(merge {} {})", self.of(Map, d), self.of(Map, d)),
            5 => format!("(update {} {} {})", self.of(Map, d), self.pick(KEYS), self.func(&[Num], Num, d)),
            6 => format!("(merge-with {} {} {})", self.func(&[Num, Num], Num, d), self.of(Map, d), self.of(Map, d)),
            7 => format!("(select-keys {} [{} {}])", self.of(Map, d), self.pick(KEYS), self.pick(KEYS)),
            8 => format!("(zipmap [\"b\" \"x\" \"a\"] {})", self.of(Nums, d)),
            9 => format!("{{\"x\" {} \"a\" {}}}", self.of(Num, d), self.of(Num, d)),
            10 => {
                let (k, m) = (self.pick(KEYS), self.of(Map, d));
                self.with(&[Str, Num], |w, n| {
                    format!("(into {{}} (map (fn [[{} {}]] [{k} {}]) {m}))", n[0], n[1], w.of(Num, d))
                })
            }
            11 => {
                let m = self.of(Map, d);
                self.with(&[Str, Num], |w, n| {
                    format!("(into {{}} (for [[{} {}] {m} :when {}] [{} {}]))", n[0], n[1], w.of(Truth, d), n[0], w.of(Num, d))
                })
            }
            12 => format!("(get-in (assoc-in {{}} [\"p\" \"q\"] {}) [\"p\" \"q\"])", self.of(Map, d)),
            // Other keys could make it more than eight, which come in another order.
            13 => format!("(select-keys (frequencies {}) [{}])", self.of(Strs, d), KEYS.join(" ")),
            _ => format!("(get (update-in {{\"p\" {}}} [\"p\"] assoc \"y\" {}) \"p\")", self.of(Map, d), self.of(Num, d)),
        }
    }
}
