//! Pub/sub channels (#595): the `channel` ask, kept in this process.
//!
//! A request (usually a streamed reply, such as server-sent events) gets a
//! [`Subscription`] on its first channel ask; it subscribes to channel
//! names, and messages published to them queue on it until it asks to
//! `receive`. When the request ends (the stream is done, or the client went
//! away), the subscription is dropped and leaves its channels. A channel
//! with no subscribers is gone.
//!
//! The channels live in one server process, shared by every isolate and
//! every reload of the app; several machines would need a broker between
//! them (not built).

use crate::server::Part;
use serde_json::{json, Map, Value as Json};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{watch, Notify};
use gay_server_core::asks::failed;
use gay_server_core::channels::{Ask, LIST_MAX, PER_SUBSCRIBER, QUEUE, QUEUE_BYTES};

/// Every channel of the server.
#[derive(Default)]
pub struct Hub {
    /// Channel name: its subscribers by id.
    channels: Mutex<HashMap<String, BTreeMap<u64, Arc<Shared>>>>,
    next: AtomicU64,
    /// The server is stopping: receives end at once (`"closing" true`), so
    /// streams can finish instead of holding the drain.
    closing: AtomicBool,
}

/// A subscriber as the hub sees it.
struct Shared {
    id: u64,
    state: Mutex<State>,
    notify: Notify,
}

#[derive(Default)]
struct State {
    channels: BTreeSet<String>,
    /// Presence data (`subscribe`'s `as`), shown to the others.
    member: Option<Json>,
    /// Messages, shared with the other subscribers they went to, and
    /// their size as JSON.
    queue: VecDeque<(Arc<Json>, usize)>,
    /// The sizes in `queue`, added up.
    bytes: usize,
    missed: u64,
}

/// A message to queue on subscribers: built once, shared by all of them.
struct Msg(Arc<Json>, usize);

impl Msg {
    fn new(v: Json) -> Msg {
        let n = v.to_string().len();
        Msg(Arc::new(v), n)
    }
}

impl Shared {
    fn push(&self, msg: &Msg) {
        let mut st = self.state.lock().unwrap();
        st.queue.push_back((msg.0.clone(), msg.1));
        st.bytes += msg.1;
        // Drop the oldest past either limit, but always keep the newest.
        while st.queue.len() > 1 && (st.queue.len() > QUEUE || st.bytes > QUEUE_BYTES) {
            let (_, n) = st.queue.pop_front().unwrap();
            st.bytes -= n;
            st.missed += 1;
        }
        drop(st);
        self.notify.notify_one();
    }
}

/// One request's subscriptions; dropping it leaves every channel.
pub struct Subscription {
    hub: Arc<Hub>,
    me: Arc<Shared>,
}

impl Drop for Subscription {
    fn drop(&mut self) {
        let names: Vec<String> = self.me.state.lock().unwrap().channels.iter().cloned().collect();
        self.hub.leave(&self.me, &names);
    }
}

impl Hub {
    pub fn new() -> Arc<Hub> {
        Arc::new(Hub::default())
    }

    /// A new subscriber, in no channel yet.
    pub fn subscriber(self: &Arc<Hub>) -> Arc<Subscription> {
        let id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        Arc::new(Subscription { hub: self.clone(), me: Arc::new(Shared { id, state: Mutex::default(), notify: Notify::new() }) })
    }

    /// The server is stopping: wake every receive.
    pub fn close(&self) {
        self.closing.store(true, Ordering::Relaxed);
        for subs in self.channels.lock().unwrap().values() {
            for s in subs.values() {
                s.notify.notify_one();
            }
        }
    }

    /// Subscribers and channels, for metrics.
    pub fn counts(&self) -> (usize, usize) {
        let ch = self.channels.lock().unwrap();
        let subs: BTreeSet<u64> = ch.values().flat_map(|s| s.keys().copied()).collect();
        (ch.len(), subs.len())
    }

