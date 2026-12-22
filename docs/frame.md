# Running a game in a sandboxed frame

A launcher page runs a game someone else made inside a sandboxed frame: `web/frame.html` in an
`<iframe sandbox>` without `allow-same-origin`. The frame's origin is opaque, so the game has no
storage, no cookies and no way to the launcher's own data, and what it keeps goes to the launcher
over a `MessagePort`. It is the browser's `gay run --sandboxed`
([Sharing a game](sharing.md#game-packages)): nothing is allowed by default, and the launcher's
`allow` list is read by the same code as `--allow`.

```html
<iframe id="game" sandbox="allow-scripts allow-pointer-lock"
        allow="fullscreen; gamepad; autoplay" src="frame.html"></iframe>
<script type="module">
const frame = document.getElementById('game');
addEventListener('message', (e) => {
  if (e.source !== frame.contentWindow || e.data?.gay !== 'frame' || e.data.op !== 'ready') return;
  const { port1, port2 } = new MessageChannel();
  port1.onmessage = ({ data }) => console.log(data.op, data);
  frame.contentWindow.postMessage({ gay: 'frame', op: 'port' }, '*', [port2]);
  port1.postMessage({ op: 'start', files: { 'main.ys': source }, allow: ['http=api.example.com'] });
});
</script>
```

`web/frame.e2e.mjs` has a whole launcher page of this kind.

## Starting a game

1. The frame loads the engine and posts `{gay: 'frame', op: 'ready'}` to its parent.
2. The launcher answers with `{gay: 'frame', op: 'port'}` and one `MessagePort`. The frame takes
   the first port its parent sends and ignores every other message to its window.
3. The launcher sends `start` on the port. The frame answers `started`, or `failed` with the
   error.

The game's files travel in `start`, already checked and unpacked by the launcher. The frame
fetches none of them: the game's folder is those files in memory, read-only for the launcher.

## Keeping what the game saves

The launcher gives the game its save slots, its `user://` files and its secrets in `start`, and
hears of every change as a message. Where they live is the launcher's choice, and the game never
names the place, so one game can't read another's.

- A `save` effect sends `{op: 'save', slot, data}`; `data` is `null` for a deleted slot.
- An [fs](prelude/fs.md) write under `user://` sends `{op: 'user', do: 'write', path, data}`, with
  `data` as text or a `Uint8Array`. `remove`, `rename` (with `to`) and `mkdir` follow the same shape.
- A `secret` effect sends `{op: 'secret', name, value}` when `secrets` is allowed, and is dropped
  otherwise. The frame has no key store: the launcher seals what it keeps.

## Allowing more

`allow` in `start` is a list of the words `--allow` takes, `"all"`, or nothing.

| Word | What the game gets |
|---|---|
| `http=HOST` | `http` requests to `HOST`, when the game's config `http` names it too |
| `http-local` | requests to this machine and its network, which are refused by name otherwise |
| `open` | the `open` effect: the frame sends `{op: 'open', url}` and the launcher opens it |
| `notify` | the `notify` effect: the frame sends `{op: 'notify', effect}` for the launcher to show |
| `secrets` | the `secret` effect and secrets in `http` headers |
| `net` | online play through the game's config `relay` |
| `all` | everything above; its storage stays the launcher's |

A list with any other word allows nothing, and the frame's console says which word it was.
Sources are always off.

## Messages

The launcher sends these on the port.

| Message | Meaning |
|---|---|
| `{op: 'start', files, allow, saves, user, secrets, seed, limit, renderer}` | Start the game. `files` maps each path to text or bytes and needs `main.ys`. `saves` is `{slot: data}`, `user` maps `user://` paths to text or bytes, `secrets` is `{name: value}`. `seed` is the random seed (a fresh one by default), `limit` the milliseconds one update may run (1000), `renderer` `auto`, `webgpu` or `webgl`. Only the first `start` counts. |
| `{op: 'send', msg}` | A message for the game, in its next update's `input.from-host`. |
| `{op: 'pause'}`, `{op: 'play'}` | Stop and resume updates. |
| `{op: 'state'}` | Ask for the game's state; the frame answers `{op: 'state', state}`. |
| `{op: 'notify', answer}` | The answer to a `notify` `ask`, for the game's `input.notify`. |
| `{op: 'close'}` | Stop the game. The launcher then removes the frame. |

The frame sends these, besides the ones under [Keeping what the game saves](#keeping-what-the-game-saves)
and [Allowing more](#allowing-more).

| Message | Meaning |
|---|---|
| `{op: 'started', title, width, height}` | The game runs; the values are its config's. |
| `{op: 'failed', error}` | It did not start, or the engine stopped. |
| `{op: 'beat', tick, status, error}` | Every half second: `status` is `starting`, `running`, `paused`, `failed` or `exited`. A frame that stops sending them is not answering. |
| `{op: 'to-host', msg}` | The game's `to-host` effect. |
| `{op: 'log', text}` | A line of the game's log. |

## In the browser

A frame with an opaque origin loads the engine's scripts and wasm as cross-origin requests, so the
host serves them with `Access-Control-Allow-Origin: *`. `web/serve.py` does for `/web/`, `/src/`
and `/plugins/`. A launcher page that is cross-origin isolated (`Cross-Origin-Embedder-Policy`)
also needs `Cross-Origin-Embedder-Policy` and `Cross-Origin-Resource-Policy: cross-origin` on the
frame's files, or the frame does not load. The engine itself needs no isolation.

The sandbox tokens are the launcher's to choose. `allow-scripts` is needed, `allow-pointer-lock`
lets `{"cursor" "lock"}` work, and `allow-same-origin` must stay out: with it the game shares the
launcher's storage.

## Limits

- A page is not told the address a request reaches, so a public name that resolves to this
  machine's network is not refused here as it is on the desktop. A request to a local name or
  address is.
- The frame can't show a passkey prompt, so config `secrets: passkey` has no effect in it.
- Writes to the game's own folder stay in memory and end with the frame.
- An update that never ends is stopped after `limit`, but a page has one thread: until then the
  launcher's page waits too.
- Chromium is the only browser the tests run in.

## Tests

`node web/frame.e2e.mjs` plays the launcher in Chromium (`web-frame` in `cargo xtask check
--full`). The allow list's own tests are in `crates/gay-core/src/sandbox.rs`.
