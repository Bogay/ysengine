//! A player's creation: one work a game's player shares (a blueprint, a level, a pattern), as a
//! `.gay` asset pack with `creation.yaml` and one data file (docs/creation.md, "The file").
//! [`pack`] writes one, [`check`] reads one and [`repack`] writes a stranger's again, the same on the desktop, in the browser and on a
//! server. A creation comes from a stranger: whatever is not written as the page says is refused.

use crate::load::{Fuzzable, InputKind, LoadError};
use crate::package::{self, Files};
use crate::creation_png::{self, Png};
use crate::{gay_file, load_archive, plugin_manifest};
use gay_ys_front::yaml::{EventType, Parser, ScalarStyle, YEvent};

/// The `format` this engine writes and reads.
pub const FORMAT: u32 = 1;
/// The most bytes of the file, of all it unpacks to, and of the parts of it.
pub const MAX_FILE: usize = 8_000_000;
pub const MAX_UNPACKED: u64 = 32_000_000;
pub const MAX_DATA: usize = 4_000_000;
pub const MAX_ABOUT_FILE: usize = 32_000;
pub const MAX_AUTHOR_FILE: usize = 4_000;
pub const MAX_INDEX: usize = 128_000;
/// The most files in it, `.gay/` ones included.
pub const MAX_FILES: usize = 200;
/// The most pictures in it, their longest side (what WebGL2 always draws) and their pixels together:
/// 32 MiB once they are decoded.
pub const MAX_PICTURES: usize = 16;
pub const MAX_PICTURE_SIDE: u32 = 2048;
pub const MAX_PICTURE_PIXELS: u64 = 1 << 23;
/// The longest name of one.
pub const MAX_PICTURE_NAME: usize = 32;
/// The most works a creation says it is made from.
pub const MAX_FROM: usize = 16;
/// The largest `version`.
pub const MAX_VERSION: u32 = 1_000_000;

/// What the creation is.
pub const ABOUT: &str = "creation.yaml";
/// The author's signature: kept for later, not read yet.
pub const AUTHOR: &str = ".gay/author.json";
/// Every creation's plugin.yaml, byte for byte.
pub const MANIFEST: &str = "name: creation\nversion: \"1.0.0\"\nkind: assets\n";
const NAME: &str = "creation";
const PACK_VERSION: &str = "1.0.0";
const ASSETS: &str = "assets/";
const ASSET_ENDINGS: [&str; 3] = ["png", "ogg", "glb"];
/// How deep creation.yaml may nest: the fields use three levels.
const MAX_DEPTH: usize = 16;

/// What the content is written in: the ending of the data file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataType {
    Json,
    Yaml,
    Txt,
}

impl DataType {
    pub const ALL: [DataType; 3] = [DataType::Json, DataType::Yaml, DataType::Txt];

    pub fn name(self) -> &'static str {
        match self {
            DataType::Json => "json",
            DataType::Yaml => "yaml",
            DataType::Txt => "txt",
        }
    }

    pub fn from_name(name: &str) -> Option<DataType> {
        DataType::ALL.into_iter().find(|t| t.name() == name)
    }

    fn file(self) -> &'static str {
        match self {
            DataType::Json => "data.json",
            DataType::Yaml => "data.yaml",
            DataType::Txt => "data.txt",
        }
    }
}

/// What a work is called and by whom, for the creation itself and for one it is made from. The
/// author is only what the file says.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Credit {
    pub title: Option<String>,
    pub author: Option<String>,
    /// An SPDX id. One the reader doesn't know counts as none.
    pub license: Option<String>,
}

/// A work the creation is made from: its content hash and credit.
#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    pub hash: String,
    pub credit: Credit,
}

/// creation.yaml.
#[derive(Debug, Clone, PartialEq)]
pub struct About {
    /// The full name of the game that defines the content, `<domain>/<name>`.
    pub game: String,
    pub kind: String,
    /// The version of this kind of content, counted by the game from 1.
    pub version: u32,
    pub credit: Credit,
    pub about: Option<String>,
    pub from: Vec<Source>,
}

