//! PROTOTYPE: shader pipelines kept by content and built on threads, to see
//! whether a hosted game can open without a long frame. Not for merging.
//!
//! `GAY_PIPES` picks how, for a live window (shots and tests are as before):
//! `off` (as before), `reuse` (on this thread, but what didn't change is
//! kept), `lazy` (and only what a frame draws with), `thread` (that, built on
//! threads), `all` (everything, on threads). `GAY_PIPES_THREADS` threads
//! (1), `GAY_PIPES_LOG=1` prints what took how long.
use super::three::pipeline_3d;
use super::*;
use std::collections::HashSet;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Mutex;
use std::time::Instant;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Mode { Off, Reuse, Lazy, Thread, All }

/// What a pipeline is made from: equal keys draw the same, whatever table
/// the shader came from, so a result is never stale (a reload, HDR).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) struct Key {
    pub(super) three: bool,
    /// The hash of the WGSL.
    pub(super) src: u64,
    pub(super) images: bool,
    pub(super) each: bool,
    pub(super) blend: draw::Blend,
    pub(super) cull: draw::Cull,
    pub(super) format: wgpu::TextureFormat,
}

struct Job { key: Key, src: Arc<str>, layout: wgpu::PipelineLayout }

type Modules = Arc<Mutex<HashMap<u64, wgpu::ShaderModule>>>;

pub(super) struct Pipes {
    pub(super) mode: Mode,
    pub(super) log: bool,
    start: Instant,
    made: HashMap<Key, wgpu::RenderPipeline>,
    flying: HashSet<Key>,
    modules: Modules,
    /// Each shader of the last table, with what `compile_shaders` made of it.
    sources: HashMap<String, (serde_json::Value, (Vec<ShaderSource>, Vec<String>))>,
    link: Option<(Sender<Job>, Receiver<(Key, Option<wgpu::RenderPipeline>)>)>,
}

pub(super) fn hash_src(s: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

fn make(device: &wgpu::Device, modules: &Modules, job: &Job) -> wgpu::RenderPipeline {
    let k = &job.key;
    let known = modules.lock().unwrap().get(&k.src).cloned();
    let module = known.unwrap_or_else(|| {
        let m = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("shader"), source: wgpu::ShaderSource::Wgsl(job.src.to_string().into()) });
        modules.lock().unwrap().insert(k.src, m.clone());
        m
    });
    if k.three {
        pipeline_3d(device, &job.layout, &module, k.format, k.blend, k.cull, k.each)
    } else {
        make_pipeline(device, &job.layout, k.format, &module, blend_state(k.blend))
    }
}

impl Pipes {
    pub(super) fn new() -> Self {
        Pipes {
            mode: Mode::Off,
            log: std::env::var_os("GAY_PIPES_LOG").is_some(),
            start: Instant::now(),
            made: HashMap::new(),
            flying: HashSet::new(),
            modules: Default::default(),
            sources: HashMap::new(),
            link: None,
        }
    }

    pub(super) fn live(&mut self) {
        self.mode = match std::env::var("GAY_PIPES").as_deref() {
            Ok("reuse") => Mode::Reuse,
            Ok("lazy") => Mode::Lazy,
            Ok("thread") => Mode::Thread,
            Ok("all") => Mode::All,
            _ => Mode::Off,
        };
    }

    /// `compile_shaders`, but a shader that didn't change isn't checked again.
    pub(super) fn compile(&mut self, shaders: &serde_json::Value) -> (Vec<ShaderSource>, Vec<String>) {
        let mut old = std::mem::take(&mut self.sources);
        let (mut ok, mut problems) = (Vec::new(), Vec::new());
        for (name, info) in shaders.as_object().into_iter().flatten() {
            let r = match old.remove(name) {
                Some((i, r)) if i == *info => r,
                _ => compile_shaders(&serde_json::Value::Object([(name.clone(), info.clone())].into_iter().collect())),
            };
            ok.extend(r.0.iter().cloned());
            problems.extend(r.1.iter().cloned());
            self.sources.insert(name.clone(), (info.clone(), r));
        }
        (ok, problems)
    }

    pub(super) fn on(&self) -> bool { self.mode != Mode::Off }
    /// Build everything a table holds, not only what is drawn with.
    pub(super) fn eager(&self) -> bool { matches!(self.mode, Mode::Reuse | Mode::All) }
    pub(super) fn pending(&self) -> usize { self.flying.len() }
    pub(super) fn get(&self, key: &Key) -> Option<&wgpu::RenderPipeline> { self.made.get(key) }

    pub(super) fn note(&self, what: &str, since: Instant) {
        if self.log {
            eprintln!("[pipes] {:9.3} {:8.2} ms {what}", self.start.elapsed().as_secs_f64(), since.elapsed().as_secs_f64() * 1e3);
        }
    }

