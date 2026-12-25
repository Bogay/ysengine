//! Loading meshes and images before a view draws them (the `preload` pick,
//! docs/3d.md "Loading ahead and freeing"). In a live window a thread reads
//! and decodes the files, and each ask uploads what it has finished, so the
//! frame rate holds. Headless (`shot`, `movie`) an ask loads everything at
//! once, so a picture never depends on how fast the disk was. The browser
//! has no thread here: an ask decodes at most one file that has arrived.

use super::*;
use crate::mesh::{rig::Rig, LoadError, MeshData};

/// The levels of `mip_chain`.
pub(super) type Mips = Vec<(u32, u32, Vec<u8>)>;

/// A mesh file read and decoded, ready to upload.
pub(super) struct LoadedMesh {
    pub(super) mesh: MeshData,
    pub(super) rig: Option<Rig>,
    /// The image it colours itself with, its mips (when made ahead) and
    /// whether it may repeat.
    pub(super) image: Option<(image::RgbaImage, Option<Mips>, bool)>,
}

/// Read the mesh `name` (`full` in messages) through `read`; with `mips`
/// also the levels its image is drawn smoothly with.
pub(super) fn load_mesh(full: &str, name: &str, mips: bool, read: crate::mesh::Read) -> Result<LoadedMesh, LoadError> {
    let (mesh, rig) = draw::mesh_geometry::load_named(name, read)?;
    let image = mesh.texture.as_ref().and_then(|t| Some((mesh_image(full, t)?, t.grid == 0)));
    let image = image.map(|(img, repeat)| {
        let levels = mips.then(|| mip_chain(img.width(), img.height(), img.as_raw().clone()));
        (img, levels, repeat)
    });
    Ok(LoadedMesh { mesh, rig, image })
}

/// The image in `bytes` of `assets/<file>`, or why not.
pub(super) fn load_png(file: &str, bytes: &[u8]) -> Result<image::RgbaImage, String> {
    crate::load::load::<crate::load_media::Png>(bytes).map(|p| p.0).map_err(|e| format!("assets/{file}: {e}"))
}

