//! Updating a game package by fetching only what changed (#915). A `.gay`
//! is a zip whose entries are each compressed on their own, so a server
//! that answers `Range` requests (the shelf does) can give the parts of a new
//! version that the kept old one doesn't have.
//!
//! The pure part, shared by the desktop (crates/gay-packages/src/pack_delta.rs) and
//! the browser (web/engine/src/delta.rs): no IO here. `Delta` reads the
//! package as the zip crate does, over the parts of it fetched so far; what
//! is missing comes back as a range to fetch (`Step::Need`), and the
//! caller adds it and steps again. In order it needs the zip's tail, its
//! central directory, `.gay/index.yaml`, then (once the index says what
//! changed) the entries to take: the new files no kept file has, and
//! the signature.
//!
//! The index is outside the package's hash and signature, so it is only
//! a plan: every file taken is checked against the index's SHA-256, every
//! file reused is checked by the caller, and the caller then checks the
//! rebuilt tree's hash and the signature as for a whole download. Anything
//! unexpected is an `Err` and the caller downloads the package whole.

// The sizes and offsets here come from a package on a server: plain `+`, `-` and `*` would panic or wrap on them.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{MAX_FILES, safe_path};
use crate::package;
use serde_json::Value;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::rc::Rc;

#[cfg(test)]
mod tests;

/// How much of the package's end the first request asks for: the zip's
/// end record, usually all of its central directory too.
pub const TAIL: u64 = 64 << 10;
/// Entries closer than this are fetched with one request.
pub const MERGE_GAP: u64 = 64 << 10;
/// More than this percent of the package to fetch: download it whole.
pub const WHOLE_PERCENT: u64 = 70;
/// The most bytes of `.gay/index.yaml` or the signature read.
const MAX_META: u64 = 1 << 20;
/// How far past a missing byte the next request reaches, when no fetched
/// part is nearer (the central directory is read this way).
const READ_AHEAD: u64 = 1 << 20;
/// The most requests one rebuild makes (a few are usual).
const MAX_STEPS: usize = 64;

/// What bounds a rebuild.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// The most bytes the package may have (the whole download's limit).
    pub pack: u64,
    /// The most bytes its files may unpack to.
    pub total: u64,
    /// The most bytes held in memory at once: the fetched parts kept, and
    /// the files taken, inflated.
    pub fetch: u64,
}

/// The parts of the package fetched so far, read as a file. A read of
/// bytes not fetched fails and notes which to fetch.
#[derive(Clone)]
struct Sparse(Rc<RefCell<Parts>>);

struct Parts {
    total: u64,
    at: u64,
    /// The fetched parts, by where each starts: none overlap or touch
    /// (adding one merges it with its neighbours), so the part with the
    /// greatest start at or before an offset is the only one that can hold it.
    parts: BTreeMap<u64, Vec<u8>>,
    /// Bytes fetched, counted as they came (overlaps too).
    fetched: u64,
    /// The first read of this attempt that wanted bytes not fetched yet.
    miss: Option<(u64, u64)>,
    /// Where each entry of the zip starts (and the central directory), once
    /// known: a missed read reaches only to the end of its entry.
    bounds: Vec<u64>,
}

impl Parts {
    /// Add bytes `start..`, merged with every part they overlap or touch.
    /// The part they start in (or right after) grows in place, and only the
    /// bytes they overlap are copied over; a part they reach into is moved
    /// on the end once. New bytes win where they overlap old ones.
    fn insert(&mut self, start: u64, bytes: Vec<u8>) {
        if bytes.is_empty() {
            return;
        }
        let left = self.parts.range(..=start).next_back().filter(|(s, v)| s.saturating_add(v.len() as u64) >= start).map(|(s, _)| *s);
        let (lo, mut buf) = match left {
            Some(s) => {
                let mut buf = self.parts.remove(&s).unwrap_or_default();
                let old = buf.get_mut(start.saturating_sub(s) as usize..).unwrap_or_default();
                let over = old.len().min(bytes.len());
                old.iter_mut().zip(&bytes).for_each(|(o, b)| *o = *b);
                buf.extend(bytes.into_iter().skip(over));
                (s, buf)
            }
            None => (start, bytes),
        };
        // The parts that start inside it, or right at its end: their bytes past it go on the end.
        loop {
            let hi = lo.saturating_add(buf.len() as u64);
            let Some(s) = self.parts.range(lo..=hi).next().map(|(s, _)| *s) else { break };
            let v = self.parts.remove(&s).unwrap_or_default();
            buf.extend_from_slice(v.get(hi.saturating_sub(s) as usize..).unwrap_or_default());
        }
        self.parts.insert(lo, buf);
    }

