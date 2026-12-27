// Channels for worker.js (docs/server.md, "Channels"): the same asks and answers as
// gay-server's (crates/gay-server/src/channels.rs), kept in Durable Objects.
//
// A request's Sub holds its messages and one WebSocket per channel it is in,
// to that channel's Channel object. The object sends each published message
// down every socket but the sender's, and sees a request leave when its
// socket closes: the request ended, or its isolate went away.

const failed = (error) => ({ ok: false, error: String(error && error.message ? error.message : error) });

const PER_SUBSCRIBER = 64;
const QUEUE = 256;
const QUEUE_BYTES = 1 << 20;
const LIST_MAX = 1000;
// The object that knows which channels have subscribers (channel-list). A
// channel's object is named '#' + its name, so no channel can be the index.
const INDEX = 'index';
// While a channel has subscribers, its object recounts them this often and
// tells the index: sockets a deploy or restart dropped send no close.
const RECOUNT_MS = 5 * 60_000;
const utf8 = new TextEncoder();

const stubNamed = (env, id) => env.CHANNELS.get(env.CHANNELS.idFromName(id));
const channelStub = (env, name) => stubNamed(env, '#' + name);
const channelUrl = (path, name) => `https://channel/${path}?name=${encodeURIComponent(name)}`;

// A channel in Sub.sockets whose socket is still opening.
const OPENING = 'opening';

class Sub {
  constructor(env) {
    this.env = env;
    // Unique across isolates: publish's `except` names it.
    this.id = Math.floor(Math.random() * 2 ** 53);
    this.member = null;
    this.sockets = new Map();
    this.queue = [];
    this.bytes = 0;
    this.missed = 0;
    this.gone = false;
    this.wake = null;
  }

  push(text) {
    // Bytes as UTF-8, as gay-server counts them.
    const n = utf8.encode(text).length;
    this.queue.push([text, n]);
    this.bytes += n;
    while (this.queue.length > 1 && (this.queue.length > QUEUE || this.bytes > QUEUE_BYTES)) {
      this.bytes -= this.queue.shift()[1];
      this.missed++;
    }
    this.poke();
  }

  poke() {
    const w = this.wake;
    this.wake = null;
    if (w) w();
  }

  /** Join one channel: open its socket, say who we are, get the others.
   * join reserved the name in `sockets` (as OPENING) before calling. */
  async open(name) {
    let res;
    try {
      res = await channelStub(this.env, name).fetch(channelUrl('join', name), { headers: { upgrade: 'websocket' } });
    } catch (e) {
      if (this.sockets.get(name) === OPENING) this.sockets.delete(name);
      throw e;
    }
    const ws = res.webSocket;
    if (!ws) {
      if (this.sockets.get(name) === OPENING) this.sockets.delete(name);
      throw new Error(`channel ${name}: the Channel object answered ${res.status}`);
    }
    ws.accept();
    // Unsubscribed (or the request ended) while the socket was opening.
    if (this.sockets.get(name) !== OPENING) {
      try { ws.close(1000, 'unsubscribed'); } catch {}
      return [];
    }
    let welcome;
    const others = new Promise((ok) => { welcome = ok; });
    ws.addEventListener('message', (e) => {
      if (welcome) {
        const w = welcome;
        welcome = null;
        w(JSON.parse(e.data).members);
      } else this.push(e.data);
    });
    ws.addEventListener('close', () => {
      if (welcome) welcome([]);
      if (this.sockets.get(name) === ws) this.sockets.delete(name);
      this.poke();
    });
    this.sockets.set(name, ws);
    ws.send(JSON.stringify({ id: this.id, member: this.member }));
    return others;
  }

