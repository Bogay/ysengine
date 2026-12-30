//! `defkernel` must give exactly what the function gives. With `check_calls` on, a kernel runs
//! both and errors when they differ; these tests call many functions with many arguments.

use gay_ys::Runtime;
use gay_ys::kernel::check_calls;
use gay_ys::value::Value;

/// Functions like a game's, each with the number of arguments it takes.
const FUNCTIONS: &[(&str, usize)] = &[
    ("(defkernel f [v k] (some (fn [i] (let [n (if (< i 2) i nil)] (and n (> (get v n) 1)))) k))", 2),
    ("(defkernel f [a b] [(let [x (if (< a b) a nil)] (and x (+ x 1))) (let [x (if (< a b) (> a 1) nil)] (or x b))])", 2),
    ("(defkernel f [v] (reduce (fn [m x] (or (and m (< m x) m) x)) nil v))", 1),
    ("(defkernel f [a b] (+ (* a 2) (- b 1)))", 2),
    ("(defkernel f [a b] [(+ (* a a 2) b) (- (* a a -2) b)])", 2),
    ("(defkernel f [a b] [(+ 9007199254740991 a) (- -9007199254740992 1)])", 2),
    ("(defkernel f [a b] (* (reduce (fn [s x] (+ s s 1)) a (range 60)) b))", 2),
    ("(defkernel f [v] (mapv (fn [x] (some (fn [y] (if (> y x) y nil)) v)) v))", 1),
    ("(defkernel f [v] (reduce (fn [s x] (+ s (reduce (fn [t y] (+ t s y)) x v))) 0.0 v))", 1),
    ("(defkernel f [a b] (add+ a (mul+ b b)))", 2),
    ("(defkernel f [a b] [(/ a b) (quot a b) (rem a b) (mod a b)])", 2),
    ("(defkernel f [a b] [(max a b) (min a b) (max a b 1) (- a) (abs b)])", 2),
    ("(defkernel f [a b] [(< a b) (> a b) (<= a b) (>= a b) (== a b) (= a b) (not= a b)])", 2),
    ("(defkernel f [a b] [(zero? a) (pos? a) (neg? a) (int b) (round b) (floor b) (clojure.math/ceil a)])", 2),
    ("(defkernel f [a] [(even? a) (odd? a) (inc a) (dec a)])", 1),
    ("(defkernel f [a] [(nil? a) (number? a) (int? a) (float? a) (map? a) (vector? a) (string? a) (not a) (boolean a)])", 1),
    ("(defkernel f [a b] (if (< a b) a (if b [a b] nil)))", 2),
    ("(defkernel f [a b] (or a b))", 2),
    ("(defkernel f [a b] (and a b))", 2),
    ("(defkernel f [v] (let [l (sqrt (+ (* (get+ v 'x) (get+ v 'x)) (* (get+ v 'y) (get+ v 'y))))] {\"x\" (/ (get+ v 'x) l) \"y\" (/ (get+ v 'y) l)}))", 1),
    ("(defkernel f [v] (assoc v \"x\" (+ (get+ v 'x) 1)))", 1),
    ("(defkernel f [v k] (get+ (assoc v \"x\" k) 'x))", 2),
    ("(defkernel f [v k] (get+ (assoc v :x k) 'x))", 2),
    ("(defkernel f [v k] (get+ v k))", 2),
    ("(defkernel f [v k] (get v k))", 2),
    ("(defkernel f [v k] (nth v k))", 2),
    ("(defkernel f [v k] (nth v k 7))", 2),
    ("(defkernel f [v k] (get v k 7))", 2),
    ("(defkernel f [v] (get v \"x\" 7))", 1),
    ("(defkernel f [v k] (contains? v k))", 2),
    ("(defkernel f [v k] (get [10 20 30] k))", 2),
    ("(defkernel f [v k] (nth [10 k 30] k))", 2),
    ("(defkernel f [v] [(first v) (second v) (last v) (count v) (empty? v)])", 1),
    ("(defkernel f [v] (let [[a b c] v] (* (+ a b) c)))", 1),
    ("(defkernel f [v] (reduce + 0 v))", 1),
    ("(defkernel f [v] (reduce (fn [a x] (max a (* x 2))) 0.0 v))", 1),
    ("(defkernel f [v] (reduce (fn [[lo hi] x] [(min lo x) (max hi x)]) [1000 -1000] v))", 1),
    ("(defkernel f [v] (reduce (fn [best x] (if (or (nil? best) (< x best)) x best)) nil v))", 1),
    ("(defkernel f [v] (reduce (fn [best x] (if (or (nil? best) (< (first x) (first best))) x best)) nil v))", 1),
    ("(defkernel f [v] (reduce (fn [[d best] x] (let [e (abs (- (get+ x 'x) 3))] (if (< e d) [e x] [d best]))) [100 nil] v))", 1),
    ("(defkernel f [v] (reduce (fn [n x] (if x (inc n) n)) 0 v))", 1),
    ("(defkernel f [v] (reduce (fn [a x] (if (= x 0) false a)) true v))", 1),
    ("(defkernel f [v] (mapv (fn [x] (* x 2)) v))", 1),
    ("(defkernel f [v] (map (fn [x] [x (+ x 0.5)]) v))", 1),
    ("(defkernel f [v] (map-indexed (fn [i x] {\"i\" i \"x\" x}) v))", 1),
    ("(defkernel f [v] (filter pos? v))", 1),
    ("(defkernel f [v] (filterv (fn [x] (= x 1)) v))", 1),
    ("(defkernel f [v] (remove nil? v))", 1),
    ("(defkernel f [v] (keep (fn [x] (if (number? x) (* x x) nil)) v))", 1),
    ("(defkernel f [v] (mapcat (fn [x] (if x [x x] [])) v))", 1),
    ("(defkernel f [v] (vec (for [x v :when (number? x) k [1 2]] (* x k))))", 1),
    ("(defkernel f [v] (some (fn [x] (if (number? x) (> x 2) false)) v))", 1),
    ("(defkernel f [v] (some (fn [x] (if (= x 1) \"one\" nil)) v))", 1),
    ("(defkernel f [v] [(every? number? v) (not-any? nil? v)])", 1),
    ("(defkernel f [v] (apply max v))", 1),
    ("(defkernel f [v] (apply min 3 v))", 1),
    ("(defkernel f [v] (apply + (map (fn [x] (* x x)) v)))", 1),
    ("(defkernel f [v w] (mapv (fn [a b] (- a b)) v w))", 2),
    ("(defkernel f [n] (reduce + 0 (map (fn [i] (* i i)) (range n))))", 1),
    ("(defkernel f [a n] (mapv (fn [i] (+ a i)) (range 1 n)))", 2),
    ("(defkernel f [v x] (conj v x))", 2),
    ("(defkernel f [v x] (assoc v 1 x))", 2),
    ("(defkernel f [v x] (assoc v x 1))", 2),
    ("(defkernel f [v x] (update v \"x\" + x))", 2),
    ("(defkernel f [v x] (assoc-in v [\"pos\" \"x\"] x))", 2),
    ("(defkernel f [v x] (get-in v [\"pos\" \"x\"]))", 2),
    ("(defkernel f [v x] (merge v {\"x\" x}))", 2),
    ("(defkernel f [v x] (merge v {}))", 2),
    ("(defkernel f [a b] (if (> a b) (throw (ex-info \"no\" {})) (* a b)))", 2),
    ("(defkernel f [a b] (let [g (fn [x] (+ x a))] (g (g b))))", 2),
    ("(defkernel f [a b] (let [g (partial + a 1)] (g b)))", 2),
    ("(defkernel f [a b] (concat [a] [b 1]))", 2),
    ("(defkernel f [v x] (concat v [x]))", 2),
    ("(defkernel f [a & more] (if more (first more) a))", 3),
    ("(defkernel f [a b] (clojure.math/atan2 a b))", 2),
    ("(defkernel f [a b] (pow a 2))", 2),
    ("(defkernel f [a b] (= [a b] [1 2]))", 2),
    ("(defkernel f [a b] (= a \"ab\"))", 2),
    ("(defkernel f [a b] (gay.v3/add a b))", 2),
    ("(defkernel f [a b] (gay.v3/sub a b))", 2),
    ("(defkernel f [a b] (gay.v3/mul a b))", 2),
    ("(defkernel f [a k] (gay.v3/scale a k))", 2),
    ("(defkernel f [a k] (gay.v3/lerp a [1 2 3] k))", 2),
    ("(defkernel f [a b] (gay.v3/cross a b))", 2),
    ("(defkernel f [a b] [(gay.v3/dot a b) (gay.v3/len a) (gay.v3/dist a b)])", 2),
    ("(defkernel f [a b] [(gay.v3/norm a) (gay.v3/neg b)])", 2),
    ("(defkernel f [a r] (gay.m4/compose a r 2))", 2),
    ("(defkernel f [a r] (gay.m4/mul (gay.m4/compose a r [1 2 3]) (gay.m4/compose r nil 1)))", 2),
    ("(defkernel f [a r] (gay.m4/apply (gay.m4/compose a r [1 2 3]) a))", 2),
    ("(defkernel f [a r] (gay.m4/apply-dir (gay.m4/compose a [0 0 0 1] 1.5) r))", 2),
];