/// A picture of a creation: `assets/<name>.png`, one of the kind that creation_png.rs reads.
#[derive(Debug, Clone, PartialEq)]
pub struct Picture {
    pub name: String,
    pub size: (u32, u32),
}

impl Picture {
    /// Where the picture called `name` is in a creation.
    pub fn path(name: &str) -> String {
        format!("{ASSETS}{name}.png")
    }
}

/// A creation read and checked. The game still checks the data's values.
#[derive(Debug, Clone, PartialEq)]
pub struct Creation {
    pub about: About,
    pub data_type: DataType,
    pub data: String,
    /// The files under `assets/`, with that in their paths.
    pub assets: Files,
    /// What the pictures among them are, in the same order.
    pub pictures: Vec<Picture>,
    /// The hash of the data and the assets: the same work under another title has the same.
    pub content: String,
    /// The hash of every file outside `.gay/`, as `gay pkg show` gives it.
    pub file: String,
    /// `.gay/author.json`, for whoever passes the same file on.
    pub signature: Option<Vec<u8>>,
}

/// Why a file is no creation this engine reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    /// Over one of the sizes above.
    TooBig,
    /// No `.gay`, or one that was changed or cut short.
    Damaged,
    /// A `.gay` that breaks the rules of a creation.
    NotCreation,
    /// Written in a newer `format`: the game needs an update.
    Newer,
}

impl Code {
    pub fn name(self) -> &'static str {
        match self {
            Code::TooBig => "too-big",
            Code::Damaged => "damaged",
            Code::NotCreation => "not-creation",
            Code::Newer => "newer",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Refused {
    pub code: Code,
    pub why: String,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.why)
    }
}

impl std::error::Error for Refused {}

fn refuse<T>(code: Code, why: impl Into<String>) -> Result<T, Refused> {
    Err(Refused { code, why: why.into() })
}

fn wrong<T>(why: impl Into<String>) -> Result<T, Refused> {
    refuse(Code::NotCreation, why)
}

fn too_big<T>(what: &str, max: usize) -> Result<T, Refused> {
    refuse(Code::TooBig, format!("{what} is over {max} bytes"))
}

impl Fuzzable for Creation {
    const KINDS: &'static [InputKind] = &[InputKind::Creation];
    type Input<'a> = &'a [u8];
    fn parse(bytes: &[u8]) -> Result<Creation, LoadError> {
        check(bytes).map_err(|e| LoadError(e.why))
    }
}

//---------------------------------------------------------------- the archive

/// Read a creation's `.gay` and check all that holds for any game's.
pub fn check(bytes: &[u8]) -> Result<Creation, Refused> {
    check_if(bytes, |_| Ok(()))
}

/// [`check`], but `takes` sees the creation before its pictures are unpacked, so that a reader who
/// takes none, or smaller ones, does no work for them. What it is given is not all checked yet.
pub fn check_if<E: From<Refused>>(bytes: &[u8], takes: impl FnOnce(&Creation) -> Result<(), E>) -> Result<Creation, E> {
    let (creation, _) = read(bytes)?;
    takes(&creation)?;
    unpack_pictures(&creation)?;
    Ok(creation)
}

/// Check that a picture is of the kind that a creation takes, and give its size.
pub fn check_picture(png: &[u8]) -> Result<(u32, u32), String> {
    let png = creation_png::read(png)?;
    let (w, h) = png.size;
    if w.max(h) > MAX_PICTURE_SIDE {
        return Err(format!("is {w} x {h}, over {MAX_PICTURE_SIDE} a side"));
    }
    png.unpack()?;
    Ok(png.size)
}

fn unpack_pictures(c: &Creation) -> Result<(), Refused> {
    for (p, b) in c.assets.iter().filter(|(p, _)| p.ends_with(".png")) {
        check_picture(b).or_else(|e| wrong(format!("{p} {e}")))?;
    }
    Ok(())
}

