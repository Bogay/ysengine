//! The app's own `kind: wasm` plugins on a Worker. Cloudflare compiles no
//! WebAssembly at run time, so `gay-server build` puts each module next to
//! this one, and worker.js calls it: these imports are its side of that
//! (`pluginImports` there). A module that traps is an error here, not a trap
//! of this module.
//!
//! A plugin under app.yaml `same-as-game:` comes as its bytes instead and
//! runs on wasmi in here, as in a game.

use base64::Engine;
use gay_guest::{number, Guest, Num, NumType};
use gay_guest_abi::{decode_answer, encode, Val};
use gay_server_core::config::AppConfig;
use gay_server_core::plugins::{one, own, Plugin, Runtime};
use gay_ys::eval::{err, R};
use gay_ys::value::Value;
use serde_json::Value as Json;
use std::rc::Rc;
use std::sync::Arc;

#[link(wasm_import_module = "env")]
unsafe extern "C" {
    /// A new instance of plugin number `plugin` of app.js, or -1.
    fn gs_plugin_new(plugin: u32) -> i32;
    /// Call function number `function` of numbers with the slots at `slots`
    /// (8 bytes each: an i64, or an f64 for the other types); the result
    /// goes in the first one. 0, or 1 when it failed.
    fn gs_plugin_call(instance: i32, function: u32, slots: *mut u64) -> u32;
    /// Call `gay_call(index, ..)` with the bytes at `ptr`; its answer's
    /// bytes, in a buffer from gs_alloc, as `ptr << 32 | len`, or -1.
    fn gs_plugin_data(instance: i32, index: u32, ptr: *const u8, len: usize) -> i64;
    /// What went wrong in the last of the calls above that failed, in the
    /// same form.
    fn gs_plugin_error() -> i64;
    /// The instance isn't used any more.
    fn gs_plugin_drop(instance: i32);
}

/// A buffer worker.js made with gs_alloc and filled.
fn taken(packed: i64) -> Vec<u8> {
    let (ptr, len) = ((packed as u64 >> 32) as usize, (packed as u64 & 0xffff_ffff) as usize);
    crate::take(ptr as *mut u8, len)
}

fn why() -> String {
    // SAFETY: it reads nothing of ours; worker.js hands over a buffer.
    String::from_utf8_lossy(&taken(unsafe { gs_plugin_error() })).into_owned()
}

/// How YS reaches one function.
#[derive(Clone)]
enum Way {
    Direct(Vec<NumType>, NumType),
    Bytes(u32),
}

struct Module {
    name: String,
    /// Its place in app.js `plugins`.
    number: u32,
    ways: Vec<Way>,
}

struct Handle {
    module: Arc<Module>,
    instance: i32,
}

/// The plugins in app.js, with their names taken out of `config.requires`.
pub fn read(app: &Json, config: &mut AppConfig) -> Result<Vec<Plugin>, String> {
    let mut out = Vec::new();
    for (i, p) in app.get("plugins").and_then(Json::as_array).into_iter().flatten().enumerate() {
        let name = crate::text(p.get("name"));
        let bytes = match p.get("wasm").and_then(Json::as_str) {
            Some(b) => base64::engine::general_purpose::STANDARD.decode(b).map_err(|e| format!("{name}.wasm: {e}"))?,
            None => Vec::new(),
        };
        let mut plugin = one(name, crate::text(p.get("yaml")), |_| Ok(bytes))?;
        if let Some(fs) = p.get("functions").and_then(Json::as_array) {
            let ways = fs.iter().map(way).collect::<Option<Vec<_>>>().filter(|w| w.len() == plugin.spec.functions.len());
            let ways = ways.ok_or_else(|| format!("plugin {name}: app.js and gay-server.wasm are of two versions of gay-server; build again"))?;
            plugin.runtime = Some(Arc::new(Loader(Arc::new(Module { name: name.to_string(), number: i as u32, ways }))));
        }
        out.push(plugin);
    }
    own(config, &out)?;
    Ok(out)
}

