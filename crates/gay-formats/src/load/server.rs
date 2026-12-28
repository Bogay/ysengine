//! What gay-server reads of a request (query, body, multipart, range and cookies),
//! and the app bundled into its binary.

use super::{Fuzzable, InputKind, LoadError};
use serde_json::{Map, Value};

/// The most query keys (or form fields) a request may have; more are a 400.
pub const MAX_QUERY_KEYS: usize = 256;

/// A request as gay-server hands it to an app: `path` (as sent, still
/// percent-encoded; the router decodes each part), `query` (decoded; a key
/// given more than once is a list), and the body: `body` is the JSON or
/// form fields when the content type says so, `text` the body as text
/// otherwise (or when the JSON is bad, with `body-error` saying why).
///
/// A body that isn't text (by [`body_is_text`]), or any body on a route
/// marked `upload: true`, is an upload: `body` is nil and the host hands
/// the app a handle for it (`req.upload`). A `multipart/form-data` body's
/// text fields are `body`, as a form's are; its files are [`FilePart`]s the
/// host hands out as `req.files`.
#[derive(Debug, Clone, PartialEq)]
pub struct ServerRequest {
    pub req: Value,
    pub kind: BodyKind,
}

/// What kind of body a request had.
#[derive(Debug, Clone, PartialEq)]
pub enum BodyKind {
    /// None, or JSON, form fields or text: all in `req`.
    Data,
    /// Bytes the app gets as a handle (`req.upload`): the whole body.
    Upload,
    /// `multipart/form-data`: its files, by where they are in the body.
    Files(Vec<FilePart>),
}

/// What [`ServerRequest`] is read from.
pub struct RequestInput<'a> {
    /// The request target: `/path?query`.
    pub target: &'a str,
    pub content_type: Option<&'a str>,
    pub body: &'a [u8],
    /// The route is marked `upload: true`: any body but multipart is an upload.
    pub upload: bool,
}

/// A content type's media type, lowercased, without its parameters.
pub fn media_type(content_type: Option<&str>) -> String {
    content_type.unwrap_or("").split(';').next().unwrap_or("").trim().to_ascii_lowercase()
}

/// Is a body of this content type text the app reads itself (JSON, form
/// fields, `text/*`, XML, YAML, ...; also a body that names no type)? Any
/// other body is an upload.
pub fn body_is_text(content_type: Option<&str>) -> bool {
    let ct = media_type(content_type);
    ct.is_empty()
        || ct.starts_with("text/")
        || ct.ends_with("+json")
        || ct.ends_with("+xml")
        || matches!(
            ct.as_str(),
            "application/json"
                | "application/x-www-form-urlencoded"
                | "application/xml"
                | "application/yaml"
                | "application/x-yaml"
                | "application/javascript"
                | "application/graphql"
                | "application/x-ndjson"
        )
}

impl Fuzzable for ServerRequest {
    const KINDS: &'static [InputKind] = &[InputKind::ServerRequest];
    type Input<'a> = RequestInput<'a>;
    fn parse(RequestInput { target, content_type, body, upload }: RequestInput<'_>) -> Result<ServerRequest, LoadError> {
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        if !path.starts_with('/') {
            return Err(LoadError(format!("a request path starts with /, not {path:?}")));
        }
        let mut out = Map::new();
        out.insert("path".into(), Value::String(path.to_string()));
        out.insert("query".into(), form_fields(query)?);
        let ct = media_type(content_type);
        out.insert("body".into(), Value::Null);
        let mut kind = BodyKind::Data;
        if body.is_empty() {
            // No body: nothing to read, whatever its type says.
        } else if ct == "multipart/form-data" {
            let boundary = multipart_boundary(content_type.unwrap_or(""))
                .ok_or_else(|| LoadError("a multipart/form-data body needs a boundary in its content type".into()))?;
            let ServerMultipart { fields, files } = ServerMultipart::parse(MultipartInput { boundary: &boundary, body })?;
            let mut m = Map::new();
            for (k, v) in fields {
                add_field(&mut m, k, Value::String(v));
            }
            out.insert("body".into(), Value::Object(m));
            kind = BodyKind::Files(files);
        } else if upload || !body_is_text(content_type) {
            kind = BodyKind::Upload;
        } else if ct == "application/json" || ct.ends_with("+json") {
            match serde_json::from_slice::<Value>(body) {
                Ok(v) => {
                    out.insert("body".into(), v);
                }
                Err(e) => {
                    out.insert("body-error".into(), Value::String(format!("the body is not JSON: {e}")));
                }
            }
        } else if ct == "application/x-www-form-urlencoded" {
            let fields = std::str::from_utf8(body).map_err(|_| LoadError("form fields must be UTF-8".into()))?;
            out.insert("body".into(), form_fields(fields)?);
        }
        if kind == BodyKind::Data && !body.is_empty() {
            // As sent, beside what it means: a webhook's signature is over these bytes.
            out.insert("text".into(), Value::String(String::from_utf8_lossy(body).into_owned()));
        }
        Ok(ServerRequest { req: Value::Object(out), kind })
    }
}