    /// The part that holds byte `at`, and where it starts.
    fn holding(&self, at: u64) -> Option<(u64, &[u8])> {
        self.parts.range(..=at).next_back().filter(|(s, v)| at < s.saturating_add(v.len() as u64)).map(|(s, v)| (*s, v.as_slice()))
    }

    /// Bytes held in memory.
    fn held(&self) -> u64 {
        self.parts.values().map(|v| v.len() as u64).sum()
    }
}

impl Sparse {
    fn have(&self, start: u64, end: u64) -> bool {
        let p = self.0.borrow();
        start >= end || p.holding(start).is_some_and(|(s, v)| s.saturating_add(v.len() as u64) >= end)
    }
}

impl Read for Sparse {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let mut p = self.0.borrow_mut();
        let at = p.at;
        if buf.is_empty() || at >= p.total {
            return Ok(0);
        }
        if let Some((s, v)) = p.holding(at) {
            let n = v.get(at.saturating_sub(s) as usize..).unwrap_or_default().read(buf)?;
            p.at = at.saturating_add(n as u64);
            return Ok(n);
        }
        // To the next part fetched, the end of the entry it is in (once the
        // entries are known), or READ_AHEAD on: never the reader's buffer.
        let next = p.parts.range(at.saturating_add(1)..).next().map_or(p.total, |(s, _)| *s);
        let entry_end = p.bounds.iter().copied().find(|b| *b > at).unwrap_or(p.total);
        let end = next.min(entry_end).min(at.saturating_add(READ_AHEAD)).min(p.total);
        if p.miss.is_none() {
            p.miss = Some((at, end));
        }
        Err(std::io::Error::other("not fetched yet"))
    }
}

impl Seek for Sparse {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        let mut p = self.0.borrow_mut();
        let at = match to {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::End(d) => p.total.checked_add_signed(d),
            SeekFrom::Current(d) => p.at.checked_add_signed(d),
        };
        p.at = at.ok_or_else(|| std::io::Error::other("seek before the start"))?;
        Ok(p.at)
    }
}

/// Where a rebuilt package's file comes from.
#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    /// A file of the kept old package, at this path there.
    Old(String),
    /// Fetched: its bytes, checked against the index.
    Bytes(Vec<u8>),
}

/// One file of the new package.
#[derive(Debug, Clone, PartialEq)]
pub struct Planned {
    pub path: String,
    pub size: u64,
    /// Its SHA-256 (hex) in the index; a reused file must have it too.
    pub sha256: String,
    pub source: Source,
}

/// What a finished rebuild gives: the new package's files, by path, and its
/// `.gay/` files, which still need the hash and signature checks.
#[derive(Debug, Clone, PartialEq)]
pub struct Rebuilt {
    pub files: Vec<Planned>,
    /// `.gay/index.yaml`, as fetched.
    pub index: Vec<u8>,
    /// The index's `game:` preview (null when it has none).
    pub game: Value,
    /// `.gay/signature.json`, when the package has one.
    pub signature: Option<Vec<u8>>,
    /// The package's whole size in bytes, and how much of it was fetched.
    pub size: u64,
    pub fetched: u64,
}

/// What a step needs next.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    /// Bytes to fetch (`start`, `end` not included), then [`Delta::add`].
    Need(Vec<(u64, u64)>),
    Done(Rebuilt),
}

/// The files an index lists: path, size, SHA-256 (hex).
type IndexFiles = Vec<(String, u64, String)>;

enum Halt {
    Need(Vec<(u64, u64)>),
    Fail(String),
}

impl<E: std::fmt::Display> From<E> for Halt {
    fn from(e: E) -> Halt {
        Halt::Fail(e.to_string())
    }
}

/// A rebuild in progress: the package's size, the parts of it fetched, and
/// the files of the kept old package (by SHA-256, as that package's index
/// listed them: the caller checks a reused file's bytes).
pub struct Delta {
    sparse: Sparse,
    want: String,
    old: HashMap<String, String>,
    limits: Limits,
}

