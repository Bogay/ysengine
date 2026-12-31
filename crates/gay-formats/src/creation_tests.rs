use super::*;

const GAME: &str = "gay-engine-website.bogay.workers.dev/rulewright";

fn about() -> About {
    About { game: GAME.into(), kind: "works".into(), version: 1, credit: Credit::default(), about: None, from: vec![] }
}

fn hash_of(s: &str) -> String {
    package::tree_hash(&[("data.txt".into(), s.into())])
}

/// A `.gay` with these files, `.gay/index.yaml` made for them and `meta` beside it.
fn gay(files: &[(&str, &[u8])], meta: &[(&str, &[u8])]) -> Vec<u8> {
    let files: Files = files.iter().map(|(p, b)| (p.to_string(), b.to_vec())).collect();
    let index = gay_file::index_yaml(&package::index("creation", Some("1.0.0"), Some("assets"), &files));
    let all: Files = files.into_iter().chain(meta.iter().map(|(p, b)| (p.to_string(), b.to_vec()))).collect();
    gay_file::gay_archive("any-name", &all, &index, None).unwrap()
}

/// A PNG with these chunks after its signature, checksums made for them.
fn png_of(chunks: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    for (name, data) in chunks {
        out.extend((data.len() as u32).to_be_bytes());
        let at = out.len();
        out.extend(*name);
        out.extend(*data);
        let mut crc = flate2::Crc::new();
        crc.update(&out[at..]);
        out.extend(crc.sum().to_be_bytes());
    }
    out
}

fn head_of(w: u32, h: u32, rest: [u8; 5]) -> Vec<u8> {
    [&w.to_be_bytes()[..], &h.to_be_bytes(), &rest].concat()
}

fn packed(rows: &[u8]) -> Vec<u8> {
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    std::io::Write::write_all(&mut z, rows).unwrap();
    z.finish().unwrap()
}

/// A picture of one colour, of the kind that a creation takes.
fn png(w: u32, h: u32) -> Vec<u8> {
    png_of(&[(b"IHDR", &head_of(w, h, [8, 2, 0, 0, 0])), (b"IDAT", &packed(&vec![0; (h * (1 + w * 3)) as usize])), (b"IEND", b"")])
}

fn with_yaml(yaml: &str) -> Result<Creation, Refused> {
    check(&gay(&[("plugin.yaml", MANIFEST.as_bytes()), (ABOUT, yaml.as_bytes()), ("data.txt", b"x")], &[]))
}

fn head(rest: &str) -> String {
    format!("format: 1\ngame: a.b/c\nkind: k\nversion: 1\n{rest}")
}

#[test]
fn a_packed_creation_reads_back() {
    let odd = "a \"b\" \\ c: #1 \u{2028}\u{200F}\u{FEFF}\u{FFFF}\u{85A9}\u{1F600}";
    let a = About {
        credit: Credit { title: Some(odd.into()), author: Some("2048".into()), license: Some("CC-BY-4.0".into()) },
        about: Some("one\n\n  two".into()),
        from: vec![Source { hash: hash_of("1"), credit: Credit { title: Some("}, x: {".into()), ..Default::default() } }, Source { hash: hash_of("2"), credit: Credit::default() }],
        ..about()
    };
    for t in DataType::ALL {
        let (bytes, c) = pack(&a, t, "{\"a\": 1}\n", &vec![("assets/a.png".into(), png(3, 2))]).unwrap();
        assert_eq!(c.about, a);
        assert_eq!(c.pictures, [Picture { name: "a".into(), size: (3, 2) }]);
        assert_eq!((c.data_type, c.data.as_str(), c.assets.len(), c.signature.clone()), (t, "{\"a\": 1}\n", 1, None));
        assert_eq!(pack(&a, t, "{\"a\": 1}\n", &c.assets).unwrap().0, bytes, "the same bytes again");
        // The other checks of a pack take it too.
        let files = crate::load::load::<load_archive::Files>(bytes.as_slice()).unwrap().0;
        let (files, _) = package::split_meta(package::strip_top(files));
        assert_eq!(package::tree_hash(&files), c.file);
        let yaml = files.iter().find(|(p, _)| p == ABOUT).unwrap();
        let v = crate::load::load::<crate::load::Yaml>(std::str::from_utf8(&yaml.1).unwrap()).unwrap().0;
        assert_eq!(v["title"], odd);
        assert_eq!(v["from"][0]["title"], "}, x: {");
    }
}