/// The most parts a `multipart/form-data` body may have; more are a 400.
pub const MAX_PARTS: usize = MAX_QUERY_KEYS;
/// The most bytes of one part's headers.
pub const MAX_PART_HEAD: usize = 8 << 10;

/// A `multipart/form-data` body (RFC 7578): its text fields, in order, and
/// where each file is in the body. A field's text that isn't UTF-8 gets
/// U+FFFD; a file input left empty (no file name, no bytes) is left out.
#[derive(Debug, Clone, PartialEq)]
pub struct ServerMultipart {
    pub fields: Vec<(String, String)>,
    pub files: Vec<FilePart>,
}

/// One file of a multipart body: its form field's name, the file name the
/// client gave (its last path part only), its content type
/// (`application/octet-stream` when it gives none) and its bytes,
/// `body[start..end]`.
#[derive(Debug, Clone, PartialEq)]
pub struct FilePart {
    pub name: String,
    pub filename: String,
    pub content_type: String,
    pub start: usize,
    pub end: usize,
}

/// What [`ServerMultipart`] is read from: the boundary (from the content
/// type, [`multipart_boundary`]) and the body.
pub struct MultipartInput<'a> {
    pub boundary: &'a str,
    pub body: &'a [u8],
}

/// The `boundary` parameter of a `multipart/form-data` content type: 1 to
/// 70 characters (RFC 2046), maybe quoted.
pub fn multipart_boundary(content_type: &str) -> Option<String> {
    let (_, params) = content_type.split_once(';')?;
    let b = header_params(params).into_iter().find(|(k, _)| k == "boundary")?.1;
    (!b.is_empty() && b.len() <= 70 && b.bytes().all(|c| c.is_ascii_graphic() || c == b' ')).then_some(b)
}

/// A header's parameters, `; a=1; b="two; x"`, as [("a", "1"), ("b", "two; x")]:
/// names lowercased, quoted values unquoted (a backslash escapes `"` and `\`).
fn header_params(s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = s;
    loop {
        rest = rest.trim_start_matches(|c: char| c == ';' || c.is_ascii_whitespace());
        if rest.is_empty() {
            return out;
        }
        let (name, after) = rest.split_at(rest.find(['=', ';']).unwrap_or(rest.len()));
        let name = name.trim().to_ascii_lowercase();
        let mut value = String::new();
        rest = match after.strip_prefix('=').map(|v| v.trim_start_matches(' ')) {
            None => after,
            Some(v) => match v.strip_prefix('"') {
                Some(quoted) => {
                    let mut chars = quoted.chars();
                    while let Some(c) = chars.next().filter(|c| *c != '"') {
                        // \" and \\ only: a Windows path's other backslashes stay.
                        let escaped = chars.clone().next().filter(|n| c == '\\' && matches!(n, '"' | '\\'));
                        if escaped.is_some() {
                            chars.next();
                        }
                        value.push(escaped.unwrap_or(c));
                    }
                    let after = chars.as_str();
                    after.find(';').map_or("", |i| after.split_at(i).1)
                }
                None => {
                    let (v, after) = v.split_at(v.find(';').unwrap_or(v.len()));
                    value.push_str(v.trim());
                    after
                }
            },
        };
        if !name.is_empty() {
            out.push((name, value));
        }
    }
}

/// Where `needle` first is in `hay` from `from`.
fn find_bytes(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    let first = needle.first()?;
    let mut i = from;
    loop {
        i += hay.get(i..)?.iter().position(|c| c == first)?;
        if hay.get(i..)?.starts_with(needle) {
            return Some(i);
        }
        i += 1;
    }
}

/// Add a form field: a name given twice becomes a list, in order.
fn add_field(m: &mut Map<String, Value>, k: String, v: Value) {
    match m.get_mut(&k) {
        None => {
            m.insert(k, v);
        }
        Some(Value::Array(a)) => a.push(v),
        Some(old) => *old = Value::Array(vec![old.take(), v]),
    }
}

