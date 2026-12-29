//! The `sql` and `kv` asks: one SQLite file per app (app.yaml `db:`,
//! `.data/app.sqlite` by default), WAL mode, shared by every isolate.
//!
//! - `{"sql" {"query" q "args" [..]}}` answers `{"ok" true "rows" [{col v}]
//!   "changes" n "last-id" id}`.
//! - `{"sql-batch" [{"query" q "args" [..]} ..]}` runs them in one
//!   transaction: `{"ok" true "results" [..]}`, or nothing at all with
//!   `{"ok" false "error" .. "at" i}`.
//! - `{"kv" {"get" k}}`, `{"kv" {"put" k "value" v "ttl" secs}}`,
//!   `{"kv" {"delete" k}}`, `{"kv" {"list" prefix "limit" n}}`: values are any
//!   JSON, kept in the table `_kv`. `{"kv" {"add" k "n" n "ttl" secs}}` adds
//!   the whole number n to a counter in one statement (atomic for every
//!   isolate and server on the file) and answers `{"ok" true "value" v}`; the
//!   ttl is set when the key is new (or had expired), a missing key counts
//!   from 0. [`KV_ADD`] is the statement, the same on D1.
//!
//! The `job` ask and its table `_jobs` are [`crate::jobs`]'.
//!
//! The `blob` asks keep their files' keys in the table `_blobs`
//! ([`crate::blobs`]).
//!
//! `migrations/*.sql` run in name order when the server starts (and on a
//! reload), each once: the table `_migrations` remembers them. The
//! migrations of the packages app.yaml `requires` run first, named
//! `<package>/<file>`.
//!
//! Every call is synchronous; the server runs them on tokio's blocking
//! threads, `gay-server test --db` directly.

use rusqlite::types::{Value as Sql, ValueRef};
use rusqlite::{params_from_iter, Connection, OpenFlags, OptionalExtension};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

/// The most rows one query answers; more is an error (use LIMIT).
pub const MAX_ROWS: usize = 10_000;

pub struct Store {
    path: PathBuf,
    /// Idle connections; a call takes one (or opens one) and puts it back.
    idle: Mutex<Vec<Connection>>,
    /// A shared lock on `<db>.lock` while the store is open, so `gay-server
    /// db restore` can tell that a server holds the file.
    _lock: std::fs::File,
}

/// The lock file beside a database: `app.sqlite` has `app.sqlite.lock`.
fn lock_path(db: &Path) -> PathBuf {
    let mut p = db.as_os_str().to_owned();
    p.push(".lock");
    PathBuf::from(p)
}

fn lock_file(db: &Path) -> Result<std::fs::File, String> {
    let p = lock_path(db);
    std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&p).map_err(|e| format!("{}: {e}", p.display()))
}

fn failed(msg: impl std::fmt::Display) -> Value {
    json!({"ok": false, "error": msg.to_string()})
}

