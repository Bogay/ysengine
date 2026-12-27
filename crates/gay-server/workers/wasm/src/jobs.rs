//! Background jobs (app.yaml `jobs:`) on a Worker: what to write to the
//! table `_jobs` in D1 comes from gay-server-core's jobs module, as on
//! gay-server, and worker.js writes it. A job's function runs like a request
//! ([`gs_job`]), its asks done by worker.js.

use crate::{json_in, next, put, secrets_of, take, text, with_state, Finish};
use gay_server_core::config::AppConfig;
use gay_server_core::jobs::{self, Taken, Verdict, Wrote};
use serde_json::{json, Map, Value as Json};
use std::rc::Rc;

fn random<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    // SAFETY: gs_random fills exactly N bytes of b.
    unsafe { crate::gs_random(b.as_mut_ptr(), N) };
    b
}

fn id() -> Result<String, String> {
    Ok(random::<16>().iter().map(|b| format!("{b:02x}")).collect())
}

/// A `job` ask, or a `sql-batch` with jobs in it, as a job for worker.js:
/// its statements, and under `"ring"` in how many ms there is one to run: each
/// new one, and a cancelled one's `done:` function.
pub fn ask(e: &Json, i: usize, config: &AppConfig, now: u64, run: Option<&Taken>) -> Result<(Json, Finish), Json> {
    let ring = |then: &jobs::Then| match then {
        jobs::Then::Added { in_ms, .. } => Some(*in_ms),
        jobs::Then::Cancelled if config.jobs.iter().any(|(_, c)| c.done.is_some()) => Some(0),
        _ => None,
    };
    if let Some(body) = e.get("job") {
        let (st, then) = jobs::parse(body, &config.jobs).and_then(|a| jobs::plan(a, &config.jobs, run, &mut id, now)).map_err(crate::failed)?;
        return Ok((json!({"i": i, "sql": st, "ring": ring(&then).into_iter().collect::<Vec<_>>()}), Finish::Job(then)));
    }
    let list = e.get("sql-batch").and_then(Json::as_array).map(Vec::as_slice).unwrap_or_default();
    let (list, then) = jobs::batch(list, &config.jobs, &mut id, now).map_err(|(at, e)| json!({"ok": false, "error": e, "at": at}))?;
    Ok((json!({"i": i, "sql-batch": list, "ring": then.iter().flatten().filter_map(ring).collect::<Vec<_>>()}), Finish::Jobs(then)))
}

fn taken(m: &Json) -> Result<Taken, String> {
    m.get("row").and_then(Taken::from_row).ok_or_else(|| "a job's row lacks something".into())
}

/// Start a run of the job in a row of the table.
#[unsafe(no_mangle)]
pub extern "C" fn gs_job(ptr: *mut u8, len: usize) -> u32 {
    let input = take(ptr, len);
    put(with_state(|st| {
        let m = json_in(&input, "the job")?;
        let now = m.get("now").and_then(Json::as_u64).unwrap_or(0);
        let job = taken(&m)?;
        let secrets = secrets_of(st, &m, text(m.get("id")));
        let Json::Object(mut event) = job.event(now) else { return Err("no event".into()) };
        event.insert("env".into(), m.get("env").cloned().unwrap_or_else(|| Json::Object(Map::new())));
        event.insert("secrets".into(), Json::Object(secrets.handles()));
        let step = st.iso.job(&job.name, job.finishing, event);
        Ok(next(st, step, 0, now, false, Rc::from([]), secrets, Some(Rc::new(job))))
    }))
}

/// A step of a job's life, for worker.js to write. `op`:
///
/// - `take` (`"worker"`), `due`, `lost`, `sweep`, `beat` (`"row"`): a statement.
/// - `end`: how the run of `"row"` ended, from its `"ended"` reply or why it
///   `"broke"`: `{"statements" "own" "state" "error" "ring" [ms]}`, where
///   `ring` says when there is something to run again.
/// - `wrote` (`"own"`, and the `"answer"` to those statements):
///   `{"end" "yes" | "lost"}`, `{"end" "again" "broke" why}` (end it with
///   that instead) or `{"end" "no" "error" why}`.
#[unsafe(no_mangle)]
pub extern "C" fn gs_jobs(ptr: *mut u8, len: usize) -> u32 {
    let input = take(ptr, len);
    put(with_state(|st| {
        let m = json_in(&input, "a job's step")?;
        let now = m.get("now").and_then(Json::as_u64).unwrap_or(0);
        let config = &st.config.jobs;
        let out = match text(m.get("op")) {
            "take" => jobs::take(config, text(m.get("worker")), now),
            "due" => jobs::next_due(config),
            "lost" => jobs::lost(now),
            "sweep" => jobs::sweep(now),
            "beat" => jobs::beat(&taken(&m)?, now),
            "end" => {
                let job = taken(&m)?;
                let verdict = match m.get("broke") {
                    Some(why) => Verdict::Broke(text(Some(why)).to_string()),
                    None => jobs::verdict(m.get("ended").unwrap_or(&Json::Null)),
                };
                let chance = f64::from(u32::from_le_bytes(random())) / f64::from(u32::MAX);
                let n = jobs::end(&job, verdict, config, &mut id, now, chance);
                let mut ring = n.added;
                if matches!(n.state, "waiting" | "finishing") {
                    ring.push(n.run_at.saturating_sub(now));
                }
                json!({"statements": n.statements, "own": n.own, "state": n.state, "error": n.error, "ring": ring})
            }
            "wrote" => match jobs::wrote(m.get("answer").unwrap_or(&Json::Null), m.get("own").and_then(Json::as_u64).unwrap_or(0) as usize) {
                Wrote::Yes => json!({"end": "yes"}),
                Wrote::Lost => json!({"end": "lost"}),
                Wrote::Again(Verdict::Broke(why) | Verdict::Fail(why) | Verdict::Retry(why)) => json!({"end": "again", "broke": why}),
                Wrote::Again(Verdict::Done { .. }) => return Err("a job that ended well twice".into()),
                Wrote::No(e) => json!({"end": "no", "error": e}),
            },
            op => return Err(format!("no op {op:?} for jobs")),
        };
        Ok(out.to_string().into_bytes())
    }))
}