/// Arguments: numbers of both kinds, the odd ones, and everything else there is.
const VALUES: &[&str] = &[
    "0", "1", "2", "3", "-1", "-7", "100", "0.0", "-0.0", "1.0", "0.5", "-2.25", "3.75", "1e300",
    "67108864", "67108865", "9007199254740993", "9223372036854775807", "(clojure.math/sqrt -1)", "(* 1e308 10)",
    "nil", "true", "false", "\"ab\"", "\"\"", "\"x\"", ":x", "'x", "[]", "[1 2 3]", "[1.5 -2.0 0.25]",
    "[0 0 0]", "[0.0 0 1]", "[0.1 0.2 0.3 0.9]", "[nil 1]", "[1 \"a\"]", "[-1 0 5 2 1]", "[true false]",
    "'(1 2 3)", "'()", "'(0.5 0.5)", "[[1 2] [0 5]]", "[{\"x\" 1} {\"x\" 2.5}]", "(range 40)",
    "(map (fn [i] (* i 0.5)) (range 5))",
    "{}", "{\"x\" 1 \"y\" 2}", "{\"x\" 1.5 \"y\" -2.0 \"pos\" {\"x\" 4 \"y\" 0}}", "{:x 3 :y 4}",
    "{'x 5 \"x\" 6 :x 7 \"y\" 1}", "{0 1 1 2 2 3}", "{\"x\" nil \"y\" 1}", "#{1 2}",
    "(into {} (map (fn [i] [(str \"k\" i) i]) (range 40)))",
];