impl Store {
    /// Open (or create) the database at `path` and run `migrations`
    /// (name, SQL) not run before.
    pub fn open(path: &Path, migrations: &[(String, String)]) -> Result<Store, String> {
        if let Some(dir) = path.parent()
            && !dir.as_os_str().is_empty()
        {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        let lock = lock_file(path)?;
        if let Err(e) = lock.try_lock_shared() {
            return Err(match e {
                std::fs::TryLockError::WouldBlock => format!("{}: a restore (gay-server db restore) is replacing it", path.display()),
                std::fs::TryLockError::Error(e) => format!("{}: {e}", lock_path(path).display()),
            });
        }
        let store = Store { path: path.to_path_buf(), idle: Mutex::new(Vec::new()), _lock: lock };
        let mut c = store.connect()?;
        c.execute_batch(
            "CREATE TABLE IF NOT EXISTS _migrations (name TEXT PRIMARY KEY, at INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS _kv (key TEXT PRIMARY KEY, value TEXT NOT NULL, expires INTEGER);
             CREATE INDEX IF NOT EXISTS _kv_expires ON _kv (expires) WHERE expires IS NOT NULL;
             CREATE TABLE IF NOT EXISTS _blobs (key TEXT PRIMARY KEY, size INTEGER NOT NULL, type TEXT NOT NULL, sha256 TEXT NOT NULL, updated INTEGER NOT NULL);
             CREATE INDEX IF NOT EXISTS _blobs_sha256 ON _blobs (sha256);",
        )
        .and_then(|()| c.execute_batch(gay_server_core::jobs::TABLES))
        .map_err(|e| format!("{}: {e}", path.display()))?;
        for (name, sql) in migrations {
            // Checked inside the write lock, so two servers on one file
            // (or a dev reload beside the old pool) never both run it.
            let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(|e| e.to_string())?;
            let done: bool = tx
                .query_row("SELECT count(*) FROM _migrations WHERE name = ?1", [name], |r| r.get::<_, i64>(0))
                .map(|n| n > 0)
                .map_err(|e| e.to_string())?;
            if done {
                continue;
            }
            tx.execute_batch(sql).map_err(|e| format!("migrations/{name}: {e}"))?;
            tx.execute("INSERT INTO _migrations (name, at) VALUES (?1, strftime('%s','now'))", [name])
                .map_err(|e| e.to_string())?;
            tx.commit().map_err(|e| format!("migrations/{name}: {e}"))?;
            crate::log::server(&format!("ran migrations/{name}"));
        }
        store.idle.lock().unwrap().push(c);
        Ok(store)
    }

    fn connect(&self) -> Result<Connection, String> {
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let c = Connection::open_with_flags(&self.path, flags).map_err(|e| format!("{}: {e}", self.path.display()))?;
        c.busy_timeout(Duration::from_secs(5)).map_err(|e| e.to_string())?;
        c.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON;")
            .map_err(|e| e.to_string())?;
        Ok(c)
    }

    /// Run `f` on a connection of the pool.
    pub fn with<T>(&self, f: impl FnOnce(&mut Connection) -> T) -> Result<T, String> {
        let taken = self.idle.lock().unwrap().pop();
        let mut c = match taken {
            Some(c) => c,
            None => self.connect()?,
        };
        let r = f(&mut c);
        // The pool shares its connections between requests: a transaction
        // left open (a BEGIN) would swallow what the next ones write.
        if !c.is_autocommit() && c.execute_batch("ROLLBACK").is_err() {
            return Ok(r); // dropped, not kept
        }
        let mut idle = self.idle.lock().unwrap();
        if idle.len() < 16 {
            idle.push(c);
        }
        Ok(r)
    }

    /// Do a `sql`, `sql-batch` or `kv` ask; None for any other kind.
    pub fn perform(&self, effect: &Value, now_ms: u64) -> Option<Value> {
        let m = effect.as_object()?;
        let (kind, body) = m.iter().next()?;
        let r = match kind.as_str() {
            "sql" => self.with(|c| one(c, body).unwrap_or_else(failed)),
            "sql-batch" => self.with(|c| batch(c, body)),
            "kv" => self.with(|c| kv(c, body, now_ms).unwrap_or_else(failed)),
            _ => return None,
        };
        Some(r.unwrap_or_else(failed))
    }
}

/// `gay-server db backup`: a copy of the database at `db` in `out`, taken
/// in one read transaction (`VACUUM INTO`), so it is consistent and safe
/// while a server writes to it. Written beside `out` then renamed over it.
/// Its size in bytes.
pub fn backup(db: &Path, out: &Path) -> Result<u64, String> {
    if !db.is_file() {
        return Err(format!("{}: no such database", db.display()));
    }
    let c = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(|e| format!("{}: {e}", db.display()))?;
    c.busy_timeout(Duration::from_secs(5)).map_err(|e| e.to_string())?;
    copy_into(&c, out)
}

/// `VACUUM INTO` a file beside `out`, then rename it over `out`.
fn copy_into(c: &Connection, out: &Path) -> Result<u64, String> {
    let mut part = out.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    let _ = std::fs::remove_file(&part);
    let text = part.to_str().ok_or_else(|| format!("{}: not a UTF-8 path", part.display()))?;
    if let Err(e) = c.execute("VACUUM INTO ?1", [text]) {
        let _ = std::fs::remove_file(&part);
        return Err(format!("{}: {e}", out.display()));
    }
    std::fs::rename(&part, out).map_err(|e| format!("{}: {e}", out.display()))?;
    Ok(std::fs::metadata(out).map(|m| m.len()).unwrap_or(0))
}

/// `gay-server db restore`: replace the database at `db` with the copy in
/// `from` (checked first). Refused while a server has `db` open (its lock
/// file is held). The database it replaces, if any, is kept as
/// `<db>.old`.
pub fn restore(db: &Path, from: &Path) -> Result<(), String> {
    let src = Connection::open_with_flags(from, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(|e| format!("{}: {e}", from.display()))?;
    let check: String = src.query_row("PRAGMA quick_check", [], |r| r.get(0)).map_err(|e| format!("{}: not a database ({e})", from.display()))?;
    if check != "ok" {
        return Err(format!("{}: the copy is damaged: {check}", from.display()));
    }
    if let Some(dir) = db.parent()
        && !dir.as_os_str().is_empty()
    {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let lock = lock_file(db)?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => return Err(format!("{}: a server has it open; stop the server first", db.display())),
        Err(std::fs::TryLockError::Error(e)) => return Err(format!("{}: {e}", lock_path(db).display())),
    }
    let side = |ext: &str| {
        let mut p = db.as_os_str().to_owned();
        p.push(ext);
        PathBuf::from(p)
    };
    if db.is_file() {
        // Fold the write-ahead log into the file, so `.old` is whole.
        let c = Connection::open(db).map_err(|e| format!("{}: {e}", db.display()))?;
        c.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(())).map_err(|e| format!("{}: {e}", db.display()))?;
        drop(c);
        std::fs::rename(db, side(".old")).map_err(|e| format!("{}: {e}", db.display()))?;
    }
    for ext in ["-wal", "-shm"] {
        let _ = std::fs::remove_file(side(ext));
    }
    copy_into(&src, db)?;
    drop(lock);
    Ok(())
}

/// `{"query" q "args" [..]}`, or the query alone.
fn statement(v: &Value) -> Result<(String, Vec<Sql>), String> {
    match v {
        Value::String(q) => Ok((q.clone(), Vec::new())),
        Value::Object(m) => {
            let q = m.get("query").and_then(Value::as_str).ok_or("sql wants {\"query\" text \"args\" [..]}")?;
            let args = match m.get("args") {
                None | Some(Value::Null) => Vec::new(),
                Some(Value::Array(a)) => a.iter().map(to_sql).collect(),
                Some(other) => vec![to_sql(other)],
            };
            Ok((q.to_string(), args))
        }
        other => Err(format!("sql wants {{\"query\" text \"args\" [..]}}, not {other}")),
    }
}

fn to_sql(v: &Value) -> Sql {
    match v {
        Value::Null => Sql::Null,
        Value::Bool(b) => Sql::Integer(*b as i64),
        Value::Number(n) => match n.as_i64() {
            Some(i) => Sql::Integer(i),
            None => Sql::Real(n.as_f64().unwrap_or(0.0)),
        },
        Value::String(s) => Sql::Text(s.clone()),
        other => Sql::Text(other.to_string()),
    }
}

fn from_sql(v: ValueRef) -> Value {
    match v {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => json!(i),
        ValueRef::Real(f) => json!(f),
        ValueRef::Text(t) => Value::String(String::from_utf8_lossy(t).into_owned()),
        ValueRef::Blob(b) => Value::String(String::from_utf8_lossy(b).into_owned()),
    }
}

/// Run one statement: its rows, changes and last insert id.
fn run(c: &Connection, q: &str, args: Vec<Sql>) -> Result<Value, String> {
    let mut st = c.prepare(q).map_err(|e| e.to_string())?;
    let names: Vec<String> = st.column_names().map(|s| s.to_string()).collect();
    // changes() and last_insert_rowid() belong to the connection, which the
    // pool shares between requests: only what this statement did counts.
    let total = c.total_changes();
    // SAFETY: the handle is this open connection's, and nothing else uses
    // it while this call has it (the pool hands a connection to one call).
    unsafe { rusqlite::ffi::sqlite3_set_last_insert_rowid(c.handle(), 0) };
    let mut rows = st.query(params_from_iter(args)).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    while let Some(r) = rows.next().map_err(|e| e.to_string())? {
        if out.len() >= MAX_ROWS {
            return Err(format!("more than {MAX_ROWS} rows (add a LIMIT)"));
        }
        let mut m = Map::new();
        for (i, n) in names.iter().enumerate() {
            m.insert(n.clone(), from_sql(r.get_ref(i).map_err(|e| e.to_string())?));
        }
        out.push(Value::Object(m));
    }
    drop(rows);
    let changes = if st.readonly() || c.total_changes() == total { 0 } else { c.changes() };
    // (A row inserted with the id 0 itself reads as none.)
    let last_id = Some(c.last_insert_rowid()).filter(|id| *id != 0);
    Ok(json!({"ok": true, "rows": out, "changes": changes, "last-id": last_id}))
}

fn one(c: &mut Connection, body: &Value) -> Result<Value, String> {
    let (q, args) = statement(body)?;
    let r = run(c, &q, args)?;
    if !c.is_autocommit() {
        // `with` rolls it back.
        return Err("a transaction can't stay open between sql asks: put its statements in one sql-batch".into());
    }
    Ok(r)
}

fn batch(c: &mut Connection, body: &Value) -> Value {
    let Value::Array(list) = body else { return failed("sql-batch wants a list of statements") };
    let tx = match c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate) {
        Ok(t) => t,
        Err(e) => return failed(e),
    };
    let mut results = Vec::new();
    for (i, s) in list.iter().enumerate() {
        match statement(s).and_then(|(q, args)| run(&tx, &q, args)) {
            Ok(r) => results.push(r),
            // Dropping tx rolls it back.
            Err(e) => return json!({"ok": false, "error": e, "at": i}),
        }
    }
    match tx.commit() {
        Ok(()) => json!({"ok": true, "results": results}),
        Err(e) => failed(e),
    }
}