/// What the pictures in `assets` are, from their headers.
fn pictures(assets: &Files) -> Result<Vec<Picture>, Refused> {
    let (mut out, mut pixels) = (Vec::new(), 0);
    for (p, b) in assets {
        let Some(name) = p.strip_prefix(ASSETS).and_then(|p| p.strip_suffix(".png")) else { continue };
        if name.contains('/') || name.len() > MAX_PICTURE_NAME {
            return wrong(format!("{p}: a picture is {ASSETS}<name>.png, the name at most {MAX_PICTURE_NAME} letters"));
        }
        let Png { size: (w, h), .. } = creation_png::read(b).or_else(|e| wrong(format!("{p} {e}")))?;
        pixels += u64::from(w) * u64::from(h);
        if w.max(h) > MAX_PICTURE_SIDE {
            return refuse(Code::TooBig, format!("{p} is {w} x {h}, over {MAX_PICTURE_SIDE} a side"));
        }
        out.push(Picture { name: name.to_string(), size: (w, h) });
    }
    if out.len() > MAX_PICTURES {
        return refuse(Code::TooBig, format!("it has over {MAX_PICTURES} pictures"));
    }
    if pixels > MAX_PICTURE_PIXELS {
        return refuse(Code::TooBig, format!("its pictures have over {MAX_PICTURE_PIXELS} pixels together"));
    }
    Ok(out)
}

/// [`check`] a creation, and write its files again as [`pack`] writes them. What the hashes don't
/// cover (the index's own text, times, bytes after the archive) is left out, so whoever passes a
/// stranger's file on knows all that is in it. The files keep their bytes, so the hashes stay, and
/// so does the author's signature.
pub fn repack(bytes: &[u8]) -> Result<(Vec<u8>, Creation), Refused> {
    let (creation, mut files) = read(bytes)?;
    unpack_pictures(&creation)?;
    let index = index_of(&files);
    files.extend(creation.signature.iter().map(|s| (AUTHOR.to_string(), s.clone())));
    let bytes = archive(&files, &index)?;
    // The same bytes, so the pictures aren't unpacked again.
    let (again, _) = read(&bytes)?;
    if again != creation {
        return refuse(Code::Damaged, "the file is not the same when it is written again");
    }
    Ok((bytes, again))
}

fn index_of(files: &Files) -> String {
    gay_file::index_yaml(&package::index(NAME, Some(PACK_VERSION), Some(plugin_manifest::ASSETS), files))
}

fn archive(files: &Files, index: &str) -> Result<Vec<u8>, Refused> {
    gay_file::gay_archive(&format!("{NAME}-{PACK_VERSION}"), files, index, None).or_else(|e| refuse(Code::Damaged, e.to_string()))
}

