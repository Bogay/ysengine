# share: clips and bug reports from inside a game

One key sends the last seconds of play to Discord as a video, another opens a window for a bug
report: a title, a few words, and what goes with it (a screenshot, the system info, the log and the
run's input recording, which [replays](../takes.md) the problem on your machine). Use it for a team
or testers who share a Discord server. The code is in [`plugins/share/`](../../plugins/share/).

```yaml
defn config()::
  title: Mash
  requires: [share]
  take: true                                       # clips and recordings need it
  servers: {mash-clips: null, mash-reports: null}  # the addresses come when the game starts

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
2. Add `requires: [share]`, `take: true` and the two servers to `config()`, and call the four
   functions as above. When `play` returns effects, take them apart first:
   `s fxs =: fx-split(play(s in))`, and give `apply(fx r.0 concat(fxs r.1))`.
3. Start the game with `--server` for each webhook.

**A webhook's address is a password**: whoever has it can post to the channel. Keep it out of the
game's files, which bundles and repositories carry (`gay lint` warns with `webhook-address`), and give
it only to people you trust. If it gets out, delete the webhook in Discord. While the game runs, the
address is in its state (`s.share`), where F1 shows it. A game that saves its whole state leaves that
key out, `dissoc(s "share")`, because recordings hold the save slots; nothing else puts the address
in a report.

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
before **Send**. The files are in `user://reports/last/` until the next report.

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
| `share-start(s env opts={})` | Returns `s` with the package's state in `s.share`. |
| `share-step(s in context={})` | Reads the keys, runs the window and takes the answers. Returns `[s effects events]`. Call it once per update, last. |
| `share-view(s)` | Returns the draw commands of the window or the progress line. Put them last. |
| `share-open?(s)` | Is the report window open? |
| `share-clip(s opts={})` | Makes a clip as F9 does; `"seconds"` sets its length and `"send" false` only keeps it. |
| `share-report(s)` | Opens the report window, as F8 does. |
| `share-attach(s name about what private=false)` | Offers one more part with every report: a `user://` path, a text or data. The same name replaces it, and nil as `what` takes it away. |

| Option of `share-start` | Default | Meaning |
|---|---|---|
| `"name"`, `"version"` | | the game's, for the messages |
| `"clips"`, `"reports"`, `"private"` | nil | names of config `servers`: where each goes |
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
The addresses come in the page's own (`?server.mash-reports=https://...`), so whoever gets the link
has the webhook.

## Cost

`take: true` keeps every input ([its cost](../takes.md#cost)). The window and the clip cost nothing
until a key is pressed; making a clip replays the run so far, so it takes longer the longer the game
has run.

## Limits

- Anyone with the address can post as much as they like, so this is for people you trust. A public
  build wants a server of yours in between.
- A message takes at most 10 files, so a game adds up to five of its own with `share-attach`.
- When Discord asks to wait, the message is sent once more after that time. A request that times out
  may have arrived, and sending it again posts it twice.
- `"max-mb"` is a guess at what your Discord server takes a file; Discord decides, and refuses with
  an error the window shows.
- Online games get no answers from files or servers, so the package does nothing useful there.

## Tests

`plugins/share/tests/share.ys` plays the engine's and Discord's answers to the package. The package
has not been tried against Discord itself yet.