/// `kv add`: ?1 key, ?2 n, ?3 expires (nil: none), ?4 now (seconds). An
/// expired row starts again from n with the new expiry. The value is kept
/// as JSON text, as every kv value is.
pub const KV_ADD: &str = "INSERT INTO _kv (key, value, expires) VALUES (?1, CAST(?2 AS TEXT), ?3) \
ON CONFLICT (key) DO UPDATE SET \
value = CASE WHEN _kv.expires IS NOT NULL AND _kv.expires <= ?4 THEN CAST(?2 AS TEXT) ELSE CAST(CAST(_kv.value AS INTEGER) + ?2 AS TEXT) END, \
expires = CASE WHEN _kv.expires IS NOT NULL AND _kv.expires <= ?4 THEN ?3 ELSE _kv.expires END \
RETURNING CAST(value AS INTEGER) AS v";

/// ?1 now (seconds). Each write with a ttl deletes a few expired rows, more
/// than it adds, so the table holds little more than what is live.
/// (workers/worker.js has the same.)
pub const KV_SWEEP: &str = "DELETE FROM _kv WHERE key IN (SELECT key FROM _kv WHERE expires IS NOT NULL AND expires <= ?1 LIMIT 20)";

/// kv add's n: a whole number (default 1).
fn add_n(v: Option<&Value>) -> Result<i64, String> {
    match v {
        None | Some(Value::Null) => Ok(1),
        Some(n) => n.as_i64().or_else(|| n.as_f64().filter(|f| f.fract() == 0.0 && f.abs() < 9e15).map(|f| f as i64)).ok_or_else(|| "kv add wants a whole number n".to_string()),
    }
}