  async join(names, member) {
    const fresh = [...new Set(names.filter((n) => !this.sockets.has(n)))];
    if (this.sockets.size + fresh.length > PER_SUBSCRIBER) return failed(`channel subscribe: at most ${PER_SUBSCRIBER} channels per request`);
    if (member !== null && member !== undefined && JSON.stringify(member) !== JSON.stringify(this.member)) {
      this.member = member;
      // As in gay-server, one member for all of the request's channels:
      // the ones it is already in show the new one (no `joined` again).
      const hello = JSON.stringify({ id: this.id, member });
      for (const ws of this.sockets.values()) if (ws !== OPENING) try { ws.send(hello); } catch {}
    }
    // Reserved now, so a name twice (or two subscribes at once) opens one socket.
    for (const n of fresh) this.sockets.set(n, OPENING);
    const members = {};
    await Promise.all([...new Set(names)].map(async (name) => {
      if (fresh.includes(name)) {
        members[name] = await this.open(name);
      } else {
        const r = await (await channelStub(this.env, name).fetch(channelUrl('members', name))).json();
        members[name] = r.members.filter((m) => m.id !== this.id).map((m) => m.member);
      }
    }));
    const ordered = {};
    for (const n of names) ordered[n] = members[n];
    return { ok: true, id: this.id, members: ordered };
  }

  leave(names) {
    for (const n of names) {
      const ws = this.sockets.get(n);
      this.sockets.delete(n);
      if (ws && ws !== OPENING) try { ws.close(1000, 'unsubscribed'); } catch {}
    }
  }

  /** The request is over (gone: the client went away first). */
  close(gone = false) {
    if (gone) this.gone = true;
    this.leave([...this.sockets.keys()]);
    this.poke();
  }

  async receive(ms, deadline) {
    // A little before the deadline, so the answer beats settle's timer.
    const until = Math.min(Date.now() + ms, deadline - 20);
    for (;;) {
      if (this.queue.length) {
        const messages = this.queue.map(([t]) => JSON.parse(t));
        const missed = this.missed;
        this.queue = [];
        this.bytes = 0;
        this.missed = 0;
        return { ok: true, messages, missed };
      }
      if (this.gone) return { ok: true, messages: [], missed: 0, gone: true };
      if (!this.sockets.size) return failed('channel receive: subscribe to a channel first');
      const left = until - Date.now();
      if (left <= 0) return { ok: true, messages: [], missed: 0 };
      let timer;
      await new Promise((ok) => {
        this.wake = ok;
        timer = setTimeout(ok, left);
      });
      clearTimeout(timer);
    }
  }
}

/** A channel ask, as the module checked it. */
export async function channel(a, env, deadline, req) {
  if (!env.CHANNELS) return failed('no channels: bind the Channel Durable Object as CHANNELS in wrangler.toml');
  const sub = () => (req.sub ||= new Sub(env));
  if ('subscribe' in a) return sub().join(a.subscribe, a.as);
  if ('unsubscribe' in a) {
    req.sub?.leave(a.unsubscribe);
    return { ok: true };
  }
  if ('receive' in a) return sub().receive(a.receive, deadline);
  if ('publish' in a) {
    const r = await channelStub(env, a.publish).fetch(channelUrl('publish', a.publish), {
      method: 'POST',
      body: JSON.stringify({ data: a.data, except: a.except }),
    });
    return r.json();
  }
  if ('members' in a) {
    const r = await (await channelStub(env, a.members).fetch(channelUrl('members', a.members))).json();
    return { ok: true, count: r.count, members: r.members.map((m) => m.member).filter((m) => m !== null) };
  }
  if ('list' in a) {
    const r = await stubNamed(env, INDEX).fetch(`https://channel/list?prefix=${encodeURIComponent(a.list)}`);
    return r.json();
  }
  return failed(`not a channel ask: ${JSON.stringify(a)}`);
}

/**
 * A Durable Object per channel name (and one more, the index, for
 * channel-list). Its subscribers are WebSockets it accepts with the
 * hibernation API, so an idle channel costs no duration; each socket's
 * attachment is {id, member, at} once the subscriber said who it is.
 */
export class Channel {
  constructor(state, env) {
    this.state = state;
    this.env = env;
    this.indexing = Promise.resolve();
  }

