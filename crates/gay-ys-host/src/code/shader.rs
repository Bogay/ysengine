//! defshader bodies for the analysis: the calls in them are checked against
//! the prelude's `sh-known-names` (crates/gay-core/prelude/90-shader.ys),
//! `Math/` names and the project's `defshader-fn`s (lint rule
//! unknown-shader-fn), since WGSL has no other functions. The bodies are
//! kept as `Form`s too, for the reads browsers refuse (code/shader_flow.rs).

use super::read::Walker;
use super::*;
use gay_ys::value::Value;

/// A form of a shader's body, with where its calls are written.
#[derive(Debug)]
pub(super) enum Form {
    Name(String),
    Vec(Vec<Form>),
    Call(Call),
    /// A number, a string, a keyword or a quoted name.
    Plain,
}

#[derive(Debug)]
pub(super) struct Call {
    pub op: String,
    pub args: Vec<Form>,
    /// Its line, first and last column.
    pub at: (u32, u32, u32),
}

/// A `defshader`, `defshader-vertex` or `defshader-fn`.
#[derive(Debug)]
pub(super) struct Shader {
    pub head: String,
    pub name: String,
    pub args: Vec<String>,
    pub body: Vec<Form>,
}

impl Walker<'_> {
    /// `defshader name(args): body` and the like: note the calls in the
    /// body (checked against the shader's known calls by the project) and
    /// the name a `defshader-fn` defines.
    pub(super) fn shader_form(&mut self, head: &str, f: &[Value]) {
        let sig: Vec<String> = match f.get(1) {
            Some(Value::List(sig)) => sig.as_slice().iter().filter_map(Value::as_sym).map(str::to_string).collect(),
            _ => Vec::new(),
        };
        let saved = self.pos;
        let body = f.iter().skip(2).map(|x| self.shader_body(x)).collect();
        self.pos = saved;
        if let Some((name, args)) = sig.split_first() {
            self.info.shaders.push(Shader { head: head.to_string(), name: name.clone(), args: args.to_vec(), body });
        }
    }

    /// v as a `Form`, its calls noted in `shader_calls`.
    fn shader_body(&mut self, v: &Value) -> Form {
        match v {
            Value::Sym(n) => Form::Name(n.to_string()),
            Value::Vec(xs) => Form::Vec(xs.iter().map(|x| self.shader_body(x)).collect()),
            Value::List(l) => {
                let saved = self.pos;
                if let Some(&p) = self.at.get(&(Rc::as_ptr(&l.items) as usize)) {
                    self.pos = p;
                }
                let f = l.as_slice();
                let form = match f.first() {
                    Some(Value::Sym(h)) if &**h == "quote" => Form::Plain,
                    Some(Value::Sym(h)) => {
                        let op = h.to_string();
                        let (line, col, end) = self.find(&op);
                        let at = (self.here(line), col, end);
                        self.info.shader_calls.push((op.clone(), at.0, col, end));
                        // A reduce's fn: its parameters are not calls.
                        let args = match f.get(1) {
                            Some(Value::Vec(ps)) if op == "fn" => {
                                let ps = ps.iter().filter_map(Value::as_sym).map(|p| Form::Name(p.to_string())).collect();
                                std::iter::once(Form::Vec(ps)).chain(f.iter().skip(2).map(|x| self.shader_body(x))).collect()
                            }
                            _ => f.iter().skip(1).map(|x| self.shader_body(x)).collect(),
                        };
                        Form::Call(Call { op, args, at })
                    }
                    _ => Form::Vec(f.iter().map(|x| self.shader_body(x)).collect()),
                };
                self.pos = saved;
                form
            }
            _ => Form::Plain,
        }
    }
}

impl Project {
    /// Calls in defshader bodies that are neither a shader's known calls
    /// (the prelude's `sh-known-names`), a `Math/` name nor a defshader-fn:
    /// WGSL has no such function, so the shader fails and its draws fall back.
    pub(super) fn shader_problems(&self, path: &str, info: &FileInfo) -> Vec<Problem> {
        let known = &self.prelude.shader_known;
        if known.is_empty() {
            return Vec::new();
        }
        let fns: HashSet<&str> = std::iter::once(&self.prelude).chain(self.files.iter().map(|(_, i)| i)).flat_map(|i| i.shaders.iter()).filter(|s| s.head == "defshader-fn").map(|s| s.name.as_str()).collect();
        info.shader_calls
            .iter()
            .filter(|(n, ..)| !n.starts_with("Math/") && !known.contains(n) && !fns.contains(n.as_str()))
            .map(|(n, line, col, end)| Problem {
                file: path.to_string(),
                line: *line,
                col: *col,
                end: *end,
                severity: "error",
                kind: "unknown",
                msg: format!("{n} in a defshader is not a WGSL built-in or a defshader-fn, so the shader fails and its draws fall back to the built-in shader"),
                rule: "unknown-shader-fn",
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRE: &str = "defn clamp(x lo hi): max(lo min(hi x))\n";

    fn lint(files: &[(&str, &str)], prelude: &str) -> Vec<Json> {
        let src: Vec<(String, String)> = files.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        request(&json!({"op": "lint"}), &src, prelude).unwrap()["problems"].as_array().unwrap().clone()
    }

    #[test]
    fn shader_bodies_call_only_what_wgsl_has() {
        let pre = format!("{}defmacro defshader [sig & body]: nil\ndefmacro defshader-fn [sig & body]: nil\nsh-known-names =: |\n  let get+ vec2 vec4 sin mix add+ reduce fn range if lt\n", PRE);
        let main = "!ys-0\ndefshader glow(uv color):\n  a =: reduce(fn([acc i] (acc + vec2(1 if((i < 3) 1 -1)))) vec2(0 0) range(4))\n  =>: vec4(sq(a.x) Math/cos(uv.y) mix(0 1 uv.x) det-sin(uv.x))\n";
        let other = "!ys-0\ndefshader-fn sq(x): sin(x)\n";
        let ps = lint(&[("main.ys", main), ("src/10-fns.ys", other)], &pre);
        let got: Vec<_> = ps.iter().map(|p| (p["rule"].as_str().unwrap(), p["line"].as_u64().unwrap(), p["col"].as_u64().unwrap())).collect();
        assert_eq!(got, [("unknown-shader-fn", 4, 49)], "{ps:?}");
        assert!(ps[0]["msg"].as_str().unwrap().starts_with("det-sin in a defshader"));
        // Without the prelude's list (an old prelude), shader bodies are not checked.
        assert!(lint(&[("main.ys", main), ("src/10-fns.ys", other)], &pre.replace("sh-known-names", "other-names")).is_empty());
    }
}