impl Fuzzable for ServerMultipart {
    const KINDS: &'static [InputKind] = &[InputKind::ServerMultipart];
    type Input<'a> = MultipartInput<'a>;
    fn parse(MultipartInput { boundary, body }: MultipartInput<'_>) -> Result<ServerMultipart, LoadError> {
        let bad = |why: &str| Err(LoadError(format!("a multipart/form-data body: {why}")));
        if boundary.is_empty() || boundary.len() > 70 {
            return bad("its boundary is 1 to 70 characters");
        }
        let delim = format!("--{boundary}").into_bytes();
        let next_delim = format!("\r\n--{boundary}").into_bytes();
        // The first boundary: at the start, or after a preamble.
        let mut at = if body.starts_with(&delim) {
            0
        } else {
            match find_bytes(body, &next_delim, 0) {
                Some(i) => i + 2,
                None => return bad("no boundary in it"),
            }
        };
        let mut out = ServerMultipart { fields: Vec::new(), files: Vec::new() };
        let mut parts = 0;
        // The body from byte `i` on: nothing past its end.
        let from = |i: usize| body.get(i..).unwrap_or_default();
        loop {
            let mut p = at + delim.len();
            if from(p).starts_with(b"--") {
                return Ok(out);
            }
            // Transport padding, then the line break.
            p += from(p).iter().take_while(|c| matches!(c, b' ' | b'\t')).count();
            if !from(p).starts_with(b"\r\n") {
                return bad("a boundary is followed by neither a line break nor --");
            }
            p += 2;
            parts += 1;
            if parts > MAX_PARTS {
                return bad(&format!("more than {MAX_PARTS} parts"));
            }
            let (head, start) = if from(p).starts_with(b"\r\n") {
                (&[][..], p + 2)
            } else {
                let window = from(p);
                let window = window.get(..MAX_PART_HEAD + 4).unwrap_or(window);
                match find_bytes(window, b"\r\n\r\n", 0) {
                    Some(i) => (window.get(..i).unwrap_or_default(), p + i + 4),
                    None => return bad(&format!("a part's headers don't end within {MAX_PART_HEAD} bytes")),
                }
            };
            let Some(end) = find_bytes(body, &next_delim, start) else {
                return bad("it ends inside a part (no closing boundary)");
            };
            let head = String::from_utf8_lossy(head);
            let (mut disposition, mut ctype) = (None, None);
            for line in head.split("\r\n") {
                let Some((k, v)) = line.split_once(':') else { return bad("a part's header line has no colon") };
                match k.trim().to_ascii_lowercase().as_str() {
                    "content-disposition" => disposition = Some(v.trim().to_string()),
                    "content-type" => ctype = Some(v.trim().to_string()),
                    _ => {}
                }
            }
            let Some(disposition) = disposition else { return bad("a part has no Content-Disposition") };
            let (kind, params) = disposition.split_once(';').unwrap_or((&disposition, ""));
            if !kind.trim().eq_ignore_ascii_case("form-data") {
                return bad("a part's Content-Disposition is not form-data");
            }
            let params = header_params(params);
            let param = |n: &str| params.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone());
            let Some(name) = param("name").filter(|n| !n.is_empty()) else { return bad("a part has no name") };
            // filename*=UTF-8''%e6%97%a5.txt wins over filename (RFC 5987).
            let filename = param("filename*")
                .and_then(|v| {
                    let (charset, rest) = v.split_once('\'')?;
                    let (_, enc) = rest.split_once('\'')?;
                    charset.eq_ignore_ascii_case("utf-8").then(|| percent_decode(enc, false))
                })
                .or_else(|| param("filename"));
            // Only the name's last path part (old browsers sent the whole path).
            match filename.map(|f| f.rsplit(['/', '\\']).next().unwrap_or("").to_string()) {
                None => out.fields.push((name, String::from_utf8_lossy(body.get(start..end).unwrap_or_default()).into_owned())),
                Some(f) if f.is_empty() && start == end => {}
                Some(filename) => {
                    let content_type = ctype.filter(|t| !t.is_empty()).unwrap_or_else(|| "application/octet-stream".into());
                    out.files.push(FilePart { name, filename, content_type, start, end });
                }
            }
            at = end + 2;
        }
    }
}

