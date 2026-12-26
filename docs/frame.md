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

`web/frame.e2e.mjs` has a whole launcher page of this kind. A launcher made with GAY Engine needs
none of it: `launch` does it.

## Opening a game in a window

A game does none of the above itself. `launch(id hash allow)` (a `game` `open` effect with
`"display" "window"`, see [Launching games](sharing.md#launching-games)) makes the frame, lays it
over the page and talks to it, in `web/windows.js`:

```yaml
defn update(s in):
  pack =: get(get(in "http" {}) "farm")
  if (pack && pack.ok):
    fx(s launch("farm" pack.hash ["http=api.example.com"]))
    s
```

- A strip above the frame shows the game's title, `signed by <did>` or `unsigned`, and a Close
  button. The page draws it from the package's checked answer, so a game can't change it.
- `input.games.<id>` is `{"display" "window" "status" "running"}`, as on the desktop.
  `host-send`, `host-pause`, `host-play`, `host-state` and `host-close` reach the game, and its
  `to-host` messages come in `"messages"`.
- Saves, `user://` files and secrets are kept by who the game is: its signer and `id` when its
  signature is verified, else its hash. The next window of the same game starts with them, on a
  later visit too: [Where a game's saves live](#where-a-games-saves-live).
- The page checks every message from the frame before it acts: what is allowed is read from
  `allow` again, an `open` address and a `notify` effect go through the engine's own checks, a
  `user://` path stays inside `user://`, and a save or file over the limits below is dropped
  with a line in the log.

| Limit | Value |
|---|---|
| Save slots, and the JSON of one | 64, 4 MB |
| `user://` files, and their bytes together | 4096, 64 MB |
| `to-host` messages between two updates, and the JSON of one | 256, 1 MB |
| The state `host-state` hands over | 16 MB |

The rest of this page is what `web/windows.js` and the frame say to each other, for a launcher
page written by hand.

## Where a game's saves live

The page keeps each game's storage in its private storage (OPFS), in `gay-engine/games/<folder>/`,
with the same rules as the desktop's sandbox ([Sandboxed runs](sharing.md#sandboxed-runs)):

- A signed game is known by its signer and `id`, so a new version keeps the saves and a game of
  the same name from someone else doesn't get them.
- The first key a game was signed with is kept. A game signed with another key later fails to
  open with `signed with another key now`, and so does a version older than one that already ran.
- An unsigned game is known by its hash, so each version starts afresh.
- Secrets are sealed with a key of their own, as a game's own secrets are
  ([http](prelude/http.md#secrets-api-tokens)), and opened only for a game allowed `secrets`.

`game.hosts.windows.keptGames()` lists what is kept, `[{folder, who, title, signer, ran, bytes,
saves}]`, and `game.hosts.windows.forget(folder)` removes one game's storage with its pinned key.
It answers `false` while that game runs in a window. Both are for the launcher's page; a game has
no effect for them yet.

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
| `http=HOST` | `http` requests to `HOST`, when the game's config's `http: hosts` names it too |
| `http-local` | requests to this machine and its network, which are refused by name otherwise |
| `capture` | pictures of its own screen (`fs` `write` with `"screen"`), handles to its `user://` files (`fs` `handle`) for uploads, and `engine://system.yaml` and `engine://log.txt` |
| `open` | the `open` effect: the frame sends `{op: 'open', url}` and the launcher opens it |
| `notify` | the `notify` effect: the frame sends `{op: 'notify', effect}` for the launcher to show |
| `secrets` | the `secret` effect and secrets in `http` headers |
| `net` | online play through the game's config's `online: relay` |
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
| `{op: 'state', paths}` | Ask for the game's state, or the parts `paths` names as `host-state` takes them; the frame answers `{op: 'state', state}`. |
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
- A browser without OPFS keeps a game's storage in memory, until the page closes, and says so in
  the console.
- A game's `user://` files are read into memory when its window opens.
- A game in a window shows and cancels notifications; `ask` and `login` are the launcher's own.
- A window covers the whole page, and the newest lies on top.
- Chromium is the only browser the tests run in.

## Tests

`node web/frame.e2e.mjs` plays the launcher in Chromium, and `node web/launch.e2e.mjs` launches
packages from a hub game (`web-frame` and `web-launch` in `cargo xtask check --full`).
`web/window-store.test.mjs` has the key and version rules. The allow list's own tests are in `crates/gay-core/src/sandbox.rs`.