/// The thread that reads files, and what it has been asked for.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
pub(super) struct Loader {
    link: Option<(std::sync::mpsc::Sender<Job>, std::sync::mpsc::Receiver<Done>)>,
    /// Asked for and not taken yet. A result not in here (its mesh was
    /// freed meanwhile) is dropped.
    flying: std::collections::HashSet<(Kind, String)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Kind {
    Mesh,
    Image,
}

/// A file to read: `full` is the name draws use, `bare` the name in `assets`.
#[cfg(not(target_arch = "wasm32"))]
struct Job {
    kind: Kind,
    full: String,
    bare: String,
    mips: bool,
    assets: Box<dyn Assets + Send>,
}

#[cfg(not(target_arch = "wasm32"))]
enum Done {
    Mesh(String, Box<Result<LoadedMesh, String>>),
    Image(String, Result<(image::RgbaImage, Option<Mips>), String>),
}

#[cfg(not(target_arch = "wasm32"))]
impl Job {
    /// Do the job. A decoder that panics fails its own file only: the
    /// thread goes on, so no ask waits for an answer that never comes.
    fn run(self) -> Done {
        let (kind, full) = (self.kind, self.full.clone());
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.load())).unwrap_or_else(|_| {
            let e = format!("{full}: reading it panicked (see the log)");
            match kind {
                Kind::Mesh => Done::Mesh(full, Box::new(Err(e))),
                Kind::Image => Done::Image(full, Err(e)),
            }
        })
    }

    fn load(mut self) -> Done {
        match self.kind {
            Kind::Mesh => {
                let r = load_mesh(&self.full, &self.bare, self.mips, &mut |f: &str| self.assets.read(f));
                Done::Mesh(self.full, Box::new(r.map_err(draw::mesh_geometry::load_message)))
            }
            Kind::Image => {
                let file = format!("{}.png", self.bare);
                let r = self.assets.read(&file).and_then(|b| load_png(&file, &b.ok_or_else(|| format!("{file} is still loading"))?));
                Done::Image(self.full, r.map(|img| {
                    let levels = self.mips.then(|| mip_chain(img.width(), img.height(), img.as_raw().clone()));
                    (img, levels)
                }))
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Loader {
    /// Hand a job to the thread (started by the first one). False when
    /// there can be no thread.
    fn send(&mut self, job: Job) -> bool {
        if self.link.is_none() {
            let (tx, jobs) = std::sync::mpsc::channel::<Job>();
            let (done, rx) = std::sync::mpsc::channel();
            // It ends when the loader is dropped: no more jobs, or nobody to tell.
            let run = move || jobs.into_iter().map(Job::run).try_for_each(|d| done.send(d));
            if std::thread::Builder::new().name("assets".into()).spawn(run).is_err() {
                return false;
            }
            self.link = Some((tx, rx));
        }
        let key = (job.kind, job.full.clone());
        let sent = self.link.as_ref().is_some_and(|(tx, _)| tx.send(job).is_ok());
        if sent {
            self.flying.insert(key);
        }
        sent
    }

    /// Forget a mesh that was asked for: its result is dropped.
    pub(super) fn cancel_mesh(&mut self, name: &str) {
        self.flying.remove(&(Kind::Mesh, name.to_string()));
    }
}

/// How long one ask may spend uploading what the thread has finished.
#[cfg(not(target_arch = "wasm32"))]
const UPLOAD_BUDGET: std::time::Duration = std::time::Duration::from_millis(4);

impl Gpu {
    /// Let `preload` read files on a thread and answer before they are all
    /// there, and build pipelines behind the frames (pipes.rs): for a live
    /// window. Without it an ask waits for every file.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn load_in_background(&mut self) {
        self.background = true;
        if self.builds_behind {
            self.pipes.behind = pipes::behind::Behind::start(&self.device);
        }
    }

    fn preloaded(&self, kind: Kind, name: &str) -> bool {
        match kind {
            Kind::Mesh => self.mesh_names.contains_key(name),
            Kind::Image => {
                self.by_name.contains_key(name) || self.canvases.contains_key(name) || self.live.contains_key(name)
            }
        }
    }

    /// Load `name` now, on this thread, with its smooth copy when `smooth`.
    fn preload_now(&mut self, kind: Kind, name: &str, smooth: bool) {
        let image = match kind {
            Kind::Mesh => match self.mesh(name) {
                Ok(id) => self.mesh_textures.get(&id).map(|t| t.0.clone()),
                Err(_) => None,
            },
            Kind::Image => Some(name.to_string()),
        };
        if let Some((id, ..)) = image.and_then(|n| self.sprite(&n))
            && smooth
        {
            self.ensure_smooth(id);
        }
    }

    /// Take what the thread has finished, for a few milliseconds.
    #[cfg(not(target_arch = "wasm32"))]
    fn take_loaded(&mut self) {
        let start = std::time::Instant::now();
        while start.elapsed() < UPLOAD_BUDGET {
            let Some(done) = self.loader.link.as_ref().and_then(|(_, rx)| rx.try_recv().ok()) else { return };
            match done {
                Done::Mesh(name, r) => {
                    // A draw may have loaded it meanwhile.
                    if self.loader.flying.remove(&(Kind::Mesh, name.clone())) && !self.preloaded(Kind::Mesh, &name) {
                        let _ = self.put_mesh(&name, *r);
                    }
                }
                Done::Image(name, r) => {
                    // So may an http answer have: that picture is the newer one.
                    let wanted = self.loader.flying.remove(&(Kind::Image, name.clone()));
                    if wanted && !self.preloaded(Kind::Image, &name) && !self.net_images.contains_key(&name) {
                        let (img, levels) = match r {
                            Ok((img, levels)) => (Ok(img), levels),
                            Err(e) => (Err(e), None),
                        };
                        if let (Some(id), Some(levels)) = (self.put_sprite(&name, img), levels) {
                            self.set_smooth(id, &levels);
                        }
                    }
                }
            }
        }
    }

    /// Give the file to the thread. False when it must be loaded here:
    /// no thread, or an image that is no file.
    #[cfg(not(target_arch = "wasm32"))]
    fn preload_later(&mut self, kind: Kind, name: &str, mips: bool) -> bool {
        if !self.background || (kind == Kind::Image && self.net_images.contains_key(name)) {
            return false;
        }
        if self.loader.flying.contains(&(kind, name.to_string())) {
            return true;
        }
        let Some((assets, bare)) = self.assets.background(name) else { return false };
        self.loader.send(Job { kind, full: name.to_string(), bare, mips, assets })
    }

    #[cfg(target_arch = "wasm32")]
    fn preload_later(&mut self, _: Kind, _: &str, _: bool) -> bool {
        false
    }

    /// `Textures::preload`: see the top of this file.
    pub(super) fn preload_assets(&mut self, ask: &draw::PreloadAsk) -> draw::PreloadState {
        #[cfg(not(target_arch = "wasm32"))]
        self.take_loaded();
        let smooth = ask.linear.unwrap_or(self.linear);
        let all = ask.meshes.iter().map(|n| (Kind::Mesh, n)).chain(ask.images.iter().map(|n| (Kind::Image, n)));
        let all: Vec<(Kind, &String)> = all.collect();
        for &(kind, name) in &all {
            // A mesh's own image is drawn smoothly unless the draw says not to.
            let smooth = smooth || kind == Kind::Mesh;
            if self.preloaded(kind, name) || self.preload_later(kind, name, smooth) {
                continue;
            }
            self.preload_now(kind, name, smooth);
            // Not loaded: the page is fetching it, so ask for the others too.
            if cfg!(target_arch = "wasm32") && self.preloaded(kind, name) {
                break;
            }
        }
        let mut state = draw::PreloadState { total: all.len(), ..Default::default() };
        for (kind, name) in all {
            if !self.preloaded(kind, name) {
                continue;
            }
            state.done += 1;
            match kind {
                Kind::Mesh => {
                    if let Some(Err(e)) = self.mesh_names.get(name) {
                        state.failed.push((name.clone(), e.clone()));
                    }
                }
                Kind::Image => {
                    if let Some(None) = self.by_name.get(name) {
                        state.failed.push((name.clone(), draw::no_image(name)));
                    }
                }
            }
        }
        state
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    struct Broken;
    impl Assets for Broken {
        fn read(&mut self, _: &str) -> Result<Option<Vec<u8>>, String> {
            panic!("a broken decoder")
        }
    }

    #[test]
    fn a_panic_fails_its_own_file() {
        let mut loader = Loader::default();
        for full in ["a", "b"] {
            assert!(loader.send(Job { kind: Kind::Image, full: full.into(), bare: full.into(), mips: false, assets: Box::new(Broken) }));
        }
        let (_, rx) = loader.link.as_ref().unwrap();
        for full in ["a", "b"] {
            match rx.recv().unwrap() {
                Done::Image(name, Err(e)) => assert!(name == full && e.contains("panicked"), "{name}: {e}"),
                _ => panic!("not a failed image"),
            }
        }
    }
}
