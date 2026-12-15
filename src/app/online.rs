//! The window app's online ticks: lockstep and rollback steps.

#[allow(unused_imports)]
use super::*;

impl App {
    /// Online play: lockstep. Each network tick sends our input for the tick
    /// `delay` ahead and runs the next tick once every player's input for it
    /// is here; until then the game waits (and keeps collecting our input).
    pub(crate) fn net_step(&mut self, elapsed: f64) {
        // A spectator's own input goes nowhere: in a game they came to from
        // the lobby, Escape takes them back there.
        if let Some(np) = &self.net
            && np.watching {
            let back = np.room.is_some() && self.input.pressed.contains("escape");
            self.input.clear_edges();
            if back {
                self.back_to_lobby(Some("you stopped watching".into()));
                return;
            }
        }
        let Some(np) = &mut self.net else { return };
        let mut dropped = false;
        while let Some(ev) = np.client.poll() {
            match ev {
                net::Event::Message(m) => {
                    let player = m.get("player").and_then(Value::as_u64).map(|p| p as usize);
                    match m.get("type").and_then(Value::as_str) {
                        Some("input") => {
                            let t = m.get("tick").and_then(Value::as_u64);
                            if let (Some(p), Some(t), Some(i)) = (player, t, m.get("input")) {
                                np.sync.receive(p, t, i.clone());
                            }
                        }
                        Some("hash") => {
                            if let (Sync::Roll(rp), Some(ack)) = (&mut np.sync, m.get("ack").and_then(Value::as_u64)) {
                                rp.acked(ack);
                            }
                            for (t, h) in net::hashes_in(&m) {
                                if let Some(p) = player
                                    && let Some(d) = np.check.theirs(p, t, h) {
                                    desync_found(np, &self.game, d);
                                }
                            }
                        }
                        Some("state") => {
                            let t = m.get("tick").and_then(Value::as_u64).unwrap_or(0);
                            let theirs = m.get("state").cloned().unwrap_or(Value::Null);
                            their_state(&self.game, player.unwrap_or(0), t, &theirs);
                        }
                        Some("away") => {
                            let p = player.unwrap_or(0);
                            let secs = m.get("seconds").and_then(Value::as_u64).unwrap_or(0);
                            println!("[net] player {} dropped out; the relay holds their seat for {secs} s", p + 1);
                            np.away.insert(p, Instant::now());
                        }
                        Some("back") => {
                            let p = player.unwrap_or(0);
                            println!("[net] player {} is back", p + 1);
                            np.away.remove(&p);
                        }
                        // Our seat, back over a new connection.
                        Some("welcome") if m["rejoined"] == true => np.reconnected(&m),
                        // Watching again: the log goes on from where we were.
                        Some("welcome") if m["watching"] == true && m.get("resume").is_some() && np.reconnect.is_some() => np.reconnected(&m),
                        // A plain welcome while reconnecting: the relay no
                        // longer has our game (it restarted), so it seated us
                        // in a new room of the same name.
                        Some("welcome") if np.reconnect.is_some() => np.end("the relay lost the room".into()),
                        Some("leave") => {
                            np.end(format!("player {} left the game", player.unwrap_or(0) + 1));
                        }
                        // An open room: someone came in or left, on a tick
                        // every machine runs with the new seats.
                        Some(kind @ ("joined" | "left")) => {
                            let p = player.unwrap_or(0);
                            if p != np.sync.me() {
                                let verb = if kind == "joined" { "joins" } else { "left" };
                                println!("[net] player {} {verb} (tick {})", p + 1, m.get("tick").and_then(Value::as_u64).unwrap_or(0));
                            }
                            np.away.remove(&p);
                            if let Err(e) = np.sync.change(&m) {
                                np.end(e);
                            }
                        }
                        Some("error") => {
                            let msg = m.get("message").and_then(Value::as_str).unwrap_or("error");
                            np.end(format!("relay: {msg}"));
                        }
                        _ => {}
                    }
                }
                net::Event::Closed(why) => {
                    if (np.secret.is_some() || np.watching) && np.gone.is_none() {
                        dropped = true;
                    } else {
                        np.end(format!("lost the relay: {why}"));
                    }
                    break;
                }
            }
        }
        // A dropped connection: try to get our seat back (now, then once a
        // second), playing on with the inputs that are here meanwhile. A
        // retry that fails waits for its turn rather than dialing again
        // every frame.
        let due = np.reconnect.is_none_or(|(_, next)| Instant::now() >= next);
        if np.gone.is_none() && (dropped || np.reconnect.is_some()) && due {
            np.reconnect();
        }
        // After a player leaves, the ticks whose inputs are all here still
        // run, so every machine sees the same last ticks (one of them may
        // be everybody going back to the lobby).
        if let Some(logged) = &mut np.sync_log
            && np.check.matched > *logged {
            *logged = np.check.matched;
            println!("[net] in sync at tick {}", np.check.matched.unwrap_or(0));
        }
        if np.catch_up > 0 && !np.confirmed && np.check.matched.is_some_and(|t| t + np.sync.delay() >= np.catch_up) {
            np.confirmed = true;
            println!("[net] caught up: the state hash matches the others' at tick {}", np.check.matched.unwrap_or(0));
        }
        if np.gone.is_some() && !np.sync.ready() {
            // A game from the lobby goes back there after a moment.
            let since = *np.gone_at.get_or_insert_with(Instant::now);
            if np.room.is_some() && since.elapsed() > Duration::from_secs(3) {
                let why = np.gone.clone().map(|g| g.trim_start_matches("[net] ").to_string());
                self.back_to_lobby(why);
            }
            return;
        }
        if np.sync.rollback() {
            self.roll_step(elapsed);
            return;
        }
        let rate = self.game.config.tick_rate;
        let turns = rate == 0;
        let dt = 1.0 / if turns { net::TURN_RATE } else { rate } as f64;
        self.acc += elapsed;
        let mut steps = 0;
        let began = Instant::now();
        loop {
            // The game may have gone back to the lobby in the last tick.
            let Some(np) = self.net.as_mut() else { return };
            // After rejoining, the log replays as fast as the game runs
            // (a bit each frame, so the window stays responsive).
            let catching = np.catching_up();
            if catching {
                self.acc = 0.0;
                if began.elapsed() > Duration::from_millis(50) {
                    return;
                }
            } else if self.acc < dt || steps >= 5 {
                break;
            }
            let Sync::Lock(lock) = &mut np.sync else { return };
            if !lock.ready() {
                if np.gone.is_none() {
                    np.stalled.get_or_insert_with(Instant::now);
                }
                self.acc = self.acc.min(dt);
                return;
            }
            np.stalled = None;
            // Our input goes through the wire format too, so every machine
            // hands YS the same values. While the log replays, our input is
            // already in it.
            let mine = net::player_input(self.input.to_json(0.0, 0));
            let mine = net::decode(&net::encode(&mine)).unwrap_or(mine);
            if let Some(tick) = lock.local(mine.clone()) {
                self.input.clear_edges();
                np.send_input(tick, mine);
            }
            let Sync::Lock(lock) = &mut np.sync else { return };
            let changes = lock.changes();
            let players = lock.take();
            if !catching {
                self.acc -= dt;
                steps += 1;
            }
            // Turn-based games update only when somebody pressed something.
            if !turns || changes.is_some() || players.iter().any(net::has_edge) {
                let inp = net::with_changes(net::merged_input(if turns { 0.0 } else { dt }, self.game.tick, players), changes);
                self.quiet = catching;
                self.game.catching_up = catching;
                self.tick_once(inp);
                self.quiet = false;
                self.game.catching_up = false;
            }
            // Every tick, compare state hashes with the others (unless that tick took the game back to the lobby). While the
            // log replays, only the ticks the others still remember.
            let Some(np) = self.net.as_mut() else { return };
            let t = np.sync.next();
            let recent = t + net::HASH_EVERY * net::HASHES_KEPT >= np.catch_up;
            if net::DesyncCheck::due_every(t, 1) && np.desync.is_none() && recent
                && let Some(h) = self.game.state_hash(t, net::DesyncCheck::forget(t)) {
                // Every tick is hashed, sent HASH_BATCH at a time.
                for msg in np.hashes.push(t, h, 1, net::HASH_BATCH) {
                    np.send_check(msg);
                }
                if let Some(d) = np.check.mine(t, h) {
                    desync_found(np, &self.game, d);
                }
            }
        }
        if steps == 5 {
            self.acc = 0.0;
        }
    }