    /// Have the pipeline for `key` made, now or on a thread. True when it is there.
    pub(super) fn want(&mut self, device: &wgpu::Device, key: Key, src: &Arc<str>, layout: &wgpu::PipelineLayout) -> bool {
        if self.made.contains_key(&key) {
            return true;
        }
        if self.flying.contains(&key) {
            return false;
        }
        let job = Job { key, src: src.clone(), layout: layout.clone() };
        if !matches!(self.mode, Mode::Thread | Mode::All) {
            let t = Instant::now();
            let p = make(device, &self.modules, &job);
            self.made.insert(key, p);
            self.note(&format!("here {key:?}"), t);
            return true;
        }
        let (log, start, modules) = (self.log, self.start, &self.modules);
        let link = self.link.get_or_insert_with(|| {
            let (tx, jobs) = channel::<Job>();
            let (done, rx) = channel();
            let jobs = Arc::new(Mutex::new(jobs));
            let n = std::env::var("GAY_PIPES_THREADS").ok().and_then(|n| n.parse().ok()).unwrap_or(1usize);
            for i in 0..n {
                let (jobs, done, device, modules) = (jobs.clone(), done.clone(), device.clone(), modules.clone());
                let run = move || loop {
                    let job = jobs.lock().unwrap().recv();
                    let Ok(job) = job else { return };
                    let t = Instant::now();
                    let p = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| make(&device, &modules, &job))).ok();
                    if log {
                        eprintln!("[pipes] {:9.3} {:8.2} ms thread {i} {:?}", start.elapsed().as_secs_f64(), t.elapsed().as_secs_f64() * 1e3, job.key);
                    }
                    if done.send((job.key, p)).is_err() { return }
                };
                std::thread::Builder::new().name("pipelines".into()).spawn(run).expect("a thread");
            }
            (tx, rx)
        });
        if link.0.send(job).is_ok() {
            self.flying.insert(key);
        }
        false
    }

    /// Take what the threads finished. True when there was something.
    pub(super) fn take(&mut self) -> bool {
        let mut any = false;
        while let Some((k, p)) = self.link.as_ref().and_then(|(_, rx)| rx.try_recv().ok()) {
            self.flying.remove(&k);
            any = true;
            if let Some(p) = p {
                self.made.insert(k, p);
            }
        }
        any
    }
}

impl Gpu {
    /// Pipelines still being built: the frame shows stand-ins for them.
    pub fn pipelines_pending(&self) -> usize { self.pipes.pending() }

    pub(super) fn key_2d(&self, shader: u32, blend: draw::Blend) -> Key {
        Key { three: false, src: self.wgsl_ids[shader as usize], images: self.shader_images.contains_key(&shader), each: false, blend, cull: draw::Cull::None, format: self.draw_format }
    }

    /// Is `shader` one whose pipelines `pipes` holds?
    pub(super) fn piped(&self, shader: u32) -> bool {
        self.pipes.on() && shader != 0 && shader < BLOOM_SHADER
    }

    pub(super) fn want_2d(&mut self, shader: u32, blend: draw::Blend) -> bool {
        let key = self.key_2d(shader, blend);
        let layout = if key.images { &self.image_pipeline_layout } else { &self.pipeline_layout };
        let src = &self.pipeline_wgsl[shader as usize];
        if self.pipes.get(&key).is_some() {
            return true;
        }
        self.pipes.want(&self.device, key, &Arc::from(src.as_str()), layout)
    }

    /// `prepare_3d`'s shader part: the pipelines of `wanted` (and of every
    /// shader, when eager), put in `Three::culled` once there.
    pub(super) fn want_3d(&mut self, wanted: &[(Option<u32>, usize, draw::Cull)]) {
        let mut all: Vec<(u32, usize, draw::Cull)> = wanted.iter().filter_map(|&(s, b, c)| Some((s?, b, c))).collect();
        if self.pipes.eager() {
            let mut ids: Vec<u32> = self.shaders3d.iter().filter(|(_, (_, s))| s.is_ok()).map(|(id, _)| *id).collect();
            ids.sort_unstable();
            all.extend(ids.into_iter().flat_map(|id| [(id, 0, draw::Cull::None), (id, 1, draw::Cull::None)]));
        }
        for (id, b, cull) in all {
            if self.three().culled.contains_key(&(Some(id), b, cull)) {
                continue;
            }
            let Some((_, Ok(src))) = self.shaders3d.get(&id) else { continue };
            let (images, each) = (self.shader_images.contains_key(&id), self.each_shaders.contains_key(&id));
            let key = Key { three: true, src: hash_src(src), images, each, blend: draw::Blend::ALL[b], cull, format: self.draw_format };
            let three = self.three.as_mut().unwrap();
            let layout = if images { &three.image_shader_layout } else { &three.shader_layout };
            if self.pipes.want(&self.device, key, &Arc::from(src.as_str()), layout) {
                three.culled.insert((Some(id), b, cull), self.pipes.get(&key).unwrap().clone());
            }
        }
    }
}