/// These can't change once a file is out.
#[test]
fn the_written_file_stays_as_it_is() {
    assert_eq!(MANIFEST.len(), 45);
    let a = About { credit: Credit { title: Some("\u{4E00}".into()), ..Default::default() }, ..about() };
    assert_eq!(write_about(&a), format!("format: 1\ngame: \"{GAME}\"\nkind: \"works\"\nversion: 1\ntitle: \"\u{4E00}\"\n"));
    let (_, c) = pack(&a, DataType::Txt, "0 1\n1 0\n", &vec![("assets/a.ogg".into(), b"abc".to_vec())]).unwrap();
    let content = |file: &str| package::tree_hash(&[("data.txt".into(), b"0 1\n1 0\n".to_vec()), (file.into(), b"abc".to_vec())]);
    assert_eq!(c.content, content("assets/a.ogg"));
    assert_eq!(content("assets/a.png"), "sha256-kP5TFLow4fzfFLJZc8yfL9epLt5VzZBqqP+wG7EVRso=");
}

#[test]
fn a_new_title_is_the_same_work_in_another_file() {
    let (_, a) = pack(&about(), DataType::Txt, "x", &vec![]).unwrap();
    let titled = About { credit: Credit { title: Some("t".into()), ..Default::default() }, ..about() };
    let (_, b) = pack(&titled, DataType::Txt, "x", &vec![]).unwrap();
    assert_eq!(a.content, b.content);
    assert_ne!(a.file, b.file);
}

/// Every character is read by this reader when any other YAML reader takes it, and else refused.
#[test]
fn characters_that_yaml_refuses_are_refused_everywhere() {
    let odd = (0..0xA1).chain([0x2028, 0xFEFF, 0xFFFD, 0xFFFE, 0xFFFF, 0x1F600]).filter_map(char::from_u32);
    for c in odd.filter(|c| !matches!(c, '\n' | '\r' | '\u{85}' | '\u{2028}')) {
        let yaml = head(&format!("# a{c}b\n"));
        let others = crate::load::load::<crate::load::Yaml>(&yaml).is_ok();
        assert_eq!(with_yaml(&yaml).is_ok(), others, "{c:?}");
    }
    assert!(with_yaml(&format!("\u{FEFF}{}", head(""))).is_ok());
}