    /// Online play by rollback (src/network/rollplay.rs, plan R3): re-run the
    /// ticks that ran on a wrong guess, settle the ticks every machine has
    /// confirmed, run new ticks on predicted inputs while the window
    /// allows (waiting, as lockstep does, past it), and draw once.
    pub(crate) fn roll_step(&mut self, elapsed: f64) {
        let mut moved = self.roll_back();
        self.roll_settle();
        let rate = self.game.config.tick_rate.max(1);
        let dt = 1.0 / rate as f64;
        let Some(np) = self.net.as_mut() else { return };
        let (catching, gone, watching) = (np.catching_up(), np.gone.is_some(), np.watching);
        let Sync::Roll(rp) = &mut np.sync else { return };
        // GAY_NET_SYNC_LOG=1 prints the overlay's line once a second too
        // (web/net-physics.e2e.mjs reads it).
        if rp.tick_stats() && np.sync_log.is_some() {
            println!("{}", rp.overlay());
        }
        self.acc += elapsed;
        // Time sync: one that runs ahead of the others lets a tick go by.
        // Measured once per tick due (not per frame: frames may come faster).
        if !catching && !gone && !watching && self.acc >= dt && rp.should_skip(rate) {
            self.acc = (self.acc - dt).max(0.0);
        }
        let mut steps = 0;
        let began = Instant::now();
        loop {
            let Some(np) = self.net.as_mut() else { return };
            let catching = np.catching_up();
            if catching {
                self.acc = 0.0;
                if began.elapsed() > Duration::from_millis(50) {
                    break;
                }
            } else if self.acc < dt || steps >= 5 {
                break;
            }
            let Sync::Roll(rp) = &mut np.sync else { return };
            // While the log replays after a rejoin, and once a player left,
            // nothing runs on a guess.
            let can = if catching || np.gone.is_some() { np.sync.ready() } else { rp.r.can_advance() };
            if !can {
                if np.gone.is_none() {
                    np.stalled.get_or_insert_with(Instant::now);
                }
                self.acc = self.acc.min(dt);
                break;
            }
            np.stalled = None;
            let mine = net::player_input(self.input.to_json(0.0, 0));
            let mine = net::decode(&net::encode(&mine)).unwrap_or(mine);
            let Sync::Roll(rp) = &mut np.sync else { return };
            let next = rp.r.next;
            if let Some(tick) = rp.r.local(mine.clone()) {
                rp.sent(tick);
                self.input.clear_edges();
                np.send_input(tick, mine);
            }
            self.roll_tick(next, true, catching);
            moved = true;
            if !catching {
                self.acc -= dt;
                steps += 1;
            }
        }
        if steps == 5 {
            self.acc = 0.0;
        }
        // Ticks that ran on real inputs settle at once.
        self.roll_settle();
        let Some(np) = self.net.as_mut() else { return };
        if let Sync::Roll(rp) = &np.sync {
            self.dev.net = Some(rp.overlay());
        }
        if moved {
            self.game.render();
        }
    }

