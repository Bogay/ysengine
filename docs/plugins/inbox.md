# inbox: tell a running game something

`gay send` tells a running game something from outside: a build that failed, the name of the song, or
a shortcut of the desktop that turns the lights off. It suits games that stay on the desktop all day, such as a
wallpaper or a desktop pet, which have no keys of their own. The game reads what comes with the
inbox plugin, plain YS in [`plugins/inbox/`](../../plugins/inbox/).

```bash
if cargo build; then gay send bell build=ok; else gay send bell build=failed; fi
```

## Using it

Name it in `config()`'s `requires:`, step the box in `update` and return the state through
`inbox/fx`, which adds the effects that read the next news:

```yaml
defn config()::
  title: Bell
  width: 480
  height: 120
  requires: [inbox]

defn init(env)::
  line: No news yet

defn update(s in):
  box =: inbox/step(s.inbox in)
  news =: last(inbox/events(box))
  s =: assoc(s "inbox" box)
  s =: if(news assoc(s "line" str(news.name " " news.value)) s)
  =>: inbox/fx(s box)

defn view(s)::
- text:: s.line
  x: 20
  y: 50
  color:: if((inbox/value(s.inbox "build") == "failed") "#ff7766" "#cfe8cf")
```

The box starts as nil, so `init` needs nothing for it. `inbox/fx` takes an `fx` result as well as a
state. Leave the box out of what the game saves: a box from a save doesn't watch the file again.

## Sending

`gay send <dir> NAME=VALUE...` takes the game's folder and one or more names with a text each. The
names are the game's to choose; one it doesn't know does nothing. It returns at once, and a
running game has the news within about half a second. In Hyprland, a key that sends one is a line of the
config:

```text
bind = SUPER, N, exec, gay send ~/games/bell light=off
```

## Something happened, or something is so

Everything sent is both, and the game picks what it means by how it reads it:

- `inbox/events(box)` is what came since the last update, each once and in order: a build that
  failed, a visitor at the door. What was sent before the game started is not in it.
- `inbox/value(box name default)` is the last text sent under a name: the song, the light. It is
  there from the start, also when it was sent before the game ran, and stays until the next one.

A wallpaper stands still while nothing of it shows. When it goes on, its values are the newest ones,
and its events are the last 32 that it missed. A name sent often pushes out only its own.
`inbox/events(box 600)` leaves out those sent more than 600 seconds ago, so a game doesn't tell the
whole day's news at once.

## The file

`gay send` writes `user/inbox.json` in the game's folder, which is the game's `user://inbox.json`, and the
plugin [watches](../prelude/fs.md#watching-files) it. Another program can write the file itself:

```json
{"count": 2,
 "values": {"build": "failed"},
 "recent": [{"n": 1, "name": "build", "value": "ok", "at": 1798894640},
            {"n": 2, "name": "build", "value": "failed", "at": 1798894702}]}
```

`count` and `n` go up by one with each thing sent (`gay send` starts a new file at the time in seconds), and `at` is in seconds since 1970. The answers
are part of the recorded input, so a replay gets the same news.

## Functions

| Function | What it does |
|---|---|
| `inbox/step(box in)` | Returns the box after this update's input. |
| `inbox/fx(r box)` | Returns `r`, a state or an `fx` result, with the effects the box needs. |
| `inbox/events(box within=nil)` | Returns what was sent since the last update, oldest first, as `{"name" "value" "at" "n"}`; with `within`, only what was sent at most that many seconds ago. |
| `inbox/value(box name default=nil)` | Returns the last text sent under a name. |

## In the browser

A page served by `web/serve.py` reads the same file, but not how old it is: there
`inbox/events(box 600)` counts from the newest event. Any other page keeps its `user://` files in the
browser, where `gay send` can't write.

## Limits

- It is for now and then, not for a stream: for the levels of a song or a log as it grows, use a
  [source](../plugins.md#sources).
- A value is text of at most 4096 bytes with its name, and a game keeps at most 256 names.
- A [bundle](../sharing.md) and a [sandboxed](../sharing.md#sandboxed-runs) game keep `user://` in a
  folder of their own, where `gay send` doesn't write.
- The game doesn't answer, and `gay send` doesn't say whether it is running.

## Tests

`plugins/inbox/tests/inbox.ys` tests the box, and `crates/gay/src/tools/send.rs` the command, also with
several sending at once.
