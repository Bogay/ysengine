//! The pipelines that draw 2D batches and meshes, and building them.
//!
//! Where nothing builds behind the frames (shots, movies and tests, the
//! browser, and a graphics API whose driver would hold up the frame anyway)
//! a shader's pipelines are all built when the shader table changes and when
//! a view first draws in 3D, so its first draw later on doesn't stall. A
//! live window (`Gpu::load_in_background`) builds only what its first frame
//! draws with before showing it; the rest is built on a thread, what a frame
//! asked for before what none has. Until a pipeline is there:
//! - an edited shader draws as it did before the edit;
//! - a post pass leaves the picture as it is, any other draw is left out;
//! - a hosted game that hasn't been shown yet stays out of its viewport
//!   (`Textures::hosted_ready`), so the host's own picture is seen there;
//! - a canvas that left something out is drawn again; one with `feedback`,
//!   and a picture taken to be kept (`render_to_image`, `finish_canvases`),
//!   waits;
//! - particles are worked out on the CPU (`particle_pipe`), in any picture.
//!   Theirs are wanted as soon as the game has a particle system.

use super::three::pipeline_3d;
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

/// Put before a game's shader in the browser. Chrome refuses a whole shader
/// that reads an image or takes a derivative in a branch that depends on the
/// pixel; the desktop and WebGL2 don't check it and draw it. This lets the
/// browser draw it too: at the branch's edge the image's mip level is then
/// any. No line of its own, so an error's line stays right.
#[cfg(any(target_arch = "wasm32", test))]
pub(super) const LET_BRANCHES_READ: &str = "diagnostic(off, derivative_uniformity); ";

/// What a shader's pipelines are made from, besides the frame's format:
/// shaders with equal ones share them, whatever their names. The modules
/// are made by whoever needs them first.
pub(super) struct Code {
    /// Its 2D and mesh modules; None where it can't draw.
    pub(super) wgsl: Option<String>,
    pub(super) wgsl3d: Option<String>,
    /// It reads images by name, and has `each` params.
    pub(super) images: bool,
    pub(super) each: bool,
    /// It draws particle programs, not vertices.
    particles: bool,
    modules: [OnceLock<wgpu::ShaderModule>; 2],
    /// Building one of its pipelines failed on the thread: it draws nothing.
    failed: AtomicBool,
}

impl Code {
    pub(super) fn new(wgsl: Option<String>, wgsl3d: Option<String>, images: bool, each: bool) -> Code {
        Code { wgsl, wgsl3d, images, each, particles: false, modules: Default::default(), failed: AtomicBool::new(false) }
    }

    /// PARTICLE_SHADER's.
    pub(super) fn particles() -> Code {
        Code { particles: true, ..Code::new(Some(crate::particles_gpu::render_wgsl()), None, false, false) }
    }

    /// As if the driver had refused it.
    #[cfg(test)]
    pub(super) fn fail(&self) {
        self.failed.store(true, Ordering::Relaxed);
    }

    fn parts(&self) -> (&Option<String>, &Option<String>, bool, bool) {
        (&self.wgsl, &self.wgsl3d, self.images, self.each)
    }

    fn build(&self, device: &wgpu::Device, layout: &wgpu::PipelineLayout, format: wgpu::TextureFormat, kind: Kind) -> wgpu::RenderPipeline {
        let (src, label) = if kind.three { (&self.wgsl3d, "3d shader") } else { (&self.wgsl, "2d") };
        let module = self.modules[kind.three as usize].get_or_init(|| {
            let src = src.clone().unwrap_or_default();
            #[cfg(target_arch = "wasm32")]
            let src = format!("{LET_BRANCHES_READ}{src}");
            let source = wgpu::ShaderSource::Wgsl(src.into());
            device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some(label), source })
        });
        if self.particles {
            crate::particles_gpu::pipeline(device, layout, module, format, kind.blend)
        } else if kind.three {
            pipeline_3d(device, layout, module, format, kind.blend, kind.cull, self.each)
        } else {
            make_pipeline(device, layout, format, module, blend_state(kind.blend))
        }
    }
}

impl PartialEq for Code {
    fn eq(&self, o: &Code) -> bool {
        self.parts() == o.parts()
    }
}

