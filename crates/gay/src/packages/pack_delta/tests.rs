use super::*;
use crate::packages::runtime_packs::tests::{TURNS, ask, game_gay, home};
use crate::packages::runtime_packs::{keep_game, kept};

/// A server of one package: what `RangeRead` asks for, with ways to go wrong.
struct Fake {
    bytes: Vec<u8>,
    /// Network time left, and spent (as gay-http's Ranges keeps them).
    budget: Option<gay_http::NetBudget>,
    /// Ranges asked for: (start, end).
    asked: Vec<(u64, u64)>,
    /// A server that ignores `Range` (answers 200).
    no_ranges: bool,
    /// Flip the byte at this offset of any range that holds it.
    flip: Option<usize>,
}

impl Fake {
    fn new(bytes: &[u8]) -> Fake {
        Fake { bytes: bytes.to_vec(), budget: None, asked: Vec::new(), no_ranges: false, flip: None }
    }
    fn get(&mut self, a: usize, b: usize) -> Result<Vec<u8>, String> {
        if self.no_ranges {
            return Err("the server answered 200, not 206 (it doesn't do ranges)".into());
        }
        self.asked.push((a as u64, b as u64));
        let mut out = self.bytes[a..b].to_vec();
        if let Some(i) = self.flip.filter(|i| (a..b).contains(i)) {
            out[i - a] ^= 0xff;
        }
        Ok(out)
    }
}

impl RangeRead for Fake {
    fn tail(&mut self, n: u64) -> Result<(u64, Vec<u8>), String> {
        let len = self.bytes.len();
        Ok((len as u64, self.get(len.saturating_sub(n as usize), len)?))
    }
    fn range(&mut self, start: u64, end: u64) -> Result<Vec<u8>, String> {
        self.get(start as usize, end as usize)
    }
    fn left(&self) -> Option<std::time::Duration> {
        self.budget.map(|b| b.left())
    }
    fn spend(&mut self, d: std::time::Duration) {
        if let Some(b) = &mut self.budget {
            b.spent += d;
        }
    }
}

/// An update with a verifier that has the signers' DID documents in hand
/// (no sockets): every domain has the test key but `wrongkey.example`.
fn delta_with(src: &mut dyn RangeRead, ask: &PackAsk) -> Option<Value> {
    let (want, from) = (ask.hash.as_ref()?, ask.from.as_ref()?);
    update(src, ask, want, from, |sig, hash, _| match gay_core::pack_check::read_signature(sig) {
        Err(v) => v,
        Ok(s) => {
            let pk = if s.did == "did:web:wrongkey.example" { [9u8; 32] } else { ed25519_dalek::SigningKey::from_bytes(&SEED).verifying_key().to_bytes() };
            gay_core::pack_check::verdict(&s, hash, Ok(package::did_document(&s.did["did:web:".len()..], &pk)))
        }
    })
    .ok()
}

const SEED: [u8; 32] = [7u8; 32];

/// The signing key and DID server every package test shares
/// (crate::pkg::tests::signing): GAY_DID_WEB is process-wide, so a second
/// value here would break the other signature tests running beside these.
fn signing() {
    crate::pkg::tests::signing();
}

/// Noise, which doesn't deflate: a file of `n` bytes that is `seed`'s.
fn noise(seed: u32, n: usize) -> Vec<u8> {
    let mut x = seed.wrapping_mul(2654435761).max(1);
    (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as u8
        })
        .collect()
}

fn sign(id: &'static str) -> impl Fn(&str) -> String {
    move |hash: &str| crate::pkg::signature_for("farm", Some(&json!({"id": id})), Some("1.2.0"), hash).unwrap()
}

type Files<'a> = Vec<(&'a str, &'a [u8])>;

fn version<'a>(cover: &'a [u8], level: &'a [u8], music: &'a [u8], script: &'a [u8]) -> Files<'a> {
    vec![("main.ys", script), ("assets/cover.png", cover), ("assets/level.glb", level), ("assets/music.ogg", music)]
}

/// The old version, kept (signed by `id`), and its hash.
fn kept_old(files: &Files, id: &'static str) -> String {
    let (b, hash) = game_gay(files, Some(&sign(id)));
    let v = keep_game(&mut b.as_slice(), &ask(None), 200);
    assert_eq!((v["ok"].clone(), v["delta"].clone(), v["signature"]["did"].is_string()), (json!(true), json!(false), true), "{v}");
    assert_eq!(v["fetched"], b.len() as u64);
    hash
}

fn asking(hash: &str, from: &str) -> gay_http::PackAsk {
    gay_http::PackAsk { from: Some(from.into()), ..ask(Some(hash)) }
}

