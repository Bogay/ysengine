//! Tests of src/remote/: a game linked to an editor's hosts over a real socket.

use super::*;
use gay_core::game::Game;
use crate::host::Hosts;
use gay_core::save::Saves;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::{Duration, Instant};

#[test]
fn tokens_and_addresses() {
    let t = wire::token();
    assert_eq!(t.len(), 12);
    assert!(t.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()) && !t.contains(['0', 'o', '1', 'l']), "{t}");
    assert_ne!(t, wire::token());
    assert_eq!(wire::token_of(Some("a=1&token=abc")), Some("abc"));
    assert_eq!(wire::token_of(Some("tokens=abc")), None);
    assert_eq!(wire::token_of(None), None);
    assert!(wire::same("abc", "abc") && !wire::same("abc", "abd") && !wire::same("abc", "ab"));
    for ip in ["127.0.0.1", "10.1.2.3", "172.16.0.9", "192.168.1.20", "169.254.3.4", "::1", "fd00::1", "fe80::2", "::ffff:192.168.0.2"] {
        assert!(wire::lan(ip.parse().unwrap()), "{ip}");
    }
    for ip in ["8.8.8.8", "172.32.0.1", "2001:db8::1", "::ffff:1.1.1.1", "100.64.0.1"] {
        assert!(!wire::lan(ip.parse().unwrap()), "{ip}");
    }
    for ip in ["100.64.0.1", "100.127.255.254", "::ffff:100.100.1.2"] {
        assert!(wire::tailscale(ip.parse().unwrap()), "{ip}");
    }
    for ip in ["100.63.0.1", "100.128.0.1", "192.168.1.20", "8.8.8.8", "2001:db8::1"] {
        assert!(!wire::tailscale(ip.parse().unwrap()), "{ip}");
    }
}

/// `gay mcp --listen --address`: what other devices are told, and who else may link.
#[test]
fn an_address_of_ones_own() {
    let l = Listener::start_as("100.101.102.103", 0, None).unwrap();
    let s = l.status();
    // Tailscale's machines at the address asked for, and nobody from that range at another one.
    assert!(l.takes("100.70.1.2", "100.101.102.103") && l.takes("192.168.1.9", "192.168.1.20"));
    assert!(!l.takes("100.70.1.2", "100.80.0.1") && !l.takes("100.70.1.2", "192.168.1.20") && !l.takes("8.8.8.8", "100.101.102.103"));
    assert!(s["urls"][0].as_str().unwrap().starts_with("ws://100.101.102.103:"), "{s}");
    assert!(s["urls"][1].as_str().unwrap().starts_with("ws://127.0.0.1:"), "{s}");
    for other in [Listener::start_as("192.168.1.20", 0, None), Listener::start_as("localhost", 0, None), Listener::start(0, None, false)] {
        assert!(!other.unwrap().takes("100.70.1.2", "100.101.102.103"));
    }
    for wrong in ["", "ws://100.1.2.3", "100.1.2.3:7781", "[::1]", "a b"] {
        assert!(Listener::start_as(wrong, 0, None).is_err(), "{wrong}");
    }
}

/// A game in a temp folder that counts its updates and logs each tenth.
fn counter(name: &str) -> (Game, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("gay-remote-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("main.ys"),
        "!ys-0\ndefn config():: {title: Counter, width: 32, height: 18, tick-rate: 60}\ndefn init(env):: {n: 0}\ndefn update(s in):\n  n =: s.n + 1\n  s2 =: assoc(s \"n\" n)\n  if (n % 10) == 0:\n    then: fx(s2 {\"log\" str(\"n=\" n)})\n    else: s2\ndefn view(s):: []\n",
    )
    .unwrap();
    let mut g = Game::open_on(Box::new(gay_core::platform::Native), &dir, 1, Saves::default(), Value::Null, Value::Null).unwrap();
    assert_eq!(g.error, None);
    g.start();
    (g, dir)
}

