# share: clips and bug reports from inside a game

One key sends the last seconds of play to Discord as a video, another opens a window for a bug
report: a title, a few words, and what goes with it (a screenshot, the system info, the log and the
run's input recording, which [replays](../takes.md) the problem on your machine). Send straight to
Discord for a team or testers you trust, or through [a relay](#a-relay) for everyone else. The code is
in [`plugins/share/`](../../plugins/share/).

```yaml
defn config()::
  title: Mash
  requires: [share]
  run: {take: true}                                       # clips and recordings need it
  http: {servers: {mash-clips: null, mash-reports: null}}  # the addresses come when the game starts

defn init(env):
  s =: new-game(env)
  =>: share-start(s env {"name" "Mash" "clips" "mash-clips" "reports" "mash-reports"})

defn update(s in):
  s =: if(share-open?(s) s play(s in))             # the game waits while the window is open
  r =: share-step(s in {"level" s.level})          # [s effects events], last thing in update
  =>: apply(fx r.0 r.1)

defn view(s): concat(draw(s) share-view(s))
```

```bash
gay run mash --server mash-clips=https://discord.com/api/webhooks/... \
             --server mash-reports=https://discord.com/api/webhooks/...
```

`examples/games/ledge` is a whole game with it.

## Using it

1. In Discord, open the channel's settings, then Integrations, and make a webhook for the clips and
   one for the reports. Copy their addresses.
2. Add `requires: [share]`, `run: {take: true}` and the two servers to `config()`, and call the four
   functions as above. When `play` returns effects, take them apart first:
   `s fxs =: fx-split(play(s in))`, and give `apply(fx r.0 concat(fxs r.1))`.
3. Start the game with `--server` for each webhook.

**A webhook's address is a password**: whoever has it can post to the channel. Keep it out of the
game's files, which bundles and repositories carry (`gay lint` warns with `webhook-address`), and give
it only to people you trust. If it gets out, delete the webhook in Discord. While the game runs, the
address is in its state (`s.share`), where F1 shows it. A game that saves its whole state leaves that
key out, `dissoc(s "share")`, because recordings hold the save slots; nothing else puts the address
in a report.

## A relay

A public build must not hold a webhook. A relay is a [gay-server](../server.md) app of yours in
between: it keeps the webhooks, checks what comes, holds the files and passes them on to Discord, to
GitHub issues or both. The game names it in `"relay"`, in place of the webhooks:

```yaml
defn config()::
  title: Mash
  requires: [share]
  run: {take: true}
  http: {servers: {mash-share: "https://share.example.com/share"}}

defn init(env):
  =>: share-start(new-game(env) env {"name" "Mash" "version" "1.2" "relay" "mash-share"})
```

The relay's address is no secret, so it can be in the game. `/share` is added to an address without a path,
such as `https://share.example.com`. `examples/server/share-relay` is a whole
app: set the private channel's webhook, name your game in it, and run it here or on Cloudflare
Workers ([its README](../../examples/server/share-relay/README.md)).

```bash
DISCORD_PRIVATE=https://discord.com/api/webhooks/... gay-server run examples/server/share-relay
gay run mash --server mash-share=http://localhost:7881/share
```

- Everything goes to the private channel until you give the relay webhooks for others. Pictures and
  videos from strangers are best seen by you first: the relay can't tell what is in them.
- It takes reports only from the games it lists, 5 in 10 minutes and 30 a day from one address, 200 a day in
  all, and only files that are a PNG, MP4, WebM or gzip by their first bytes, or text.
- Links in the player's words become `[link]`, and no name in them calls anyone.
- Up to 10 MB of a report's files go into the Discord message itself, where a video plays. Bigger ones
  stay on the relay and the message links to them.
- A file's address has a long random name in it. The private files have another one than the rest, and
  only the private channel's message has it. Whoever gets the address can open the file.
- When the end of a report gets lost, sending again asks only for the end, so what the relay already
  posted isn't posted twice. (A message that Discord took without answering in 20 seconds is.)

### The relay's own rules

An app has `requires: [rate-limit, share]` in its `app.yaml` and gives each step a route, with the same
options for all three:

```yaml
routes =::
- [POST, /share,                 begin]
- [PUT,  /share/:id/files/:name, upload, {upload: true}]
- [POST, /share/:id/finish,      finish]
- [GET,  /shared/:key/:name,     share-file]

defn options(req):
  hooks =: hash-map('private' req.secrets.DISCORD_PRIVATE)
  =>: hash-map('url' req.env.SHARE_URL 'games' {'Mash' ['1.2']} 'notify' [share-discord(hooks)])

defn begin(req): share-begin(req options(req))
defn upload(req): share-upload(req options(req))
defn finish(req): share-finish(req options(req))
```

| Option | Default | Meaning |
|---|---|---|
| `'url'` | | the app's public address, for the links to the files |
| `'games'` | `{}` | `{name versions}`: the games it takes reports from, each with a list of versions, or nil for any |
| `'notify'` | `[]` | functions that tell someone, each in turn |
| `'store'` | `share-app-store` | where files go: to this app, or with `share-bucket-store(bucket)` straight to an R2 bucket ([Uploads straight to the bucket](../server.md#uploads-straight-to-the-bucket)) |
| `'max-mb'`, `'total-mb'`, `'max-files'` | 10, 40, 10 | the most a file, a report and its list may be |
| `'per-ip'` | `[5 600]` | reports from one address in that many seconds; it may ask for the end of one four times as often |
| `'per-ip-day'` | 30 | reports from one address in a day |
| `'per-day'` | 200 | reports from everyone in a day |
| `'kept-mb'` | nil | the most the files of all reports take together, with those of a report that is still coming; one over it gets a 507. nil: no limit |
| `'off'` | false | true: every new report gets a 503 |

`share-discord(hooks)` makes the notifier for Discord: `'private'` (needed), `'clips'` and `'reports'`
are webhooks, each one of the app's [secrets](../server.md#sending-a-secret-with-fetch) with
`{hosts: [discord.com], in: url}`, and `'forum'`, `'tags'` and `'guild'` are as [below](#a-forum-channel). `'attach-mb'`
(10) is how much of the files goes into a message; 0 links to all of them. One of your own is a
function of the request and the report, which has `'kind'`, `'title'`, `'about'`, `'nick'`,
`'context'` and `'files'` (each with `'name'`, `'private'` and `'link'`). It gives `{'ok' true}`, with a
`'url'` when it has one, or `{'ok' false 'error' why}`. Wrap what it sends in `share-once`, so that a
report sent again after an error doesn't do it twice:

```yaml
defn to-chat(req report):
  send =: hash-map('method' 'post' 'body' hash-map('text' report.title))
  =>: share-once(report 'chat' \(ask(fetch(req.secrets.CHAT_HOOK send) identity)))
```

When one of several notifiers fails, the others still get the report, and sending it again tells only
the one that failed.

### GitHub issues

`share-github` opens an issue for each report and error, and none for a clip:

```yaml
defn issues(req):
  to =::
    repo: ann/mash
    token:: req.secrets.GITHUB_TOKEN
    labels: [player-report]
  =>: share-github(to)
```

Give it a [fine-grained token](https://github.com/settings/personal-access-tokens) for that repository
alone, with the Issues permission. GitHub takes no files with an issue this way, so the issue shows
the picture and links to the rest on the relay: when `share-clean` deletes the files, those links end.
An issue in a public repository only counts the private files, but everyone sees the picture and the
player's words at once, before you have looked at them. With `private: true`, for a
repository only your team sees, it links to them too, and the player gets no **Open** button. What the
player wrote is in a code block, so it calls nobody. `examples/server/share-relay` does this when
`GITHUB_REPO` is set.

### Reports on the operator's page

An app with the [admin plugin](admin.md) shows its reports at `/admin`: add
`share-screens(options)` to the plugin's `'screens'`, with the function that gives the routes their
options. An app that uses nothing else to tell its team takes `share-keep` as its notifier, which
keeps the report and tells nobody:

```yaml
defn options(req):
  =>: hash-map('url' req.env.PUBLIC_URL 'games' {'Mash' nil} 'notify' [share-keep] 'kept-mb' 2000)

defn admin-options(req):
  =>: hash-map('key' req.secrets.ADMIN_KEY 'screens' share-screens(options))
```

**Problem reports** lists them, those to look at first, with a search in the game, the title and what the
player wrote. A report's page shows its pictures and films, links to its other files, private ones too,
and has these buttons:

- **Dealt with** puts it at the end of the list, and **Look at it again** brings it back.
- **Tell the team again** tells every notifier once more, for a message that got lost or was deleted. When telling
  failed, it tells only the ones that are left. It is
  there when `share-screens` has the options.
- **Delete with its files** ends the links to them as well.

In an app with [players' accounts](auth.md#players-of-a-game) the page also says which account sent a report. The
notifiers aren't given it, and deleting the account leaves the report. Files that went straight to
another bucket (`share-bucket-store`) are listed, but the page can't show them.
`examples/server/gaymeroom` is an app with this page.

### Cleaning up

`share-clean(event days)` in the app's [`scheduled`](../server.md#scheduled-runs-cron) deletes reports
whose files didn't come within an hour, and with `days` those that came that long ago, with their files:
20 at a time, so run it every hour. A report that reached the relay while Discord or GitHub refused it is
kept as long as the others.

## Clips

**F9** asks the engine for the last 30 seconds ([`take`](../takes.md#the-last-seconds-as-a-video)) and
goes on; a line at the bottom left says how far it is. The file goes to `user://clips/` first, then to
the webhook in `"clips"`. It stays in the folder when it is bigger than `"max-mb"`, when it can't be
sent, or when the game names no webhook for clips.

A video needs [ffmpeg](https://ffmpeg.org) on the player's machine. Without it the clip is a folder
of pictures, which isn't sent.

`share-clip` does the same from the game:

```yaml
s =: if(boss-down?(s) share-clip(s {"seconds" 15 "send" false}) s)
```

## Bug reports

**F8** takes the screenshot, collects the rest and opens the window. The player sees every part that
would be sent, with a line on what it holds, and can untick any of them. Nothing leaves the machine
before **Send**, which waits for a ticked part that is still being made. The files are in
`user://reports/last/` until the next report.

| Part | What is in it |
|---|---|
| Screenshot | the picture when the key was pressed |
| Game and place | `"name"`, `"version"`, the engine's version and the map given to `share-step` |
| System | [`engine://system.yaml`](../prelude/fs.md#the-engines-own-files-engine): system, graphics card, window size, language |
| Log | [`engine://log.txt`](../prelude/fs.md#the-engines-own-files-engine): the game's last messages |
| Input recording | every input since the game started, with the save slots it started from |
| Video | the last `"report-clip"` seconds, for a game that sets it |

The input recording is worth the most to you: `gay replay mash run.jsonl.gz` plays the run up to the
key press. It also holds the most about the player: each key and typed text, their saves, and what
servers answered. With `"public" true` it is there but not ticked.

`share-attach` adds a part of the game's own, a file or a text:

```yaml
s =: share-attach(s "Deck" "The cards you hold." s.deck)
```

### A private channel for the files

With a third server in `"private"`, the system info, the log and the recording go to that webhook,
in a message of their own, and only the rest to `"reports"`. Given the Discord server's id in
`"guild"`, the public message links to the private one, which only members who can see that channel
can open. `"guild"` also gives the player an **Open** button once the report is sent.

### A forum channel

`"forum" true` makes each report a post of its own in a forum channel, with the title as the post's
title. (Discord refuses a post title in other channels, and a message without one in a forum.)
`"tags" {"Bug" 1187... "Idea" 1188...}` offers the forum's tags by name; Discord wants their ids.

### After an error

When the game stops with an error, the engine leaves a report in `user://reports/pending/`
([docs/takes.md](../takes.md#when-the-game-stops-with-an-error)). At the next start the window opens
with it: the player sends it, throws it away, or closes the window and is asked again next time.

## The window's words and looks

The window is in English or Traditional Chinese, by `"lang"` or else the game's own
[`locale()`](../prelude/lang.md). For another language, or other words, put them in the game's
`lang/` files: the key `share.send` replaces the Send button's, and the rest are in
`share-impl-words` in `plugins/share/20-share-window.ys`. `"notice"` replaces the line that says what
the data is for.

`"theme"` is a [ui theme](../prelude/ui.md#theme). The window fits its text to the game's size from
320x200 up. The built-in bitmap font has no Chinese: give a font that does,
`{"font" "notosans-tc"}`.

## Functions

| Function | What it does |
|---|---|
| `share-start(s env opts={})` | Returns `s` with the plugin's state in `s.share`. |
| `share-step(s in context={})` | Reads the keys, runs the window and takes the answers. Returns `[s effects events]`. Call it once per update, last. |
| `share-view(s)` | Returns the draw commands of the window or the progress line. Put them last. |
| `share-open?(s)` | Is the report window open? |
| `share-clip(s opts={})` | Makes a clip as F9 does; `"seconds"` sets its length and `"send" false` only keeps it. |
| `share-report(s)` | Opens the report window, as F8 does. |
| `share-attach(s name about what private=false)` | Offers one more part with every report: a `user://` path, a text or data. The same name replaces it, and nil as `what` takes it away. |

| Option of `share-start` | Default | Meaning |
|---|---|---|
| `"name"`, `"version"` | | the game's, for the messages |
| `"clips"`, `"reports"`, `"private"` | nil | names of config's `http: servers`: where each goes |
| `"relay"` | nil | the name of a config server: [a relay](#a-relay) in place of those three |
| `"keys"` | `{"clip" "f9" "report" "f8"}` | the keys; nil turns one off |
| `"seconds"`, `"fps"`, `"scale"` | 30, 30, 1 | the clip's length, frames a second and size against the game's |
| `"max-mb"` | 10 | the biggest file to send |
| `"report-clip"` | 0 | seconds of video in a report; 0 leaves it out |
| `"public"` | false | true: the recording isn't ticked at first |
| `"forum"`, `"tags"`, `"guild"` | false, `{}`, nil | see above |
| `"notice"`, `"lang"`, `"theme"` | | see above |

Events (`r.2`), each a map with a `"name"`:

| Name | With | When |
|---|---|---|
| `"clip-saved"` | `"path"` | the clip is in the player's folder |
| `"sent"` | `"what"` (`"clip"` or `"report"`), `"url"` | Discord has it; `"url"` is nil without a `"guild"` |
| `"failed"` | `"what"`, `"error"` | it wasn't made or sent |

## In the browser

Reports work, without the recording: the browser keeps no take. F9 says that there are no clips.
A webhook's address comes in the page's own (`?server.mash-reports=https://...`), so whoever gets the
link has the webhook: use a relay for a page others open.

## Cost

`take: true` keeps every input ([its cost](../takes.md#cost)). The window and the clip cost nothing
until a key is pressed; making a clip replays the run so far, so it takes longer the longer the game
has run.

## Limits

- Anyone with the address can post as much as they like, so this is for people you trust. A public
  build wants [a relay](#a-relay).
- A message takes at most 10 files, so a game adds up to five of its own with `share-attach`.
- When Discord asks to wait, the message is sent once more after that time. Without a relay, a request
  that times out may have arrived, and sending it again posts it twice.
- A relay doesn't look inside a recording: anything that starts as a gzip file passes.
- A relay with a bucket needs Workers, where the app sees the bucket's files. A file gets 60 seconds to
  arrive.
- `"max-mb"` is a guess at what your Discord server takes a file; Discord decides, and refuses with
  an error the window shows.
- Online games get no answers from files or servers, so the plugin does nothing useful there.

## Tests

`plugins/share/tests/share.ys` plays the engine's, Discord's and a relay's answers to the plugin, and
`tests/server/share-relay.e2e.ys` runs the relay on gay-server and as a Worker against a fake
Discord and GitHub. `tests/server/reports.e2e.ys` runs the operator's page on both. None has been tried against Discord or GitHub itself, or a real bucket, yet.