    fn join(&self, me: &Arc<Shared>, names: &[String], member: Option<Json>) -> Json {
        let mut ch = self.channels.lock().unwrap();
        let mut st = me.state.lock().unwrap();
        if member.is_some() {
            st.member = member;
        }
        let new: BTreeSet<&String> = names.iter().filter(|n| !st.channels.contains(*n)).collect();
        if st.channels.len() + new.len() > PER_SUBSCRIBER {
            return failed(format!("channel subscribe: at most {PER_SUBSCRIBER} channels per request"));
        }
        let member = st.member.clone();
        let mut members = Map::new();
        for name in names {
            let subs = ch.entry(name.clone()).or_default();
            let fresh = !st.channels.contains(name);
            // The others' presence, as this subscriber arrives.
            let others: Vec<Json> = subs.values().filter(|s| s.id != me.id).filter_map(|s| s.state.lock().unwrap().member.clone()).collect();
            members.insert(name.clone(), Json::Array(others));
            if fresh {
                if let Some(m) = &member {
                    let msg = Msg::new(json!({"channel": name, "joined": m}));
                    for s in subs.values() {
                        s.push(&msg);
                    }
                }
                subs.insert(me.id, me.clone());
                st.channels.insert(name.clone());
            }
        }
        json!({"ok": true, "id": me.id, "members": members})
    }

    fn leave(&self, me: &Arc<Shared>, names: &[String]) {
        let mut ch = self.channels.lock().unwrap();
        let mut st = me.state.lock().unwrap();
        for name in names {
            if !st.channels.remove(name) {
                continue;
            }
            let Some(subs) = ch.get_mut(name) else { continue };
            subs.remove(&me.id);
            if subs.is_empty() {
                ch.remove(name);
            } else if let Some(m) = &st.member {
                let msg = Msg::new(json!({"channel": name, "left": m}));
                for s in subs.values() {
                    s.push(&msg);
                }
            }
        }
    }

    fn publish(&self, name: &str, data: Json, except: Option<u64>) -> Json {
        let ch = self.channels.lock().unwrap();
        let mut n = 0;
        if let Some(subs) = ch.get(name) {
            let msg = Msg::new(json!({"channel": name, "data": data}));
            for s in subs.values().filter(|s| Some(s.id) != except) {
                s.push(&msg);
                n += 1;
            }
        }
        json!({"ok": true, "subscribers": n})
    }

    fn members(&self, name: &str) -> Json {
        let ch = self.channels.lock().unwrap();
        let subs = ch.get(name);
        let members: Vec<Json> = subs.into_iter().flat_map(|s| s.values()).filter_map(|s| s.state.lock().unwrap().member.clone()).collect();
        json!({"ok": true, "count": subs.map_or(0, |s| s.len()), "members": members})
    }

    fn list(&self, prefix: &str) -> Json {
        let ch = self.channels.lock().unwrap();
        let mut names: Vec<(&String, usize)> = ch.iter().filter(|(n, _)| n.starts_with(prefix)).map(|(n, s)| (n, s.len())).collect();
        names.sort();
        let list: Vec<Json> = names.into_iter().take(LIST_MAX).map(|(n, c)| json!({"name": n, "count": c})).collect();
        json!({"ok": true, "channels": list})
    }
}

/// Wait for messages, at most until `until`, until `closed` says the
/// client went away, or until `retired` says a reload replaced this app.
async fn receive(hub: &Hub, me: &Shared, until: Instant, closed: Option<&tokio::sync::mpsc::Sender<Part>>, retired: Option<&watch::Receiver<bool>>) -> Json {
    let gone = async {
        match closed {
            Some(tx) => tx.closed().await,
            None => std::future::pending().await,
        }
    };
    tokio::pin!(gone);
    let mut retired = retired.cloned();
    let replaced = async {
        match retired.as_mut() {
            // A dropped sender (the app is gone) counts as replaced too.
            Some(rx) => drop(rx.wait_for(|r| *r).await),
            None => std::future::pending().await,
        }
    };
    tokio::pin!(replaced);
    loop {
        {
            let mut st = me.state.lock().unwrap();
            if !st.queue.is_empty() {
                let messages: Vec<Json> = st.queue.drain(..).map(|(m, _)| Arc::unwrap_or_clone(m)).collect();
                st.bytes = 0;
                let missed = std::mem::take(&mut st.missed);
                return json!({"ok": true, "messages": messages, "missed": missed});
            }
            if st.channels.is_empty() {
                return failed("channel receive: subscribe to a channel first");
            }
        }
        if hub.closing.load(Ordering::Relaxed) {
            return json!({"ok": true, "messages": [], "missed": 0, "closing": true});
        }
        tokio::select! {
            _ = me.notify.notified() => {}
            _ = tokio::time::sleep_until(until.into()) => return json!({"ok": true, "messages": [], "missed": 0}),
            _ = &mut gone => return json!({"ok": true, "messages": [], "missed": 0, "gone": true}),
            // Streams end, so their clients (an EventSource reconnects)
            // come back to the new version instead of holding the old one.
            _ = &mut replaced => return json!({"ok": true, "messages": [], "missed": 0, "closing": true}),
        }
    }
}