/// The creation in `bytes`, and its files outside `.gay/`. Of the pictures only the headers are read.
fn read(bytes: &[u8]) -> Result<(Creation, Files), Refused> {
    if bytes.len() > MAX_FILE {
        return too_big("the file", MAX_FILE);
    }
    let mut files: Files = Vec::new();
    let mut over = false;
    let comment = load_archive::zip_each(std::io::Cursor::new(bytes), MAX_UNPACKED, |path, r| {
        if files.len() >= MAX_FILES {
            over = true;
            return Err(format!("more than {MAX_FILES} files"));
        }
        let mut b = Vec::new();
        r.read_to_end(&mut b).map_err(|e| {
            over |= e.kind() == std::io::ErrorKind::Other;
            e.to_string()
        })?;
        files.push((path.to_string(), b));
        Ok(())
    });
    match comment {
        Err(e) => return refuse(if over { Code::TooBig } else { Code::Damaged }, e.0),
        Ok(c) if c != package::GAY_COMMENT => return refuse(Code::Damaged, format!("not a .gay file (no {:?} zip comment)", package::GAY_COMMENT)),
        Ok(_) => {}
    }
    // What is in .gay/ is looked at before split_meta leaves it out.
    let files = package::strip_top(files);
    let meta = format!("{}/", package::META_DIR);
    let extra = files.iter().find(|(p, _)| p.starts_with(&meta) && p != package::INDEX && p != AUTHOR).map(|(p, _)| p.clone());
    let signature = files.iter().find(|(p, _)| p == AUTHOR).map(|(_, b)| b.clone());
    let (files, index) = package::split_meta(files);
    let Some(index) = index else { return refuse(Code::Damaged, format!("no {}", package::INDEX)) };
    if index.len() > MAX_INDEX {
        return too_big(package::INDEX, MAX_INDEX);
    }
    package::check_index(&index, &files).or_else(|e| refuse(Code::Damaged, e))?;
    if package::index_kind(&index).as_deref() != Some(plugin_manifest::ASSETS) {
        return wrong(format!("{} doesn't say kind: assets", package::INDEX));
    }
    let find = |name: &str| files.iter().find(|(p, _)| p == name).map(|(_, b)| b.as_slice());
    let Some(about) = find(ABOUT) else { return wrong(format!("no {ABOUT}")) };
    // The format comes first: a newer one may have other files and fields.
    let about = read_about(about)?;
    if let Some(p) = extra {
        return wrong(format!("{p} doesn't belong in a creation"));
    }
    if signature.as_ref().is_some_and(|s| s.len() > MAX_AUTHOR_FILE) {
        return too_big(AUTHOR, MAX_AUTHOR_FILE);
    }
    if find(plugin_manifest::FILE) != Some(MANIFEST.as_bytes()) {
        return wrong(format!("its {} is not a creation's", plugin_manifest::FILE));
    }
    for (p, _) in &files {
        if p != ABOUT && p != plugin_manifest::FILE && !DataType::ALL.iter().any(|t| t.file() == p) && !asset_path(p) {
            return wrong(format!("{p} doesn't belong in a creation"));
        }
    }
    let mut found = DataType::ALL.into_iter().filter_map(|t| Some((t, find(t.file())?)));
    let Some((data_type, data)) = found.next() else { return wrong("no data.json, data.yaml or data.txt") };
    if found.next().is_some() {
        return wrong("more than one data file");
    }
    if data.len() > MAX_DATA {
        return too_big(data_type.file(), MAX_DATA);
    }
    let Ok(data) = std::str::from_utf8(data).map(str::to_string) else { return wrong(format!("{} is not UTF-8 text", data_type.file())) };
    if data_type == DataType::Yaml
        && let Err(e) = crate::load::bounded_yaml(&data)
    {
        return wrong(format!("{}: {e}", data_type.file()));
    }
    let content: Files = files.iter().filter(|(p, _)| p == data_type.file() || p.starts_with(ASSETS)).cloned().collect();
    let content_hash = package::tree_hash(&content);
    let file = package::tree_hash(&files);
    let assets = content.into_iter().filter(|(p, _)| p.starts_with(ASSETS)).collect();
    let pictures = pictures(&assets)?;
    Ok((Creation { about, data_type, data, assets, pictures, content: content_hash, file, signature }, files))
}

/// Whether a creation may hold a file at `p`: `assets/` and then lowercase names that every disk
/// can hold, ending in `.png`, `.ogg` or `.glb`.
fn asset_path(p: &str) -> bool {
    let word = |s: &str| {
        s.bytes().next().is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit()) && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
    };
    let Some((path, ending)) = p.strip_prefix(ASSETS).and_then(|p| p.rsplit_once('.')) else { return false };
    p.len() <= 100 && ASSET_ENDINGS.contains(&ending) && path.split('/').all(word)
}

/// Write a creation, and read it back: what this gives, [`check`] takes. The same creation gives
/// the same bytes.
pub fn pack(about: &About, data_type: DataType, data: &str, assets: &Files) -> Result<(Vec<u8>, Creation), Refused> {
    let mut files = assets.clone();
    files.push((plugin_manifest::FILE.into(), MANIFEST.into()));
    files.push((ABOUT.into(), write_about(about).into()));
    files.push((data_type.file().into(), data.into()));
    let bytes = archive(&files, &index_of(&files))?;
    let read = check(&bytes)?;
    Ok((bytes, read))
}

//-------------------------------------------------------------- creation.yaml