/// [`KV_SWEEP`] after a write with a ttl. The write is done, so a failure
/// here isn't its failure: the next one tries again.
fn sweep(c: &Connection, expires: Option<i64>, now: i64) {
    if expires.is_some() {
        let _ = c.execute(KV_SWEEP, [now]);
    }
}

fn kv(c: &mut Connection, body: &Value, now_ms: u64) -> Result<Value, String> {
    let m = body.as_object().ok_or("kv wants {\"get\" key}, {\"put\" key \"value\" v}, {\"delete\" key} or {\"list\" prefix}")?;
    let now = (now_ms / 1000) as i64;
    let live = "(expires IS NULL OR expires > ?2)";
    if let Some(k) = m.get("get") {
        let k = k.as_str().ok_or("kv get wants a text key")?;
        let mut st = c.prepare(&format!("SELECT value FROM _kv WHERE key = ?1 AND {live}")).map_err(|e| e.to_string())?;
        let v: Option<String> = st.query_row(rusqlite::params![k, now], |r| r.get(0)).optional().map_err(|e| e.to_string())?;
        let value = v.map(|t| crate::load::load::<crate::load::Json>(t.as_bytes()).map(|j| j.0).unwrap_or(Value::Null));
        return Ok(json!({"ok": true, "value": value}));
    }
    if let Some(k) = m.get("put") {
        let k = k.as_str().ok_or("kv put wants a text key")?;
        let value = m.get("value").cloned().unwrap_or(Value::Null).to_string();
        let expires = match m.get("ttl") {
            None | Some(Value::Null) => None,
            Some(t) => Some(now + t.as_f64().filter(|s| *s > 0.0).ok_or("kv ttl wants seconds")?.ceil() as i64),
        };
        c.execute("INSERT OR REPLACE INTO _kv (key, value, expires) VALUES (?1, ?2, ?3)", rusqlite::params![k, value, expires])
            .map_err(|e| e.to_string())?;
        sweep(c, expires, now);
        return Ok(json!({"ok": true}));
    }
    if let Some(k) = m.get("add") {
        let k = k.as_str().ok_or("kv add wants a text key")?;
        let n = add_n(m.get("n"))?;
        let expires = match m.get("ttl") {
            None | Some(Value::Null) => None,
            Some(t) => Some(now + t.as_f64().filter(|s| *s > 0.0).ok_or("kv ttl wants seconds")?.ceil() as i64),
        };
        let v: i64 = c.query_row(KV_ADD, rusqlite::params![k, n, expires, now], |r| r.get(0)).map_err(|e| e.to_string())?;
        sweep(c, expires, now);
        return Ok(json!({"ok": true, "value": v}));
    }
    if let Some(k) = m.get("delete") {
        let k = k.as_str().ok_or("kv delete wants a text key")?;
        let n = c.execute("DELETE FROM _kv WHERE key = ?1", [k]).map_err(|e| e.to_string())?;
        return Ok(json!({"ok": true, "deleted": n > 0}));
    }
    if let Some(p) = m.get("list") {
        let p = p.as_str().unwrap_or("");
        let limit = m.get("limit").and_then(Value::as_u64).unwrap_or(1000).min(MAX_ROWS as u64) as i64;
        // Keys from prefix up to (not including) the next prefix.
        let mut st = c
            .prepare(&format!("SELECT key FROM _kv WHERE substr(key, 1, length(?1)) = ?1 AND {live} ORDER BY key LIMIT ?3"))
            .map_err(|e| e.to_string())?;
        let keys: Vec<Value> = st
            .query_map(rusqlite::params![p, now, limit], |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?
            .filter_map(Result::ok)
            .map(Value::String)
            .collect();
        return Ok(json!({"ok": true, "keys": keys}));
    }
    Err("kv wants get, put, add, delete or list".into())
}

/// The migrations of the packages `requires` names (`<package>/<file>`),
/// then the app's own in `dir/migrations/*.sql`, by name.
pub fn migrations(dir: &Path, requires: &[String]) -> Result<Vec<(String, String)>, String> {
    let mut out = gay_server_core::packages::migrations_for(requires).map_err(|e| format!("app.yaml: {e}"))?;
    out.extend(app_migrations(dir)?);
    Ok(out)
}

fn app_migrations(dir: &Path) -> Result<Vec<(String, String)>, String> {
    let mdir = dir.join("migrations");
    let Ok(rd) = std::fs::read_dir(&mdir) else { return Ok(Vec::new()) };
    let mut out: Vec<(String, String)> = Vec::new();
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().is_some_and(|x| x == "sql") {
            let name = e.file_name().to_string_lossy().into_owned();
            let sql = std::fs::read_to_string(&p).map_err(|e| format!("migrations/{name}: {e}"))?;
            out.push((name, sql));
        }
    }
    out.sort();
    Ok(out)
}

