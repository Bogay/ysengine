use super::*;
use std::io::Write;

/// A `.gay` as gay_archive (crates/gay-formats/src/gay_file.rs) writes one: the comment, one top
/// folder, paths in order, media stored and the rest deflated.
fn gay(top: &str, files: &[(&str, &[u8])], sign: bool) -> (Vec<u8>, String) {
    let owned: Vec<(String, Vec<u8>)> = files.iter().map(|(p, b)| (p.to_string(), b.to_vec())).collect();
    let hash = package::tree_hash(&owned);
    let index = package::index("farm", Some("1.0.0"), Some("game"), &owned);
    let mut text = String::new();
    for k in ["format", "name", "version", "kind", "hash"] {
        text.push_str(&format!("{k}: {}\n", index[k]));
    }
    text.push_str("game:\n  title: Farm\nfiles:\n");
    for f in index["files"].as_array().unwrap() {
        text.push_str(&format!("- path: {}\n  size: {}\n  sha256: {}\n", f["path"], f["size"], f["sha256"]));
    }
    let mut all: Vec<(String, Vec<u8>)> = owned.clone();
    all.push((package::INDEX.into(), text.into_bytes()));
    if sign {
        all.push((package::SIGNATURE.into(), format!("{{\"hash\": \"{hash}\"}}").into_bytes()));
    }
    all.sort();
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    z.set_comment(package::GAY_COMMENT).unwrap();
    for (p, b) in all {
        let method = if p.ends_with(".png") { zip::CompressionMethod::Stored } else { zip::CompressionMethod::Deflated };
        z.start_file(format!("{top}/{p}"), zip::write::SimpleFileOptions::default().compression_method(method).last_modified_time(zip::DateTime::default())).unwrap();
        z.write_all(&b).unwrap();
    }
    (z.finish().unwrap().into_inner(), hash)
}

/// A server of one file that counts what it gives.
struct Server<'a> {
    bytes: &'a [u8],
    asked: Vec<(u64, u64)>,
}

impl<'a> Server<'a> {
    fn new(bytes: &'a [u8]) -> Server<'a> {
        Server { bytes, asked: Vec::new() }
    }
    fn run(&mut self, want: &str, old: &[(&str, &[u8])], limits: Limits) -> Result<Rebuilt, String> {
        let old: HashMap<String, String> = old.iter().map(|(p, b)| (package::sha256_hex(b), p.to_string())).collect();
        let bytes = self.bytes;
        let asked = RefCell::new(Vec::new());
        let r = rebuild(
            &mut |n| {
                let from = bytes.len().saturating_sub(n as usize);
                asked.borrow_mut().push((from as u64, bytes.len() as u64));
                Ok((bytes.len() as u64, bytes[from..].to_vec()))
            },
            &mut |a, b| {
                asked.borrow_mut().push((a, b));
                Ok(bytes[a as usize..b as usize].to_vec())
            },
            want,
            old,
            limits,
            &mut |_, _| {},
        );
        self.asked = asked.into_inner();
        r
    }
}

const LIMITS: Limits = Limits { pack: 1 << 30, total: 1 << 30, fetch: 1 << 30 };

/// A package big enough that its tail doesn't hold it all: noise doesn't deflate.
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

fn big() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("assets/a.png", noise(1, 300_000)),
        ("assets/b.png", noise(2, 300_000)),
        ("assets/c.png", noise(3, 300_000)),
        ("main.ys", b"say: hi\n".repeat(50)),
        ("plugin.yaml", b"kind: game\n".to_vec()),
    ]
}