impl Delta {
    /// For a package of `total` bytes whose last bytes are `tail`, asked
    /// for with hash `want`. `old` maps a SHA-256 (hex) to the path of a
    /// file with it in the kept copy.
    pub fn new(total: u64, tail: Vec<u8>, want: &str, old: HashMap<String, String>, limits: Limits) -> Result<Delta, String> {
        let start = total.checked_sub(tail.len() as u64).ok_or("the tail is longer than the package")?;
        let parts = Parts { total, at: 0, parts: BTreeMap::new(), fetched: 0, miss: None, bounds: Vec::new() };
        let d = Delta { sparse: Sparse(Rc::new(RefCell::new(parts))), want: want.to_string(), old, limits };
        d.add(start, tail);
        Ok(d)
    }

    /// Bytes `start..` of the package, fetched.
    pub fn add(&self, start: u64, bytes: Vec<u8>) {
        let mut p = self.sparse.0.borrow_mut();
        p.fetched = p.fetched.saturating_add(bytes.len() as u64);
        p.insert(start, bytes);
    }

    /// Bytes fetched so far (the tail's too).
    pub fn fetched(&self) -> u64 {
        self.sparse.0.borrow().fetched
    }

    /// Go on with what has been fetched: the next ranges to fetch, or the
    /// rebuilt package. An `Err` says why this package can't be taken this
    /// way (the caller downloads it whole).
    pub fn step(&self) -> Result<Step, String> {
        // Only a read of this attempt counts as missing bytes.
        self.sparse.0.borrow_mut().miss = None;
        let out = self.run();
        let miss = self.sparse.0.borrow_mut().miss.take();
        match out {
            Ok(r) => Ok(Step::Done(r)),
            Err(Halt::Need(r)) => Ok(Step::Need(r)),
            // A read that went past the fetched parts failed in the zip crate's
            // words: those bytes, if fetching them is still worth it.
            Err(Halt::Fail(e)) => match miss {
                Some(r) => match self.need(&[r], 0) {
                    Err(Halt::Need(r)) => Ok(Step::Need(r)),
                    Err(Halt::Fail(why)) => Err(why),
                    // Fetched already: the failure was not for want of bytes.
                    Ok(()) => Err(e),
                },
                None => Err(e),
            },
        }
    }