impl Eq for Code {}

impl std::hash::Hash for Code {
    fn hash<H: std::hash::Hasher>(&self, h: &mut H) {
        self.parts().hash(h);
    }
}

/// Which of a shader's pipelines: for meshes or 2D, its blend, and the
/// faces it leaves out (3D only).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) struct Kind {
    pub(super) three: bool,
    pub(super) blend: draw::Blend,
    pub(super) cull: draw::Cull,
}

impl Kind {
    pub(super) fn flat(blend: draw::Blend) -> Kind {
        Kind { three: false, blend, cull: draw::Cull::None }
    }

    pub(super) fn mesh(blend: draw::Blend, cull: draw::Cull) -> Kind {
        Kind { three: true, blend, cull }
    }

    /// The kinds a shader draws with unless a draw asks for more.
    fn usual(three: bool) -> [Kind; draw::Blend::ALL.len()] {
        draw::Blend::ALL.map(|blend| Kind { three, blend, cull: draw::Cull::None })
    }
}

/// The pipelines there are, by shader id (0: the built-in shader; from
/// BLOOM_SHADER on: the built-in passes, 2D only).
#[derive(Default)]
pub(super) struct Pipes {
    pub(super) made: HashMap<(u32, Kind), wgpu::RenderPipeline>,
    /// Those an edited shader had before the edit.
    pub(super) before: HashMap<(u32, Kind), wgpu::RenderPipeline>,
    /// The thread that builds, for a live window.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) behind: Option<behind::Behind>,
    /// Build what is missing now, on this thread: from the start until a
    /// frame has been drawn, and while a picture that is kept is drawn.
    pub(super) now: bool,
    /// Something drawn since this was cleared lacked its own pipeline.
    pub(super) missing: bool,
    /// The shaders changed (or 3D began): ask for the rest after this frame.
    pub(super) warm: bool,
}

impl Pipes {
    pub(super) fn get(&self, shader: u32, kind: Kind) -> Option<&wgpu::RenderPipeline> {
        self.made.get(&(shader, kind)).or_else(|| self.before.get(&(shader, kind)))
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn has_thread(&self) -> bool {
        self.behind.is_some()
    }

    #[cfg(target_arch = "wasm32")]
    pub(super) fn has_thread(&self) -> bool {
        false
    }
}

impl Gpu {
    /// The layout of `code`'s pipelines; the mesh ones once 3D has begun.
    fn pipe_layout(&self, shader: u32, images: bool, three: bool) -> Option<&wgpu::PipelineLayout> {
        Some(match (three, images) {
            (false, false) => &self.pipeline_layout,
            (false, true) => &self.image_pipeline_layout,
            (true, _) if shader == 0 => &self.three.as_ref()?.default_layout,
            (true, false) => &self.three.as_ref()?.shader_layout,
            (true, true) => &self.three.as_ref()?.image_shader_layout,
        })
    }

    /// The code of `shader`: a `defshader`'s, the built-in one's, or a
    /// built-in pass's.
    fn code_of(&self, shader: u32) -> Option<&Arc<Code>> {
        match shader.checked_sub(BLOOM_SHADER) {
            Some(k) => self.pass_codes.get(k as usize),
            None => self.codes.get(shader as usize),
        }
    }

    /// Have a pipeline made: now, or on the thread. True when it needn't be
    /// waited for (an earlier version of it doesn't count).
    pub(super) fn want_pipe(&mut self, shader: u32, kind: Kind) -> bool {
        if self.pipes.made.contains_key(&(shader, kind)) {
            return true;
        }
        let Some(code) = self.code_of(shader).cloned() else { return true };
        let source = if kind.three { &code.wgsl3d } else { &code.wgsl };
        // Refused when parsed (`shader_works`), or it can't be built.
        if source.is_none() || code.failed.load(Ordering::Relaxed) {
            return true;
        }
        let Some(layout) = self.pipe_layout(shader, code.images, kind.three).cloned() else { return true };
        // The built-in ones are few and small, and everything needs them.
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(b) = &mut self.pipes.behind
            && !self.pipes.now
            && shader != 0
            && shader < BLOOM_SHADER
        {
            b.ask(behind::Job { code, kind, layout, format: self.draw_format }, true);
            self.pipes.missing = true;
            return false;
        }
        let pipe = code.build(&self.device, &layout, self.draw_format, kind);
        self.pipes.made.insert((shader, kind), pipe);
        true
    }