    /// Run tick `t` (`first`: for the first time; `quiet`: catching up, so
    /// no one-shot sounds) from the state current now, kept first as
    /// frame `t`.
    pub(crate) fn roll_tick(&mut self, t: u64, first: bool, quiet: bool) {
        let Some(np) = self.net.as_mut() else { return };
        let Sync::Roll(rp) = &mut np.sync else { return };
        if let Err(e) = self.game.snap(t) {
            np.end(format!("rollback could not keep tick {t}: {e}"));
            return;
        }
        let step = rp.r.run(t);
        // The rate the frame had (a tick-rate effect rolls back with it).
        let dt = 1.0 / self.game.config.tick_rate.max(1) as f64;
        let input = net::with_changes(net::merged_input(dt, self.game.tick, step.inputs), step.changes);
        let started = Instant::now();
        let fx = self.game.advance(&input);
        self.dev.timed_tick(started.elapsed(), self.game.ys_time, self.game.hist_time, self.game.tick);
        let now = rp.ran(t, input, fx, first, quiet);
        self.finish_tick(now);
    }

    /// A guess turned out wrong: load the frame before the first tick that
    /// ran on it and run every tick since again, quietly and without view.
    /// Returns whether it did.
    pub(crate) fn roll_back(&mut self) -> bool {
        let Some(np) = self.net.as_mut() else { return false };
        let catching = np.catching_up();
        let Sync::Roll(rp) = &mut np.sync else { return false };
        let Some(from) = rp.r.rollback_to() else { return false };
        let to = rp.r.next;
        rp.rolled_back(to - from);
        if let Err(e) = self.game.load(from) {
            np.end(format!("rollback could not go back to tick {from}: {e}"));
            return false;
        }
        for t in from..to {
            self.roll_tick(t, false, catching);
        }
        true
    }

    /// Ticks that ran on real inputs only and never run again: record
    /// them, hash them for the desync check, carry out the effects that
    /// waited for them (saves, the lobby, the window...) and forget their
    /// frames.
    pub(crate) fn roll_settle(&mut self) {
        let mut gone = Vec::new();
        while let Some(np) = self.net.as_mut() {
            let Sync::Roll(rp) = &mut np.sync else { break };
            let u = rp.done;
            if u >= rp.r.settled() {
                break;
            }
            rp.done += 1;
            let next = rp.r.next;
            let ack = rp.ack();
            let (input, commits) = rp.settle(u);
            let catching = u + np.sync.delay() < np.catch_up;
            if let (Some(f), Some(i)) = (&mut self.record, &input) {
                let _ = writeln!(f, "{i}");
            }
            // The state after tick u, hashed under u + 1 as lockstep does:
            // frame u + 1, or the current state when u + 1 has not run.
            let t = u + 1;
            let recent = t + net::HASH_EVERY * net::HASHES_KEPT >= np.catch_up;
            if np.desync.is_none() && recent {
                let forget = net::DesyncCheck::forget(t);
                let h = if t == next { self.game.state_hash(t, forget) } else { self.game.frame_hash(t, t, forget) };
                if let Some(h) = h {
                    for mut msg in np.hashes.push(t, h, 1, net::HASH_BATCH) {
                        if let Some(a) = ack {
                            msg["ack"] = json!(a);
                        }
                        np.send_check(msg);
                    }
                    if let Some(d) = np.check.mine(t, h) {
                        desync_found(np, &self.game, d);
                    }
                }
            }
            gone.push(u);
            if !commits.is_empty() {
                self.game.catching_up = catching;
                let fx = self.game.commit_saves(commits);
                self.game.catching_up = false;
                self.finish_tick(fx);
            }
        }
        if self.net.is_some() {
            self.game.drop_frames(&gone);
        }
    }
}
