//! Reads that WebGPU browsers refuse in a shader (lint rule
//! shader-branch-read). An image read or a derivative compares a pixel with
//! its neighbours, so WGSL allows it only where all pixels run the same code.
//! Chrome (Tint) checks that; naga, which the desktop and WebGL2 go through,
//! does not. This follows a shader the way
//! crates/gay-core/prelude/90-shader.ys compiles it: an `if` or `cond` is a
//! `select`, which runs both sides, but at the end of a `reduce` fn it is a
//! WGSL `if`; a loop that some pixels leave early is a branch too; and a
//! `defshader-fn` is inlined at each call.

use super::shader::{Call, Form, Shader};
use super::*;

/// The inputs that differ from pixel to pixel. Any other free name is a
/// parameter or the same for the whole draw (`time`, `sun-dir`).
const VARYING: &[&str] = &["uv", "color", "xy", "world-pos", "world-normal", "view-dir", "ambient", "sunlit", "scene-light"];

/// Whether op compares the pixel with its neighbours.
fn needs_neighbours(op: &str) -> bool {
    matches!(op, "image" | "image-repeat" | "sample") || ["fwidth", "dpdx", "dpdy"].iter().any(|d| op.starts_with(d))
}

/// Whether each name in scope differs from pixel to pixel.
type Env = HashMap<String, bool>;

/// What the end of a loop's body does: whether the value it gives, and
/// whether leaving the loop there, differs from pixel to pixel.
#[derive(Clone, Copy, Default)]
struct Tail {
    varies: bool,
    leaves: bool,
}

/// The code being followed.
struct Frame<'a> {
    file: &'a str,
    /// In a shader fn called from a branch: the first refused read in it,
    /// which is the caller's problem.
    called_in_branch: bool,
    read: Option<&'a str>,
}

/// The value of a call of a shader fn varies, and the refused read in it.
type Called<'a> = (bool, Option<&'a str>);

/// File, place, the call there and the read it makes.
type Found<'a> = (&'a str, (u32, u32, u32), &'a str, &'a str);

struct Flow<'a> {
    fns: HashMap<&'a str, (&'a str, &'a Shader)>,
    calling: Vec<&'a str>,
    /// Shader fns already followed, by whether each argument varies and
    /// whether the call is in a branch.
    called: HashMap<(&'a str, Vec<bool>, bool), Called<'a>>,
    found: Vec<Found<'a>>,
}

impl<'a> Flow<'a> {
    /// Whether the last form's value varies. In a branch every value does:
    /// it depends on which pixels got there.
    fn body(&mut self, forms: &'a [Form], env: &Env, branch: bool, fr: &mut Frame<'a>) -> bool {
        forms.iter().fold(branch, |_, f| self.value(f, env, branch, fr))
    }

    fn value(&mut self, f: &'a Form, env: &Env, branch: bool, fr: &mut Frame<'a>) -> bool {
        let varies = match f {
            Form::Plain => false,
            Form::Name(n) => env.get(n).copied().unwrap_or_else(|| VARYING.contains(&n.as_str())),
            Form::Vec(xs) => self.any(xs, env, branch, fr),
            Form::Call(c) => self.call(c, env, branch, fr),
        };
        varies || branch
    }

    fn any(&mut self, xs: &'a [Form], env: &Env, branch: bool, fr: &mut Frame<'a>) -> bool {
        // Every one is followed, also after one that varies.
        xs.iter().filter(|x| self.value(x, env, branch, fr)).count() > 0
    }

    fn call(&mut self, c: &'a Call, env: &Env, branch: bool, fr: &mut Frame<'a>) -> bool {
        match c.op.as_str() {
            "let" => {
                let env = self.bind(c, env, branch, fr);
                self.body(c.args.get(1..).unwrap_or_default(), &env, branch, fr)
            }
            "do" => self.body(&c.args, env, branch, fr),
            "param" => c.args.iter().any(|a| matches!(a, Form::Name(n) if n == "each")),
            "reduce" => self.reduce(c, env, branch, fr),
            op if self.fns.contains_key(op) => {
                let args: Vec<bool> = c.args.iter().map(|a| self.value(a, env, branch, fr)).collect();
                let (varies, read) = self.shader_fn(op, args, branch);
                if let Some(read) = read {
                    self.refuse(c, read, fr);
                }
                varies
            }
            op => {
                let varies = self.any(&c.args, env, branch, fr);
                if needs_neighbours(op) && branch {
                    self.refuse(c, op, fr);
                }
                varies || needs_neighbours(op)
            }
        }
    }