/// What the front end makes of a `defkernel`.
fn source(code: &str) -> String {
    code.replace("(defkernel f ", "(defn f {:kernel true} ").replace("(defkernel k ", "(defn k {:kernel true} ")
}

struct Rng(u64);
impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 20) as usize % n
    }
}

fn is_huge(v: &Value) -> bool {
    match v {
        Value::Int(i) => i.unsigned_abs() > 1000,
        Value::Float(f) => f.abs() > 1000.0,
        _ => false,
    }
}

/// Call it with checks on; the text of the error when the answers differ.
fn call(rt: &mut Runtime, args: &[Value]) -> Option<String> {
    match rt.call("f", args) {
        Err(e) if e.message.starts_with("the kernel f gave") => Some(e.message),
        _ => None,
    }
}

fn values(rt: &mut Runtime) -> Vec<Value> {
    VALUES.iter().map(|v| rt.load(v).unwrap_or_else(|e| panic!("{v}: {}", e.message))).collect()
}

#[test]
fn a_kernel_gives_what_its_function_gives() {
    check_calls(true);
    let mut rt = Runtime::new();
    let values = values(&mut rt);
    let mut bad = Vec::new();
    for (code, n) in FUNCTIONS {
        rt.load(&source(code)).unwrap_or_else(|e| panic!("{code}: {}", e.message));
        if let Err(e) = rt.check_kernels() {
            bad.push(format!("{code}\n  {}", e.message));
            continue;
        }
        let mut rng = Rng(88172645463325252);
        let rounds = if *n == 1 { values.len() * 2 } else { values.len() * values.len() };
        for i in 0..rounds {
            let args: Vec<Value> = if *n <= 2 {
                [i % values.len(), i / values.len()][..*n].iter().map(|i| values[i % values.len()].clone()).collect()
            } else {
                (0..*n).map(|_| values[rng.below(values.len())].clone()).collect()
            };
            // A list of 10^18 numbers takes the plain function all the memory there is.
            if code.contains("(range") && args.iter().any(is_huge) {
                continue;
            }
            if let Some(why) = call(&mut rt, &args) {
                bad.push(format!("{code}\n  {why}"));
                break;
            }
        }
    }
    check_calls(false);
    assert!(bad.is_empty(), "{} of {}:\n{}", bad.len(), FUNCTIONS.len(), bad.join("\n\n"));
}