/// Run both ends until `done` holds for the editor's view of the game
/// (`input.games.r`), the game updating once a round unless held.
fn until(hosts: &mut Hosts, game: &mut Game, r: &mut Remote, frames: &mut gay_ys_host::frames::FrameHistory, files: &mut Vec<Value>, done: impl Fn(&Value) -> bool) -> Value {
    let t = Instant::now();
    let mut seen = Value::Null;
    while t.elapsed() < Duration::from_secs(20) {
        for req in r.poll() {
            let extra = match answer(game, frames, r, &req) {
                Ask::Close => continue,
                Ask::Reply(x) => x,
                Ask::Files(all) => {
                    files.push(all);
                    Default::default()
                }
                Ask::Hash => Default::default(),
                Ask::Restart(_) => {
                    game.start();
                    Default::default()
                }
                Ask::Shot(width) => [("problem".to_string(), json!(format!("no window for a shot {width} wide")))].into_iter().collect(),
                Ask::StepOn(steps) => {
                    for input in steps.inputs {
                        let fx = game.update(&input);
                        r.note(&fx, game.tick);
                    }
                    Default::default()
                }
                Ask::Step(n) => {
                    for _ in 0..n {
                        let fx = game.update(&json!({"dt": 1.0 / 60.0}));
                        r.note(&fx, game.tick);
                    }
                    Default::default()
                }
            };
            let playing = !r.held();
            let reply = reply(game, r, playing, extra);
            r.reply(reply);
        }
        if !r.held() {
            let fx = game.update(&json!({"dt": 1.0 / 60.0}));
            r.note(&fx, game.tick);
        }
        hosts.advance(&json!({}), 1.0 / 60.0, &[], &mut |_, _| json!([]));
        let s = hosts.status()["r"].clone();
        // Logs and answers come once: keep the last of each.
        for k in ["logs", "state", "eval"] {
            if let Some(v) = s.get(k) {
                seen[k] = v.clone();
            }
        }
        let mut all = s.clone();
        for k in ["logs", "state", "eval"] {
            if !seen[k].is_null() {
                all[k] = seen[k].clone();
            }
        }
        if done(&all) {
            return all;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("the remote game never got there: {}", hosts.status());
}

#[test]
fn a_linked_game_answers_the_editors_tools() {
    let (mut game, dir) = counter("link");
    let mut hosts = Hosts::new(1);
    hosts.root = dir.parent().unwrap().to_path_buf();
    hosts.effect(&json!({"game": "listen", "id": "r", "port": 0, "dir": dir.file_name().unwrap().to_str().unwrap()}));
    let s = hosts.status()["r"].clone();
    assert_eq!(s["status"], "waiting", "{s}");
    let url = s["remote"]["urls"].as_array().and_then(|u| u.last()).and_then(Value::as_str).unwrap().to_string();
    assert!(url.starts_with("ws://127.0.0.1:") && url.contains("/?token="), "{url}");

    // A wrong token is turned away, and the editor says so.
    let bad = url.split("token=").next().unwrap().to_string() + "token=nope";
    let mut stray = Remote::connect(&bad).unwrap();
    let mut frames = Default::default();
    let t = Instant::now();
    while hosts.status()["r"]["remote"]["refused"].is_null() && t.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(hosts.status()["r"]["remote"]["refused"].as_str().unwrap().contains("token"));
    assert!(stray.poll().is_empty());
    drop(stray);

    let mut r = Remote::connect(&url).unwrap();
    let mut files = Vec::new();
    let s = until(&mut hosts, &mut game, &mut r, &mut frames, &mut files, |s| s["status"] == "playing" && s["tick"].as_u64() > Some(20) && s["logs"].is_array());
    assert_eq!(s["remote"]["linked"], true, "{s}");
    assert_eq!(s["config"]["title"], "Counter");
    assert!(s["logs"][0]["text"].as_str().unwrap().starts_with("n="), "{s}");

    // A file changed here goes to it, with the ones before (src/remote/sync.rs).
    std::thread::sleep(Duration::from_millis(20));
    std::fs::create_dir_all(dir.join("data")).unwrap();
    std::fs::write(dir.join("data/level.json"), "{\"n\": 1}").unwrap();
    std::fs::write(dir.join("data/art.png"), [0u8, 1, 2]).unwrap();
    let t = Instant::now();
    while files.is_empty() && t.elapsed() < Duration::from_secs(10) {
        until(&mut hosts, &mut game, &mut r, &mut frames, &mut files, |_| true);
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(files.last().cloned(), Some(json!({"data/level.json": "{\"n\": 1}"})), "only the text file, by its path");

    // Paused from the editor, it stops; a step moves it one update.
    hosts.effect(&json!({"game": "pause", "id": "r"}));
    let s = until(&mut hosts, &mut game, &mut r, &mut frames, &mut files, |s| s["status"] == "paused");
    let at = s["tick"].as_u64().unwrap();
    hosts.effect(&json!({"game": "step", "id": "r", "ticks": 3}));
    let s = until(&mut hosts, &mut game, &mut r, &mut frames, &mut files, |s| s["tick"].as_u64() == Some(at + 3));
    assert_eq!(s["status"], "paused");

    // Live state, the Console and the debugger, as for a hosted game.
    hosts.effect(&json!({"game": "state", "id": "r"}));
    let s = until(&mut hosts, &mut game, &mut r, &mut frames, &mut files, |s| s["state"]["n"].is_number());
    assert_eq!(s["state"]["n"].as_u64(), Some(at + 3));
    hosts.effect(&json!({"game": "set-state", "id": "r", "state": {"n": 100}}));
    hosts.effect(&json!({"game": "eval", "id": "r", "code": "=>: S.n", "n": 1}));
    let s = until(&mut hosts, &mut game, &mut r, &mut frames, &mut files, |s| s["eval"]["n"] == 1);
    assert_eq!(s["eval"]["value"], 100, "{s}");
    hosts.effect(&json!({"game": "debug", "id": "r", "on": true}));
    until(&mut hosts, &mut game, &mut r, &mut frames, &mut files, |s| s["debug"]["on"] == true);
    hosts.effect(&json!({"game": "play", "id": "r"}));
    let s = until(&mut hosts, &mut game, &mut r, &mut frames, &mut files, |s| s["status"] == "playing");
    assert!(game.state()["n"].as_u64().unwrap() >= 100, "{s}");
    // Replies stay paired with their requests: another eval gets its own answer.
    hosts.effect(&json!({"game": "eval", "id": "r", "code": "=>: S.n", "n": 2}));
    let s = until(&mut hosts, &mut game, &mut r, &mut frames, &mut files, |s| s["eval"]["n"] == 2);
    assert!(s["eval"]["value"].as_u64() >= Some(100), "{s}");

    // When the editor closes it, the game plays on, unheld.
    hosts.effect(&json!({"game": "pause", "id": "r"}));
    until(&mut hosts, &mut game, &mut r, &mut frames, &mut files, |s| s["status"] == "paused");
    hosts.effect(&json!({"game": "close", "id": "r"}));
    let t = Instant::now();
    while r.held() && t.elapsed() < Duration::from_secs(10) {
        for req in r.poll() {
            assert_eq!(answer(&mut game, &mut frames, &mut r, &req), Ask::Close);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!r.held());

    // Listening again on the same port works at once, with a new token.
    let port = s["remote"]["port"].as_u64().unwrap();
    hosts.effect(&json!({"game": "listen", "id": "r", "port": port}));
    hosts.effect(&json!({"game": "listen", "id": "r", "port": port}));
    let again = hosts.status()["r"].clone();
    assert_eq!(again["status"], "waiting", "{again}");
    assert_ne!(again["remote"]["token"], s["remote"]["token"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A step can send the input its updates run on (a test, a script, an agent
/// playing the game): one for the first update, held after it, or one an update.
#[test]
fn a_step_runs_on_the_input_it_sends() {
    let dir = std::env::temp_dir().join(format!("gay-remote-input-{}", std::process::id())).join("game");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let code = "!ys-0\ndefn config():: {title: Keys, width: 32, height: 18, tick-rate: 50}\ndefn init(env):: {held: 0, pressed: 0, dts: []}\ndefn update(s in):\n  h =: if(get(in.keys \"z\") 1 0)\n  p =: if(get(in.pressed \"z\") 1 0)\n  =>: assoc(s \"held\" (s.held + h) \"pressed\" (s.pressed + p) \"dts\" conj(s.dts in.dt))\ndefn view(s):: []\n";
    std::fs::write(dir.join("main.ys"), code).unwrap();
    let mut game = Game::open(&dir, 1, Saves::memory(Default::default())).unwrap();
    assert_eq!(game.error, None);
    let mut frames = Default::default();
    let mut hosts = Hosts::new(1);
    hosts.effect(&json!({"game": "listen", "id": "r", "port": 0}));
    let url = hosts.status()["r"]["remote"]["urls"].as_array().and_then(|u| u.last()).and_then(Value::as_str).unwrap().to_string();
    let mut r = Remote::connect(&url).unwrap();
    let mut files = Vec::new();
    until(&mut hosts, &mut game, &mut r, &mut frames, &mut files, |s| s["status"] == "playing");
    hosts.effect(&json!({"game": "pause", "id": "r"}));
    // The editor shows it paused at once; the game is held when the request has reached it.
    let t = Instant::now();
    while !r.held() && t.elapsed() < Duration::from_secs(10) {
        until(&mut hosts, &mut game, &mut r, &mut frames, &mut files, |_| true);
    }
    assert!(r.held());
    let (h0, at) = (game.state()["held"].as_u64().unwrap(), game.tick);
    assert_eq!(h0, 0, "nothing is held on the device");
    let before = game.state()["dts"].as_array().unwrap().len() as u64;
    assert_eq!(before, at);

    // One input: pressed on the first update, held on all three.
    hosts.effect(&json!({"game": "step", "id": "r", "ticks": 3, "input": {"keys": {"z": true}, "pressed": {"z": true}}}));
    until(&mut hosts, &mut game, &mut r, &mut frames, &mut files, |s| s["tick"].as_u64() == Some(at + 3));
    let s = game.state();
    assert_eq!((s["held"].as_u64(), s["pressed"].as_u64()), (Some(3), Some(1)), "{s}");
    assert_eq!(s["dts"].as_array().unwrap().last().and_then(Value::as_f64), Some(0.02), "the tick's dt");

    // A list: one update each, as a recording's lines, with their own dt when they have one.
    hosts.effect(&json!({"game": "step", "id": "r", "inputs": [{"keys": {"z": true}}, {}, {"keys": {"z": true}, "pressed": {"z": true}, "dt": 0.5}]}));
    until(&mut hosts, &mut game, &mut r, &mut frames, &mut files, |s| s["tick"].as_u64() == Some(at + 6));
    let s = game.state();
    assert_eq!((s["held"].as_u64(), s["pressed"].as_u64()), (Some(5), Some(2)), "{s}");
    assert_eq!(s["dts"].as_array().unwrap().last().and_then(Value::as_f64), Some(0.5));

    // Something that is no input is a problem, and no update runs.
    let req = json!({"op": "step", "inputs": [1]});
    let Ask::Reply(extra) = answer(&mut game, &mut frames, &mut r, &req) else { panic!("a step on a number ran") };
    assert!(extra["problem"].as_str().unwrap().contains("an input is a map"), "{extra:?}");
    assert_eq!(game.tick, at + 6);
    // A shot says how wide: 640 when it doesn't, and within what a picture can be.
    assert_eq!(answer(&mut game, &mut frames, &mut r, &json!({"op": "shot"})), Ask::Shot(640));
    assert_eq!(answer(&mut game, &mut frames, &mut r, &json!({"op": "shot", "width": 1280})), Ask::Shot(1280));
    assert_eq!(answer(&mut game, &mut frames, &mut r, &json!({"op": "shot", "width": 1})), Ask::Shot(16));

    // A restart runs init again, from the seed it names when it names one.
    assert_eq!(answer(&mut game, &mut frames, &mut r, &json!({"op": "restart"})), Ask::Restart(Restart::default()));
    assert_eq!(answer(&mut game, &mut frames, &mut r, &json!({"op": "restart", "seed": 5, "record": true})), Ask::Restart(Restart { seed: Some(5), record: true, live: false }));
    assert_eq!(game.seed, 1, "the app may refuse it, so the seed is not changed yet");
    // How a step on sent inputs goes: at once and exactly, unless it says otherwise.
    let Ask::StepOn(s) = answer(&mut game, &mut frames, &mut r, &json!({"op": "step", "inputs": [{}]})) else { panic!("no step") };
    assert!(s.exact && !s.pace && !s.hash && s.until.is_none());
    let Ask::StepOn(s) = answer(&mut game, &mut frames, &mut r, &json!({"op": "step", "inputs": [{}], "exact": false, "pace": true, "hash": true, "until": 3})) else { panic!("no step") };
    assert!(!s.exact && s.pace && s.hash && s.until == Some(3));
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
}

/// A game kept for the other end tells each update once, with the start it is counted from, and says
/// when it started over by itself.
#[test]
fn a_kept_game_tells_its_updates() {
    let (mut game, dir) = counter("kept");
    let mut kept = Kept::new(&game, 1);
    let update = |game: &mut Game, kept: &mut Kept, i: usize| {
        let input = json!({"i": i});
        kept.input(game, &input);
        let fx = game.update(&input);
        kept.effects(&fx);
    };
    let tell = |game: &Game, kept: &mut Kept| {
        let mut out = serde_json::Map::new();
        kept.tell(game, &mut out);
        Value::Object(out)
    };
    (0..601).for_each(|i| update(&mut game, &mut kept, i));
    let r = tell(&game, &mut kept);
    assert_eq!((r["ran"].as_array().unwrap().len(), &r["more"], &r["start"]["seed"]), (600, &json!(true), &json!(1)));
    assert!(r.get("restarted").is_none());
    let r = tell(&game, &mut kept);
    assert_eq!((&r["ran"], r.get("more"), r.get("start")), (&json!([{"i": 600}]), None, None));
    // The answer to the call that is waited for, and to no other.
    kept.wait_for(Some(2));
    kept.effects(&[json!({"to-host": {"agent": {"id": 1, "value": 5}}}), json!({"to-host": "hello"})]);
    assert!(!kept.answered());
    kept.effects(&[json!({"to-host": {"agent": {"id": 2, "value": 6}}})]);
    assert!(kept.answered());
    assert_eq!(tell(&game, &mut kept)["answer"]["value"], 6);
    // The same state gives the same hash.
    let h = kept.hash(&mut game).unwrap();
    assert_eq!(kept.hash(&mut game), Some(h));
    // It started over: what ran before is gone.
    update(&mut game, &mut kept, 0);
    game.start();
    update(&mut game, &mut kept, 1);
    let r = tell(&game, &mut kept);
    assert_eq!((&r["ran"], &r["restarted"], r["start"].is_object()), (&json!([{"i": 1}]), &json!(true), true));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A script's `remote` asks (src/remote/client.rs): it listens, a game links,
/// and each request waits for its own reply.
#[test]
fn a_script_plays_a_linked_game() {
    use super::client::script_ask;
    let ask = |body: Value| script_ask("remote", &body).expect("a remote ask");
    assert!(script_ask("file", &json!({})).is_none(), "other asks are not its own");
    assert!(ask(json!({"op": "ask", "req": {"op": "poll"}})).unwrap_err().contains("remote-listen first"));
    let (mut game, dir) = counter("script");
    let s = ask(json!({"op": "listen", "port": 0})).unwrap();
    let url = s["urls"].as_array().and_then(|u| u.last()).and_then(Value::as_str).unwrap().to_string();
    assert!(s["qr"].is_null() && s["linked"] == false, "{s}");
    // Nothing linked yet: an ask waits its timeout, then says so.
    assert!(ask(json!({"op": "ask", "req": {"op": "poll"}, "timeout": 0.2})).unwrap_err().contains("no game linked"));
    assert!(ask(json!({"op": "ask", "req": 3})).unwrap_err().contains("a request is a map"));

    // The script asks from its own thread while the game answers here.
    let script = std::thread::spawn(move || {
        let ask = |body: Value| script_ask("remote", &body).expect("a remote ask");
        let paused = ask(json!({"op": "ask", "req": {"op": "pause"}})).unwrap();
        let stepped = ask(json!({"op": "ask", "req": {"op": "step", "inputs": [{}, {}, {}]}})).unwrap();
        let state = ask(json!({"op": "ask", "req": {"op": "state"}})).unwrap();
        let linked = ask(json!({"op": "status"})).unwrap();
        (paused, stepped, state, linked)
    });
    let mut r = Remote::connect(&url).unwrap();
    let mut frames = Default::default();
    let t = Instant::now();
    while !script.is_finished() && t.elapsed() < Duration::from_secs(20) {
        for req in r.poll() {
            let extra = match answer(&mut game, &mut frames, &mut r, &req) {
                Ask::Reply(x) => x,
                Ask::StepOn(steps) => {
                    steps.inputs.iter().for_each(|i| drop(game.update(i)));
                    Default::default()
                }
                other => panic!("{other:?}"),
            };
            let playing = !r.held();
            let reply = reply(&game, &mut r, playing, extra);
            r.reply(reply);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let (paused, stepped, state, linked) = script.join().unwrap();
    assert_eq!((paused["playing"].as_bool(), paused["title"].as_str()), (Some(false), Some("Counter")), "{paused}");
    assert_eq!(stepped["tick"].as_u64(), paused["tick"].as_u64().map(|t| t + 3), "{stepped}");
    assert_eq!(state["state"]["n"], stepped["tick"], "each reply is its own request's: {state}");
    assert_eq!(linked["linked"], true);

    // The game goes away: the next ask says the link ended.
    drop(r);
    let gone = ask(json!({"op": "ask", "req": {"op": "poll"}, "timeout": 12})).unwrap_err();
    assert!(gone.contains("the link to the game ended"), "{gone}");
    assert_eq!(ask(json!({"op": "close"})).unwrap(), Value::Null);
    assert!(ask(json!({"op": "status"})).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

/// With `web`, the listener also answers a browser on its port: the page's
/// address (and its QR code) is in the status, and only the token's folder
/// is served.
#[test]
fn a_listener_serves_the_page_under_its_token() {
    use std::io::{Read, Write};
    let (_game, dir) = counter("web");
    let mut hosts = Hosts::new(1);
    hosts.root = dir.parent().unwrap().to_path_buf();
    let name = dir.file_name().unwrap().to_str().unwrap();
    hosts.effect(&json!({"game": "listen", "id": "r", "port": 0, "web": true}));
    assert!(hosts.status()["r"]["error"].as_str().unwrap().contains("web wants the game's dir"));
    hosts.effect(&json!({"game": "listen", "id": "r", "port": 0, "dir": name, "web": true}));
    let s = hosts.status()["r"].clone();
    let (port, token) = (s["remote"]["port"].as_u64().unwrap(), s["remote"]["token"].as_str().unwrap().to_string());
    let play = s["remote"]["play"].as_str().unwrap();
    assert!(play.contains(&format!(":{port}/{token}/?remote=ws%3A%2F%2F")), "{play}");
    let qr = s["remote"]["qr"].as_array().unwrap();
    assert!(qr.len() >= 21 && qr.iter().all(|r| r.as_str().unwrap().len() == qr.len()), "a square QR code");
    let get = |path: &str| {
        let mut c = std::net::TcpStream::connect(("127.0.0.1", port as u16)).unwrap();
        write!(c, "GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
        let mut out = String::new();
        c.read_to_string(&mut out).unwrap();
        out.lines().next().unwrap_or("").to_string()
    };
    assert_eq!(get("/nope/index.html"), "HTTP/1.1 403 Forbidden");
    assert_eq!(get("/favicon.ico"), "HTTP/1.1 204 No Content");
    assert_eq!(get(&format!("/{token}/../main.ys")), "HTTP/1.1 404 Not Found");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A browser that takes gzip gets the engine's module packed, and a picture as it is.
#[test]
fn big_files_go_packed() {
    use std::io::Read;
    let body = vec![7u8; 100_000];
    let web = web::Web::new(PathBuf::new());
    // Nothing of an export stays on disk, one that failed included: Ctrl-C would leave it there.
    let mut out = PathBuf::new();
    let failed = web.files_from(|dir| {
        out = dir.to_path_buf();
        std::fs::create_dir_all(dir)?;
        std::fs::write(dir.join("half"), "")?;
        anyhow::bail!("no engine")
    });
    assert!(failed.is_err() && out.is_absolute() && !out.exists());
    let made = web.files_from(|dir| {
        out = dir.to_path_buf();
        std::fs::create_dir_all(dir.join("sub"))?;
        for f in ["a.wasm", "a.png", "sub/b.json"] {
            std::fs::write(dir.join(f), &body)?;
        }
        Ok(())
    });
    assert_eq!(made.unwrap().len(), 3);
    assert!(!out.exists());
    let get = |file: &str, gzip: bool| {
        let l = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let mut c = std::net::TcpStream::connect(l.local_addr().unwrap()).unwrap();
        let mut s = l.accept().unwrap().0;
        web.answer(&mut s, &format!("/tok/{file}"), "tok", gzip);
        drop(s);
        let mut out = Vec::new();
        c.read_to_end(&mut out).unwrap();
        let at = out.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
        (String::from_utf8(out[..at].to_vec()).unwrap(), out[at..].to_vec())
    };
    let (head, packed) = get("a.wasm", true);
    assert!(head.contains("Content-Encoding: gzip\r\n") && head.contains(&format!("Content-Length: {}\r\n", packed.len())), "{head}");
    assert_eq!(gay_formats::load_archive::gunzip_own(&packed), body);
    for (file, gzip) in [("a.wasm", false), ("a.png", true), ("sub/b.json", false)] {
        let (head, got) = get(file, gzip);
        assert!(!head.contains("gzip") && got == body, "{file}: {head}");
    }
}

/// What `gay run --remote` does with the files the editor sends: laid over
/// the folder, they reload the code as an edit on disk does, state kept.
#[test]
fn sent_files_reload_the_game() {
    let (_, dir) = counter("files");
    let files = gay_core::platform::Overlay::new(gay_core::platform::Native, &dir);
    let mut g = Game::open_on(Box::new(files.clone()), &dir, 1, Saves::default(), Value::Null, Value::Null).unwrap();
    g.start();
    g.update(&json!({"dt": 1.0 / 60.0}));
    assert_eq!(g.state()["n"], 1);
    let mut r = Remote::connect("ws://127.0.0.1:1/?token=x").unwrap();
    let code = "!ys-0\ndefn config():: {title: Counter, width: 32, height: 18, tick-rate: 60}\ndefn init(env):: {n: 0}\ndefn update(s in): assoc(s \"n\" (s.n + 10))\ndefn view(s):: []\n";
    let all = r.merge_files(&json!({"main.ys": code})).unwrap();
    assert!(files.set(&all).unwrap());
    assert!(g.poll_reload(), "the new code is noticed");
    g.update(&json!({"dt": 1.0 / 60.0}));
    assert_eq!(g.state()["n"], 11, "the state kept, the new update run");
    let all = r.merge_files(&json!({"data/x.json": "{}"})).unwrap();
    assert_eq!(all.as_object().unwrap().len(), 2, "later files go with the ones before");
    // Never a plugin's manifest, nor a path out of the folder; nothing of a refused set stays.
    assert!(r.merge_files(&json!({"plugins/cam/plugin.yaml": "kind: source", "a.ys": ""})).is_err());
    assert!(r.merge_files(&json!({"../x.ys": ""})).is_err());
    assert_eq!(r.merge_files(&json!({})).unwrap().as_object().unwrap().len(), 2);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Edits made while no game is linked reach the next one, and every game
/// that links gets all of them (src/remote/sync.rs); plugin manifests never go.
#[test]
fn a_new_link_gets_every_change_so_far() {
    let dir = std::env::temp_dir().join(format!("gay-remote-watch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("plugins/cam")).unwrap();
    std::fs::write(dir.join("main.ys"), "a").unwrap();
    let mut w = super::sync::Watch::new(&dir);
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(dir.join("main.ys"), "b").unwrap();
    std::fs::write(dir.join("plugins/cam/plugin.yaml"), "kind: source").unwrap();
    w.resend();
    assert_eq!(w.poll(), Some(json!({"main.ys": "b"})), "made before the game linked");
    assert_eq!(w.poll(), None);
    w.resend();
    assert_eq!(w.poll(), Some(json!({"main.ys": "b"})), "again for the next game");
    let _ = std::fs::remove_dir_all(&dir);
}