    fn refuse(&mut self, c: &'a Call, read: &'a str, fr: &mut Frame<'a>) {
        if fr.called_in_branch {
            fr.read.get_or_insert(read);
        } else {
            self.found.push((fr.file, c.at, &c.op, read));
        }
    }

    /// env with a let's names.
    fn bind(&mut self, c: &'a Call, env: &Env, branch: bool, fr: &mut Frame<'a>) -> Env {
        let mut env = env.clone();
        if let Some(Form::Vec(kvs)) = c.args.first() {
            for [name, value] in kvs.as_chunks::<2>().0 {
                let varies = self.value(value, &env, branch, fr);
                if let Form::Name(n) = name {
                    env.insert(n.clone(), varies);
                }
            }
        }
        env
    }

    fn shader_fn(&mut self, name: &str, args: Vec<bool>, branch: bool) -> Called<'a> {
        let Some((&name, &(file, f))) = self.fns.get_key_value(name) else { return (true, None) };
        // A shader fn that calls itself doesn't compile.
        if self.calling.contains(&name) {
            return (true, None);
        }
        let key = (name, args, branch);
        if let Some(&r) = self.called.get(&key) {
            return r;
        }
        let env: Env = f.args.iter().cloned().zip(key.1.iter().copied()).collect();
        let mut fr = Frame { file, called_in_branch: branch, read: None };
        self.calling.push(name);
        let varies = self.body(&f.body, &env, branch, &mut fr);
        self.calling.pop();
        self.called.insert(key, (varies, fr.read));
        (varies, fr.read)
    }

    /// `reduce(fn([acc i] ...) start range(n))`: whether what it gives varies.
    fn reduce(&mut self, c: &'a Call, env: &Env, branch: bool, fr: &mut Frame<'a>) -> bool {
        let [Form::Call(f), start, range] = c.args.as_slice() else { return true };
        let Some((Form::Vec(names), body)) = f.args.split_first() else { return true };
        let [Form::Name(acc), Form::Name(i)] = names.as_slice() else { return true };
        let mut acc_varies = self.value(start, env, branch, fr);
        // range-max(n 32) leaves the loop after n rounds.
        let mut inside = self.value(range, env, branch, fr);
        // What a round does to the next one: at most two things can change.
        loop {
            let mut env = env.clone();
            env.insert(acc.clone(), acc_varies);
            env.insert(i.clone(), inside);
            let t = self.tail_of(body, &env, inside, fr);
            if (t.varies && !acc_varies) || (t.leaves && !inside) {
                acc_varies |= t.varies;
                inside |= t.leaves;
            } else {
                return acc_varies || inside;
            }
        }
    }

    fn tail_of(&mut self, forms: &'a [Form], env: &Env, branch: bool, fr: &mut Frame<'a>) -> Tail {
        let Some((last, first)) = forms.split_last() else { return Tail::default() };
        self.body(first, env, branch, fr);
        self.tail(last, env, branch, fr)
    }

    /// The end of a loop's body, where an `if` runs only the side taken.
    fn tail(&mut self, f: &'a Form, env: &Env, branch: bool, fr: &mut Frame<'a>) -> Tail {
        if let Form::Call(c) = f {
            match c.op.as_str() {
                "let" => {
                    let env = self.bind(c, env, branch, fr);
                    return self.tail_of(c.args.get(1..).unwrap_or_default(), &env, branch, fr);
                }
                "do" => return self.tail_of(&c.args, env, branch, fr),
                // A cond is ifs, each in the else of the one before.
                "if" | "cond" => {
                    let mut out = Tail::default();
                    let mut branch = branch;
                    let mut rest = c.args.as_slice();
                    while let [test, then, more @ ..] = rest {
                        branch = self.value(test, env, branch, fr);
                        let t = self.tail(then, env, branch, fr);
                        out = Tail { varies: out.varies || t.varies, leaves: out.leaves || t.leaves };
                        rest = more;
                    }
                    if let [other] = rest {
                        let t = self.tail(other, env, branch, fr);
                        out = Tail { varies: out.varies || t.varies, leaves: out.leaves || t.leaves };
                    }
                    return out;
                }
                "reduced" => {
                    let varies = self.any(&c.args, env, branch, fr);
                    return Tail { varies, leaves: branch };
                }
                _ => {}
            }
        }
        Tail { varies: self.value(f, env, branch, fr), leaves: false }
    }
}