/// Every file of a kept folder, with its bytes.
fn tree(dir: &Path) -> Vec<(String, Vec<u8>)> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(root, &p, out);
            } else {
                out.push((p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"), std::fs::read(&p).unwrap()));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

fn leftovers() -> Vec<String> {
    std::fs::read_dir(packs::base().unwrap()).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.ends_with(".part")).collect()
}

#[test]
fn an_update_fetches_what_changed_and_keeps_what_a_whole_download_keeps() {
    let _turn = TURNS.lock().unwrap_or_else(|e| e.into_inner());
    let _ = home("delta-a");
    signing();
    let (cover, level, music) = (noise(1, 200_000), noise(2, 200_000), noise(3, 200_000));
    let old = kept_old(&version(&cover, &level, &music, b"!ys-0\n# one\n"), "example.org/farm");
    let level2 = noise(22, 200_000);
    let new_files = version(&cover, &level2, &music, b"!ys-0\n# two\n");
    let (b, hash) = game_gay(&new_files, Some(&sign("example.org/farm")));
    let mut src = Fake::new(&b);
    let a = asking(&hash, &old);
    let v = delta_with(&mut src, &a).expect("an update by ranges");
    assert_eq!((v["ok"].clone(), v["delta"].clone(), v["hash"].as_str()), (json!(true), json!(true), Some(hash.as_str())), "{v}");
    let fetched = v["fetched"].as_u64().unwrap();
    assert!((200_000..300_000).contains(&fetched), "{fetched} of {}", b.len());
    assert_eq!(v["size"], b.len() as u64);
    assert_eq!(a.progress.get(), (fetched, b.len() as u64));
    assert_eq!(v["signature"]["verified"], true);
    assert_eq!(v["game"]["title"], "Farm");
    // The bytes of the changed file came, the others' did not.
    let data: u64 = src.asked.iter().map(|(a, b)| b - a).sum();
    assert_eq!(data, fetched);
    // What is kept is what a whole download keeps.
    let dir = kept(&hash).unwrap();
    // (Its verdict differs: the whole download below has no DID document to check against.)
    let files_of = |d: &Path| -> Vec<(String, Vec<u8>)> { tree(d).into_iter().filter(|(p, _)| p != VERDICT).collect() };
    let by_delta = files_of(&dir);
    let kept_answer = packs::kept_answer(&ask(Some(&hash))).expect("kept whole");
    assert_eq!(kept_answer["delta"], false);
    std::fs::remove_dir_all(&dir).unwrap();
    let whole = keep_game(&mut b.as_slice(), &ask(None), 200);
    assert_eq!(files_of(&dir), by_delta);
    for k in ["ok", "status", "pack", "hash", "size", "files", "game"] {
        assert_eq!(whole[k], v[k], "{k}");
    }
    assert_eq!((whole["delta"].clone(), whole["fetched"].clone()), (json!(false), json!(b.len() as u64)));
    assert!(leftovers().is_empty(), "{:?}", leftovers());
}

#[test]
fn an_update_that_goes_wrong_falls_back_to_the_whole_download() {
    let _turn = TURNS.lock().unwrap_or_else(|e| e.into_inner());
    let _ = home("delta-b");
    signing();
    let (cover, level, music) = (noise(4, 200_000), noise(5, 200_000), noise(6, 200_000));
    let old = kept_old(&version(&cover, &level, &music, b"!ys-0\n# one\n"), "example.org/farm");
    let level2 = noise(55, 200_000);
    let new_files = version(&cover, &level2, &music, b"!ys-0\n# two\n");
    let (b, hash) = game_gay(&new_files, Some(&sign("example.org/farm")));
    let a = asking(&hash, &old);
    // Sanity: it works with an honest server.
    let good = delta_with(&mut Fake::new(&b), &a);
    assert!(good.is_some());
    std::fs::remove_dir_all(kept(&hash).unwrap()).unwrap();
    let nothing_kept = || assert!(kept(&hash).is_none_or(|d| !d.exists()), "nothing kept for the new hash");
    // The server answers 200 and ignores ranges.
    let mut s = Fake::new(&b);
    s.no_ranges = true;
    assert!(delta_with(&mut s, &a).is_none());
    nothing_kept();
    // An entry's bytes changed on the way: the zip's CRC or the index's SHA-256 says so.
    let at = b.windows(64).position(|w| w == &level2[..64]).unwrap() + 1000;
    let mut s = Fake::new(&b);
    s.flip = Some(at);
    assert!(delta_with(&mut s, &a).is_none());
    nothing_kept();
    // The old copy isn't kept (any more), or is another.
    assert!(delta_with(&mut Fake::new(&b), &asking(&hash, "sha256-nope")).is_none());
    assert!(delta_with(&mut Fake::new(&b), &ask(Some(&hash))).is_none());
    assert!(delta_with(&mut Fake::new(&b), &asking("sha256-other", &old)).is_none());
    // Not a package.
    assert!(delta_with(&mut Fake::new(b"PK nope"), &a).is_none());
    nothing_kept();
    // Another owner: the signature verifies, but reuse stops at the old copy's owner.
    let (other, other_hash) = game_gay(&new_files, Some(&sign("other.example/farm")));
    assert_eq!(other_hash, hash);
    assert!(delta_with(&mut Fake::new(&other), &a).is_none());
    nothing_kept();
    // A signature for other files.
    let wrong = sign("example.org/farm")("sha256-other");
    let (bad, _) = game_gay(&new_files, Some(&|_: &str| wrong.clone()));
    assert!(delta_with(&mut Fake::new(&bad), &a).is_none());
    nothing_kept();
    // Unsigned.
    let (unsigned, _) = game_gay(&new_files, None);
    assert!(delta_with(&mut Fake::new(&unsigned), &a).is_none());
    nothing_kept();
    // Most of it changed: not worth it.
    let (c3, l3, m3) = (noise(7, 200_000), noise(8, 200_000), noise(9, 200_000));
    let everything = version(&c3, &l3, &m3, b"!ys-0\n# three\n");
    let (all, all_hash) = game_gay(&everything, Some(&sign("example.org/farm")));
    let mut s = Fake::new(&all);
    assert!(delta_with(&mut s, &asking(&all_hash, &old)).is_none());
    assert!(s.asked.iter().all(|(a, b)| b - a <= 70_000), "only the ends were asked for: {:?}", s.asked);
    assert!(leftovers().is_empty(), "{:?}", leftovers());
}

#[test]
fn an_old_copy_without_a_known_signer_is_not_reused() {
    let _turn = TURNS.lock().unwrap_or_else(|e| e.into_inner());
    let _ = home("delta-c");
    signing();
    let (cover, level, music) = (noise(10, 100_000), noise(11, 100_000), noise(12, 100_000));
    let files = version(&cover, &level, &music, b"!ys-0\n# one\n");
    let (b, old) = game_gay(&files, None);
    assert_eq!(keep_game(&mut b.as_slice(), &ask(None), 200)["signature"], json!({"verified": false, "why": "unsigned"}));
    let level2 = noise(13, 100_000);
    let (n, hash) = game_gay(&version(&cover, &level2, &music, b"!ys-0\n# one\n"), Some(&sign("example.org/farm")));
    assert!(delta_with(&mut Fake::new(&n), &asking(&hash, &old)).is_none());
}

#[test]
fn an_old_copy_whose_signature_failed_is_not_signed_by_anyone() {
    let _turn = TURNS.lock().unwrap_or_else(|e| e.into_inner());
    let _ = home("delta-d");
    signing();
    let (cover, level, music) = (noise(14, 100_000), noise(15, 100_000), noise(16, 100_000));
    let old = kept_old(&version(&cover, &level, &music, b"!ys-0\n# one\n"), "example.org/farm");
    let level2 = noise(17, 100_000);
    let (n, hash) = game_gay(&version(&cover, &level2, &music, b"!ys-0\n# one\n"), Some(&sign("example.org/farm")));
    // The kept verdict failed, but names the DID the signature claimed (as pack_check::verdict does).
    let at = packs::kept_game(&old).unwrap().join(VERDICT);
    let good = std::fs::read_to_string(&at).unwrap();
    std::fs::write(&at, json!({"verified": false, "why": "its DID document could not be fetched", "did": "did:web:example.org", "id": "example.org/farm", "version": "1.2.0"}).to_string()).unwrap();
    assert!(delta_with(&mut Fake::new(&n), &asking(&hash, &old)).is_none());
    assert!(kept(&hash).is_none_or(|d| !d.exists()));
    // Verified, the same update goes through.
    std::fs::write(&at, good).unwrap();
    assert_eq!(delta_with(&mut Fake::new(&n), &asking(&hash, &old)).unwrap()["delta"], true);
}

#[test]
fn the_engines_own_files_are_written_new_not_through_a_link() {
    let _turn = TURNS.lock().unwrap_or_else(|e| e.into_inner());
    let (_, dir) = home("delta-e");
    let (a, b) = (dir.join("old.json"), dir.join("new.json"));
    std::fs::write(&a, b"the old copy's").unwrap();
    std::fs::hard_link(&a, &b).unwrap();
    packs::write_new(&b, b"the engine's").unwrap();
    assert_eq!(std::fs::read(&a).unwrap(), b"the old copy's");
    assert_eq!(std::fs::read(&b).unwrap(), b"the engine's");
    let left: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(left.len(), 2, "{left:?}");
}

#[test]
fn a_package_with_a_case_blind_meta_path_is_refused_whole_too() {
    let _turn = TURNS.lock().unwrap_or_else(|e| e.into_inner());
    let _ = home("delta-f");
    let (b, _) = game_gay(&[("main.ys", b"!ys-0\n"), (".GAY/signature.json", b"{}")], None);
    let v = keep_game(&mut b.as_slice(), &ask(None), 200);
    assert!(v["error"].as_str().unwrap_or("").contains(".GAY/signature.json"), "{v}");
    let e = gay_core::pack_check::check_game("farm".into(), None, 200, b).unwrap_err();
    assert!(e.contains(".GAY/signature.json"), "{e}");
}

#[test]
fn a_file_that_is_there_already_fails_the_update_and_the_old_copy_stays() {
    let _turn = TURNS.lock().unwrap_or_else(|e| e.into_inner());
    let (_, dir) = home("delta-g");
    let (old, root) = (dir.join("old"), dir.join("new"));
    std::fs::create_dir_all(old.join("assets")).unwrap();
    std::fs::create_dir_all(root.join("assets")).unwrap();
    let kept: &[u8] = b"the old copy's picture";
    std::fs::write(old.join("assets/a.png"), kept).unwrap();
    let planned = |path: &str, source: Source| delta::Planned { path: path.into(), size: kept.len() as u64, sha256: package::sha256_hex(kept), source };
    // As a disk that ignores case makes `A.png` the `a.png` reused (linked) just before:
    // a fetched file over it, and a second reuse onto it.
    std::fs::hard_link(old.join("assets/a.png"), root.join("assets/A.png")).unwrap();
    let fetched = [planned("assets/A.png", Source::Bytes(b"a fetched picture!!!!!".to_vec()))];
    let e = fill(&root, &old, &fetched).unwrap_err();
    assert!(e.contains("A.png"), "{e}");
    assert_eq!(std::fs::read(old.join("assets/a.png")).unwrap(), kept);
    let reused = [planned("assets/A.png", Source::Old("assets/a.png".into()))];
    let e = fill(&root, &old, &reused).unwrap_err();
    assert!(e.contains("there already"), "{e}");
    assert_eq!(std::fs::read(old.join("assets/a.png")).unwrap(), kept);
    // A clean folder takes both.
    let (fresh, _) = (dir.join("fresh"), ());
    std::fs::create_dir_all(&fresh).unwrap();
    fill(&fresh, &old, &[planned("assets/a.png", Source::Old("assets/a.png".into())), planned("b.ys", Source::Bytes(kept.to_vec()))]).unwrap();
    assert_eq!(std::fs::read(fresh.join("b.ys")).unwrap(), kept);
}

static VERIFY_GOT: std::sync::Mutex<Option<std::time::Duration>> = std::sync::Mutex::new(None);

#[test]
fn the_did_document_gets_only_the_network_time_left_and_counts_against_it() {
    let _turn = TURNS.lock().unwrap_or_else(|e| e.into_inner());
    let _ = home("delta-h");
    signing();
    let (cover, level, music) = (noise(18, 100_000), noise(19, 100_000), noise(20, 100_000));
    let old = kept_old(&version(&cover, &level, &music, b"!ys-0\n# one\n"), "example.org/farm");
    let level2 = noise(21, 100_000);
    let (n, hash) = game_gay(&version(&cover, &level2, &music, b"!ys-0\n# one\n"), Some(&sign("example.org/farm")));
    let mut src = Fake::new(&n);
    let mut budget = gay_http::NetBudget::new(std::time::Duration::from_secs(10));
    budget.spent = std::time::Duration::from_secs(7);
    src.budget = Some(budget);
    let v = update(&mut src, &asking(&hash, &old), &hash, &old, |sig, hash, left| {
        *VERIFY_GOT.lock().unwrap() = Some(left);
        // A slow DID server.
        std::thread::sleep(std::time::Duration::from_millis(50));
        let s = gay_core::pack_check::read_signature(sig).unwrap();
        let pk = ed25519_dalek::SigningKey::from_bytes(&SEED).verifying_key().to_bytes();
        gay_core::pack_check::verdict(&s, hash, Ok(package::did_document(&s.did["did:web:".len()..], &pk)))
    })
    .unwrap();
    assert_eq!(v["delta"], true);
    let got = VERIFY_GOT.lock().unwrap().unwrap();
    assert!(got <= std::time::Duration::from_secs(3), "{got:?}");
    // Its time is spent, as the range requests' would be.
    assert!(src.budget.unwrap().spent >= std::time::Duration::from_millis(7050));
}