#[test]
fn the_yaml_is_read_strictly() {
    assert!(with_yaml(&head("title: plain words\nlater: {a: [1, 2.5, true]}\n")).is_ok());
    assert_eq!(with_yaml(&head("title: \"\"\n")).unwrap().about.credit.title, None);
    for bad in [
        "title: 2048\n",
        "title: 1.5\n",
        "title: -.INF\n",
        "title: 0x1F\n",
        "title: true\n",
        "title: ~\n",
        "title:\n",
        "title: [a]\n",
        "title: !!str a\n",
        "title: ! a\n",
        "title: &a x\n",
        "title: a\nabout: b\ntitle: c\n",
        "later: &a x\n",
        "later: null\n",
        "later: {a: 1, \"a\": 2}\n",
        "title: \"a\\tb\"\n",
        "title: \"a\\u0085b\"\n",
        "title: |\n  a\n",
        "about: \"a\\rb\"\n",
        "license: \"MIT OR X\"\n",
        "from: {}\n",
        "from: [a]\n",
        "from: [{title: a}]\n",
        "from: [{hash: \"sha256-abc\"}]\n",
        "version: 2\n",
        "---\na: 1\n",
        "<<: *a\n",
    ] {
        assert_eq!(with_yaml(&head(bad)).map_err(|e| e.code), Err(Code::NotCreation), "{bad}");
    }
    let of = |format: &str, version: &str, game: &str, kind: &str| with_yaml(&format!("format: {format}\ngame: {game}\nkind: {kind}\nversion: {version}\n")).map(|_| ()).map_err(|e| e.code);
    assert_eq!(of("1", "1000000", "a.b/c", "k-2"), Ok(()));
    for v in ["0", "1000001", "1.0", "0x1", "+1", "01", "-1", "\"1\"", "1e0", "99999999999999999999"] {
        assert_eq!(of("1", v, "a.b/c", "k"), Err(Code::NotCreation), "version {v}");
    }
    for f in ["0", "1.0", "\"1\"", "+1", "2.0", "x"] {
        assert_eq!(of(f, "1", "a.b/c", "k"), Err(Code::NotCreation), "format {f}");
    }
    // A newer format is told before anything else about the file.
    for f in ["2", "99999999999999999999"] {
        assert_eq!(of(f, "x", "[]", "k"), Err(Code::Newer), "format {f}");
    }
    for g in ["rulewright", "A.b/c", "a.b/c/d", "a.b/"] {
        assert_eq!(of("1", "1", g, "k"), Err(Code::NotCreation), "game {g}");
    }
    for k in ["K", "2k", "k_a", "-k", "\u{4E00}"] {
        assert_eq!(of("1", "1", "a.b/c", k), Err(Code::NotCreation), "kind {k}");
    }
}

#[test]
fn lengths_are_in_bytes() {
    let title = |n: usize| pack(&About { credit: Credit { title: Some("\u{4E00}".repeat(n)), ..Default::default() }, ..about() }, DataType::Txt, "x", &vec![]);
    assert!(title(66).is_ok());
    assert!(title(67).is_err());
    let from = |n: usize| pack(&About { from: (0..n).map(|i| Source { hash: hash_of(&i.to_string()), credit: Credit::default() }).collect(), ..about() }, DataType::Txt, "x", &vec![]);
    assert!(from(16).is_ok());
    assert!(from(17).is_err());
}

#[test]
fn only_a_creations_own_files_are_taken() {
    let yaml = head("");
    let base: Vec<(&str, &[u8])> = vec![("plugin.yaml", MANIFEST.as_bytes()), (ABOUT, yaml.as_bytes()), ("data.txt", b"x")];
    let with = |p: &str, b: &[u8]| {
        let mut f = base.clone();
        f.push((p, b));
        check(&gay(&f, &[])).map(|_| ()).map_err(|e| e.code)
    };
    assert_eq!(with("assets/fur_2/a-b.glb", b""), Ok(()));
    let long = format!("assets/{}.png", "a".repeat(90));
    for p in ["LICENSE", "main.ys", "assets/a.webp", "assets/A.png", "assets/a.PNG", "assets/.png", "assets/a.b.png", "assets/_a.png", "assets/png", "b/a.png", ".GAY/a", "data.json", &long] {
        assert_eq!(with(p, b"{}"), Err(Code::NotCreation), "{p}");
    }
    assert!(check(&gay(&base, &[(AUTHOR, b"{}")])).is_ok_and(|c| c.signature == Some(b"{}".to_vec())));
    assert_eq!(check(&gay(&base, &[(".gay/more", b"")])).unwrap_err().code, Code::NotCreation);
    assert_eq!(check(&gay(&base, &[(AUTHOR, &[b' '; 4001])])).unwrap_err().code, Code::TooBig);
    assert_eq!(check(&gay(&[base[0], base[1]], &[])).unwrap_err().code, Code::NotCreation, "no data");
    assert_eq!(check(&gay(&[base[1], base[2]], &[])).unwrap_err().code, Code::NotCreation, "no plugin.yaml");
    assert_eq!(check(&gay(&[("plugin.yaml", b"name: creation\nkind: assets\n"), base[1], base[2]], &[])).unwrap_err().code, Code::NotCreation);
    assert_eq!(check(&gay(&[base[0], base[1], ("data.yaml", b"a: [")], &[])).unwrap_err().code, Code::NotCreation);
    assert_eq!(check(&gay(&[base[0], base[1], ("data.txt", b"\xff")], &[])).unwrap_err().code, Code::NotCreation);
    let twice = b"a: &a [1, 2]\nb: *a\n";
    assert_eq!(check(&gay(&[base[0], base[1], ("data.yaml", twice)], &[])).unwrap().data.as_bytes(), twice);
    let often = format!("a: &a {}\nb: [{}]\n", "w".repeat(100), "*a, ".repeat(30));
    assert!(check(&gay(&[base[0], base[1], ("data.yaml", often.as_bytes())], &[])).unwrap_err().why.contains("aliases"));
}