/// Random functions of four arguments: a and b numbers, v a vector, m a map (mostly).
struct Writer {
    rng: Rng,
    names: Vec<&'static str>,
}

impl Writer {
    fn pick<'a>(&mut self, xs: &[&'a str]) -> &'a str {
        xs[self.rng.below(xs.len())]
    }

    fn num(&mut self, deep: usize) -> String {
        if deep == 0 {
            let names: Vec<&str> = self.names.clone();
            return match self.rng.below(8) {
                0 => self.pick(&["0", "1", "2", "-3", "0.0", "0.5", "-1.5", "3.0"]).into(),
                1 => format!("(get+ v {})", self.rng.below(4)),
                2 => format!("(get+ m '{})", self.pick(&["x", "y"])),
                3 => "(count v)".into(),
                4 => "(get m \"x\")".into(),
                _ => self.pick(&names).into(),
            };
        }
        let d = deep - 1;
        match self.rng.below(24) {
            0..=6 => format!(
                "({} {} {})",
                self.pick(&["+", "add+", "-", "sub+", "*", "mul+", "/", "div+", "max", "min", "quot", "rem", "mod"]),
                self.num(d),
                self.num(d)
            ),
            7 => format!("({} {})", self.pick(&["-", "abs", "inc", "dec", "int", "floor", "round", "float", "sqrt"]), self.num(d)),
            8 => format!("(+ {} {} {} {})", self.num(d), self.num(d), self.num(d), self.num(d)),
            9..=11 => format!("(if {} {} {})", self.truth(d), self.num(d), self.num(d)),
            12 => {
                let was = self.names.clone();
                let x = self.num(d);
                self.names.push("p");
                let body = self.num(d);
                self.names = was;
                format!("(let [p {x}] {body})")
            }
            13 => {
                let was = self.names.clone();
                self.names.extend(["s", "x"]);
                let body = self.num(d);
                self.names = was;
                format!("(reduce (fn [s x] {body}) {} {})", self.num(0), self.list(d))
            }
            14 => {
                let was = self.names.clone();
                self.names.extend(["s", "t", "x"]);
                let (p, q) = (self.num(d), self.num(d));
                self.names = was;
                format!("(first (reduce (fn [[s t] x] [{p} {q}]) [{} {}] {}))", self.num(0), self.num(0), self.list(d))
            }
            15 => format!("({} {} {})", self.pick(&["get", "nth", "get+"]), self.list(d), self.num(0)),
            16 => format!("(count {})", self.list(d)),
            17 => format!("({} {})", self.pick(&["first", "second", "last"]), self.list(d)),
            18 => format!("(or {} {})", self.num(d), self.num(d)),
            19 => format!("(get+ {} '{})", self.map(d), self.pick(&["x", "y"])),
            20 => format!("(gay.v3/dot {} {})", self.list(d), self.list(d)),
            21 => format!("(apply + {})", self.list(d)),
            _ => self.num(0),
        }
    }

    fn truth(&mut self, deep: usize) -> String {
        let d = deep.saturating_sub(1);
        match self.rng.below(9) {
            0..=3 => format!("({} {} {})", self.pick(&["<", ">", "<=", ">=", "==", "=", "not="]), self.num(d), self.num(d)),
            4 => format!("(and {} {})", self.leaf_truth(), self.leaf_truth()),
            5 => format!("(or {} {})", self.leaf_truth(), self.leaf_truth()),
            6 => format!("(not {})", self.leaf_truth()),
            7 if deep > 0 => {
                let was = self.names.clone();
                self.names.push("x");
                let body = self.leaf_truth();
                self.names = was;
                format!("({} (fn [x] {body}) {})", self.pick(&["some", "every?", "not-any?"]), self.list(d))
            }
            _ => self.leaf_truth(),
        }
    }

    fn leaf_truth(&mut self) -> String {
        match self.rng.below(5) {
            0 => format!("(nil? {})", self.any()),
            1 => format!("({} {})", self.pick(&["number?", "int?", "zero?", "pos?", "neg?", "even?"]), self.num(0)),
            2 => self.any(),
            _ => format!("({} {} {})", self.pick(&["<", ">", "="]), self.num(0), self.num(0)),
        }
    }

    fn any(&mut self) -> String {
        self.pick(&["a", "b", "v", "m", "(get+ m 'x)", "(get m \"z\")", "(get+ v 1)", "(get+ v 9)", "(first v)"]).into()
    }

    fn list(&mut self, deep: usize) -> String {
        if deep == 0 {
            return self.pick(&["v", "v", "[1 2 3]", "[a b]", "[a b 0.5]", "(range 3)", "(get+ m 'v)"]).into();
        }
        let d = deep - 1;
        match self.rng.below(12) {
            0..=2 => {
                let f = self.pick(&["map", "mapv"]);
                let was = self.names.clone();
                self.names.push("x");
                let body = self.num(d);
                self.names = was;
                format!("({f} (fn [x] {body}) {})", self.list(d))
            }
            3 => {
                let f = self.pick(&["filter", "filterv", "remove"]);
                let was = self.names.clone();
                self.names.push("x");
                let body = self.truth(d);
                self.names = was;
                format!("({f} (fn [x] {body}) {})", self.list(d))
            }
            4 => {
                let was = self.names.clone();
                self.names.push("x");
                let (c, body) = (self.truth(d), self.num(d));
                self.names = was;
                format!("(for [x {} :when {c}] {body})", self.list(d))
            }
            5 => format!("[{} {} {}]", self.num(d), self.num(d), self.num(d)),
            6 => format!("(if {} {} {})", self.truth(d), self.list(d), self.list(d)),
            7 => format!("(gay.v3/{} {} {})", self.pick(&["add", "sub", "cross"]), self.list(d), self.list(d)),
            8 => format!("(gay.v3/norm {})", self.list(d)),
            9 => format!("(concat {} {})", self.list(d), self.list(d)),
            10 => {
                let was = self.names.clone();
                self.names.push("i");
                self.names.push("x");
                let body = self.num(d);
                self.names = was;
                format!("(map-indexed (fn [i x] {body}) {})", self.list(d))
            }
            _ => self.list(0),
        }
    }

    fn map(&mut self, deep: usize) -> String {
        if deep == 0 {
            return "m".into();
        }
        let d = deep - 1;
        match self.rng.below(5) {
            0 => format!("{{\"x\" {} \"y\" {}}}", self.num(d), self.num(d)),
            1 | 2 => format!("(assoc {} {} {})", self.map(d), self.pick(&["\"x\"", "\"z\"", ":x"]), self.num(d)),
            3 => format!("(if {} {} {})", self.truth(d), self.map(d), self.map(d)),
            _ => "m".into(),
        }
    }
}