fn refs<'a>(f: &'a [(&'static str, Vec<u8>)]) -> Vec<(&'a str, &'a [u8])> {
    f.iter().map(|(p, b)| (*p, b.as_slice())).collect()
}

fn fetched_files(r: &Rebuilt) -> Vec<&str> {
    r.files.iter().filter(|f| matches!(f.source, Source::Bytes(_))).map(|f| f.path.as_str()).collect()
}

#[test]
fn the_same_files_fetch_nothing_but_the_ends() {
    let files = big();
    let (zip, hash) = gay("farm-1.0.0", &refs(&files), true);
    let mut s = Server::new(&zip);
    let r = s.run(&hash, &refs(&files), LIMITS).unwrap();
    assert!(fetched_files(&r).is_empty());
    assert_eq!(r.files.len(), 5);
    assert!(r.signature.is_some());
    assert_eq!(r.game["title"], "Farm");
    assert!(r.fetched < 100_000, "{} bytes of {}", r.fetched, r.size);
    assert_eq!(r.size, zip.len() as u64);
}

#[test]
fn one_changed_file_is_one_range() {
    let old = big();
    let mut new = big();
    new[1].1 = noise(9, 300_000);
    let (zip, hash) = gay("farm-1.0.1", &refs(&new), true);
    let mut s = Server::new(&zip);
    let r = s.run(&hash, &refs(&old), LIMITS).unwrap();
    assert_eq!(fetched_files(&r), ["assets/b.png"]);
    let Source::Bytes(b) = &r.files[1].source else { panic!() };
    assert_eq!(b, &new[1].1);
    // The tail, the index, then the one file (the signature is beside the index).
    assert!(r.fetched < 400_000, "{}", r.fetched);
    assert!(s.asked.iter().filter(|(a, b)| b - a > 200_000).count() == 1, "{:?}", s.asked);
}

#[test]
fn renamed_added_and_removed_files() {
    let old = big();
    let mut new = big();
    // a.png moves, c.png goes, d.png and a script are new.
    new[0].0 = "assets/moved.png";
    new.remove(2);
    new.push(("assets/d.png", noise(4, 3_000)));
    new.push(("lib/util.ys", b"x: 1\n".to_vec()));
    let (zip, hash) = gay("farm-2.0.0", &refs(&new), false);
    let mut s = Server::new(&zip);
    let r = s.run(&hash, &refs(&old), LIMITS).unwrap();
    let mut got = fetched_files(&r);
    got.sort();
    assert_eq!(got, ["assets/d.png", "lib/util.ys"]);
    let moved = r.files.iter().find(|f| f.path == "assets/moved.png").unwrap();
    assert_eq!(moved.source, Source::Old("assets/a.png".into()));
    assert!(r.files.iter().all(|f| f.path != "assets/c.png"));
    assert_eq!(r.signature, None);
}

#[test]
fn near_entries_share_a_request_and_far_ones_do_not() {
    assert_eq!(merge(vec![(100, 200), (210, 300)], 64), [(100, 300)]);
    assert_eq!(merge(vec![(210, 300), (100, 200)], 64), [(100, 300)]);
    assert_eq!(merge(vec![(100, 200), (300, 400)], 64), [(100, 200), (300, 400)]);
    assert_eq!(merge(vec![(100, 400), (150, 200)], 0), [(100, 400)]);
    assert_eq!(merge(vec![], 64), []);
}

#[test]
fn many_small_changes_in_a_row_are_one_range() {
    let old: Vec<(String, Vec<u8>)> = (0..40).map(|i| (format!("assets/f{i:02}.png"), noise(i, 20_000))).collect();
    let mut new = old.clone();
    for i in [10, 11, 12, 30] {
        new[i].1 = noise(100 + i as u32, 20_000);
    }
    fn as_refs(v: &[(String, Vec<u8>)]) -> Vec<(&str, &[u8])> {
        v.iter().map(|(p, b)| (p.as_str(), b.as_slice())).collect()
    }
    let (zip, hash) = gay("farm-1.0.1", &as_refs(&new), true);
    let mut s = Server::new(&zip);
    let r = s.run(&hash, &as_refs(&old), LIMITS).unwrap();
    assert_eq!(fetched_files(&r).len(), 4);
    // Entries 10-12 touch; 30 is far (more than the gap) from them: two data requests.
    let data = s.asked.iter().filter(|(a, b)| *a < zip.len() as u64 - TAIL && b - a >= 20_000).count();
    assert_eq!(data, 2, "{:?}", s.asked);
}

#[test]
fn more_than_seventy_percent_changed_downloads_whole() {
    let old = big();
    let new: Vec<(&str, Vec<u8>)> = old.iter().map(|(p, b)| (*p, if p.ends_with(".png") { noise(b.len() as u32 + 7, b.len()) } else { b.clone() })).collect();
    let (zip, hash) = gay("farm-1.0.1", &refs(&new), true);
    let err = Server::new(&zip).run(&hash, &refs(&old), LIMITS).unwrap_err();
    assert!(err.contains("70%"), "{err}");
    // Half changed is still worth it.
    let mut half = big();
    half[0].1 = noise(50, 300_000);
    let (zip, hash) = gay("farm-1.0.1", &refs(&half), true);
    assert!(Server::new(&zip).run(&hash, &refs(&old), LIMITS).is_ok());
    // And a smaller cap on what is held in memory refuses it too.
    let err = Server::new(&zip).run(&hash, &refs(&old), Limits { fetch: 1000, ..LIMITS }).unwrap_err();
    assert!(err.contains("held at once"), "{err}");
}

/// Parts of a package of `total` bytes, as a Sparse.
fn sparse(total: u64) -> Sparse {
    Sparse(Rc::new(RefCell::new(Parts { total, at: 0, parts: BTreeMap::new(), fetched: 0, miss: None, bounds: Vec::new() })))
}

#[test]
fn what_the_changed_files_inflate_to_counts_against_the_memory_cap() {
    let old = big();
    // One changed file: a script that deflates to almost nothing but inflates to 2 MB.
    let mut new = big();
    new[3].1 = b"say: hello again\n".repeat(120_000);
    let (zip, hash) = gay("farm-1.0.1", &refs(&new), true);
    // Little is fetched (the 70% rule is far off), but what is held once it is inflated is over the cap.
    let fetched = Server::new(&zip).run(&hash, &refs(&old), LIMITS).unwrap().fetched;
    assert!(fetched < 200_000, "{fetched}");
    let err = Server::new(&zip).run(&hash, &refs(&old), Limits { fetch: 1 << 20, ..LIMITS }).unwrap_err();
    assert!(err.contains("held at once"), "{err}");
    // With room for it, the same update goes through.
    assert!(Server::new(&zip).run(&hash, &refs(&old), Limits { fetch: 3 << 20, ..LIMITS }).is_ok());
}

#[test]
fn bytes_a_read_missed_are_asked_for_through_the_same_checks() {
    let files = big();
    let (zip, hash) = gay("farm-1.0.0", &refs(&files), true);
    let old: HashMap<String, String> = refs(&files).iter().map(|(p, b)| (package::sha256_hex(b), p.to_string())).collect();
    // A tail of only the end record: the central directory is missed, and asked for.
    let eocd = 22 + package::GAY_COMMENT.len();
    let tail = zip[zip.len() - eocd..].to_vec();
    let d = Delta::new(zip.len() as u64, tail.clone(), &hash, old.clone(), LIMITS).unwrap();
    let Step::Need(r) = d.step().unwrap() else { panic!("the central directory first") };
    assert_eq!(r.len(), 1);
    let (a, b) = r[0];
    // It reaches no further than the end record already held (not the reader's buffer).
    assert!(b <= (zip.len() - eocd) as u64 && b > a, "{r:?}");
    // A cap too small for that read: refused, not fetched.
    let small = Delta::new(zip.len() as u64, tail, &hash, old, Limits { fetch: 100, ..LIMITS }).unwrap();
    assert!(small.step().unwrap_err().contains("held at once"));
    // Fetched, and counted.
    d.add(a, zip[a as usize..b as usize].to_vec());
    assert_eq!(d.fetched(), (eocd as u64) + (b - a));
    let mut steps = 0;
    loop {
        steps += 1;
        match d.step().unwrap() {
            Step::Done(r) => {
                assert!(r.files.iter().all(|f| matches!(f.source, Source::Old(_))));
                break;
            }
            Step::Need(rs) => {
                for (a, b) in rs {
                    d.add(a, zip[a as usize..b as usize].to_vec());
                }
            }
        }
        assert!(steps < 10);
    }
}

#[test]
fn parts_added_out_of_order_and_overlapping_are_read_right() {
    let total = 100u64;
    let bytes: Vec<u8> = (0..total as u8).collect();
    let s = sparse(total);
    let add = |a: usize, b: usize| s.0.borrow_mut().insert(a as u64, bytes[a..b].to_vec());
    // A long part, then a short one that starts inside it, then one that bridges a gap.
    add(10, 60);
    add(20, 30);
    add(70, 80);
    add(55, 72);
    add(0, 5);
    add(5, 10);
    assert!(s.have(0, 80) && s.have(15, 65) && !s.have(0, 81) && !s.have(80, 90));
    assert_eq!(s.0.borrow().parts.len(), 1, "touching and overlapping parts are one");
    let mut r = s.clone();
    for at in [0u64, 15, 25, 58, 79] {
        r.seek(SeekFrom::Start(at)).unwrap();
        let mut b = [0u8; 1];
        r.read_exact(&mut b).unwrap();
        assert_eq!(b[0], at as u8, "{at}");
    }
    // A part far away stays apart; one over both joins them.
    add(90, 95);
    assert_eq!(s.0.borrow().parts.len(), 2);
    add(75, 92);
    assert_eq!(s.0.borrow().parts.len(), 1);
    assert!(s.have(0, 95));
    assert_eq!(s.0.borrow().held(), 95);
}

#[test]
fn new_bytes_win_where_parts_overlap_and_a_part_grows_at_its_end() {
    let s = sparse(100);
    s.0.borrow_mut().insert(0, vec![1; 10]);
    // Right at its end: the same part, longer.
    s.0.borrow_mut().insert(10, vec![2; 10]);
    // Over its middle and past its end.
    s.0.borrow_mut().insert(15, vec![3; 10]);
    // A part further on, then one that starts inside the first and reaches into it.
    s.0.borrow_mut().insert(40, vec![5; 10]);
    s.0.borrow_mut().insert(22, vec![4; 20]);
    let p = s.0.borrow();
    assert_eq!(p.parts.len(), 1);
    let v = &p.parts[&0];
    let want: Vec<u8> = [vec![1; 10], vec![2; 5], vec![3; 7], vec![4; 20], vec![5; 8]].concat();
    assert_eq!(v, &want);
}

#[test]
fn an_index_path_that_is_meta_to_a_case_blind_disk_is_refused() {
    let files = vec![("main.ys", b"x: 1\n".as_slice()), (".GAY/signature.json", b"{}".as_slice())];
    let (zip, hash) = gay("farm-1.0.0", &files, true);
    let err = Server::new(&zip).run(&hash, &[], LIMITS).unwrap_err();
    assert!(err.contains(".GAY/signature.json"), "{err}");
}

#[test]
fn what_the_index_says_is_checked() {
    let files = big();
    let (zip, hash) = gay("farm-1.0.0", &refs(&files), true);
    // Not the hash asked for.
    let err = Server::new(&zip).run("sha256-nope", &refs(&files), LIMITS).unwrap_err();
    assert!(err.contains("hash"), "{err}");
    // A fetched file whose bytes were changed on the way: the zip's own CRC or the index's SHA-256 says so.
    let mut tampered = zip.clone();
    let i = tampered.windows(8).position(|w| w == &files[1].1[..8]).unwrap();
    tampered[i + 100] ^= 0xff;
    let old = [refs(&files)[0], refs(&files)[2]];
    let err = Server::new(&tampered).run(&hash, &old, LIMITS).unwrap_err();
    assert!(err.contains("checksum") || err.contains("match the index"), "{err}");
    // The same bytes, with the changed file reused from the old copy, never read.
    assert!(Server::new(&tampered).run(&hash, &refs(&files), LIMITS).is_ok());
}

#[test]
fn a_zip_that_is_not_a_gay_package_is_refused() {
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    z.start_file("a/x.txt", zip::write::SimpleFileOptions::default()).unwrap();
    z.write_all(b"hello").unwrap();
    let zip = z.finish().unwrap().into_inner();
    assert!(Server::new(&zip).run("sha256-x", &[], LIMITS).unwrap_err().contains("zip comment"));
    assert!(Server::new(b"not a zip at all").run("sha256-x", &[], LIMITS).is_err());
    assert!(Server::new(b"").run("sha256-x", &[], LIMITS).is_err());
}

#[test]
fn a_package_over_the_limit_is_refused() {
    let files = big();
    let (zip, hash) = gay("farm-1.0.0", &refs(&files), true);
    let err = Server::new(&zip).run(&hash, &refs(&files), Limits { pack: 1000, ..LIMITS }).unwrap_err();
    assert!(err.contains("more than"), "{err}");
    let err = Server::new(&zip).run(&hash, &refs(&files), Limits { total: 1000, ..LIMITS }).unwrap_err();
    assert!(err.contains("unpack"), "{err}");
}

#[test]
fn a_sparse_file_says_what_it_lacks() {
    let mut s = sparse(100);
    s.0.borrow_mut().insert(50, vec![7; 50]);
    let mut b = [0u8; 4];
    assert!(s.read(&mut b).is_err());
    // Up to the next part it has.
    assert_eq!(s.0.borrow().miss, Some((0, 50)));
    s.seek(SeekFrom::End(-10)).unwrap();
    assert_eq!(s.read(&mut b).unwrap(), 4);
    assert_eq!(b, [7; 4]);
    assert!(s.seek(SeekFrom::Current(-1000)).is_err());
    s.seek(SeekFrom::Start(100)).unwrap();
    assert_eq!(s.read(&mut b).unwrap(), 0);
}