#[test]
fn damaged_and_large_files_are_told_apart() {
    let (bytes, _) = pack(&about(), DataType::Txt, "some data", &vec![]).unwrap();
    assert_eq!(check(b"hello").unwrap_err().code, Code::Damaged);
    assert_eq!(check(&bytes[..bytes.len() - 40]).unwrap_err().code, Code::Damaged);
    assert_eq!(check(&vec![0; MAX_FILE + 1]).unwrap_err().code, Code::TooBig);
    assert_eq!(pack(&about(), DataType::Txt, &" ".repeat(MAX_DATA + 1), &vec![]).unwrap_err().code, Code::TooBig);
    let many: Files = (0..MAX_FILES).map(|i| (format!("assets/{i}.ogg"), vec![])).collect();
    assert_eq!(pack(&about(), DataType::Txt, "x", &many).unwrap_err().code, Code::TooBig);
    // 40 MB of zeros in a small file (stored files don't shrink, so under another name).
    let bomb = gay(&[("zeros.txt", &vec![0; 40_000_000])], &[]);
    assert!(bomb.len() < 100_000);
    assert_eq!(check(&bomb).unwrap_err().code, Code::TooBig);
    let index = [b"# ".as_slice(), &vec![b'x'; MAX_INDEX]].concat();
    let files: Files = vec![("data.txt".into(), b"x".to_vec())];
    let long = gay_file::gay_archive("any-name", &files, std::str::from_utf8(&index).unwrap(), None).unwrap();
    assert_eq!(check(&long).unwrap_err().code, Code::TooBig);
    // An index that doesn't fit the files.
    let files: Files = vec![("data.txt".into(), b"x".to_vec())];
    let index = gay_file::index_yaml(&package::index("creation", None, Some("assets"), &[]));
    assert_eq!(check(&gay_file::gay_archive("t", &files, &index, None).unwrap()).unwrap_err().code, Code::Damaged);
}

#[test]
fn sources_are_listed_once_and_the_first_work_stays() {
    let s = |n: &str| Source { hash: hash_of(n), credit: Credit { title: Some(n.into()), ..Default::default() } };
    let titles = |v: Vec<Source>| v.into_iter().map(|s| s.credit.title.unwrap()).collect::<Vec<_>>().join(" ");
    assert_eq!(titles(from_sources(&[(s("a"), vec![s("x"), s("b")]), (s("b"), vec![s("y"), s("x")])])), "a b x y");
    let long: Vec<Source> = (0..16).map(|i| s(&i.to_string())).collect();
    assert_eq!(titles(from_sources(&[(s("a"), long)])), "a 0 1 2 3 4 5 6 7 8 9 10 11 12 13 15");
}

#[test]
fn shown_text_keeps_its_direction() {
    assert_eq!(shown("a\u{202E}b\u{2066}c\u{61C}\u{200F}\u{200D}\u{4E00}"), "abc\u{200D}\u{4E00}");
}