#[test]
fn random_functions_agree() {
    check_calls(true);
    let programs = std::env::var("GAY_KERNEL_PROGRAMS").ok().and_then(|n| n.parse().ok()).unwrap_or(1500);
    let seed = std::env::var("GAY_KERNEL_SEED").ok().and_then(|n| n.parse().ok()).unwrap_or(1u64);
    let mut rt = Runtime::new();
    let odd = values(&mut rt);
    let mut read = |xs: &[&str]| -> Vec<Value> { xs.iter().map(|x| rt.load(x).ok().unwrap()).collect() };
    let nums = read(&["0", "1", "2", "-3", "0.0", "-0.0", "0.5", "-1.5", "7.25", "3.0"]);
    let vecs = read(&["[]", "[1 2 3]", "[0.5 1.5 -2.0]", "[1 0.5 2 -4.0]", "[0 0 0]", "[2.0]", "'(1.0 2.0 3.0)", "[nil 1 2]"]);
    let maps = read(&[
        "{\"x\" 1.5 \"y\" 2.5 \"v\" [1.0 2.0 3.0]}",
        "{\"x\" 1 \"y\" -2 \"v\" []}",
        "{:x 1.0 :y 2}",
        "{\"y\" 0.0}",
        "{'x 2 \"x\" 3.5 :x 4}",
    ]);
    let (mut bad, mut compiled) = (Vec::new(), 0);
    let (mut calls, mut fell_back) = (0, 0);
    let mut w = Writer { rng: Rng(0x9E3779B97F4A7C15 ^ (seed << 8)), names: vec!["a", "b"] };
    for _ in 0..programs {
        let deep = 1 + w.rng.below(4);
        let body = match w.rng.below(4) {
            0 => w.num(deep),
            1 => w.list(deep),
            2 => w.map(deep),
            _ => format!("[{} {}]", w.truth(deep), w.num(deep)),
        };
        let code = format!("(defkernel f [a b v m] {body})");
        rt.load(&source(&code)).unwrap_or_else(|e| panic!("{code}: {}", e.message));
        if rt.check_kernels().is_err() {
            continue;
        }
        compiled += 1;
        for i in 0..40 {
            let mut args = [&nums, &nums, &vecs, &maps].map(|xs| xs[w.rng.below(xs.len())].clone());
            if i % 5 == 0 {
                args[w.rng.below(4)] = odd[w.rng.below(odd.len())].clone();
            }
            if let Some(why) = call(&mut rt, &args) {
                bad.push(format!("{code}\n  {why}"));
                break;
            }
        }
        let k = &rt.kernel_reports()[0];
        calls += k.calls;
        fell_back += k.fell_back;
    }
    check_calls(false);
    // Most of the arguments are what a game would give, so most calls stay in the kernel.
    assert!(fell_back * 2 < calls, "{fell_back} of {calls} calls fell back to the function");
    assert!(compiled * 3 > programs * 2, "only {compiled} of {programs} random functions could be kernels");
    let first: Vec<_> = { bad.sort_by_key(String::len); bad.iter().take(8).cloned().collect() };
    assert!(bad.is_empty(), "{} of {compiled}:\n{}", bad.len(), first.join("\n\n"));
}

