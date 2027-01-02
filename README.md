# GAY Engine (Great Animated Yaml Engine)

Write games and apps entirely in [YAMLScript](https://github.com/yaml/yamlscript).
The engine is a generic Rust program (winit + wgpu) that owns the window,
input, time, rendering and side effects. A game is a folder holding
`main.ys` (plus optional `assets/`), written as pure functions in the Elm style:

```
config()             -> settings          (optional)
init(env)            -> state
update(state input)  -> state   or   fx(state effect...)
view(state)          -> [draw commands]
```

```
┌──────────── Rust engine ─────────────┐           ┌──── main.ys ─────┐
│ winit window, keyboard/mouse/gamepad │ ────────► │ init / update    │
│ fixed-step or turn-based loop        │           │ (pure functions) │
│ wgpu 2D and 3D renderer              │ ◄──────── │ view → draw cmds │
│ effects, hot reload, record/replay   │           └──────────────────┘
└──────────────────────────────────────┘
```

Games run on ysc, the engine's own YS runtime, built into the engine on the desktop and
compiled to wasm for the browser. The same game runs in a desktop window, headless (for
screenshots and tests), in a browser tab and in the [scene editor](docs/editor.md).
Same seed plus same inputs gives the same game, so every run can be recorded and replayed.

**New here?** [docs/getting-started.md](docs/getting-started.md) builds a small game
from an empty folder in about ten minutes. When something doesn't start, see
[docs/troubleshooting.md](docs/troubleshooting.md).

## Quick start

```bash
cargo run --release -- run examples/games/delve
cargo run --release -- run examples/games/pong
```

You need a recent stable Rust (1.98 or later). On Linux you also need the usual desktop
libraries (X11 or Wayland, `libxkbcommon-x11`), a Vulkan or GL driver, and two development
packages: the ALSA headers for audio and libudev for gamepads. On Debian or Ubuntu:

```bash
sudo apt-get install -y libasound2-dev libudev-dev
```

`cargo build --release --no-default-features` builds without them (no sound, no gamepads,
no clipboard). The repo's development commands are in the [`justfile`](justfile): run `just`
to list them.

## What's in it

- **2D and 3D drawing**: shapes, sprites and sheets, tilemaps, TTF text, 2D lights and
  shadows, shaders written in YS, particles and effect files; glTF meshes with skinning,
  lights and fog.
- **A batteries-included prelude**: ui widgets, tweens, timelines, cameras, input actions,
  save slots, localization, pathfinding and more ([by task](docs/prelude/README.md)).
- **Physics** (Rapier), **sound and music**, **online multiplayer** (lockstep or rollback
  through a relay), **HTTP** to the game's own backend.
- **A scene editor** that is itself a GAY Engine game, with commands for scripts and agents.
- **Tools**: hot reload, time travel (F2), profiling, tests, lint, format and an LSP.
- **Plugins**: YS plugins, native Rust plugins and WebAssembly plugins.
- **`gay-server`**: HTTP APIs and sites written in YS ([docs/server.md](docs/server.md)).

## Commands

| Command | What it does |
|---|---|
| `gay run <dir>` | Play, with hot reload; F1 shows an overlay, F2 time travel |
| `gay edit <dir>` | Open the [scene editor](docs/editor.md) |
| `gay shot <dir> --out F.png` | Run headless and save frames |
| `gay test <dir>` | Run the game's `tests/*.ys` ([docs/testing.md](docs/testing.md)) |
| `gay bundle <dir> --out F.zip [--web]` | Package a game to share ([docs/sharing.md](docs/sharing.md)) |
| `gay lint`, `fmt`, `lsp`, `doc` | Check, format, editor support, HTML reference |

Every command, its options and the dev tools are in [docs/commands.md](docs/commands.md).
To play in a browser: `scripts/build-web.sh && python3 web/serve.py`, then open
http://localhost:8000/web/play.html#pong, or http://localhost:8000/web/edit.html#pong for the studio ([web/README.md](web/README.md)).

## Sample games

`examples/games/` holds nearly fifty small games, each showing a feature: `delve` (turn-based crawl),
`pong` (real-time, online), `tumble` (2D physics), `cubes` (3D with glTF), `lantern` (2D
lights), `widgets` (ui), `rig` (parent and child entities, IK) and more. See
[docs/games.md](docs/games.md) for the full list. Bigger games and apps live in the
separate [gay-engine-examples](https://github.com/Bogay/gay-engine-examples) repository; play
them on the [website](https://gay-engine-website.bogay.workers.dev/examples/).

## Documentation

| Guide | What it covers |
|---|---|
| [docs/getting-started.md](docs/getting-started.md) | A first game from an empty folder: drawing, input, state, sound, tests, sharing |
| [docs/when-to-use.md](docs/when-to-use.md) | Which games fit the engine, and when Godot, Unity, Bevy or LÖVE is the better choice |
| [docs/troubleshooting.md](docs/troubleshooting.md) | Build errors, no window or GPU, no sound, browser problems, game errors |
| [docs/game-api.md](docs/game-api.md) | The game API: `config`, `init`, `update` (input and effects), `view` (draw commands), scene files, plugins |
| [docs/drawing.md](docs/drawing.md), [docs/3d.md](docs/3d.md), [docs/physics.md](docs/physics.md) | Sprites, text, tilemaps, 2D lights, shaders; 3D; physics |
| [docs/commands.md](docs/commands.md), [docs/sharing.md](docs/sharing.md) | Every command, the dev tools, the browser; bundling a game to share |
| [docs/wallpaper.md](docs/wallpaper.md) | A game as the desktop's wallpaper on Linux |
| [docs/nono.md](docs/nono.md) | Playing someone else's game, or working on a project, in a sandbox of the operating system |
| [docs/yamlscript.md](docs/yamlscript.md) | How the engine runs YS, and YAMLScript traps |
| [docs/known-limits.md](docs/known-limits.md) | Platforms, how much moves at once, and other limits |
| [docs/games.md](docs/games.md) | The sample games in `examples/games/` |
| [docs/editor.md](docs/editor.md) | The scene editor: tools, scene and prefab files, commands for agents |
| [docs/accessibility.md](docs/accessibility.md) | Text size, high contrast, zoom and key rebinding for players (and the editor's own) |
| [docs/prelude/](docs/prelude/README.md) | The prelude's helpers, by task and one page per module |
| [docs/animation.md](docs/animation.md), [docs/vfx.md](docs/vfx.md) | Sprite animation clips and the timeline; particle and effect files |
| [docs/testing.md](docs/testing.md) | `gay test` and the test helpers |
| [docs/mcp.md](docs/mcp.md) | `gay mcp`: an AI agent plays a game, sees it and saves recordings |
| [docs/multiplayer.md](docs/multiplayer.md), [docs/cloudflare.md](docs/cloudflare.md) | Online play, the relay, the lobby, accounts, hosting on Cloudflare |
| [docs/leaderboard.md](docs/leaderboard.md) | A leaderboard Worker to deploy yourself, for the `http` effect |
| [docs/server.md](docs/server.md) | `gay-server`: HTTP APIs written in YS (routes as data, middleware, asks, tests) |
| [docs/server-jobs.md](docs/server-jobs.md) | Background jobs in gay-server: retries, deadlines, a function for the end |
| [docs/kernels.md](docs/kernels.md) | `defkernel`: functions on numbers that run several times as fast |
| [docs/performance.md](docs/performance.md) | Measurements, profiling, flame graphs, traces, the regression check, soak tests |
| [docs/plugins.md](docs/plugins.md), [docs/ldtk.md](docs/ldtk.md), [docs/aseprite.md](docs/aseprite.md), [docs/blender.md](docs/blender.md) | Plugins, the LDtk, Aseprite and Blender importers |
| [docs/plugins/](docs/plugins.md#built-in-plugins) | Built-in plugins a game loads with `requires: [name]`: hex grids, procgen, Yarn dialogue, avg stories, templates, HTML, SDF shapes, breakable structures, credits, cloud saves, accounts, cartridges |
| [docs/spatial.md](docs/spatial.md), [docs/pathfinding.md](docs/pathfinding.md), [docs/explore.md](docs/explore.md), [docs/synth.md](docs/synth.md), [docs/tui.md](docs/tui.md), [docs/table.md](docs/table.md), [docs/markdown.md](docs/markdown.md), [docs/video.md](docs/video.md), [docs/qr.md](docs/qr.md), [docs/shape.md](docs/shape.md), [docs/creation.md](docs/creation.md) | Native plugins: spatial hash, pathfinding, exhaustive search for tests, sound synthesis, terminal UIs, data tables, Markdown, video, QR codes, meshes from outlines, players' works as files |
| [docs/lsp.md](docs/lsp.md), [docs/lint.md](docs/lint.md), [docs/doc-comments.md](docs/doc-comments.md) | Editor support (LSP), the lint and its rules, doc comments |
| [docs/stability.md](docs/stability.md), [CHANGELOG.md](CHANGELOG.md) | What each version promises, file formats; every change a game author could notice |
| [CONTRIBUTING.md](CONTRIBUTING.md), [AGENTS.md](AGENTS.md) | Working on the engine: checks, tests, the changelog; notes for coding agents |

Ideas and their status are tracked in the [issues](https://github.com/Bogay/ysengine/issues).

## License

GAY Engine is released under the [MIT License](LICENSE). Third-party code keeps its own
license: Rust dependencies are permissive (MIT, Apache-2.0, BSD and similar) except the
Symphonia audio decoders, which are MPL-2.0. `gay licenses` prints the notices for a
binary, and every bundle carries them. See [docs/notices.md](docs/notices.md).