/// An app's database, opened on first use (or at once when the app has
/// migrations, so a bad one stops the start).
pub struct Slot {
    path: PathBuf,
    migrations: Vec<(String, String)>,
    store: std::sync::OnceLock<Result<Store, String>>,
    /// The blob files (app.yaml `blobs:`; beside the database by default).
    pub blobs: crate::blobs::Folder,
    /// app.yaml `jobs`, for the `job` ask.
    pub jobs: Vec<(String, crate::config::JobConfig)>,
}

/// The folder app.yaml's relative `db:` and `blobs:` start from: `$GAY_SERVER_DATA`, for a
/// server whose app folder is read-only or replaced on a deploy (the gay-server image), else
/// `other`, the app's own folder.
pub fn data_dir(other: &Path) -> PathBuf {
    match std::env::var_os("GAY_SERVER_DATA") {
        Some(d) if !d.is_empty() => d.into(),
        _ => other.to_path_buf(),
    }
}

impl Slot {
    pub fn new(path: PathBuf, migrations: Vec<(String, String)>) -> Result<Slot, String> {
        let blobs = crate::blobs::Folder::new(path.with_extension("blobs"));
        let slot = Slot { path, migrations, store: std::sync::OnceLock::new(), blobs, jobs: Vec::new() };
        if !slot.migrations.is_empty() {
            slot.get()?;
        }
        Ok(slot)
    }