fn error(rt: &mut Runtime, code: &str) -> String {
    rt.load(&source(code)).unwrap_or_else(|e| panic!("{code}: {}", e.message));
    rt.check_kernels().expect_err(code).message
}

/// What can't be a kernel is a mistake `check_kernels` finds, with the function's name.
#[test]
fn what_a_kernel_cannot_do_is_an_error_at_load() {
    let mut rt = Runtime::new();
    for (code, says) in [
        ("(defkernel k [a] (str a))", "k can't be a kernel: it can't use str"),
        ("(defkernel k [a] (swap! a inc))", "k can't be a kernel: it can't use swap!"),
        ("(defkernel k [f] (f 1))", "it can't call a function it gets as an argument"),
        ("(defkernel k [a] (loop [i 0] (if (< i 3) (recur (inc i)) i)))", "it can't have loop/recur"),
        ("(defkernel k [a] (try a (catch Exception e 1)))", "it can't have try/catch"),
        ("(defkernel k [a & more] (if more (str more) a))", "it can't use str"),
        ("(defkernel k [a] (fn [x] x))", "it can't give back a function"),
        ("(defn up [n] (if (< n 1) 0 (up (- n 1)))) (defkernel k [a] (up a))", "calls go too deep in up: it can't call itself"),
    ] {
        let e = error(&mut rt, code);
        assert!(e.contains(says) && e.starts_with("k can't be a kernel: "), "{code}: {e}");
    }
}