    fn run(&self) -> Result<Rebuilt, Halt> {
        let total = self.sparse.0.borrow().total;
        if total > self.limits.pack {
            return Err(Halt::Fail(format!("the package is {total} bytes, more than {}", self.limits.pack)));
        }
        let mut z = zip::ZipArchive::new(self.sparse.clone())?;
        if z.offset() != 0 || z.has_duplicate_names() {
            return Err(Halt::Fail("an odd zip (data before it, or a name twice)".into()));
        }
        if z.comment() != package::GAY_COMMENT.as_bytes() {
            return Err(Halt::Fail(format!("not a .gay package (no {:?} zip comment)", package::GAY_COMMENT)));
        }
        if z.len() > MAX_FILES + 8 {
            return Err(Halt::Fail(format!("more than {MAX_FILES} files")));
        }
        // Every entry's place: it runs to where the next one starts.
        let mut starts = Vec::new();
        for i in 0..z.len() {
            starts.push(z.by_index_data(i)?.header_start());
        }
        starts.push(z.central_directory_start());
        starts.sort_unstable();
        self.sparse.0.borrow_mut().bounds = starts.clone();
        let mut top: Option<String> = None;
        let mut found: HashMap<String, Ent> = HashMap::new();
        for i in 0..z.len() {
            let e = z.by_index_data(i)?;
            if e.is_dir() {
                continue;
            }
            let name = e.name()?.into_owned();
            if e.is_symlink() || !e.is_file() || e.encrypted() || !safe_path(&name) {
                return Err(Halt::Fail(format!("{name}: a link, a special file or an unsafe path")));
            }
            let (t, path) = name.split_once('/').ok_or_else(|| Halt::Fail(format!("{name} is not in a top folder")))?;
            if *top.get_or_insert_with(|| t.to_string()) != t {
                return Err(Halt::Fail("not one top folder".into()));
            }
            let start = e.header_start();
            let end = *starts.get(starts.partition_point(|s| *s <= start)).ok_or("an entry starts past the central directory")?;
            let ent = Ent { index: i, start, end, size: e.size(), method: e.compression() };
            found.insert(path.to_string(), ent);
        }
        let ent = |p: &str| found.get(p).ok_or_else(|| Halt::Fail(format!("no {p}")));
        let index_ent = ent(package::INDEX)?;
        self.need(&[(index_ent.start, index_ent.end)], 0)?;
        let index = read_entry(&mut z, index_ent, MAX_META)?;
        let (files, game) = self.read_index(&index)?;
        // The zip's files are the index's, no more, no fewer: each one the index
        // lists is found below, so the count settles it.
        let meta = format!("{}/", package::META_DIR);
        if let Some(p) = found.keys().find(|p| (p.starts_with(&meta) && *p != package::INDEX && *p != package::SIGNATURE) || package::meta_lookalike(p)) {
            return Err(Halt::Fail(format!("{p}: not a file a delta knows")));
        }
        let meta_files = if found.contains_key(package::SIGNATURE) { 2 } else { 1 };
        if found.len() != files.len().saturating_add(meta_files) {
            return Err(Halt::Fail("the zip's files are not the index's".into()));
        }
        let mut planned = Vec::new();
        // The entries to fetch, by their place in `planned`.
        let mut take: std::collections::BTreeMap<usize, &Ent> = Default::default();
        for (path, size, sha256) in files {
            let e = ent(&path).map_err(|_| Halt::Fail(format!("{path} is in the index, not in the zip")))?;
            if e.size != size {
                return Err(Halt::Fail(format!("{path}: the zip says {} bytes, the index {size}", e.size)));
            }
            match self.old.get(&sha256) {
                Some(old) => planned.push(Planned { path, size, sha256, source: Source::Old(old.clone()) }),
                None => {
                    take.insert(planned.len(), e);
                    planned.push(Planned { path, size, sha256, source: Source::Bytes(Vec::new()) });
                }
            }
        }
        let sig_ent = found.get(package::SIGNATURE);
        let mut spans: Vec<(u64, u64)> = take.values().map(|e| (e.start, e.end)).collect();
        spans.extend(sig_ent.map(|e| (e.start, e.end)));
        // The files taken are held inflated until the caller writes them.
        let inflated: u64 = take.values().map(|e| e.size).sum();
        self.need(&merge(spans, MERGE_GAP), inflated)?;
        for (i, file) in planned.iter_mut().enumerate() {
            let Some(e) = take.get(&i) else { continue };
            let bytes = read_entry(&mut z, e, file.size)?;
            if package::sha256_hex(&bytes) != file.sha256 {
                return Err(Halt::Fail(format!("{}: its bytes don't match the index", file.path)));
            }
            file.source = Source::Bytes(bytes);
        }
        let signature = sig_ent.map(|e| read_entry(&mut z, e, MAX_META)).transpose()?;
        Ok(Rebuilt { files: planned, index, game, signature, size: total, fetched: self.fetched() })
    }

    /// Ask for the ranges not fetched yet, if fetching them is worth it:
    /// all that is fetched stays under WHOLE_PERCENT of the package, and what
    /// is held then (the parts, the new ones, and `inflated` bytes of files
    /// about to be taken) under `limits.fetch`.
    fn need(&self, ranges: &[(u64, u64)], inflated: u64) -> Result<(), Halt> {
        let missing: Vec<(u64, u64)> = ranges.iter().filter(|(a, b)| !self.sparse.have(*a, *b)).copied().collect();
        let (total, held) = {
            let p = self.sparse.0.borrow();
            (p.total, p.held())
        };
        let more = missing.iter().map(|(a, b)| b.saturating_sub(*a)).fold(0, u64::saturating_add);
        let fetched = self.fetched().saturating_add(more);
        // (A package whose tail held all of it fetches nothing more.)
        if more > 0 && fetched.saturating_mul(100) > total.saturating_mul(WHOLE_PERCENT) {
            return Err(Halt::Fail(format!("more than {WHOLE_PERCENT}% of the package ({fetched} of {total} bytes) has changed")));
        }
        let at_once = held.saturating_add(more).saturating_add(inflated);
        if at_once > self.limits.fetch {
            return Err(Halt::Fail(format!("{at_once} bytes would be held at once, more than {}", self.limits.fetch)));
        }
        if missing.is_empty() {
            return Ok(());
        }
        Err(Halt::Need(missing))
    }

