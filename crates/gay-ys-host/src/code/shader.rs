//! defshader bodies for the analysis: the calls in them are checked against
//! the prelude's `sh-known-names` (crates/gay-core/prelude/90-shader.ys),
//! `Math/` names and the project's `defshader-fn`s (lint rule
//! unknown-shader-fn), since WGSL has no other functions.

use super::*;

impl Walker<'_> {
    /// `defshader name(args): body` and the like: note the calls in the
    /// body (checked against the shader's known calls by the project) and
    /// the name a `defshader-fn` defines.
    pub(super) fn shader_form(&mut self, head: &str, f: &[Value]) {
        if head == "defshader-fn"
            && let Some(Value::List(sig)) = f.get(1)
            && let Some(n) = sig.as_slice().first().and_then(Value::as_sym)
        {
            self.info.shader_fns.push(n.to_string());
        }
        let saved = self.pos;
        for x in f.iter().skip(2) {
            self.shader_calls(x);
        }
        self.pos = saved;
    }

    fn shader_calls(&mut self, v: &Value) {
        match v {
            Value::Vec(xs) => xs.iter().for_each(|x| self.shader_calls(x)),
            Value::List(l) => {
                let saved = self.pos;
                if let Some(&p) = self.at.get(&(Rc::as_ptr(&l.items) as usize)) {
                    self.pos = p;
                }
                let f = l.as_slice();
                match f.first() {
                    Some(Value::Sym(h)) if &**h == "quote" => {}
                    Some(Value::Sym(h)) => {
                        let h = h.to_string();
                        let (line, col, end) = self.find(&h);
                        let line = self.here(line);
                        // A reduce's fn: its parameters are not calls.
                        let skip = if h == "fn" { 2 } else { 1 };
                        self.info.shader_calls.push((h, line, col, end));
                        f.iter().skip(skip).for_each(|x| self.shader_calls(x));
                    }
                    _ => f.iter().for_each(|x| self.shader_calls(x)),
                }
                self.pos = saved;
            }
            _ => {}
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
        let fns: HashSet<&str> = std::iter::once(&self.prelude).chain(self.files.iter().map(|(_, i)| i)).flat_map(|i| i.shader_fns.iter().map(String::as_str)).collect();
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