/// creation.yaml's text: a flat map, decimal numbers, text in double quotes, and one line for each
/// work it is made from.
fn write_about(a: &About) -> String {
    let credit = |c: &Credit| [("title", c.title.clone()), ("author", c.author.clone()), ("license", c.license.clone())];
    let given = |v: Option<String>| v.filter(|v| !v.is_empty());
    let mut out = format!("format: {FORMAT}\ngame: {}\nkind: {}\nversion: {}\n", quoted(&a.game), quoted(&a.kind), a.version);
    let [title, author, license] = credit(&a.credit);
    for (k, v) in [title, ("about", a.about.clone()), author, license] {
        if let Some(v) = given(v) {
            out.push_str(&format!("{k}: {}\n", quoted(&v)));
        }
    }
    if !a.from.is_empty() {
        out.push_str("from:\n");
    }
    for s in &a.from {
        out.push_str(&format!("  - {{hash: {}", quoted(&s.hash)));
        for (k, v) in credit(&s.credit) {
            if let Some(v) = given(v) {
                out.push_str(&format!(", {k}: {}", quoted(&v)));
            }
        }
        out.push_str("}\n");
    }
    out
}

fn quoted(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            // Controls, YAML's other line breaks, and what a YAML text may not hold as it is.
            c if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}' | '\u{FEFF}' | '\u{FFFE}' | '\u{FFFF}') => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Whether YAML lets `c` stand in a text as it is: no controls but tabs and line breaks.
fn may_stand(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | '\u{85}') || !(c.is_control() || matches!(c, '\u{FFFE}' | '\u{FFFF}'))
}

/// A value of creation.yaml. `plain` text had no quotes.
enum Node {
    Text { text: String, plain: bool },
    List(Vec<Node>),
    Map(Fields),
}

type Fields = Vec<(String, Node)>;

fn read_about(bytes: &[u8]) -> Result<About, Refused> {
    if bytes.len() > MAX_ABOUT_FILE {
        return too_big(ABOUT, MAX_ABOUT_FILE);
    }
    let Ok(text) = std::str::from_utf8(bytes) else { return wrong(format!("{ABOUT} is not UTF-8 text")) };
    // Other YAML readers refuse the whole text, also when it is only a comment.
    if let Some(c) = text.chars().find(|c| !may_stand(*c)) {
        return wrong(format!("{ABOUT} has the character {c:?}, which YAML takes only as an escape in quotes"));
    }
    let events = Parser::new(text).events().or_else(|e| wrong(format!("{ABOUT}: {}", e.message)))?;
    if events.iter().filter(|e| e.typ == EventType::DocumentStart).count() != 1 {
        return wrong(format!("{ABOUT} should be one YAML document"));
    }
    let mut events = events.into_iter().filter(|e| !matches!(e.typ, EventType::StreamStart | EventType::StreamEnd | EventType::DocumentStart | EventType::DocumentEnd));
    let Some(first) = events.next() else { return wrong(format!("{ABOUT} is empty")) };
    let Node::Map(m) = node(first, &mut events, 0)? else { return wrong(format!("{ABOUT} should be a map")) };

    match field(&m, "format").and_then(whole) {
        Some(Whole::Is(FORMAT)) => {}
        Some(Whole::Is(n)) if n > FORMAT => return refuse(Code::Newer, format!("{ABOUT}: format {n} is newer than this engine reads ({FORMAT})")),
        Some(Whole::Huge) => return refuse(Code::Newer, format!("{ABOUT}: its format is newer than this engine reads ({FORMAT})")),
        _ => return wrong(format!("{ABOUT}: format should be {FORMAT}")),
    }
    // The parser above takes some texts that others refuse. With no aliases left in it, this is quick.
    crate::load::bounded_yaml(text.strip_prefix('\u{FEFF}').unwrap_or(text)).or_else(|e| wrong(format!("{ABOUT}: {e}")))?;
    let need = |k: &str, max: usize| text_field(&m, k, max, false)?.map_or_else(|| wrong(format!("{ABOUT}: no {k}")), Ok);
    let game = need("game", 318)?;
    if let Err(e) = check_game(&game) {
        return wrong(format!("{ABOUT}: {e}"));
    }
    let kind = need("kind", 32)?;
    if let Err(e) = check_kind(&kind) {
        return wrong(format!("{ABOUT}: {e}"));
    }
    let version = match field(&m, "version").and_then(whole) {
        Some(Whole::Is(n)) if (1..=MAX_VERSION).contains(&n) => n,
        _ => return wrong(format!("{ABOUT}: version should be a whole number from 1 to {MAX_VERSION}")),
    };
    let mut from = Vec::new();
    match field(&m, "from") {
        None => {}
        Some(Node::List(l)) if l.len() <= MAX_FROM => {
            for n in l {
                let Node::Map(m) = n else { return wrong(format!("{ABOUT}: from should list maps")) };
                match text_field(m, "hash", 51, false)? {
                    Some(hash) if is_hash(&hash) => from.push(Source { hash, credit: read_credit(m)? }),
                    _ => return wrong(format!("{ABOUT}: from needs each work's hash, sha256-...")),
                }
            }
        }
        Some(_) => return wrong(format!("{ABOUT}: from should be a list of at most {MAX_FROM} works")),
    }
    Ok(About { game, kind, version, credit: read_credit(&m)?, about: text_field(&m, "about", 3_000, true)?, from })
}

