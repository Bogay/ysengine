# source: ask a plugin that reads the outside world

Ask a plugin that reads the outside world: the machine's load from `/proc`, a
serial port, a MIDI device, a local database, a command's output. The plugin's
**source** answers in a later input, as `http` does, so `--record` keeps the
answers and a replay, `shot` or `test` plays them back instead of reading the
machine again ([docs/plugins.md, "Sources"](../plugins.md#sources)). A source
is a native plugin's, or a program in the game's `plugins/` in any language
([process sources](../plugins.md#process-sources), desktop only).
The code is in [`crates/gay-core/prelude/89-source.ys`](../../crates/gay-core/prelude/89-source.ys).

```yaml
defn config():: {requires: [sysstat]}    # the plugin with the source

defn update(s in):
  cond:
    source-ok?(in "cpu"): assoc(s "cpu" source-value(in "cpu"))
    source-error(in "cpu"): assoc(s "cpu-error" source-error(in "cpu"))
    in.pressed.r: fx(s source-call("sysstat" "sample" "cpu"))
    else: s
```

## The effect

| Effect | Does |
|---|---|
| `{"source" p "call" op "id" i "args" a}` | asks `op` of plugin `p` once; answered under `i` |
| `{"source" p "open" op "id" i "args" a}` | opens the stream `op`: its events come under `i` in each input that has some |
| `{"source" p "close" i}` | closes the stream `i` (`p` may be nil) |

`args` is any JSON-able data, passed to the source as it is (nil when left
out). The id is the op's name when left out. The answers, in `input.sources`
under the id:

| Answer | When |
|---|---|
| `{"ok" true "value" v}` | a call came back |
| `{"ok" true "events" [e1 e2]}` | a stream sent events since the last input (`"dropped" n` when it sent more than fit) |
| `{"ok" false "error" "..."}` | a call failed, or the effect was wrong |
| `{"ok" false "error" "..." "closed" true}` | a stream failed or couldn't open; it sends nothing more |
| `{"ok" false "error" "sources are off in shot" "off" true}` | `shot` (without `--input`): no source is called; fall back to sample data. A `shot --input` plays the recording's answers instead |

- Name the plugin in config `requires:`. A source the game doesn't require, or
  that this engine doesn't have, answers `{"ok" false "error" "no source NAME ..."}`.
- The lint knows the operations of the engine's native plugins:
  `unknown-source-op` is an error for one the plugin doesn't have, or a stream
  asked with `source-call`. `plugin-info(name)` lists them under `"sources"`.
- Only an interactive `run` (and a desktop bundle, and the browser) calls
  sources. A replay, `movie` and `test` never do: their inputs bring the
  answers. Online games and games hosted in another (the editor's Play) don't
  either. `env.mode` says which this is.
- Limits: an answer, or one input's events of a stream, is at most 256 KB as
  JSON; at most 16 calls are out at once.
- A restart (init again) forgets calls still out and closes every stream; a hot
  reload keeps them open.
- A stream should send changes, not a sample every tick: every event goes into
  recordings.

## Functions

| Helper | Gives |
|---|---|
| `source-call(plugin op id args=nil)` | the call effect |
| `source-open(plugin op id args=nil)` | the effect that opens a stream |
| `source-close(id)` | the effect that closes the stream `id` |
| `source-answer(in id)` | the whole answer, or nil when this input has none for `id` |
| `source-ok?(in id)` | true for an answer that came back fine, false for a failed one, nil without one |
| `source-value(in id)` | a call's value when it came back fine, else nil |
| `source-events(in id)` | a stream's events in this input, oldest first; `[]` when none |
| `source-error(in id)` | what went wrong, or nil |

In a test, pass the answer in the input:
`test-step(s {"sources" {"cpu" {"ok" true "value" {"load" 0.4}}}})`.
