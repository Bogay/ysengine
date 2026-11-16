# Changelog

Every change a game author could notice, newest first. What each version number
promises is in [docs/stability.md](docs/stability.md): before 1.0, a game made for
`0.1.x` keeps working on every later `0.1.x`, and breaking changes wait for `0.2.0`.
Breaking changes are marked **Breaking**, with what to change.

Keep an `Unreleased` section at the top; a release renames it to the version and date.

## Unreleased

## 0.1.0

The first versioned release. Everything below was already in the engine before version
numbers; from here on, changes are listed one by one.

- **Version numbers:** `gay-engine --version`; `env.engine` in `init`; config
  `engine: "0.1"` refuses to run on an older engine and warns on a newer release line.
- **File formats:** scene and prefab files may carry `format: 1` (missing means 1), and
  recordings write `"format": 1` and the engine version in their header. A file in a
  newer format than the engine reads is refused by name (desktop, browser, editor,
  `replay`, `shot` and `bundle --web`).
- **The game API:** `config`, `init`, `update`, `view` and `scene-edited`; input from
  keys, mouse, gamepads and screen size; effects for saving,
  sound, logging, physics, files, picking, clipboard, cursor and tick rate; draw
  commands for shapes, sprites, text, groups with clipping, viewports, shaders and 3D
  meshes.
- **The prelude:** math, deterministic floats, easing, collision, random numbers,
  input, picking, physics (Rapier), timers, scenes and scene files, colour,
  particles, juice, tilemaps, 3D, sprites, text, the UI kit, saves, sound, online
  play and the lobby, files, hosted games and shaders.
- **Tools:** `run`, `edit` (the scene editor, with `--cmd` for scripts), `replay`,
  `shot`, `test`, `doc`, `bench`, `bundle` (desktop and web), and `serve` / `token`
  for the relay; YS plugins in `plugins/<name>/`.
- **Online play:** lockstep through a relay (native or Cloudflare Workers), lobby,
  player accounts, rejoin after a drop, desync check. Relay protocol version 1.
- **Browser:** the REPL, play and editor pages, with a wgpu or Canvas 2D renderer.