fn read_credit(m: &Fields) -> Result<Credit, Refused> {
    let license = text_field(m, "license", 64, false)?;
    if let Some(l) = &license
        && !l.bytes().all(|b| b.is_ascii_alphanumeric() || b".-+".contains(&b))
    {
        return wrong(format!("{ABOUT}: license should be one SPDX id"));
    }
    Ok(Credit { title: text_field(m, "title", 200, false)?, author: text_field(m, "author", 100, false)?, license })
}

/// Whether `game` is a game's full name, `<domain>/<name>`.
pub fn check_game(game: &str) -> Result<(), String> {
    plugin_manifest::parse_id(game).map(|_| ()).map_err(|_| format!("game should be the game's package id, <domain>/<name>, not {game:?}"))
}

/// Whether `kind` names a kind of content.
pub fn check_kind(kind: &str) -> Result<(), String> {
    let ok = kind.len() <= 32 && kind.starts_with(|c: char| c.is_ascii_lowercase()) && kind.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if ok { Ok(()) } else { Err(format!("kind should be at most 32 of a-z, 0-9 and -, a letter first, not {kind:?}")) }
}

/// Whether `h` is a hash as [`package::tree_hash`] writes one.
pub fn is_hash(h: &str) -> bool {
    use base64::Engine;
    h.strip_prefix("sha256-").is_some_and(|b| base64::engine::general_purpose::STANDARD.decode(b).is_ok_and(|b| b.len() == 32))
}

/// The event `e` and what belongs to it, as a value. What another YAML reader could take
/// differently is refused anywhere, in fields this engine doesn't know too.
fn node(e: YEvent, events: &mut impl Iterator<Item = YEvent>, depth: usize) -> Result<Node, Refused> {
    let cut = || Refused { code: Code::NotCreation, why: format!("{ABOUT} ends too early") };
    if e.typ == EventType::Alias || !e.anchor.is_empty() {
        return wrong(format!("{ABOUT} may have no anchors or aliases"));
    }
    if !e.tag.is_empty() {
        return wrong(format!("{ABOUT} may have no tags"));
    }
    if depth > MAX_DEPTH {
        return wrong(format!("{ABOUT} nests too deep"));
    }
    match e.typ {
        EventType::Scalar => {
            let Ok(text) = String::from_utf8(e.value) else { return wrong(format!("{ABOUT} is not UTF-8 text")) };
            let plain = e.style == ScalarStyle::Plain;
            if plain && matches!(text.as_str(), "" | "~" | "null" | "Null" | "NULL") {
                return wrong(format!("{ABOUT} may have no empty values (null)"));
            }
            Ok(Node::Text { text, plain })
        }
        EventType::SequenceStart => {
            let mut out = Vec::new();
            loop {
                let e = events.next().ok_or_else(cut)?;
                if e.typ == EventType::SequenceEnd {
                    return Ok(Node::List(out));
                }
                out.push(node(e, events, depth + 1)?);
            }
        }
        EventType::MappingStart => {
            let mut out: Fields = Vec::new();
            let mut seen = std::collections::HashSet::new();
            loop {
                let e = events.next().ok_or_else(cut)?;
                if e.typ == EventType::MappingEnd {
                    return Ok(Node::Map(out));
                }
                let Node::Text { text: key, .. } = node(e, events, depth + 1)? else { return wrong(format!("{ABOUT}: a key should be a word")) };
                if !seen.insert(key.clone()) {
                    return wrong(format!("{ABOUT} has {key:?} twice"));
                }
                let e = events.next().ok_or_else(cut)?;
                out.push((key, node(e, events, depth + 1)?));
            }
        }
        _ => wrong(format!("{ABOUT} is not a map")),
    }
}