/// A request's `Range` header against a file of `size` bytes, for
/// `blob-reply`: one range of bytes (RFC 9110 section 14.1.2), `start..end`
/// (end exclusive). `Whole` when there is no header, or one this doesn't
/// serve in part (another unit, several ranges, a bad one): the file is
/// sent whole. `Unsatisfiable` when the range starts past the end (a 416).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ServerRange {
    Whole,
    Part { start: u64, end: u64 },
    Unsatisfiable,
}

/// What [`ServerRange`] is read from.
pub struct RangeInput<'a> {
    pub header: Option<&'a str>,
    pub size: u64,
}

impl Fuzzable for ServerRange {
    const KINDS: &'static [InputKind] = &[InputKind::ServerRange];
    type Input<'a> = RangeInput<'a>;
    fn parse(RangeInput { header, size }: RangeInput<'_>) -> Result<ServerRange, LoadError> {
        let Some(h) = header else { return Ok(ServerRange::Whole) };
        let Some(spec) = h.trim().strip_prefix("bytes=") else { return Ok(ServerRange::Whole) };
        if spec.contains(',') {
            return Ok(ServerRange::Whole);
        }
        let Some((a, b)) = spec.trim().split_once('-') else { return Ok(ServerRange::Whole) };
        let num = |s: &str| -> Option<u64> {
            let s = s.trim();
            if s.is_empty() || s.len() > 19 || !s.bytes().all(|c| c.is_ascii_digit()) {
                return None;
            }
            s.parse().ok()
        };
        Ok(match (a.trim().is_empty(), num(a), num(b)) {
            // bytes=-n: the last n bytes.
            (true, _, Some(n)) => {
                if n == 0 || size == 0 {
                    ServerRange::Unsatisfiable
                } else {
                    ServerRange::Part { start: size.saturating_sub(n), end: size }
                }
            }
            (false, Some(start), last) => {
                if !b.trim().is_empty() && last.is_none() {
                    return Ok(ServerRange::Whole);
                }
                if last.is_some_and(|l| l < start) {
                    return Ok(ServerRange::Whole);
                }
                if start >= size {
                    ServerRange::Unsatisfiable
                } else {
                    ServerRange::Part { start, end: last.map_or(size, |l| l.saturating_add(1).min(size)) }
                }
            }
            _ => ServerRange::Whole,
        })
    }
}

/// The most cookies a request may carry; the rest are left out.
pub const MAX_COOKIES: usize = 64;

/// A request's `Cookie` header (`a=1; b="two"`) as gay-server hands it to
/// an app in `req.cookies`: name to value. Values stay as sent (no percent
/// decoding), without the quotes RFC 6265 allows around them. A pair with
/// no `=`, an empty or bad name, or a bad value is left out; a name sent
/// twice keeps its first value (browsers send the most specific first).
#[derive(Debug, Clone, PartialEq)]
pub struct ServerCookies(pub Map<String, Value>);

/// A cookie name: an HTTP token (RFC 6265 section 4.1.1).
pub fn cookie_name_ok(n: &str) -> bool {
    !n.is_empty() && n.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

/// A cookie value's characters (RFC 6265 cookie-octet): no controls,
/// spaces, quotes, commas, semicolons or backslashes.
pub fn cookie_value_ok(v: &str) -> bool {
    v.bytes().all(|b| matches!(b, 0x21 | 0x23..=0x2b | 0x2d..=0x3a | 0x3c..=0x5b | 0x5d..=0x7e))
}

impl Fuzzable for ServerCookies {
    const KINDS: &'static [InputKind] = &[InputKind::ServerCookies];
    type Input<'a> = &'a str;
    fn parse(header: &str) -> Result<ServerCookies, LoadError> {
        let mut out = Map::new();
        for pair in header.split(';') {
            if out.len() >= MAX_COOKIES {
                break;
            }
            let Some((name, value)) = pair.split_once('=') else { continue };
            let (name, mut value) = (name.trim(), value.trim());
            if let Some(inner) = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
                value = inner;
            }
            if !cookie_name_ok(name) || !cookie_value_ok(value) || out.contains_key(name) {
                continue;
            }
            out.insert(name.to_string(), Value::String(value.to_string()));
        }
        Ok(ServerCookies(out))
    }
}

/// The app `gay-server build` appends to a copy of the binary: its files
/// (path relative to the app folder, and bytes). The end of the binary is
///
/// ```text
/// "GAYAPP1\n" { u32 path length, path, u32 data length, data } ...  u64 payload length  "GAYSRVB1"
/// ```
///
/// with lengths little-endian; the payload length counts from the first
/// magic to the end of the last file. The input is the file's tail: at
/// least the payload and the 16 trailer bytes.
#[derive(Debug, Clone, PartialEq)]
pub struct ServerBundle(pub Vec<(String, Vec<u8>)>);