    /// `.gay/index.yaml` read: the files `(path, size, sha256)` and the `game:` preview.
    fn read_index(&self, bytes: &[u8]) -> Result<(IndexFiles, Value), Halt> {
        let text = std::str::from_utf8(bytes).map_err(|_| "the index is not UTF-8 text")?;
        let v = crate::load::load::<crate::load::Yaml>(text).map_err(|e| format!("the index: {e}"))?.0;
        match v.get("format").and_then(Value::as_u64) {
            Some(f) if f <= package::INDEX_FORMAT => {}
            _ => return Err(Halt::Fail("the index has no format this engine reads".into())),
        }
        if package::index_kind(bytes).as_deref() != Some(package::GAME_KIND) {
            return Err(Halt::Fail("not a game package".into()));
        }
        if v.get("hash").and_then(Value::as_str) != Some(self.want.as_str()) {
            return Err(Halt::Fail("the index's hash is not the one asked for".into()));
        }
        let list = v.get("files").and_then(Value::as_array).ok_or("the index lists no files")?;
        if list.len() > MAX_FILES {
            return Err(Halt::Fail(format!("more than {MAX_FILES} files")));
        }
        let (mut files, mut seen, mut sum) = (Vec::new(), HashSet::new(), 0u64);
        for f in list {
            let (Some(path), Some(size), Some(sha)) = (f.get("path").and_then(Value::as_str), f.get("size").and_then(Value::as_u64), f.get("sha256").and_then(Value::as_str)) else {
                return Err(Halt::Fail("a file of the index lacks a path, size or sha256".into()));
            };
            if !safe_path(path) || path.starts_with(&format!("{}/", package::META_DIR)) || package::meta_lookalike(path) || !seen.insert(path) {
                return Err(Halt::Fail(format!("the index's path {path:?} is unsafe or twice")));
            }
            sum = sum.saturating_add(size);
            files.push((path.to_string(), size, sha.to_string()));
        }
        if sum > self.limits.total {
            return Err(Halt::Fail(format!("the files unpack to more than {} bytes", self.limits.total)));
        }
        Ok((files, v.get("game").cloned().unwrap_or(Value::Null)))
    }
}

/// An entry of the zip: its index there, where it runs (local header and
/// data, to the next entry) and its size and method.
struct Ent {
    index: usize,
    start: u64,
    end: u64,
    size: u64,
    method: zip::CompressionMethod,
}

/// An entry's bytes, inflated if need be, at most `limit`: it must be as big as its `size`.
fn read_entry(z: &mut zip::ZipArchive<Sparse>, e: &Ent, limit: u64) -> Result<Vec<u8>, Halt> {
    if !matches!(e.method, zip::CompressionMethod::Stored | zip::CompressionMethod::Deflated) {
        return Err(Halt::Fail(format!("compression method {:?} is not one a delta reads", e.method)));
    }
    if e.size > limit {
        return Err(Halt::Fail(format!("an entry of {} bytes, more than {limit}", e.size)));
    }
    let mut out = Vec::new();
    z.by_index(e.index)?.take(e.size.saturating_add(1)).read_to_end(&mut out)?;
    if out.len() as u64 != e.size {
        return Err(Halt::Fail("an entry's size is not the one its header gives".into()));
    }
    Ok(out)
}

/// `ranges` sorted, those less than `gap` apart (or overlapping) as one.
pub fn merge(mut ranges: Vec<(u64, u64)>, gap: u64) -> Vec<(u64, u64)> {
    ranges.sort_unstable();
    let mut out: Vec<(u64, u64)> = Vec::new();
    for (a, b) in ranges {
        match out.last_mut() {
            Some(last) if a < last.1.saturating_add(gap) => last.1 = last.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

/// Rebuild a package from a source of its bytes: `tail(n)` gives its size
/// and last `n` bytes (fewer when it is shorter), `range(a, b)` bytes
/// `a..b`. `progress(fetched, size)` is called as bytes come.
pub fn rebuild(
    tail: &mut dyn FnMut(u64) -> Result<(u64, Vec<u8>), String>,
    range: &mut dyn FnMut(u64, u64) -> Result<Vec<u8>, String>,
    want: &str,
    old: HashMap<String, String>,
    limits: Limits,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<Rebuilt, String> {
    let (size, bytes) = tail(TAIL)?;
    let d = Delta::new(size, bytes, want, old, limits)?;
    for _ in 0..MAX_STEPS {
        progress(d.fetched(), size);
        match d.step()? {
            Step::Done(r) => return Ok(r),
            Step::Need(ranges) => {
                for (a, b) in ranges {
                    let bytes = range(a, b)?;
                    let asked = b.saturating_sub(a);
                    if bytes.len() as u64 != asked {
                        return Err(format!("asked for {asked} bytes, got {}", bytes.len()));
                    }
                    d.add(a, bytes);
                }
            }
        }
    }
    Err("too many requests".into())
}