fn field<'a>(m: &'a Fields, key: &str) -> Option<&'a Node> {
    m.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

/// A field's text, None when it is left out or empty.
fn text_field(m: &Fields, key: &str, max: usize, lines: bool) -> Result<Option<String>, Refused> {
    let text = match field(m, key) {
        None => return Ok(None),
        Some(Node::Text { text, plain }) if !(*plain && not_text(text)) => text,
        Some(_) => return wrong(format!("{ABOUT}: {key} should be text")),
    };
    if text.len() > max {
        return wrong(format!("{ABOUT}: {key} is over {max} bytes"));
    }
    if text.chars().any(|c| c.is_control() && !(lines && c == '\n')) {
        return wrong(format!("{ABOUT}: {key} has control characters"));
    }
    Ok(Some(text.clone()).filter(|t| !t.is_empty()))
}

/// Whether YAML reads this text without quotes as true, false or a number.
fn not_text(s: &str) -> bool {
    let number = s.strip_prefix(['-', '+']).unwrap_or(s);
    let special = ["true", "false", ".inf", ".nan"].iter().any(|w| number.eq_ignore_ascii_case(w));
    let based = ["0x", "0o"].iter().any(|b| number.strip_prefix(b).is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_hexdigit())));
    special || based || (number.starts_with(|c: char| c.is_ascii_digit() || c == '.') && number.parse::<f64>().is_ok())
}

/// A whole number above nothing: one that fits, or a larger one.
enum Whole {
    Is(u32),
    Huge,
}

/// A number written in decimal digits alone, with no sign and no zero before it.
fn whole(n: &Node) -> Option<Whole> {
    match n {
        Node::Text { text, plain: true } if text.bytes().all(|b| b.is_ascii_digit()) && !text.starts_with('0') => Some(text.parse().map_or(Whole::Huge, Whole::Is)),
        _ => None,
    }
}

//------------------------------------------------------- what a game does with one

/// `text` as it may be shown: without the characters that turn or break the writing's direction,
/// which could make a stranger's title read as something else.
pub fn shown(text: &str) -> String {
    text.chars().filter(|c| !matches!(c, '\u{61C}' | '\u{200E}' | '\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2066}'..='\u{2069}')).collect()
}

/// The `from` of a work made from `sources`, each a work with its own `from`, the main one first:
/// the sources themselves, then what they are made from. A work is listed once; of more than
/// [`MAX_FROM`], the first ones and the last stay.
pub fn from_sources(sources: &[(Source, Vec<Source>)]) -> Vec<Source> {
    let mut out: Vec<Source> = Vec::new();
    for s in sources.iter().map(|(s, _)| s).chain(sources.iter().flat_map(|(_, from)| from)) {
        if !out.iter().any(|o| o.hash == s.hash) {
            out.push(s.clone());
        }
    }
    if out.len() > MAX_FROM {
        let last = out.pop();
        out.truncate(MAX_FROM - 1);
        out.extend(last);
    }
    out
}

#[cfg(test)]
#[path = "creation_tests.rs"]
mod tests;