    /// For the app in `dir` with its app.yaml `db` (or `over`, from --db).
    pub fn for_app(dir: &Path, config: &crate::config::AppConfig, over: Option<&Path>) -> Result<Slot, String> {
        let data = data_dir(dir);
        let path = match over {
            Some(p) => p.to_path_buf(),
            None => data.join(&config.db),
        };
        let mut slot = Slot::new(path, migrations(dir, &config.requires)?)?;
        slot.jobs = config.jobs.clone();
        // With --db, the blobs go beside that file (`x.sqlite`: `x.blobs/`).
        if over.is_none() {
            slot.blobs = crate::blobs::Folder::new(data.join(&config.blobs));
        }
        Ok(slot)
    }

    /// Do a blob ask, with the request's uploads (none for `later` work
    /// and scheduled runs).
    pub fn blob(&self, ask: gay_server_core::blobs::Ask, up: Option<&crate::blobs::Uploads>, cap: usize, now_ms: u64) -> Value {
        match self.get() {
            Ok(s) => self.blobs.perform(ask, s, up, cap, now_ms),
            Err(e) => failed(e),
        }
    }

    /// A stored file whole, and its name, for a request that sends it.
    pub fn stored(&self, key: &str) -> Result<(Vec<u8>, String), String> {
        let row = self.blobs.row(self.get()?, key)?.ok_or_else(|| format!("no blob {key:?}"))?;
        if row.meta.size > crate::http::MAX_UPLOAD {
            return Err(format!("{key} is more than {} MB", crate::http::MAX_UPLOAD >> 20));
        }
        Ok((self.blobs.read(&row.meta.sha256, 0, row.meta.size)?, key.rsplit('/').next().unwrap_or(key).to_string()))
    }

    pub fn get(&self) -> Result<&Store, String> {
        self.store.get_or_init(|| Store::open(&self.path, &self.migrations)).as_ref().map_err(Clone::clone)
    }