    /// Whether particles can be drawn on the GPU with `blend`: their pipeline
    /// is made now where nothing builds behind the frames, else asked for
    /// (`soon`: before what no frame has needed). The CPU draws the same
    /// picture until it is there, so no frame waits for it, not even the
    /// first, nor counts as `missing` something.
    pub(super) fn particle_pipe(&mut self, blend: draw::Blend, soon: bool) -> bool {
        let kind = Kind::flat(blend);
        if self.pipes.made.contains_key(&(PARTICLE_SHADER, kind)) {
            return true;
        }
        let pg = self.particle_gpu();
        let (code, layout) = (pg.code.clone(), pg.pipeline_layout.clone());
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(b) = &mut self.pipes.behind {
            if !code.failed.load(Ordering::Relaxed) {
                b.ask(behind::Job { code, kind, layout, format: self.draw_format }, soon);
            }
            return false;
        }
        #[cfg(target_arch = "wasm32")]
        let _ = soon;
        let pipe = code.build(&self.device, &layout, self.draw_format, kind);
        self.pipes.made.insert((PARTICLE_SHADER, kind), pipe);
        true
    }

    /// Have what these draws need made. True when all of it is there.
    pub(super) fn want_drawn(&mut self, batches: &[Batch], scenes3d: &[draw::Scene3d]) -> bool {
        let mut all = true;
        for b in batches.iter().filter(|b| b.particles.is_none()) {
            all &= self.want_pipe(b.shader, Kind::flat(b.blend));
        }
        // A batch's items ask for the same one, thousands of times.
        let mut last = None;
        for d in scenes3d.iter().flat_map(|s| &s.draws) {
            let pipe = (d.shader.as_ref().map_or(0, |s| s.0), Kind::mesh(d.blend, d.cull.under(&d.model)));
            if last.replace(pipe) != Some(pipe) {
                all &= self.want_pipe(pipe.0, pipe.1);
            }
        }
        all
    }