#[test]
fn a_file_written_again_keeps_its_hashes_and_nothing_else() {
    let yaml = head("title: plain words\nlater: {a: 1}\n");
    let picture = png(2, 2);
    let files: Vec<(&str, &[u8])> = vec![("plugin.yaml", MANIFEST.as_bytes()), (ABOUT, yaml.as_bytes()), ("data.txt", b"x"), ("assets/a.png", &picture)];
    let bytes = gay(&files, &[(AUTHOR, b"{\"later\": 1}")]);
    let (again, c) = repack(&bytes).unwrap();
    assert_eq!(c, check(&bytes).unwrap());
    let read = crate::load::load::<load_archive::Files>(again.as_slice()).unwrap().0;
    assert_eq!(read.len(), files.len() + 2);
    assert!(read.iter().any(|(p, b)| p.ends_with(AUTHOR) && b == b"{\"later\": 1}"));
    assert!(read.iter().any(|(p, b)| p.ends_with(ABOUT) && b == yaml.as_bytes()));
    assert!(read.iter().all(|(p, _)| p.starts_with("creation-1.0.0/")));
    assert_eq!(repack(&again).unwrap().0, again, "the same bytes again");
    // Text hidden in the index is gone.
    let index = format!("{}note: hidden\n", index_of(&files.iter().map(|(p, b)| (p.to_string(), b.to_vec())).collect()));
    let all: Files = files.iter().map(|(p, b)| (p.to_string(), b.to_vec())).collect();
    let noted = gay_file::gay_archive("x", &all, &index, None).unwrap();
    let (clean, _) = repack(&noted).unwrap();
    let read = crate::load::load::<load_archive::Files>(clean.as_slice()).unwrap().0;
    assert!(read.iter().all(|(_, b)| !String::from_utf8_lossy(b).contains("hidden")));
}

#[test]
fn a_picture_is_pixels_and_nothing_else() {
    let rgb = [8, 2, 0, 0, 0];
    let two = head_of(2, 2, rgb);
    let rows = packed(&[0, 1, 2, 3, 4, 5, 6, 4, 1, 2, 3, 4, 5, 6]);
    let of = |parts: &[(&[u8; 4], &[u8])]| check_picture(&png_of(parts));
    assert_eq!(of(&[(b"IHDR", &two), (b"IDAT", &rows), (b"IEND", b"")]), Ok((2, 2)));
    let (a, b) = rows.split_at(5);
    assert_eq!(of(&[(b"IHDR", &two), (b"IDAT", a), (b"IDAT", b""), (b"IDAT", b), (b"IEND", b"")]), Ok((2, 2)));
    assert_eq!(check_picture(&png(2048, 2048)), Ok((2048, 2048)));
    let rgba = head_of(1, 1, [8, 6, 0, 0, 0]);
    assert_eq!(of(&[(b"IHDR", &rgba), (b"IDAT", &packed(&[0; 5])), (b"IEND", b"")]), Ok((1, 1)));

    let idat = |b: &[u8]| of(&[(b"IHDR", &two), (b"IDAT", b), (b"IEND", b"")]).unwrap_err();
    assert!(idat(&packed(&[0; 13])).contains("fewer pixels"));
    assert!(idat(&packed(&[0; 15])).contains("more pixels"));
    assert!(idat(&packed(&vec![0; 40_000_000])).contains("more pixels"));
    assert!(idat(&[&rows[..], b"hidden"].concat()).contains("after its pixels"));
    assert!(idat(&packed(&[[0; 7], [5; 7]].concat())).contains("damaged"));
    assert!(idat(b"no zlib").contains("damaged"));
    assert!(idat(&rows[..rows.len() - 6]).contains("fewer pixels"));
    assert!(idat(b"").contains("fewer pixels"));
    let hidden = [(b"IHDR", &two[..]), (b"IDAT", &rows), (b"IDAT", b"hidden"), (b"IEND", b"")];
    assert!(of(&hidden).unwrap_err().contains("after its pixels"));
    for name in [b"tEXt", b"eXIf", b"iCCP", b"tRNS", b"acTL", b"PLTE"] {
        assert!(of(&[(b"IHDR", &two), (name, b"x"), (b"IDAT", &rows), (b"IEND", b"")]).unwrap_err().contains("more than pixels"));
        assert!(of(&[(b"IHDR", &two), (b"IDAT", &rows), (name, b"x"), (b"IEND", b"")]).unwrap_err().contains("more than pixels"));
    }
    for rest in [[16, 2, 0, 0, 0], [8, 0, 0, 0, 0], [8, 3, 0, 0, 0], [8, 2, 1, 0, 0], [8, 2, 0, 1, 0], [8, 2, 0, 0, 1]] {
        assert!(of(&[(b"IHDR", &head_of(2, 2, rest)), (b"IDAT", &rows), (b"IEND", b"")]).is_err(), "{rest:?}");
    }
    assert!(of(&[(b"IHDR", &head_of(0, 2, rgb)), (b"IDAT", &rows), (b"IEND", b"")]).is_err());
    assert!(of(&[(b"IDAT", &rows), (b"IEND", b"")]).is_err());
    // Rows of 2^32 bytes, a length of 0 in a 32-bit build, and more pixels than a u64 counts.
    for (w, h) in [(1_431_655_765, 1), (u32::MAX, u32::MAX), (2049, 1), (1, 2049)] {
        assert!(of(&[(b"IHDR", &head_of(w, h, rgb)), (b"IDAT", &rows), (b"IEND", b"")]).unwrap_err().contains("a side"), "{w} x {h}");
    }
    let whole = png(2, 2);
    for n in 0..whole.len() {
        assert!(check_picture(&whole[..n]).is_err(), "cut at {n}");
    }
    assert!(check_picture(&[&whole[..], b"x"].concat()).unwrap_err().contains("after its end"));
    let mut wrong = whole;
    wrong[20] ^= 1;
    assert!(check_picture(&wrong).unwrap_err().contains("checksum"));
}