/// A kernel follows the functions and values it was made from when they are defined again.
#[test]
fn a_kernel_follows_what_it_calls() {
    let mut rt = Runtime::new();
    let x = [Value::Float(2.5)];
    rt.load(&source("(def k0 10.0) (defn twice [a] (* a 2)) (defkernel k [a] (+ k0 (twice a)))")).ok().unwrap();
    assert_eq!(rt.call("k", &x).ok(), Some(Value::Float(15.0)));
    rt.load("(defn twice [a] (* a 20))").ok().unwrap();
    assert_eq!(rt.call("k", &x).ok(), Some(Value::Float(60.0)));
    rt.load("(def k0 1.0)").ok().unwrap();
    assert_eq!(rt.call("k", &x).ok(), Some(Value::Float(51.0)));
    // A new version that can't be in a kernel is a mistake now.
    rt.load("(defn twice [a] (* a (count (str a))))").ok().unwrap();
    assert!(rt.check_kernels().is_err());
}

/// Calls whose numbers a kernel can't hold are counted, so that a slow kernel can be found.
#[test]
fn calls_the_plain_function_answers_are_counted() {
    let mut rt = Runtime::new();
    rt.load(&source("(defkernel k [a b] (/ a b))")).ok().unwrap();
    for (a, b) in [(1.0, 2.0), (3.0, 4.0), (1.0, 0.0)] {
        let _ = rt.call("k", &[Value::Float(a), Value::Float(b)]);
    }
    let r = &rt.kernel_reports()[0];
    assert_eq!((r.name.as_str(), r.calls, r.fell_back), ("k", 3, 1));
}

/// A call with a wrong number of arguments gives the function's error.
#[test]
fn a_wrong_number_of_arguments_is_the_functions_error() {
    let mut rt = Runtime::new();
    rt.load(&source("(defkernel k [a] (+ a 1))")).ok().unwrap();
    assert_eq!(rt.load("(k 1 2)").unwrap_err().message, "wrong number of args (2) passed to k");
}

/// A whole number can need more steps than there may be: the game goes on without the kernel.
#[test]
fn a_kernel_too_long_for_whole_numbers_leaves_them_to_its_function() {
    let mut rt = Runtime::new();
    let code = "(defkernel k [a b] (reduce (fn [s i] (- (* s b) i)) a (vec (for [i (range 60) j (range 60) k (range 6)] 1))))";
    rt.load(&source(code)).ok().unwrap();
    rt.check_kernels().unwrap_or_else(|e| panic!("{}", e.message));
    let float = rt.call("k", &[Value::Float(2.0), Value::Float(1.0)]).ok();
    assert_eq!(float, Some(Value::Float(2.0 - 21600.0)));
    for _ in 0..2 {
        let whole = rt.call("k", &[Value::Int(2), Value::Int(1)]).unwrap_or_else(|e| panic!("{}", e.message));
        assert_eq!(whole, Value::Int(2 - 21600));
    }
    assert_eq!(rt.kernel_reports()[0].fell_back, 2);
}

/// Working out calls with known arguments counts against the time limit.
#[test]
fn a_kernel_that_takes_forever_to_compile_is_stopped() {
    let mut rt = Runtime::new();
    let code = "(defn up [n] (if (< n 1) 1 (+ (up (- n 1)) (up (- n 1))))) (defkernel k [a] (+ a (up 60)))";
    rt.load(&source(code)).ok().unwrap();
    assert!(gay_ys::eval::with_time_limit(200.0, || rt.check_kernels()).is_err());
}