    /// Have every `defshader`'s usual pipelines made, and the particles' in a
    /// game that has them: all now where nothing builds behind the frames,
    /// else after what the frames ask for. `three`: the mesh ones too, or
    /// only those.
    pub(super) fn want_all(&mut self, two: bool, three: bool) {
        if two && self.gpu_particles && !self.particles.is_empty() {
            for blend in draw::Blend::ALL {
                self.particle_pipe(blend, false);
            }
        }
        for shader in 1..self.codes.len() as u32 {
            for kind in [two.then(|| Kind::usual(false)), three.then(|| Kind::usual(true))].into_iter().flatten().flatten() {
                if !self.pipes.has_thread() {
                    self.want_pipe(shader, kind);
                    continue;
                }
                #[cfg(not(target_arch = "wasm32"))]
                self.warm_pipe(shader, kind);
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn warm_pipe(&mut self, shader: u32, kind: Kind) {
        let code = self.codes[shader as usize].clone();
        let source = if kind.three { &code.wgsl3d } else { &code.wgsl };
        if source.is_none() || code.failed.load(Ordering::Relaxed) || self.pipes.made.contains_key(&(shader, kind)) {
            return;
        }
        let Some(layout) = self.pipe_layout(shader, code.images, kind.three).cloned() else { return };
        if let Some(b) = &mut self.pipes.behind {
            b.ask(behind::Job { code, kind, layout, format: self.draw_format }, false);
        }
    }

    /// The shaders or the particle systems changed: what no frame asks for is wanted as well.
    pub(super) fn warm_pipes(&mut self) {
        if self.pipes.has_thread() {
            self.pipes.warm = true;
        } else {
            self.want_all(true, self.three.is_some());
        }
    }

    /// Before a frame: take what the thread has built.
    pub(super) fn begin_pipes(&mut self) {
        self.pipes.missing = false;
        let ids = &self.hosted;
        self.hosted_shown.retain(|id| ids.contains_key(id));
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(b) = &mut self.pipes.behind {
            for done in b.take() {
                let Some(pipe) = done.pipe else {
                    if done.code.failed.swap(true, Ordering::Relaxed) {
                        continue;
                    }
                    if done.code.particles {
                        gay_formats::note!("particles: the graphics driver couldn't build their shader, so the CPU draws them");
                        continue;
                    }
                    let name = self.shader_names.iter().find(|(_, (id, _))| self.codes.get(*id as usize).is_some_and(|c| Arc::ptr_eq(c, &done.code)));
                    gay_formats::note!("shader {}: the graphics driver couldn't build it", name.map_or("(closed)", |(n, _)| n));
                    continue;
                };
                if done.code.particles && done.format == self.draw_format {
                    self.pipes.made.insert((PARTICLE_SHADER, done.kind), pipe.clone());
                }
                // Not from a table, or for a format, that is gone.
                for (id, c) in self.codes.iter().enumerate() {
                    if Arc::ptr_eq(c, &done.code) && done.format == self.draw_format {
                        self.pipes.made.insert((id as u32, done.kind), pipe.clone());
                    }
                }
            }
        }
    }

    /// After a frame of the window: the next ones needn't wait, and what
    /// none has asked for can be built.
    pub(super) fn end_pipes(&mut self) {
        if self.pipes.has_thread() {
            self.pipes.now = false;
            if std::mem::take(&mut self.pipes.warm) {
                self.want_all(true, self.three.is_some());
            }
        }
    }

    /// 3D has begun: build the mesh pipelines too.
    pub(super) fn warm_meshes(&mut self) {
        if self.pipes.has_thread() {
            self.pipes.warm = true;
        } else {
            self.want_all(false, true);
        }
    }

    /// The last frame left something out, or drew it as it was before an
    /// edit, that is being built: draw again soon.
    pub fn waits_for_pipelines(&self) -> bool {
        self.pipes.missing
    }

    /// Run `f` with nothing left out: what it draws is kept.
    pub(super) fn complete<T>(&mut self, f: impl FnOnce(&mut Gpu) -> T) -> T {
        let now = std::mem::replace(&mut self.pipes.now, true);
        let r = f(self);
        self.pipes.now = now;
        r
    }

    /// `Textures::hosted_ready`: build what hosted game `id`'s view draws
    /// with; true once it is all there, and from then on.
    pub(super) fn hosted_has_pipes(&mut self, id: &str, game: &draw::HostedView) -> bool {
        if !self.pipes.has_thread() || self.pipes.now || game.error.is_some() || game.view.is_empty() || self.hosted_shown.contains(id) {
            return true;
        }
        let before = std::mem::take(&mut self.pipes.missing);
        let (batches, mut scenes3d, posts, layers) = {
            let mut b = draw::Builder::new(self);
            b.scope = draw::scope_prefix(id);
            b.logical = Some(game.size);
            b.linear = game.linear;
            b.frame_of_its_own();
            for c in game.view.iter() {
                let _ = b.command(c);
            }
            let mut scenes3d = vec![b.scene];
            scenes3d.append(&mut b.clipped);
            (b.batches, scenes3d, b.posts, b.layers)
        };
        if scenes3d.iter().chain(layers.iter().flat_map(|l| &l.scenes3d)).any(|s| !s.draws.is_empty()) {
            self.three();
        }
        self.want_drawn(&batches, &std::mem::take(&mut scenes3d));
        // Its own posts run on a frame of its own, as a layer's do.
        for p in posts.iter().chain(layers.iter().flat_map(|l| &l.posts)).filter(|p| p.0 < BLOOM_SHADER) {
            self.want_pipe(p.0, Kind::flat(draw::Blend::Copy));
        }
        for l in &layers {
            self.want_drawn(&l.batches, &l.scenes3d);
        }
        let ready = !self.pipes.missing;
        self.pipes.missing |= before;
        if ready {
            self.hosted_shown.insert(id.to_string());
        }
        ready
    }
}

/// Building on a thread.
#[cfg(not(target_arch = "wasm32"))]
pub(super) mod behind {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::{mpsc, Condvar, Mutex};

    pub struct Job {
        pub code: Arc<Code>,
        pub kind: Kind,
        pub layout: wgpu::PipelineLayout,
        pub format: wgpu::TextureFormat,
    }

    pub struct Done {
        pub code: Arc<Code>,
        pub kind: Kind,
        pub format: wgpu::TextureFormat,
        /// None: building it failed.
        pub pipe: Option<wgpu::RenderPipeline>,
    }

    /// What tells jobs apart. The address is the code's own while the job
    /// (or its answer) holds it.
    type Key = (usize, Kind, wgpu::TextureFormat);

    impl Job {
        fn key(&self) -> Key {
            (Arc::as_ptr(&self.code) as usize, self.kind, self.format)
        }

        /// A driver that panics (wgpu's answer to a refused pipeline) fails
        /// its own shader only.
        fn run(self, device: &wgpu::Device) -> Done {
            let built = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.code.build(device, &self.layout, self.format, self.kind)));
            Done { code: self.code, kind: self.kind, format: self.format, pipe: built.ok() }
        }
    }

    #[derive(Default)]
    struct Queue {
        /// What a frame lacked, then what none has asked for.
        asked: VecDeque<Job>,
        spare: VecDeque<Job>,
        stop: bool,
    }

    /// The thread, and what it was given and hasn't answered.
    pub struct Behind {
        queue: Arc<(Mutex<Queue>, Condvar)>,
        done: mpsc::Receiver<Done>,
        flying: std::collections::HashSet<Key>,
        thread: Option<std::thread::JoinHandle<()>>,
    }

    impl Behind {
        /// None when there can be no thread.
        pub fn start(device: &wgpu::Device) -> Option<Behind> {
            let queue = Arc::new((Mutex::new(Queue::default()), Condvar::new()));
            let (tx, done) = mpsc::channel();
            let (q, device) = (queue.clone(), device.clone());
            let run = move || {
                while let Some(job) = next(&q) {
                    if tx.send(job.run(&device)).is_err() {
                        return;
                    }
                }
            };
            let thread = std::thread::Builder::new().name("pipelines".into()).spawn(run).ok()?;
            Some(Behind { queue, done, flying: Default::default(), thread: Some(thread) })
        }

        /// Give it a job, unless it has it; `asked`: a frame lacks it.
        pub fn ask(&mut self, job: Job, asked: bool) {
            let key = job.key();
            let new = self.flying.insert(key);
            if !new && !asked {
                return;
            }
            let mut q = lock(&self.queue.0);
            if new {
                if asked { q.asked.push_back(job) } else { q.spare.push_back(job) }
                self.queue.1.notify_one();
            } else if let Some(at) = q.spare.iter().position(|j| j.key() == key)
                && let Some(job) = q.spare.remove(at)
            {
                q.asked.push_back(job);
            }
        }

        /// What it has built since the last look.
        pub fn take(&mut self) -> Vec<Done> {
            let done: Vec<Done> = self.done.try_iter().collect();
            for d in &done {
                self.flying.remove(&(Arc::as_ptr(&d.code) as usize, d.kind, d.format));
            }
            done
        }

        /// Forget what it hasn't begun (the shaders changed).
        pub fn clear(&mut self) {
            let mut q = lock(&self.queue.0);
            let Queue { asked, spare, .. } = &mut *q;
            for j in asked.drain(..).chain(spare.drain(..)) {
                self.flying.remove(&j.key());
            }
        }
    }

    impl Drop for Behind {
        /// Wait for the pipeline it is at: a driver that is still compiling
        /// while the process ends can crash it.
        fn drop(&mut self) {
            self.clear();
            lock(&self.queue.0).stop = true;
            self.queue.1.notify_one();
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
        }
    }

    fn lock(q: &Mutex<Queue>) -> std::sync::MutexGuard<'_, Queue> {
        q.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn next((queue, wake): &(Mutex<Queue>, Condvar)) -> Option<Job> {
        let mut q = lock(queue);
        loop {
            if q.stop {
                return None;
            }
            if let Some(job) = q.asked.pop_front().or_else(|| q.spare.pop_front()) {
                return Some(job);
            }
            q = wake.wait(q).unwrap_or_else(|e| e.into_inner());
        }
    }
}