#[test]
fn pictures_have_limits_that_are_checked_before_they_are_unpacked() {
    let try_pack = |files: Files| pack(&about(), DataType::Txt, "x", &files).map(|(_, c)| c.pictures.len()).map_err(|e| e.code);
    let many = |n: usize, w: u32, h: u32| (0..n).map(|i| (format!("assets/p{i:02}.png"), png(w, h))).collect::<Files>();
    assert_eq!(try_pack(many(16, 4, 4)), Ok(16));
    assert_eq!(try_pack(many(17, 4, 4)), Err(Code::TooBig));
    assert_eq!(try_pack(many(1, 2049, 1)), Err(Code::TooBig));
    assert_eq!(try_pack(many(2, 2048, 2048)), Ok(2));
    assert_eq!(try_pack([many(2, 2048, 2048), vec![("assets/q.png".into(), png(1, 1))]].concat()), Err(Code::TooBig));
    let name = |p: &str| try_pack(vec![(p.into(), png(1, 1))]);
    assert_eq!(name(&format!("assets/{}.png", "a".repeat(32))), Ok(1));
    assert_eq!(name(&format!("assets/{}.png", "a".repeat(33))), Err(Code::NotCreation));
    assert_eq!(name("assets/in/a.png"), Err(Code::NotCreation));

    // Damaged rows: a reader that takes no pictures never gets to them.
    let bad = png_of(&[(b"IHDR", &head_of(9, 9, [8, 2, 0, 0, 0])), (b"IDAT", b"no zlib"), (b"IEND", b"")]);
    let yaml = head("");
    let file = gay(&[("plugin.yaml", MANIFEST.as_bytes()), (ABOUT, yaml.as_bytes()), ("data.txt", b"x"), ("assets/a.png", &bad)], &[]);
    assert_eq!(check(&file).unwrap_err().code, Code::NotCreation);
    assert_eq!(repack(&file).unwrap_err().code, Code::NotCreation);
    let none = |c: &Creation| {
        assert_eq!(c.pictures[0].size, (9, 9));
        refuse(Code::TooBig, "none")
    };
    assert_eq!(check_if(&file, none).unwrap_err().why, "none");
}