  async fetch(request) {
    const url = new URL(request.url);
    const name = url.searchParams.get('name');
    if (url.pathname === '/list') return this.list(url.searchParams.get('prefix') || '');
    if (url.pathname === '/count') return this.setCount(name, Number(url.searchParams.get('count')));
    if (url.pathname === '/join') {
      if (request.headers.get('upgrade') !== 'websocket') return new Response('a WebSocket upgrade', { status: 426 });
      const [client, server] = Object.values(new WebSocketPair());
      this.state.acceptWebSocket(server, [name]);
      return new Response(null, { status: 101, webSocket: client });
    }
    const subs = this.joined();
    if (url.pathname === '/members') {
      subs.sort((a, b) => a.at - b.at);
      return Response.json({ ok: true, count: subs.length, members: subs.map((s) => ({ id: s.id, member: s.member })) });
    }
    if (url.pathname === '/publish') {
      const { data, except } = await request.json();
      const text = JSON.stringify({ channel: name, data: data ?? null });
      let n = 0;
      for (const s of subs) {
        if (s.id === except) continue;
        try {
          s.ws.send(text);
          n++;
        } catch {}
      }
      return Response.json({ ok: true, subscribers: n });
    }
    return new Response('not found', { status: 404 });
  }

  /** The sockets whose subscriber said who it is, but not `skip`. */
  joined(skip) {
    const out = [];
    for (const ws of this.state.getWebSockets()) {
      if (ws === skip || ws.readyState > 1) continue;
      const a = ws.deserializeAttachment();
      if (a) out.push({ ws, ...a });
    }
    return out;
  }

  name(ws) {
    return this.state.getTags(ws)[0];
  }

  /** The subscriber's messages, {id, member}: the first says who it is,
   * later ones change its member (a subscribe with a new `as`). */
  async webSocketMessage(ws, text) {
    let hello;
    try {
      hello = JSON.parse(text);
    } catch {
      return ws.close(1003, 'not JSON');
    }
    const was = ws.deserializeAttachment();
    if (was) {
      ws.serializeAttachment({ ...was, member: hello.member ?? null });
      return;
    }
    const name = this.name(ws);
    const others = this.joined(ws);
    others.sort((a, b) => a.at - b.at);
    const member = hello.member ?? null;
    ws.serializeAttachment({ id: hello.id, member, at: Date.now() });
    ws.send(JSON.stringify({ members: others.map((s) => s.member).filter((m) => m !== null) }));
    if (member !== null) {
      const text2 = JSON.stringify({ channel: name, joined: member });
      for (const s of others) try { s.ws.send(text2); } catch {}
    }
    this.count(name, others.length + 1);
  }

  async webSocketClose(ws, code) {
    const a = ws.deserializeAttachment();
    try { ws.close(code === 1005 ? 1000 : code, 'bye'); } catch {}
    if (!a) return;
    // Announced once, though an error may come with the close.
    ws.serializeAttachment(null);
    const name = this.name(ws);
    const others = this.joined(ws);
    if (a.member !== null) {
      const text = JSON.stringify({ channel: name, left: a.member });
      for (const s of others) try { s.ws.send(text); } catch {}
    }
    this.count(name, others.length);
  }

  async webSocketError(ws) {
    return this.webSocketClose(ws, 1011);
  }

  /** Recount (RECOUNT_MS while anyone is here), for the sockets that went
   * without a close: a deploy or a restart drops them silently. */
  async alarm() {
    const name = await this.state.storage.get('name');
    if (name !== undefined) this.count(name, this.joined().length);
  }

  /** Tell the index how many subscribe here now (in order). */
  count(name, n) {
    if (n > 0) {
      if (!this.named) this.named = this.state.storage.put('name', name);
      this.state.storage.getAlarm().then((t) => t ?? this.state.storage.setAlarm(Date.now() + RECOUNT_MS));
    }
    const index = stubNamed(this.env, INDEX);
    this.indexing = this.indexing
      .then(() => index.fetch(`https://channel/count?name=${encodeURIComponent(name)}&count=${n}`))
      .catch((e) => console.error(`[gay-server] channel index: ${e}`));
    this.state.waitUntil?.(this.indexing);
  }

  // ---- as the index

  async setCount(name, n) {
    if (n > 0) await this.state.storage.put(name, n);
    else await this.state.storage.delete(name);
    return new Response(null, { status: 204 });
  }

  async list(prefix) {
    const m = await this.state.storage.list({ prefix, limit: LIST_MAX });
    return Response.json({ ok: true, channels: [...m].map(([name, count]) => ({ name, count })) });
  }
}