pub const BUNDLE_MAGIC: &[u8; 8] = b"GAYAPP1\n";
pub const BUNDLE_TRAILER: &[u8; 8] = b"GAYSRVB1";
/// The most files and bytes a bundled app may have.
const MAX_BUNDLE_FILES: usize = 10_000;
pub const MAX_BUNDLE_BYTES: u64 = 256 << 20;

impl Fuzzable for ServerBundle {
    const KINDS: &'static [InputKind] = &[InputKind::ServerBundle];
    type Input<'a> = &'a [u8];
    fn parse(bytes: &[u8]) -> Result<ServerBundle, LoadError> {
        let bad = |why: &str| LoadError(format!("the app inside this binary: {why}"));
        let Some((before, len)) = bytes.strip_suffix(BUNDLE_TRAILER).and_then(|b| b.split_last_chunk::<8>()) else {
            return Err(bad("there is none"));
        };
        let len = Some(u64::from_le_bytes(*len)).filter(|len| *len <= MAX_BUNDLE_BYTES);
        let Some(body) = len.and_then(|len| before.get(before.len().checked_sub(len as usize)?..)) else {
            return Err(bad("its length is wrong"));
        };
        if !body.starts_with(BUNDLE_MAGIC) {
            return Err(bad("it doesn't start where its length says"));
        }
        let mut at = BUNDLE_MAGIC.len();
        let take = |at: &mut usize, k: usize| -> Result<&[u8], LoadError> {
            let part = body.get(*at..).and_then(|b| b.get(..k)).ok_or_else(|| bad("it is cut short"))?;
            *at += k;
            Ok(part)
        };
        let number = |at: &mut usize| -> Result<usize, LoadError> {
            let four = take(at, 4)?.first_chunk::<4>().ok_or_else(|| bad("it is cut short"))?;
            Ok(u32::from_le_bytes(*four) as usize)
        };
        let mut files = Vec::new();
        while at < body.len() {
            let name_len = number(&mut at)?;
            let name = std::str::from_utf8(take(&mut at, name_len)?).map_err(|_| bad("a file name isn't UTF-8"))?.to_string();
            let data_len = number(&mut at)?;
            let data = take(&mut at, data_len)?.to_vec();
            let ok_name = !name.is_empty()
                && name.len() <= 1024
                && !name.starts_with('/')
                && !name.contains('\\')
                && !name.contains('\0')
                && name.split('/').all(|part| !part.is_empty() && part != "." && part != "..");
            if !ok_name {
                return Err(bad(&format!("a file name like {name:?} isn't a path inside the app")));
            }
            if files.len() >= MAX_BUNDLE_FILES {
                return Err(bad(&format!("more than {MAX_BUNDLE_FILES} files")));
            }
            files.push((name, data));
        }
        Ok(ServerBundle(files))
    }
}

/// `a=1&b=x+y&a=2` as `{"a": ["1", "2"], "b": "x y"}`.
fn form_fields(s: &str) -> Result<Value, LoadError> {
    let mut out = Map::new();
    for pair in s.split('&').filter(|p| !p.is_empty()) {
        if out.len() >= MAX_QUERY_KEYS {
            return Err(LoadError(format!("more than {MAX_QUERY_KEYS} query keys")));
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let (k, v) = (percent_decode(k, true), Value::String(percent_decode(v, true)));
        match out.get_mut(&k) {
            None => {
                out.insert(k, v);
            }
            Some(Value::Array(a)) => a.push(v),
            Some(old) => *old = Value::Array(vec![old.take(), v]),
        }
    }
    Ok(Value::Object(out))
}

/// `%41` as `A` (bad escapes stay as they are; bytes that aren't UTF-8 become
/// U+FFFD), and `+` as a space when `plus` (query strings and forms).
pub fn percent_decode(s: &str, plus: bool) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    let hex = |i: usize| b.get(i).and_then(|c| char::from(*c).to_digit(16));
    while let Some(&c) = b.get(i) {
        match (c, hex(i + 1), hex(i + 2)) {
            (b'%', Some(h), Some(l)) => {
                out.push((h * 16 + l) as u8);
                i += 2;
            }
            (b'+', ..) if plus => out.push(b' '),
            _ => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