/// What a request's channel asks need: its subscription, and for a
/// streamed reply its body (to see the client go away while waiting).
#[derive(Clone)]
pub struct Me {
    pub sub: Arc<Subscription>,
    pub stream: Option<tokio::sync::mpsc::Sender<Part>>,
    /// Turns true when a reload replaces the app this request runs in.
    pub retired: Option<watch::Receiver<bool>>,
}

/// Do a channel ask.
pub async fn perform(ask: Ask, me: Option<&Me>, deadline: Instant) -> Json {
    let Some(me) = me else { return failed("channel asks need a request") };
    let (hub, shared) = (&me.sub.hub, &me.sub.me);
    match ask {
        Ask::Subscribe { names, member } => hub.join(shared, &names, member),
        Ask::Unsubscribe { names } => {
            hub.leave(shared, &names);
            json!({"ok": true})
        }
        Ask::Publish { name, data, except } => hub.publish(&name, data, except),
        Ask::Receive { ms } => {
            let until = (Instant::now() + Duration::from_secs_f64(ms / 1000.0)).min(deadline);
            receive(hub, shared, until, me.stream.as_ref(), me.retired.as_ref()).await
        }
        Ask::Members { name } => hub.members(&name),
        Ask::List { prefix } => hub.list(&prefix),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run<F: std::future::Future>(f: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap().block_on(f)
    }

    fn me(hub: &Arc<Hub>) -> Me {
        Me { sub: hub.subscriber(), stream: None, retired: None }
    }

    fn later() -> Instant {
        Instant::now() + Duration::from_secs(5)
    }

    #[test]
    fn publish_reaches_subscribers_but_not_except() {
        run(async {
            let hub = Hub::new();
            let (a, b) = (me(&hub), me(&hub));
            for m in [&a, &b] {
                let r = perform(Ask::Subscribe { names: vec!["room".into()], member: None }, Some(m), later()).await;
                assert_eq!(r["ok"], true);
            }
            let p = perform(Ask::Publish { name: "room".into(), data: json!({"x": 1}), except: Some(b.sub.me.id) }, Some(&b), later()).await;
            assert_eq!(p, json!({"ok": true, "subscribers": 1}));
            let r = perform(Ask::Receive { ms: 1000.0 }, Some(&a), later()).await;
            assert_eq!(r["messages"], json!([{"channel": "room", "data": {"x": 1}}]));
            // b got nothing: the receive times out empty.
            let r = perform(Ask::Receive { ms: 10.0 }, Some(&b), later()).await;
            assert_eq!(r["messages"], json!([]));
            assert_eq!(hub.counts(), (1, 2));
        });
    }

    #[test]
    fn presence_and_drop() {
        run(async {
            let hub = Hub::new();
            let a = me(&hub);
            perform(Ask::Subscribe { names: vec!["r".into()], member: Some(json!("ann")) }, Some(&a), later()).await;
            let b = me(&hub);
            let r = perform(Ask::Subscribe { names: vec!["r".into()], member: Some(json!("bo")) }, Some(&b), later()).await;
            assert_eq!(r["members"], json!({"r": ["ann"]}));
            assert_eq!(perform(Ask::Members { name: "r".into() }, Some(&a), later()).await, json!({"ok": true, "count": 2, "members": ["ann", "bo"]}));
            drop(b);
            let r = perform(Ask::Receive { ms: 100.0 }, Some(&a), later()).await;
            assert_eq!(r["messages"], json!([{"channel": "r", "joined": "bo"}, {"channel": "r", "left": "bo"}]));
            drop(a);
            assert_eq!(hub.counts(), (0, 0));
            assert_eq!(hub.list(""), json!({"ok": true, "channels": []}));
        });
    }

    #[test]
    fn a_full_queue_drops_the_oldest() {
        run(async {
            let hub = Hub::new();
            let a = me(&hub);
            perform(Ask::Subscribe { names: vec!["r".into()], member: None }, Some(&a), later()).await;
            for i in 0..QUEUE + 3 {
                hub.publish("r", json!(i), None);
            }
            let r = perform(Ask::Receive { ms: 0.0 }, Some(&a), later()).await;
            assert_eq!(r["missed"], 3);
            assert_eq!(r["messages"][0]["data"], 3);
            assert_eq!(r["messages"].as_array().unwrap().len(), QUEUE);
        });
    }

    #[test]
    fn a_queue_keeps_at_most_queue_bytes() {
        run(async {
            let hub = Hub::new();
            let (a, b) = (me(&hub), me(&hub));
            for m in [&a, &b] {
                perform(Ask::Subscribe { names: vec!["r".into()], member: None }, Some(m), later()).await;
            }
            let big = "x".repeat(60 << 10);
            for _ in 0..40 {
                hub.publish("r", json!(big), None);
            }
            // One message, shared by both queues, not copied for each.
            let q = a.sub.me.state.lock().unwrap().queue.back().unwrap().0.clone();
            assert!(Arc::ptr_eq(&q, &b.sub.me.state.lock().unwrap().queue.back().unwrap().0));
            drop(q);
            let r = perform(Ask::Receive { ms: 0.0 }, Some(&a), later()).await;
            let kept = r["messages"].as_array().unwrap().len();
            assert_eq!(kept as u64 + r["missed"].as_u64().unwrap(), 40);
            assert!(kept * (60 << 10) <= QUEUE_BYTES && kept >= 16, "{kept}");
            assert_eq!(a.sub.me.state.lock().unwrap().bytes, 0);
        });
    }

    #[test]
    fn receive_ends_when_a_reload_retires_the_app() {
        run(async {
            let hub = Hub::new();
            let (tx, rx) = watch::channel(false);
            let a = Me { sub: hub.subscriber(), stream: None, retired: Some(rx) };
            perform(Ask::Subscribe { names: vec!["r".into()], member: None }, Some(&a), later()).await;
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(20)).await;
                tx.send_replace(true);
            });
            let t = Instant::now();
            let r = perform(Ask::Receive { ms: 5000.0 }, Some(&a), later()).await;
            assert_eq!(r["closing"], true);
            assert!(t.elapsed() < Duration::from_secs(2));
        });
    }

    #[test]
    fn receive_wakes_on_publish_and_on_close() {
        run(async {
            let hub = Hub::new();
            let a = me(&hub);
            perform(Ask::Subscribe { names: vec!["r".into()], member: None }, Some(&a), later()).await;
            let h2 = hub.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(20)).await;
                h2.publish("r", json!("hi"), None);
            });
            let t = Instant::now();
            let r = perform(Ask::Receive { ms: 5000.0 }, Some(&a), later()).await;
            assert_eq!(r["messages"][0]["data"], "hi");
            assert!(t.elapsed() < Duration::from_secs(2));
            let h2 = hub.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(20)).await;
                h2.close();
            });
            let r = perform(Ask::Receive { ms: 5000.0 }, Some(&a), later()).await;
            assert_eq!(r["closing"], true);
            // The deadline caps the wait.
            let hub = Hub::new();
            let b = me(&hub);
            perform(Ask::Subscribe { names: vec!["r".into()], member: None }, Some(&b), later()).await;
            let t = Instant::now();
            perform(Ask::Receive { ms: 60_000.0 }, Some(&b), Instant::now() + Duration::from_millis(30)).await;
            assert!(t.elapsed() < Duration::from_secs(2));
        });
    }

    #[test]
    fn receive_before_subscribe_fails() {
        run(async {
            let hub = Hub::new();
            let r = perform(Ask::Receive { ms: 10.0 }, Some(&me(&hub)), later()).await;
            assert_eq!(r["ok"], false);
        });
    }
}