    /// Do a storage ask, None for another kind. `running`: the job whose
    /// function asks.
    pub fn perform(&self, effect: &Value, now_ms: u64, running: Option<&gay_server_core::jobs::Taken>) -> Option<Value> {
        let kind = effect.as_object()?.keys().next()?;
        if !matches!(kind.as_str(), "sql" | "sql-batch" | "kv" | "job") {
            return None;
        }
        if gay_server_core::jobs::adds(effect) {
            return Some(match (self.get(), effect.get("job")) {
                (Err(e), _) => failed(e),
                (Ok(s), Some(body)) => crate::jobs::perform(body, s, &self.jobs, running, now_ms),
                (Ok(s), None) => crate::jobs::batch(&effect["sql-batch"], s, &self.jobs, now_ms),
            });
        }
        Some(match self.get() {
            Ok(s) => s.perform(effect, now_ms)?,
            Err(e) => failed(e),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(name: &str, migs: &[(&str, &str)]) -> Store {
        let p = gay_test_tmp::dir().join(format!("gay-store-{name}-{}.sqlite", std::process::id()));
        for ext in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{ext}", p.display()));
        }
        let migs: Vec<_> = migs.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        Store::open(&p, &migs).unwrap()
    }

    #[test]
    fn sql_and_batches() {
        let s = store("sql", &[("001.sql", "CREATE TABLE t (id INTEGER PRIMARY KEY, name TEXT, n REAL);")]);
        let r = s.perform(&json!({"sql": {"query": "INSERT INTO t (name, n) VALUES (?, ?)", "args": ["a", 1.5]}}), 0).unwrap();
        assert_eq!((r["changes"].clone(), r["last-id"].clone()), (json!(1), json!(1)));
        let r = s.perform(&json!({"sql": "SELECT * FROM t"}), 0).unwrap();
        assert_eq!(r["rows"], json!([{"id": 1, "name": "a", "n": 1.5}]));
        // A failing statement rolls the whole batch back.
        let r = s
            .perform(&json!({"sql-batch": [{"query": "INSERT INTO t (name) VALUES ('b')"}, {"query": "INSERT INTO nope VALUES (1)"}]}), 0)
            .unwrap();
        assert_eq!((r["ok"].clone(), r["at"].clone()), (json!(false), json!(1)));
        assert_eq!(s.perform(&json!({"sql": "SELECT count(*) AS n FROM t"}), 0).unwrap()["rows"][0]["n"], json!(1));
        // A read reports no changes and no id, whatever the connection did before.
        let r = s.perform(&json!({"sql": "SELECT name FROM t"}), 0).unwrap();
        assert_eq!((r["changes"].clone(), r["last-id"].clone()), (json!(0), Value::Null));
        let r = s.perform(&json!({"sql": {"query": "UPDATE t SET n = 2 WHERE name = ?", "args": ["a"]}}), 0).unwrap();
        assert_eq!((r["changes"].clone(), r["last-id"].clone()), (json!(1), Value::Null));
        // One statement per sql: a second one (an injected `; DROP ..`) is refused.
        let r = s.perform(&json!({"sql": "SELECT 1; DROP TABLE t"}), 0).unwrap();
        assert_eq!(r["ok"], json!(false));
        assert_eq!(s.perform(&json!({"sql": "SELECT count(*) AS n FROM t"}), 0).unwrap()["rows"][0]["n"], json!(1));
        let r = s.perform(&json!({"sql": "SELEC"}), 0).unwrap();
        assert_eq!(r["ok"], json!(false));
        assert!(s.perform(&json!({"fetch": {}}), 0).is_none());
    }

    #[test]
    fn migrations_run_once() {
        let p = gay_test_tmp::dir().join(format!("gay-store-mig-{}.sqlite", std::process::id()));
        let _ = std::fs::remove_file(&p);
        let m = vec![("001.sql".to_string(), "CREATE TABLE a (x);".to_string())];
        Store::open(&p, &m).unwrap();
        Store::open(&p, &m).unwrap();
        let bad = vec![("002.sql".to_string(), "CREATE TABLE".to_string())];
        assert!(Store::open(&p, &bad).err().unwrap().contains("002.sql"));
    }

    #[test]
    fn key_values() {
        let s = store("kv", &[]);
        s.perform(&json!({"kv": {"put": "user:1", "value": {"name": "ann"}}}), 0).unwrap();
        s.perform(&json!({"kv": {"put": "user:2", "value": 2, "ttl": 10}}), 0).unwrap();
        s.perform(&json!({"kv": {"put": "other", "value": 3}}), 0).unwrap();
        assert_eq!(s.perform(&json!({"kv": {"get": "user:1"}}), 0).unwrap()["value"], json!({"name": "ann"}));
        assert_eq!(s.perform(&json!({"kv": {"list": "user:"}}), 0).unwrap()["keys"], json!(["user:1", "user:2"]));
        // Ten seconds later user:2 is gone.
        assert_eq!(s.perform(&json!({"kv": {"get": "user:2"}}), 11_000).unwrap()["value"], Value::Null);
        assert_eq!(s.perform(&json!({"kv": {"delete": "user:1"}}), 0).unwrap()["deleted"], json!(true));
        assert_eq!(s.perform(&json!({"kv": {"list": ""}}), 20_000).unwrap()["keys"], json!(["other"]));
    }

    #[test]
    fn kv_add_counts_with_a_window() {
        let s = store("kv-add", &[]);
        let add = |k: &str, n: Value, ttl: Value, at: u64| s.perform(&json!({"kv": {"add": k, "n": n, "ttl": ttl}}), at).unwrap();
        assert_eq!(add("rl", json!(1), json!(60), 0)["value"], json!(1));
        assert_eq!(add("rl", json!(1), json!(60), 30_000)["value"], json!(2));
        assert_eq!(add("rl", json!(5), Value::Null, 59_000)["value"], json!(7));
        // The window ends at 60 s (set when the key was new): it starts again.
        assert_eq!(add("rl", json!(1), json!(60), 60_000)["value"], json!(1));
        assert_eq!(s.perform(&json!({"kv": {"get": "rl"}}), 60_000).unwrap()["value"], json!(1));
        // No n: 1; no ttl: kept for good; it goes down too.
        assert_eq!(s.perform(&json!({"kv": {"add": "c"}}), 0).unwrap()["value"], json!(1));
        assert_eq!(add("c", json!(-3), Value::Null, 0)["value"], json!(-2));
        assert_eq!(add("c", json!(1.5), Value::Null, 0)["ok"], json!(false));
        assert_eq!(s.perform(&json!({"kv": {"get": "c"}}), 999_999_999).unwrap()["value"], json!(-2));
    }

    #[test]
    fn expired_rows_are_deleted_by_later_writes() {
        let s = store("kv-sweep", &[]);
        let kv = |ask: Value, at: u64| s.perform(&json!({"kv": ask}), at).unwrap();
        let rows = || s.perform(&json!({"sql": "SELECT count(*) AS n FROM _kv"}), 0).unwrap()["rows"][0]["n"].as_i64().unwrap();
        kv(json!({"put": "kept", "value": 1}), 0);
        for i in 0..30 {
            kv(json!({"add": format!("rl:{i}"), "ttl": 60}), 0);
        }
        assert_eq!(rows(), 31);
        // 20 at a time, by a write with a ttl; what is live stays.
        kv(json!({"put": "plain", "value": 1}), 61_000);
        assert_eq!(rows(), 32);
        kv(json!({"add": "rl:new", "ttl": 60}), 61_000);
        assert_eq!(rows(), 13);
        kv(json!({"put": "s", "value": 1, "ttl": 60}), 61_000);
        assert_eq!(kv(json!({"list": ""}), 61_000)["keys"], json!(["kept", "plain", "rl:new", "s"]));
        assert_eq!(rows(), 4);
    }

    #[test]
    fn a_transaction_left_open_is_rolled_back() {
        let s = store("sql-begin", &[("001.sql", "CREATE TABLE t (id INTEGER PRIMARY KEY);")]);
        let sql = |q: &str| s.perform(&json!({"sql": q}), 0).unwrap();
        for q in ["BEGIN", "BEGIN IMMEDIATE", "SAVEPOINT a"] {
            let r = sql(q);
            assert!(r["ok"] == json!(false) && r["error"].as_str().unwrap().contains("sql-batch"), "{q}: {r}");
        }
        // A batch that ends its own transaction and opens another.
        s.perform(&json!({"sql-batch": [{"query": "COMMIT"}, {"query": "BEGIN"}, {"query": "INSERT INTO t VALUES (1)"}, {"query": "nope"}]}), 0);
        // What comes next is committed: another connection sees it.
        assert_eq!(sql("INSERT INTO t VALUES (2)")["ok"], json!(true));
        let n: i64 = Connection::open(&s.path).unwrap().query_row("SELECT count(*) FROM t WHERE id = 2", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1);
    }
}