/// One of app.js's `functions` (gay-server's wasm.rs, `for_workers`).
fn way(f: &Json) -> Option<Way> {
    let ty = |t: &Json| {
        Some(match t.as_str()? {
            "i32" => NumType::I32,
            "i64" => NumType::I64,
            "f32" => NumType::F32,
            "f64" => NumType::F64,
            _ => return None,
        })
    };
    if let Some(i) = f.get("call") {
        return Some(Way::Bytes(u32::try_from(i.as_u64()?).ok()?));
    }
    Some(Way::Direct(f.get("in")?.as_array()?.iter().map(ty).collect::<Option<_>>()?, ty(f.get("out")?)?))
}

struct Loader(Arc<Module>);

impl Runtime for Loader {
    /// `functions` are plugin.yaml's, which `ways` has in the same order.
    fn instance(&self, _functions: &[&str]) -> Result<Rc<dyn Guest>, String> {
        // SAFETY: a number in, a number out.
        match unsafe { gs_plugin_new(self.0.number) } {
            -1 => Err(why()),
            instance => Ok(Rc::new(Handle { module: self.0.clone(), instance })),
        }
    }
}

impl Handle {
    fn fail<T>(&self, what: impl std::fmt::Display) -> R<T> {
        err(format!("plugin {}: {what}", self.module.name))
    }

    fn call_direct(&self, index: usize, params: &[NumType], result: NumType, args: &[Value]) -> R<Value> {
        if args.len() != params.len() {
            return self.fail(format_args!("wants {} arguments, got {}", params.len(), args.len()));
        }
        // One at least, for the result.
        let mut slots = Vec::with_capacity(args.len().max(1));
        for (a, t) in args.iter().zip(params) {
            slots.push(match number(a, *t) {
                Ok(Num::I32(i)) => f64::from(i).to_bits(),
                Ok(Num::I64(i)) => i as u64,
                Ok(Num::F32(x)) => f64::from(x).to_bits(),
                Ok(Num::F64(x)) => x.to_bits(),
                Err(e) => return self.fail(e),
            });
        }
        slots.resize(args.len().max(1), 0);
        // SAFETY: worker.js reads a slot for each of `params` (the same list
        // in app.js) and writes the first.
        if unsafe { gs_plugin_call(self.instance, index as u32, slots.as_mut_ptr()) } != 0 {
            return self.fail(why());
        }
        let x = f64::from_bits(slots[0]);
        Ok(match result {
            NumType::I32 => Num::I32(x as i32),
            NumType::I64 => Num::I64(slots[0] as i64),
            NumType::F32 | NumType::F64 => Num::F64(x),
        }
        .value())
    }

    fn call_bytes(&self, index: u32, args: &[Value]) -> R<Value> {
        let vals = Val::Vec(args.iter().map(gay_guest::to_val).collect::<R<_>>()?);
        let mut buf = Vec::new();
        encode(&vals, &mut buf);
        // SAFETY: worker.js reads buf.len() bytes of buf, and hands over a buffer.
        let packed = unsafe { gs_plugin_data(self.instance, index, buf.as_ptr(), buf.len()) };
        if packed == -1 {
            return self.fail(why());
        }
        match decode_answer(&taken(packed)) {
            Some(Ok(v)) => Ok(gay_guest::from_val(v)),
            Some(Err(msg)) => self.fail(msg),
            None => self.fail("gave back bytes that aren't an answer"),
        }
    }
}

impl Guest for Handle {
    fn call(&self, index: usize, args: &[Value]) -> R<Value> {
        match &self.module.ways[index] {
            Way::Direct(params, result) => self.call_direct(index, params, *result, args),
            Way::Bytes(i) => self.call_bytes(*i, args),
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: a number in.
        unsafe { gs_plugin_drop(self.instance) };
    }
}
