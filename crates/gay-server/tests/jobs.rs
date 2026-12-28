//! Background jobs (docs/server-jobs.md) on a running server: what an app's
//! functions see, and what is left in the table however a run ends.

use gay_server::server::{start, Options, Running};
use gay_server::storage::Store;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[global_allocator]
static GLOBAL: gay_ys::mem::Counting<std::alloc::System> = gay_ys::mem::Counting(std::alloc::System);

/// Every app here can start a job with an args text, look at one, call one
/// off, and list what the jobs wrote in the table `seen`.
const ROUTES: &str = "routes =::
- [GET, /add/:name/:arg, add]
- [GET, /job/:id, look]
- [GET, /cancel/:id, cancel]
- [GET, /seen, seen]
defn add(req):
  ask job(req.params.name hash-map('a' req.params.arg) hash-map('key' req.query.key 'in-ms' if(req.query.later 600000 0))): json
defn look(req): ask(job-get(req.params.id) json)
defn cancel(req): ask(job-cancel(req.params.id) json)
defn seen(req): ask(sql('SELECT what FROM seen ORDER BY n') \\(json(mapv(\\(get(_ 'what')) _.rows))))
defn note(what): sql('INSERT INTO seen (what) VALUES (?)' what)
";

fn app(name: &str, main: &str, yaml: &str) -> PathBuf {
    let dir = gay_test_tmp::dir().join(format!("gay-server-jobs-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("migrations")).unwrap();
    std::fs::write(dir.join("migrations/001.sql"), "CREATE TABLE seen (n INTEGER PRIMARY KEY, what TEXT);").unwrap();
    std::fs::write(dir.join("main.ys"), format!("!ys-0\n{ROUTES}{main}")).unwrap();
    std::fs::write(dir.join("app.yaml"), yaml).unwrap();
    dir
}

fn serve(dir: &Path) -> Running {
    start(dir, Options { port: Some(0), isolates: Some(2), quiet: true, ..Options::default() }).unwrap()
}

fn get(s: &Running, path: &str) -> Value {
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    let text = agent.get(format!("http://{}{path}", s.addr)).call().unwrap().body_mut().read_to_string().unwrap();
    text.parse().unwrap_or(Value::String(text))
}

fn add(s: &Running, path: &str) -> String {
    let a = get(s, &format!("/add/{path}"));
    a["id"].as_str().unwrap_or_else(|| panic!("{a}")).to_string()
}

/// Wait until job `id` is in `state`.
fn until(s: &Running, id: &str, state: &str) -> Value {
    let t = Instant::now();
    loop {
        let j = get(s, &format!("/job/{id}"));
        if j["state"] == state {
            return j;
        }
        assert!(t.elapsed() < Duration::from_secs(15), "still {j}, not {state}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn sql(dir: &Path, q: &str) -> Vec<Value> {
    let a = Store::open(&dir.join(".data/app.sqlite"), &[]).unwrap().perform(&json!({"sql": q}), 0).unwrap();
    assert_eq!(a["ok"], true, "{a}");
    a["rows"].as_array().unwrap().clone()
}

#[test]
fn a_job_runs_and_its_sql_goes_in_with_its_end() {
    let main = "defn work(event):
  asks:
    ask: job-progress(0.5 'half')
    p =: ask(job-get(event.id))
    =>: job-done(vector(event.args.a event.try p.state p.progress p.note) vector(vector('INSERT INTO seen (what) VALUES (?)' event.args.a) job('after' event.args.a)))
defn after(event): job-done(nil vector(vector('INSERT INTO seen (what) VALUES (?)' str('after ' event.args))))
defn bad(event): job-done(1 vector(vector('INSERT INTO seen (what) VALUES (?)' 'never') vector('INSERT INTO nope VALUES (1)')))
defn mute(event): json(1)
";
    let dir = app("run", main, "jobs: {work: {}, after: , bad: {tries: 1}, mute: {tries: 2, retry-ms: 20}}\n");
    let s = serve(&dir);
    let j = until(&s, &add(&s, "work/hi"), "done");
    assert_eq!(j["result"], json!(["hi", 1, "running", 0.5, "half"]));
    let t = Instant::now();
    while get(&s, "/seen") != json!(["hi", "after hi"]) {
        assert!(t.elapsed() < Duration::from_secs(10), "{}", get(&s, "/seen"));
        std::thread::sleep(Duration::from_millis(20));
    }
    // One bad statement keeps all of them out, and is the job's error.
    let j = until(&s, &add(&s, "bad/x"), "failed");
    assert_eq!(j["error"], "job-done's statement 2: no such table: nope");
    assert_eq!(get(&s, "/seen"), json!(["hi", "after hi"]));
    // A function has to say how it ended.
    let j = until(&s, &add(&s, "mute/x"), "failed");
    assert!(j["error"].as_str().unwrap().contains("job-done(..)") && j["tries"] == 2, "{j}");
    assert_eq!(get(&s, "/add/nope/x")["error"], "app.yaml jobs has no nope");
    assert_eq!(get(&s, "/job/nope")["missing"], true);
}

#[test]
fn a_job_is_tried_again() {
    let main = "defn flaky(event):
  asks:
    ask: note(str(event.id ' ' event.try))
    cond:
      event.args.a == 'die': die('boom')
      event.args.a == 'no': job-fail('never')
      event.try < 3: job-retry('not yet')
      else: job-done('at last')
defn slow(event): ask(sleep(20000) \\(job-done(1)))
";
    let dir = app("retry", main, "jobs: {flaky: {tries: 3, retry-ms: 20}, slow: {tries: 1, deadline-ms: 150}}\n");
    let s = serve(&dir);
    let id = add(&s, "flaky/x");
    let j = until(&s, &id, "done");
    assert_eq!((&j["result"], &j["tries"], &j["error"]), (&json!("at last"), &json!(2), &Value::Null));
    assert_eq!(get(&s, "/seen"), json!([format!("{id} 1"), format!("{id} 2"), format!("{id} 3")]));
    let j = until(&s, &add(&s, "flaky/die"), "failed");
    assert!(j["error"].as_str().unwrap().contains("boom") && j["tries"] == 3, "{j}");
    let j = until(&s, &add(&s, "flaky/no"), "failed");
    assert_eq!((&j["error"], &j["tries"]), (&json!("never"), &json!(1)));
    let j = until(&s, &add(&s, "slow/x"), "failed");
    assert_eq!(j["error"], "no end in 150 ms (app.yaml jobs.slow.deadline-ms)");
}

/// A sleep is cut at the deadline, and its end must not get in before the
/// deadline's own: the run would go on as if it had slept.
#[test]
fn a_run_past_its_deadline_never_goes_on() {
    let main = "defn slow(event): ask(sleep(20000) \\(ask(note('went on') \\(job-done(1)))))\n";
    let dir = app("late", main, "limits: {jobs-at-once: 8}\njobs: {slow: {tries: 1, deadline-ms: 20}}\n");
    let s = serve(&dir);
    let ids: Vec<String> = (0..200).map(|i| add(&s, &format!("slow/{i}"))).collect();
    for id in ids {
        until(&s, &id, "failed");
    }
    assert_eq!(get(&s, "/seen"), json!([]));
}

#[test]
fn a_done_function_gets_every_end() {
    let main = "defn work(event):
  if event.args.a == 'no': job-fail('bad file') job-done(event.try)
defn check(event):
  asks:
    n =: ask(kv-add(event.id 1))
    ask: note(str(event.outcome ' ' event.result ' ' event.error ' ' event.try))
    cond:
      event.outcome != 'ok': job-done('unused')
      (event.args.a == 'again') && (n.value < 2): job-retry('do it better')
      (event.args.a == 'trip') && (n.value < 2): die('tripped')
      event.args.a == 'reject': job-fail('not good')
      else: job-done(str('checked ' event.result))
defn long(event): ask(sleep(20000) \\(job-done(1)))
";
    let dir = app("done", main, "jobs: {work: {done: check, tries: 3, retry-ms: 20}, long: {done: check}}\n");
    let s = serve(&dir);
    let end = |arg: &str, state: &str| {
        let before = get(&s, "/seen").as_array().unwrap().len();
        let j = until(&s, &add(&s, &format!("work/{arg}")), state);
        (j["result"].clone(), j["error"].clone(), get(&s, "/seen").as_array().unwrap()[before..].to_vec())
    };
    assert_eq!(end("x", "done"), (json!("checked 1"), Value::Null, vec![json!("ok 1  1")]));
    assert_eq!(end("no", "failed"), (Value::Null, json!("bad file"), vec![json!("failed  bad file 1")]));
    // Sent back, the work is done again; a done function that breaks is run again alone.
    assert_eq!(end("again", "done"), (json!("checked 2"), Value::Null, vec![json!("ok 1  1"), json!("ok 2  1")]));
    assert_eq!(end("trip", "done").0, json!("checked 1"));
    assert_eq!(end("reject", "failed").1, json!("not good"));
    // Called off while it runs: its end is told too, and its own never counts.
    let id = add(&s, "long/x");
    until(&s, &id, "running");
    assert_eq!(get(&s, &format!("/cancel/{id}")), json!({"ok": true, "cancelled": true}));
    until(&s, &id, "cancelled");
    assert_eq!(get(&s, &format!("/cancel/{id}"))["cancelled"], false);
    assert!(get(&s, "/seen").as_array().unwrap().contains(&json!("cancelled   1")));
}

#[test]
fn a_key_is_one_job_until_it_is_over() {
    let dir = app("key", "defn work(event): job-done()\n", "jobs: {work: {}}\n");
    let s = serve(&dir);
    let first = get(&s, "/add/work/a?key=k&later=1");
    let again = get(&s, "/add/work/b?key=k");
    assert_eq!((first["new"].clone(), again["new"].clone(), &again["id"]), (json!(true), json!(false), &first["id"]));
    let id = first["id"].as_str().unwrap();
    assert_eq!(get(&s, &format!("/job/{id}"))["state"], "waiting");
    get(&s, &format!("/cancel/{id}"));
    assert_eq!(get(&s, "/add/work/a?key=k&later=1")["new"], true);
    // The one called off can't come back beside it.
    let config = gay_server::isolate::App::read(&dir).unwrap().config;
    let store = Store::open(&dir.join(".data/app.sqlite"), &[]).unwrap();
    let e = gay_server::jobs::command(&store, &config, &["retry".into(), id.into()]).unwrap_err();
    assert_eq!(e, format!("another job with {id}'s name and key waits or runs already"));
}

#[test]
fn jobs_outlive_their_server() {
    let main = "defn work(event): job-done(event.try)
defn long(event): ask(sleep(if((event.args.a == 'long') 20000 300)) \\(job-done(event.try)))\n";
    let dir = app("restart", main, "jobs: {work: {retry-ms: 20}, long: {}}\nlimits: {drain-ms: 1000}\n");
    let s = serve(&dir);
    let (short, long) = (add(&s, "long/short"), add(&s, "long/long"));
    until(&s, &short, "running");
    until(&s, &long, "running");
    // A graceful stop: what ends in time ends, the rest goes back unharmed.
    assert!(s.shutdown());
    let rows = sql(&dir, "SELECT state, tries, lease_until FROM _jobs ORDER BY n");
    assert_eq!(rows, vec![json!({"state": "done", "tries": 0, "lease_until": null}), json!({"state": "waiting", "tries": 0, "lease_until": null})]);
    // A crash: the job is still marked as running when its lease ends.
    sql(&dir, "UPDATE _jobs SET name = 'work', state = 'running', attempt = 7, lease_until = 5 WHERE state = 'waiting'");
    let s = serve(&dir);
    let j = until(&s, &long, "done");
    assert_eq!((&j["result"], &j["tries"]), (&json!(2), &json!(1)));
}

#[test]
fn only_so_many_at_once() {
    let main = "defn work(event):
  asks:
    a =: ask(kv-add('now' 1))
    ask: note(str(a.value))
    ask: sleep(60)
    ask: kv-add('now' -1)
    =>: job-done()\n";
    let dir = app("places", main, "jobs: {work: {}}\nlimits: {jobs-at-once: 2, asks: 2}\n");
    let s = serve(&dir);
    let ids: Vec<_> = (0..12).map(|i| add(&s, &format!("work/{i}"))).collect();
    for id in &ids {
        until(&s, id, "done");
    }
    let seen = get(&s, "/seen");
    assert_eq!(seen.as_array().unwrap().iter().filter_map(|v| v.as_str()).max(), Some("2"), "{seen}");
}

#[test]
fn the_command_line_and_what_doesnt_load() {
    let dir = app("cli", "defn work(event): job-fail('no')\n", "jobs: {work: {}}\n");
    let s = serve(&dir);
    let id = add(&s, "work/x");
    until(&s, &id, "failed");
    drop(s);
    let config = gay_server::isolate::App::read(&dir).unwrap().config;
    let store = Store::open(&dir.join(".data/app.sqlite"), &[]).unwrap();
    let run = |args: &[&str]| gay_server::jobs::command(&store, &config, &args.iter().map(|a| a.to_string()).collect::<Vec<_>>());
    let list = run(&[]).unwrap();
    assert!(list.contains(&id) && list.contains("failed") && list.trim_end().ends_with("ago  no"), "{list}");
    assert!(run(&["retry", &id]).is_ok());
    assert!(run(&["retry", &id]).is_err());
    assert!(run(&[]).unwrap().contains("waiting"));
    assert!(run(&["cancel", &id]).is_ok());

    let dir = app("none", "", "jobs: {work: {done: check}}\n");
    let e = start(&dir, Options { port: Some(0), ..Options::default() }).err().unwrap();
    assert_eq!(e, "app.yaml has jobs.work, but main.ys defines no work(event) for it");
}

/// What `build --target workers` writes for jobs (workers/e2e.mjs runs them there).
#[test]
fn a_worker_gets_a_queue_and_a_cron() {
    let build = |name: &str, yaml: &str| {
        let dir = app(name, "defn work(event): job-done()\ndefn scheduled(event): text('')\n", yaml);
        let (dist, wasm) = (dir.join("dist"), dir.join("w.wasm"));
        std::fs::write(&wasm, "").unwrap();
        gay_server::workers::build(&dir, &dist, gay_server::workers::Wasm::File(wasm), &[]).map(|()| std::fs::read_to_string(dist.join("wrangler.toml")).unwrap())
    };
    let t = build("queue", "jobs: {work: }\nlimits: {jobs-at-once: 3}\ncron: ['0 * * * *']\nworkers: {name: shop}\n").unwrap();
    for part in ["binding = \"JOBS\"\nqueue = \"shop-jobs\"", "[[queues.consumers]]\nqueue = \"shop-jobs\"", "max_concurrency = 3\n", "crons = [\"0 * * * *\", \"* * * * *\"]"] {
        assert!(t.contains(part), "no {part} in {t}");
    }
    let t = build("no-queue", "cron: ['0 * * * *']\n").unwrap();
    assert!(!t.contains("queues") && t.contains("crons = [\"0 * * * *\"]"), "{t}");
    let e = build("too-long", "jobs: {work: {deadline-ms: 900000}}\n").unwrap_err();
    assert!(e.contains("jobs.work.deadline-ms is 900000 ms"), "{e}");
}

/// The error of a transaction that fails as it ends names no statement.
#[test]
fn a_constraint_checked_at_the_end_is_a_failed_try() {
    let main = "defn work(event): job-done(nil vector(vector('INSERT INTO debts (id, to_id) VALUES (1, 99)')))\n";
    let dir = app("commit", main, "jobs: {work: {tries: 1}}\n");
    std::fs::write(dir.join("migrations/002.sql"), "CREATE TABLE debts (id INTEGER PRIMARY KEY, to_id INTEGER REFERENCES debts (id) DEFERRABLE INITIALLY DEFERRED);").unwrap();
    let s = serve(&dir);
    let j = until(&s, &add(&s, "work/x"), "failed");
    assert_eq!(j["error"], "job-done's statements: FOREIGN KEY constraint failed");
}

#[test]
fn tests_of_jobs() {
    let main = "defn work(event): ask(note(event.args.a) \\(if(_.ok job-done(event.try) job-retry(_.error))))
defn check(event): job-done(nil vector(vector('DELETE FROM seen WHERE what = ?' event.result)))\n";
    let dir = app("test", main, "jobs: {work: {done: check}}\n");
    std::fs::create_dir_all(dir.join("test")).unwrap();
    std::fs::write(dir.join("test/a.yaml"), "- name: works
  job: {name: work, args: {a: hi}, try: 2}
  answers: [{ask: {sql: {args: [hi]}}, answer: {ok: true}}]
  reply: {job: done, result: 2}
- name: later
  job: {name: work}
  answers: [{answer: {ok: false, error: busy}}]
  reply: {job: retry, error: busy}
- name: checks
  job: {name: work, outcome: ok, result: hi}
  reply: {job: done, sql: [{query: 'DELETE FROM seen WHERE what = ?', args: [hi]}]}
").unwrap();
    let o = gay_server::testrun::run(&dir, None, false).unwrap();
    assert_eq!((o.passed, o.failed), (3, vec![]));
}