/// The names a form declares with `param(... each)`: each item of a batch
/// has its own value.
fn each_params(f: &Form, out: &mut Env) {
    let xs = match f {
        Form::Vec(xs) => xs,
        Form::Call(c) => &c.args,
        _ => return,
    };
    for kv in xs.windows(2) {
        if let [Form::Name(n), Form::Call(c)] = kv
            && c.op == "param"
            && c.args.iter().any(|a| matches!(a, Form::Name(e) if e == "each"))
        {
            out.insert(n.clone(), true);
        }
    }
    xs.iter().for_each(|x| each_params(x, out));
}

impl Project {
    /// The reads that a WebGPU browser refuses in the project's shaders,
    /// each in the file it is written in.
    pub(super) fn shader_branch_reads(&self) -> Vec<Problem> {
        let files = || std::iter::once((PRELUDE_FILE, &self.prelude)).chain(self.files.iter().map(|(p, i)| (p.as_str(), i)));
        let shaders = |head: &'static str| files().flat_map(|(p, i)| i.shaders.iter().map(move |s| (p, s))).filter(move |(_, s)| s.head == head);
        let mut flow = Flow {
            fns: shaders("defshader-fn").map(|(p, s)| (s.name.as_str(), (p, s))).collect(),
            calling: Vec::new(),
            called: HashMap::new(),
            found: Vec::new(),
        };
        for (file, s) in shaders("defshader") {
            let mut env: Env = s.args.iter().map(|a| (a.clone(), true)).collect();
            // The two parts of a shader share their params.
            for (_, v) in shaders("defshader-vertex").filter(|(_, v)| v.name == s.name) {
                v.body.iter().for_each(|f| each_params(f, &mut env));
            }
            let mut fr = Frame { file, called_in_branch: false, read: None };
            flow.body(&s.body, &env, false, &mut fr);
        }
        flow.found.sort_unstable();
        flow.found.dedup();
        flow.found
            .into_iter()
            .map(|(file, (line, col, end), op, read)| {
                let what = if op == read { op.to_string() } else { format!("{op} (it uses {read})") };
                Problem {
                    file: file.to_string(),
                    line,
                    col,
                    end,
                    severity: "error",
                    kind: "trap",
                    msg: format!("{what} is in a branch that depends on the pixel, where WGSL has no value for it and a browser may refuse the shader (nothing is drawn); read it before the reduce and use the value in the branch"),
                    rule: "shader-branch-read",
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRE: &str = "defmacro defshader [sig & body]: nil\ndefmacro defshader-vertex [sig & body]: nil\ndefmacro defshader-fn [sig & body]: nil\n";

    /// The rule's problems in files, as file, line, column and message.
    fn lint(files: &[(&str, &str)]) -> Vec<(String, u64, u64, String)> {
        let src: Vec<(String, String)> = files.iter().map(|(a, b)| (a.to_string(), format!("!ys-0\n{b}"))).collect();
        let ps = request(&json!({"op": "lint"}), &src, PRE).unwrap()["problems"].as_array().unwrap().clone();
        let text = |p: &Json, k: &str| p[k].as_str().unwrap().to_string();
        ps.iter().filter(|p| p["rule"] == "shader-branch-read").map(|p| (text(p, "file"), p["line"].as_u64().unwrap(), p["col"].as_u64().unwrap(), text(p, "msg"))).collect()
    }

    const NONE: [u64; 0] = [];

    /// The lines with a problem in a shader whose body is this.
    fn lines(body: &str) -> Vec<u64> {
        let body: String = body.lines().map(|l| format!("  {l}\n")).collect();
        lint(&[("main.ys", &format!("defshader s(uv color):\n{body}"))]).into_iter().map(|(_, l, ..)| l - 2).collect()
    }

    #[test]
    fn an_image_read_in_a_branch_by_pixel() {
        // The ground of Eaveline: the river's depth read only where it is wet.
        let ground = "defshader ground(uv color):\n  p =: world-pos.xz\n  river =: marks-at(p).g\n  bed =:\n    reduce _ color.rgb range(1):\n      fn(bare once): if((river > 0.28) (bare * midstream(p)) bare)\n  =>: vec4(bed 1)\n";
        let fns = "defshader-fn marks-at(p): image(\"marks\" (p / 128))\ndefshader-fn midstream(p): smoothstep(0.4 0.9 marks-at((p + 1)).g)\n";
        let got = lint(&[("main.ys", ground), ("src/10-fns.ys", fns)]);
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!((got[0].0.as_str(), got[0].1, got[0].2), ("main.ys", 7, 48));
        assert!(got[0].3.starts_with("midstream (it uses image) is in a branch"), "{}", got[0].3);
        // Read before the branch.
        let fixed = ground.replace("  bed =:", "  deep =: midstream(p)\n  bed =:").replace("(bare * midstream(p))", "(bare * deep)");
        assert_eq!(lint(&[("main.ys", &fixed), ("src/10-fns.ys", fns)]), []);
    }

    #[test]
    fn a_branch_in_a_shader_fn_is_its_own_problem() {
        let fns = "defshader-fn hatch(p k):\n  reduce _ 0 range(2):\n    fn(acc i): if((k > 0.5) (acc + fwidth(p.x)) acc)\n";
        let by = |k: &str| lint(&[("main.ys", &format!("defshader s(uv color):\n  =>: vec4(hatch(uv {k}) 0 0 1)\n")), ("src/10-fns.ys", fns)]);
        let got = by("uv.x");
        assert_eq!(got.iter().map(|g| (g.0.as_str(), g.1)).collect::<Vec<_>>(), [("src/10-fns.ys", 4)]);
        // The same for the whole draw: a param, the time.
        assert_eq!(by("strength"), []);
        assert_eq!(by("time"), []);
    }

    #[test]
    fn what_makes_a_branch() {
        let read = |test: &str| lines(&format!("reduce _ color range(3):\n  fn(acc i): if({test} (acc + image(\"a\" uv)) acc)"));
        assert_eq!(read("(uv.x > 0.5)"), [2]);
        assert_eq!(read("(sunlit > 0.5)"), [2]);
        assert_eq!(read("(acc.r > 0.5)"), [2]);
        assert_eq!(read("(i > 1)"), NONE);
        assert_eq!(read("(snow > 0.5)"), NONE);
        // Elsewhere an if is a select, which runs both sides.
        assert_eq!(lines("if((uv.x > 0.5) image(\"a\" uv) color)"), NONE);
        // One pixel of an image is read anywhere.
        assert_eq!(lines("reduce _ color range(3):\n  fn(acc i): if((uv.x > 0.5) image-pixel(\"a\" uv) acc)"), NONE);
        // A name keeps what it was bound to.
        assert_eq!(lines("k =: uv.x * 2\nm =: snow * 2\nreduce _ color range(1):\n  fn(acc i):\n    cond:\n      (m > 1): image(\"a\" uv)\n      (k > 1): image(\"b\" uv)\n      else: sample(uv)"), [7, 8]);
    }

    #[test]
    fn a_loop_that_some_pixels_leave() {
        let leave = |test: &str| lines(&format!("reduce _ color range(9):\n  fn(acc i):\n    c =: image(\"a\" (uv * i))\n    =>: if({test} reduced(acc) (acc + c))"));
        assert_eq!(leave("(uv.x > 0.5)"), [3]);
        assert_eq!(leave("(acc.a > 0.9)"), [3]);
        assert_eq!(leave("(i > steps)"), NONE);
        let rounds = |n: &str| lines(&format!("reduce _ color range-max({n} 9):\n  fn(acc i): acc + image(\"a\" (uv * i))"));
        assert_eq!(rounds("(uv.x * 9)"), [2]);
        assert_eq!(rounds("steps"), NONE);
    }

    #[test]
    fn params_of_each_item_of_a_batch() {
        let fs = "defshader leaf(uv color):\n  reduce _ color range(1):\n    fn(acc i): if((kind > 0.5) image(\"a\" uv) acc)\n";
        let vs = "defshader-vertex leaf(pos):\n  kind =: param(float each)\n  =>: pos * kind\n";
        assert_eq!(lint(&[("main.ys", fs)]), []);
        assert_eq!(lint(&[("main.ys", &format!("{fs}{vs}"))]).len(), 1);
    }
}
