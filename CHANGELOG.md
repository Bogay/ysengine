# Changelog

Every change a game author could notice, newest first. What each version number
promises is in [docs/stability.md](docs/stability.md): before 1.0, a game made for
`0.1.x` keeps working on every later `0.1.x`, and breaking changes wait for `0.2.0`.
Breaking changes are marked **Breaking**, with what to change.

Changes waiting for a release are files in [changelog.d/](changelog.d/README.md), one each;
`cargo xtask release` puts them, and any entries under `Unreleased`, in the new version's
section.

## Unreleased

## 0.8.0 (2026-12-29)

- **`config()` keys are in groups.** **Breaking:** 27 keys moved into six maps: `window` (`zoom`,
  `icon`, `resizable`, `fullscreen`, `transparent`, `decorations`, `always-on-top`, `click-through`,
  and `moves`, which was `window-moves`), `graphics` (`filter`, `hdr`, `vfx-quality`), `online`
  (`relay`, `netcode`, `rollback-window`, `seats`, `max-players`), `http` (`hosts`, which was the list
  `http`, and `servers`), `package` (`id`, `version`, `app-id`, `shared`) and `run` (`memory-limit`,
  `history`, `take`, `performance-record`). Write `window: {zoom: 2, icon: icon}` for `zoom: 2` and
  `icon: icon`. A game that still has one at the top level stops with an error that says what to write
  instead, and `gay lint` finds them before a run. Pack a `.gay` game again after the change, and
  publish a hosted world's new version before its hub moves to this engine: a version with the old
  keys doesn't start there, so it can't hand over its state. `host-config` gives the groups as the
  hosted game wrote them ([docs/game-api.md](docs/game-api.md#config-optional)).
- **The LDtk and Aseprite importers are installed when you need them.** They no longer come with the
  engine. **Breaking** for a script that runs `ldtk-import` or `aseprite-import`: run
  `gay pkg add --editor ldtk-import` (or `aseprite-import`) once on that machine. In a window the editor offers
  it when a project has such files. Scenes, atlases and clips imported before work as they are
  ([docs/ldtk.md](docs/ldtk.md), [docs/aseprite.md](docs/aseprite.md)).
- **Darker corners in 3D scenes.** The new [`ao`](docs/plugins/ao.md) plugin darkens corners, cracks and
  the ground under things (ambient occlusion): `ao-posts` at the end of the group that draws the 3D.
- **Compare two engines' speed.** `gay bench --against ENGINE` measures another `gay` in the same run and
  reports what got slower ([docs/performance.md](docs/performance.md#regression-check)). The committed
  `perf/baseline-ysc.json` is gone, as one machine's numbers did not fit another; `--update` keeps your
  own in `out/perf-baseline.json`.
- **Browser games run on the desktop's game core.** `play.html`, and so a web export and the website's
  player, now loads, starts and updates a game with the same Rust code as `gay run`, where it had a second
  copy in JavaScript. Games play and look the same. So do the studio (`edit.html`), the sketch and
  a launcher's sandboxed frames (`frame.html`). `?core=0` in the address of a page other than `frame.html`
  goes back to the old copy for a release, in case a game behaves differently there; please report it if
  one does.
- **Solids joined, cut and intersected.** The native plugin `csg` has `csg-boolean(a b op)`: `"union"`,
  `"subtract"` or `"intersect"` of two closed solids of flat faces, the shape the model plugin keeps.
  The result has flat faces again, with their materials ([docs/csg.md](docs/csg.md)).
- **Cutting faces with holes into triangles, natively.** The new native plugin `csg`
  (`requires: [csg]`) has `csg-triangles(solid)` for solids of flat faces, the shape the model plugin
  keeps. A face with 64 holes takes well under a millisecond ([docs/csg.md](docs/csg.md)).
- `gay dump` also prints the WGSL made from a game's shaders (`shaders`, and `shader_problems` for
  those that failed), so that a browser or another compiler can check them.
- **The editor offers to install an official editor plugin** when the project has files that the plugin
  reads, once a project, and never installs one by itself. The Plugins tool lists the ones you don't have, and
  `gay pkg add --editor NAME` installs one by its short name
  ([docs/editor.md](docs/editor.md#plugins-for-a-file-format)).
- **Films of a game from a recorded run.** The new [`film`](docs/plugins/film.md) plugin reads a
  YAML file of shots (a stretch of the run, a camera of its own, slow motion, moving type, sounds),
  previews it with a bar to drag, and `gay movie` renders it. The game itself does not change.
- **GAYtekeeper's page** shows each pull request's title, how long its test has run and a link to its
  CI, and for a dropped one the reason with a link to the log. It reloads itself, and new columns are
  added to the database at the first request after a deploy.
- **A hosted game plays a recording.** `host-open` takes `"replay"` (a file from `gay run --record`)
  and `"mute"`. `host-watch` runs updates and answers with parts of the state after each, so a camera
  can follow a hero through a run it has not shown yet. Desktop only
  ([host](docs/prelude/host.md#playing-a-recording)).
  `host-recall` also brings back the meshes the game had made (`mesh-make`).
- **A hosted game can make meshes.** `mesh-make` and `mesh-free` in a game opened with
  `host-open` now reach the renderer that draws it, on the desktop and in the browser, so games
  that build their ground or models as they run (chunks, lathes, built towns) show whole in a
  `viewport`. They were dropped before, and the meshes were missing.
- **A hosted game's posts and image groups draw.** A game shown in a `viewport` whose view has a
  `post`, or a group drawn `into` an image, now gets a frame of its own, so its post-processing and
  its portals, outlines and masks look as they do in a window. Its posts were left out before, and a
  group drawn `into` an image was an error. HDR follows the hosting game's `hdr`.
- **In the browser a game reads files beside its own page.** An `http` `get` whose `url` is a path (`"booths/forest.gay"`) asks for that file in the folder the page is in, with no host listed in `config()`: a street of game booths keeps each game as one `.gay` file beside the page and loads it when the player comes near. Only below the page's folder, and not for a sandboxed game (docs/prelude/http.md, "Files beside the page").
- **`gay lint` finds `== 0` on a mouse or pad number.** In a window these are floats and `0.0 == 0`
  is false, so `in.mouse.dx != 0` is true for a mouse that lies still. The new rule `float-zero`
  suggests `zero?(...)` ([docs/lint.md](docs/lint.md)).
- **`gay lint` finds image reads that browsers refuse.** The new rule `shader-branch-read` reports
  `image`, `sample` or `fwidth` in a branch of a `defshader` that depends on the pixel, also inside a
  `defshader-fn` called there: Chrome with WebGPU can refuse such a shader and draw nothing, while the
  desktop draws it ([docs/drawing.md](docs/drawing.md#helper-functions-and-loops)).
- **64 lights in a 3D scene.** A 3D scene uses up to 64 `light3d` lamps at a time instead of 8, and
  only those that reach something in the picture count. Each part of the picture works out only the
  lamps that reach it. A game that already sent more than 8 now shows more of them lit.
- **Add a saved model to the one being modelled.** **Add**, beside each model in the Model tool's
  list, puts its solids and materials in the open model, picked as one to move, turn, size, copy or
  delete together, and `{cmd: model-add, name: chair}` does the same
  ([docs/editor.md](docs/editor.md#model)).
- **Models: solids cut with solids.** `model-boolean(model solid other op)` in the model plugin makes two
  solids of a model one, takes one away from the other or keeps what both have, wherever they go through
  each other: a door down to the floor, a slit that leaves two walls, a round window. The scene editor's
  command is `{cmd: model-boolean, solid: 0, with: 1, op: subtract}`
  ([docs/plugins/model.md](docs/plugins/model.md#cutting-solids-with-solids)).
- **Union, Subtract and Intersect in the Model tool.** Pick a solid, press the button and click the solid
  that goes through it: the two become one, the second is cut out of the first (a door down to the
  floor), or what both have stays ([docs/editor.md](docs/editor.md#model)).
- **Model tool: paint stays through cuts, doors stand on the ground.** Paint, saved or not, follows Union,
  Subtract, Intersect, Join and Tidy, and the inside of a cut shows the paint of the solid taken away.
  In and Through take an outline that reaches the face's edge, so a door needs no sill
  ([docs/editor.md](docs/editor.md#model)).
- **The Model tool moves holes.** With **Hole** on, a click picks a window, a door or a pocket that was cut
  before; a drag slides it along the wall, with shift it gets deeper, **Copy** makes a second one and **Delete**
  closes the wall. Its paint goes along. Scripts and agents have the `model-hole` command
  ([docs/editor.md](docs/editor.md#model)).
- **A hole can be moved after it was cut.** A solid of the model plugin remembers what
  `model-boolean`'s `"subtract"` and `model-pocket` cut out of it. `model-move-hole`, `model-deepen-hole`,
  `model-copy-hole` and `model-remove-hole` move a window along its wall, change its depth, make a second one or
  close the wall again
  ([docs/plugins/model.md](docs/plugins/model.md#moving-a-hole)).
- **`gay mutate`** changes one place of a game's code at a time (`==` to `!=`, an `assoc` that does
  nothing) and lists the changes no test notices, the ones that change how the game plays first
  ([docs/testing.md](docs/testing.md#what-no-test-notices-gay-mutate)).
- **Post passes that draw an image.** A `post` with `into: {name: shade, size: 0.5}` puts its result in an
  image for the posts after it, at a smaller size if you like, and still reads the whole frame and its
  depth. `depth-size` in a shader is how many pixels that depth has. The `ao` plugin uses both to work out
  its shade at half size.
- **QR codes.** The native plugin `qr` (`requires: [qr]`) makes a QR code of a text with `qr-encode` and
  gives the texts of the codes in a PNG or JPEG with `qr-read`, on the desktop and in the browser
  ([docs/qr.md](docs/qr.md)).
- **Letters that grow and turn.** A `rich-text` effect can give a letter a `"scale"` and a `"rot"`,
  about its own middle and with its outline and shadow, and reads `"word"`, the number of its word
  ([docs/prelude/rich.md](docs/prelude/rich.md#custom-tags)).
- **Scripts can test a server.** `fetch` in a `gay script` answers the response's `"headers"`, sends
  HEAD and OPTIONS, a cookie, and a body of plain text (`"text"`) or a file (`"file"`), and keeps the
  answer's bytes in a file (`"as" "file" "to" path`). `now-ms()` is the time, and `requires` takes
  `.ys` files beside the script, for code that scripts share ([docs/scripts.md](docs/scripts.md)).
- **Scripts can open WebSockets and streams.** In a `gay script`, `open-socket(url)` and
  `open-stream(url)` give a connection, and `conn-next`, `conn-send` and `conn-close` use it, so a
  script can play a client of an actor or read server-sent events
  ([docs/scripts.md](docs/scripts.md)).
- **Deploying a server app to Cloudflare Workers needs no source checkout.** The release's Linux
  downloads have `gay-server.wasm` next to `gay-server`, and `gay-server build --target workers` takes it
  from there. It is also a download of its own, `gay-server-<version>.wasm`, for `--wasm FILE`
  ([docs/server.md](docs/server.md#on-cloudflare-workers)).
- **Meshes can mirror the sky.** A `defshader` on a mesh reads the camera's sky in any direction with
  `sky(dir)`, or `sky(dir blur)` for a duller surface, and `scene-light` is all the light the surface
  takes, point and spot lights included. docs/drawing.md, "Shaders on meshes", has a shiny material.
- **Spot lights in 3D.** A `light3d` with a `pos` and a direction (`light3d: [0, -1, 0]`) lights only
  what is inside its `cone` (its width in radians), with an edge as `soft` as you like. 3D groups turn
  it, and so does an entity's `rot` when its look has a `cone`; the scene editor has a Cone row for it.
- **A link can lead into a game.** `?param.NAME=VALUE` in the page's address, or
  `gay run --param NAME=VALUE`, gives the game a short text that `init` finds in `env.params`: a level
  to start at, or the code of a friend's town
  ([docs/game-api.md](docs/game-api.md#start-parameters)).
- **A plugin registry can be plain files on any static host**, such as a GitHub repo: `gay pkg publish` to a
  folder also writes `index.json`, which lists every package, and `gay pkg search` reads it when the host has
  no search. `gay pkg index <folder>` writes it again. A plugin's `opens: [.ldtk]` in `plugin.yaml` says
  which files it is for, and the registry lists that too ([docs/plugins.md](docs/plugins.md#registries)).
- **`gay test --coverage`** lists the functions of `main.ys` and `src/*.ys` that no test calls, each
  with its line, and how many the tests do call ([docs/testing.md](docs/testing.md)).
- **`expect-steps` and `test-steps`** in `gay test` count how much work a frame is, the same on every
  machine, so a test can hold a budget for it ([docs/testing.md](docs/testing.md#how-much-work-a-frame-is-expect-steps)).
- **Layout sized by its content.** `ui-layout(rect tree)` places a page, a dialog or a card from a
  description of its parts: sizes by content (`fit`) beside px, percents and shares, each with a least
  and a greatest, text that wraps and picks the largest size that fits, and `fits` and `over` to tell
  when something doesn't. It gives a rect for each name, for the widgets you already use
  ([docs/prelude/ui-measure.md](docs/prelude/ui-measure.md)).
- **Film a hosted game with your own camera.** `host-viewport` takes `"between" k`, which draws a
  moment between the game's last two updates so that slow motion is smooth, `"hud" false` (no 2D
  overlay), `"light3d"` (another sun) and `"with" [commands]` (your own things in its 3D scene)
  ([docs/prelude/host.md](docs/prelude/host.md#the-viewport)).
- **The website has an API reference**: every function of the prelude and the engine's plugins, a page
  per module, made from the comments in the code as `gay doc` does. The site's search finds functions
  and docs together, and each guide links to its functions.
- **`#(...)` takes at most 20 arguments.** A higher `%N` is an error that says so; a large number,
  such as `%9999999999`, used to take all the memory.
- **Every function of the prelude and the engine's plugins has a description in `gay doc`.** The 200
  or so public names that had none are described, internal helpers of the shader compiler and of the
  `auth`, `registry`, `shelf`, `session`, `email` and `world-update` plugins are no longer listed, and
  the answers of `auth`'s steps are spelt out.
- **The editor no longer draws while nothing changes.** A game that hosts others (the editor
  hosts the game it edits) drew a frame on every pass of its event loop, as fast as the window
  let it: hundreds of frames a second with the editor left alone. It now draws when a hosted game
  sends a new picture, and looks for one every 2 ms while an answer is awaited.
- **The editor's Log tab shows the game's log lines.** It showed 0, 1, 2 in place of each line's
  tick and text.
- **Views with tens of thousands of 2D things draw faster.** `riders`, `rects` and `sprites` with long lists
  are read in about half the time, and their vertices go to the GPU without being gathered and copied again
  each frame. Rulewright's big works, with 3,600 belts and 30,000 items in view, takes 9 ms of processor
  time a frame where it took 15 (without a graphics card).
- **`fs-open-file(id accept "bytes")` reads the file the player picks as bytes**, as
  docs/prelude/fs.md says. It answered "open-file: as is text, yaml, json, image or file".
- **No more dropped frame every 64 updates in a game with a big state.** `gay run` keeps past states to
  step back through, and measured the size of a whole one that often, 25 ms for a state of 20 MB. The bigger
  the state, the less often it does so now.
- **A hosted game's mesh questions are answered.** A `{"pick" "mesh"}` effect of a hosted game was
  taken for a point and answered `[]`, so a VRM avatar in a hosted game never loaded and stood in its
  T-pose. It is answered about the game's own mesh now, and `{"pick" "particles"}` about its own
  particle system.
- **A hosted turn-based game wakes and reads its files.** A hosted game with `tick-rate: 0` now takes
  its first update when it starts to play, and its `update-again` and `wake-in` effects wake it as in
  a window. A hosted game's `fs` and `load` requests are answered (they never were), through the
  hosting game's input like its `http` answers, so tools such as Siftglass and Wayglass work inside
  another game.
- **A file beside the page is read where the host wants the visitor's cookies.** An `http` `get` whose `url` is a path goes out as the page's own requests do, with the cookies of the page's own origin, so a game in the frame of a private page can load the files beside it (it got a 403). Requests to a whole address still carry no cookies.
- **Shaders that read images draw faster.** What a `defshader` with `image(...)` needs of its
  images was made anew for every draw of every frame; now it is made once and kept while the images
  stay the same. A 3D game with many meshes under such a shader gains most, in the browser above all.
- **`init` can return any effect.** `window`, `title`, `cursor`, `fullscreen`, `music`, `tick-rate`
  and others were dropped without a word on the desktop, and since the browser runs the Rust core there
  too. They now come out with the first update's effects.
- **A hosted game that opens or closes no longer rebuilds every shader.** The engine built the
  pipelines of all shaders again, the host's and every open game's, each time a hosted game with
  shaders opened or closed, which froze the picture. A shader that didn't change now keeps its
  pipelines; reloading code that changes one shader builds that one only.
- **A held key no longer adds frames in a window.** The engine drew an extra frame each time the
  OS repeated a held key (25 or more a second), on top of the frames its ticks draw, so a heavy
  game's frames came at uneven gaps while a key was down. A game that ticks now draws only for
  its ticks; a game with `tick-rate: 0` still updates and draws for each repeat.
- **Which Linux the release runs on.** The Linux downloads need glibc 2.43 (Ubuntu 26.04), as 0.6.0
  and 0.7.0 already did, not 2.39 as the docs said. [docs/sharing.md](docs/sharing.md) says how to
  build for older systems, and `gay bundle` compares with the right version.
- **New sheets in the Model tool's stamp list.** A sheet sliced in the Assets tool shows in the
  **Stamp** list when the Model tool is picked again, without a restart or **Refresh**, and so
  does an added image. A region with a pivot can be stamped: before, it stopped the editor's update
  ([docs/editor.md](docs/editor.md#model)).
- **Models with many windows no longer stall the Model tool.** The model plugin cuts faces into
  triangles with the native `csg-triangles`, so the mesh of a wall with 32 windows takes a few
  milliseconds instead of about 4 seconds, and `model-collider` gains as much. An outline that touches
  itself keeps all its triangles.
- **`assoc-in`, `update-in` and `update` change big data faster.** When nothing else holds the value, they
  change it in place at every level, where they copied part of each vector or map on the way: one item in a
  vector of 3,600 inside a map takes 0.3 microseconds instead of 1.8. `assoc(s "xs" assoc(s.xs i x))` still
  copies, so `assoc-in(s ["xs" i] x)` is now the faster way to write it.
- **The F1 overlay no longer stalls a game with a large state.** Four times a second it wrote out
  every part of the state several times over to find what fits on a line, about 25 ms for a state of 3.8 MB.
- **A game package runs on every host.** In the browser, a game opened from a package (`host-open-pack`)
  asked the site for the files a package doesn't have. On Cloudflare that request failed instead of
  answering 404, and the package's `src/` files and plugins were left out, so the game didn't start.
- **A flat particle file with a range for `angle`, `spread` or `drag` says what is wrong.** These
  take a number in a flat file, and `[0, 1]` there passed the check and then stopped the game with an
  internal error when `particle-emitter` ran it. A malformed `parts` list did the same.
- **A particle file's first draw no longer stops the game**: with an empty shader cache, the first
  frame that drew particles waited about half a second on the desktop for the graphics driver. Their
  shader is now built in the background as soon as the game has a particle file, and the CPU draws the
  particles until it is ready.
- **Remote play leaves nothing in the temp folder.** Once a browser had opened the page of
  `gay mcp --listen` or of the editor's remote play, stopping `gay` with Ctrl-C left its web export
  there, about 30 MB each time. `gay` now keeps the export in memory.
- **New shaders no longer freeze a game's window on Linux and Windows with Vulkan.** A window now
  opens once the shaders of its first frame are built, and the engine builds the others in the
  background while the game runs. Until a shader is ready, an edited one draws as it did before the
  edit, a post pass leaves the picture as it is and any other draw with it is left out; a hosted game
  stays out of its viewport, so what the hosting game draws under the viewport shows. Screenshots,
  movies and tests, and the browser and macOS versions, wait for every shader as before.
- **The browser engine is 5% smaller to download** (8.04 MB gzipped, from 8.46). A change in the Rust
  compiler had copied the memory allocator into every place that frees memory.
- **A terrain with `at:` left empty starts at the sheet's corner**, as one without `at`. It passed
  the tileset check and then stopped the game, and the editor's terrain tool.
- **Steadier motion in the browser.** When a game's updates happened to fall just before the screen's refresh, a
  few in a hundred refreshes showed no new frame and as many skipped one. Such an update now waits the few
  milliseconds for the refresh.
- **Long lists that stay the same are read once.** A `rects` or `riders` command that gets the same vectors
  as in the last frame is drawn from what was read then, so keep such lists in the state instead of making
  them again in `view`. Rulewright's big works goes from 47 to 58 frames a second on a GTX 1060.
- **A web export has everything the games inside it need.** For a game that opens others from its own folder
  (`host-open`), `gay bundle --web` now writes each one's file lists and built-in plugins, where the page met
  missing files and, on `?core=0`, "unknown plugin".
- **A game that is heavy to draw no longer grinds to a halt in the browser.** The page drew after
  every tick, whether or not the browser had shown the last frame. On a phone, or anywhere a frame took
  longer to draw than a tick, frames piled up until hardly any reached the screen. A frame now waits
  until the browser has shown the one before, while the ticks keep their rate.
- **A web export no longer asks the server for mesh files the game doesn't have.** A mesh named without an
  ending made the page ask for its `.glb` and `.gltf` before its `.obj`, two requests answered 404 for each OBJ
  mesh. The page now looks in the export's list of files first.
- **Games run faster in the browser on a slow computer.** The page ran `view` after every tick, also for
  ticks that no frame showed. It now runs it only for a state that is drawn, or whose view is needed (by a
  pick, a hosted game or another window). With the CPU slowed 4 times in Chrome, Eaveline goes from about 18
  to 30 fps, at its full speed. An error in `view` can show a few ticks later there. A computer that keeps up
  draws as before.
- **A frame of many passes no longer runs the browser page out of memory.** On WebGL2 the page kept
  everything a frame submitted to the GPU until the frame was over, so a frame that drew many
  canvases, layers or hosted games at once could pass the page's 1024 MB and stop the game with
  "memory went over its limit". What a frame submits is now freed as the frame goes.
- **Chrome no longer goes black over an image read in a branch.** A shader (`defshader` or
  `defshader-glsl`) that reads an image or takes a derivative in an `if` that depends on the pixel
  drew on the desktop, but Chrome with WebGPU refused it, and with it all the 3D or 2D it was drawn with. The
  browser now draws it as the desktop does.

## 0.7.0 (2026-12-25)

- **Breaking: a gay-server app reaches a local address only by name.** In app.yaml `fetch:`, `*`,
  `did:web` and a public name that resolves to a loopback or private address no longer let a request
  through to it. Add the host itself, such as `localhost:9000`, `10.0.0.5` or `db.internal`
  ([docs/server.md](docs/server.md)).
- **The auth plugin reads a client secret from `secrets:`.** **Breaking**: move `GITHUB_CLIENT_SECRET` (and
  `OIDC_CLIENT_SECRET`, `<PREFIX>_CLIENT_SECRET`) from the app's `env:` to its `secrets:`, with the
  host of the token request: `GITHUB_CLIENT_SECRET: {hosts: [github.com], in: [body, header]}`
  ([docs/plugins/auth.md](docs/plugins/auth.md)). For this, a secret's `hosts` take `env:NAME`, the
  host a setting names, and a header takes `{"oauth-basic" [id handle]}`, an OAuth client's HTTP
  Basic ([docs/server.md](docs/server.md#sending-a-secret-with-fetch)).
- **Each item of a batch can have its own shader params**: a param declared `param(float each)` (or
    `vec2` to `vec4`) takes a list with a value for every item of a `meshes` or `billboards` command,
    so each blade of grass sways and withers its own way, still in one draw call
    ([docs/drawing.md](docs/drawing.md#a-value-for-each-item-of-a-batch)).
- **F1 in the browser.** A game in the browser shows the same overlay as `gay run`: frame, update and
  GPU times, the graph of the last 600 ticks, memory and the state
  ([Dev tools](docs/commands.md#dev-tools-overlay-and-time-travel)). A game no longer sees the F1 key
  there, as on the desktop.
- **Shaders that read their own last picture.** A `canvas` with `feedback: true` keeps the picture
  it had a tick before, and its commands read it by the canvas's own name (`image("pond" uv)`,
  `sprite: pond`): ripples, trails, reaction-diffusion and Shadertoy-style buffers. It is drawn once
  per game tick, so its speed doesn't depend on the screen
  ([docs/drawing.md](docs/drawing.md#canvases-that-build-on-their-last-picture)).
- **A hosting game's canvas draws a hosted game's assets.** Inside a `canvas`, `host-asset` names
  (`"sprite" host-asset("game" "tiles")`) now find the hosted game's files, as they do outside one.
- **The desktop's game core in the browser, to try.** `play.html?core=1` runs a game on the same
  core as `gay run` (inside the engine's wasm module) in place of the page's own copy of the game
  flow. Loading, updates, physics, save slots and `http` requests are the core's, and `fs` requests
  reach the page's folders through it. Picks, stored secrets, hosting other games (each on the core
  as well), hot reload, the debugger, the profiler, packs over `http` and online play (the lobby, lockstep and
  rollback) work. The default page stays as it was ([web/ENGINE.md](web/ENGINE.md)).
- **Data files reload too.** Saving a file in `data/` while a game runs runs `init` again with the new
  `env.data`: the state is kept, and a bad file stops the game with its error until it is fixed
  ([docs/commands.md](docs/commands.md#commands)).
- **Play and tidy up from `gay edit --cmd`.** `{cmd: play, ticks: 30, keys: [right]}` plays that many
  updates with those keys held and then holds the game. `rename-scene` and `delete-scene` do what the
  buttons do, `timeline` closes the Timeline that `anim-*` commands open, and `slice`'s `pivot` goes
  on the regions it is given when there is no `grid`. In the window, the arrow keys no longer move the
  entity list's selection while the game plays, and **Follow** names a camera target that has no
  entity instead of showing "(none)". `host-step` takes the input its updates get
  (docs/prelude/host.md).
- **See what you edit.** **L** shows a dark 2D scene in plain light while you edit it: a viewport's
  `full-bright` now leaves out 2D lights and `ambient` too (docs/prelude/host.md). While playing, the
  editor dims what is outside the game's screen. After an error it dims the last picture and says that
  it is not the scene as it is. The first scene `gay edit --cmd` shows is no longer drawn away from
  its dots when the game starts in another scene.
- **Meshes have their own pictures in the editor.** The Assets tool draws each mesh file, and each
  prefab with a mesh, as a small picture of it instead of the same cube (docs/editor.md, "Assets").
- **The machine and the log, for a bug report.** A game can read `engine://system.yaml` (engine
  version, operating system, GPU and driver, window size, language) and `engine://log.txt` (the last
  2000 lines of its log and of the engine's messages, from the renderer, the sound and online play
  too). Neither names the player or the computer. A sandboxed game reads them only with
  `--allow capture` ([docs/prelude/fs.md](docs/prelude/fs.md#the-engines-own-files-engine)).
- **A fuzz crash in CI can be reproduced from the run.** `cargo xtask fuzz` prints why a target
  failed (the panic message, or libFuzzer's timeout or memory error) under its `FAIL` line, and the
  `check-logs` artifact of a failed CI or release run keeps each target's log and
  `fuzz/regressions/`, the crashing inputs.
- **`gay fuzz` plays a game on random input to find what breaks it.** `gay fuzz <game-dir>` runs
  the game without a window, holds random sets of the keys the game reads, and looks for errors,
  updates that never end, NaN in the state and engine panics. A game that defines
  `fuzz-key(state)` guides it: each new value is a place later runs start from, so they get ever
  farther in. `fuzz-check(state)` states the game's own rules, and `--input FILE` starts from a
  recording. A problem that happens again from a fresh start is shortened to the inputs it takes
  and saved as a recording for `gay replay` and `gay shot --input`; `--json` prints it all for a
  script ([docs/testing.md](docs/testing.md#random-input-gay-fuzz)).
- **An agent plays your game.** `gay mcp <dir>` is an MCP server an AI agent such as Claude Code starts
  by itself: it holds keys for some updates, sees the picture, reads the state, runs YS, goes back to
  checkpoints and saves a recording that is played back to check it. The game stands still between
  calls and loads your edits as they come ([docs/mcp.md](docs/mcp.md)).
- **An agent plays on your phone over Tailscale.** `gay mcp --listen --address HOST` puts the address you
  choose in the link and the QR code, and with one of Tailscale's lets the machines of your Tailscale
  network link ([docs/mcp.md](docs/mcp.md#on-another-device)).
  The page now loads in a third of the bytes, tries a broken download again, and says why it failed.
- **Tools and skills of your game, for agents.** With the `agent` plugin a game offers `gay mcp` tools
  of its own, such as "walk to this cell", and answers when they are done
  ([docs/plugins/agent.md](docs/plugins/agent.md)). Folders in `skills/` are served to the agent as
  skills: procedures such as how to test your levels. The engine adds one on play-testing
  ([docs/mcp.md](docs/mcp.md#skills)).
- **An agent edits your scenes.** `gay mcp --edit <dir>` serves the scene editor to AI agents: they run
  its commands, see the scene as the game draws it and save when it looks right. An editor plugin that
  describes its commands (`about` and `params` in `ed-<name>-cmds`) adds them as tools
  ([docs/mcp.md](docs/mcp.md#editing-scenes)).
- **An agent plays in your browser or on your phone.** `gay mcp --listen <dir>` also prints an address
  and a QR code: the page that opens plays the game for the agent, and `play` hands it to you. The
  recording plays back on the desktop engine, with the page's `env.platform`
  ([docs/mcp.md](docs/mcp.md#on-another-device)).
- **Play together with an agent.** `gay mcp --window <dir>` plays in a window at the game's own speed, and
  its `play` tool hands the game to you for a while: what you do is in the recording too. `gay mcp
  --listen <dir>` does the same with the game on another device, such as a Steam Deck
  ([docs/mcp.md](docs/mcp.md)).
- **GAYtekeeper** (`examples/server/gaytekeeper`): a merge queue for a GitHub repository, on
  gay-server or Workers, run by comments as Rust's bors is. `gaytekeeper r+` on a pull request from
  someone with write access tests it on top of the newest `main` and merges it when that is green;
  there are `r-`, `retry`, `p=5` and `try` too.
- **Ground made of chunks without seams**: `mesh-heightfield` takes `"border"` (chunks shade alike
  where they meet), `"step"` (fewer triangles far away) and `"skirt"` (no cracks between steps), and
  a shader tiles an image with `image-repeat("rock" uv)`, to paint ground by height and slope
  (docs/3d.md, "Ground made of chunks").
- **Components in the html plugin.** A `+card(title="{{b.title}}"):` key calls a function of its props
  and children that returns a tree, from `"components"` in the options of `html-string` and
  `html-render`. `html-shadow` puts the same component in a declarative shadow root, without
  JavaScript. The template plugin has `{{#call name}}` for functions of your own
  ([docs/plugins/html.md](docs/plugins/html.md#components)).
- `image-pixel("name" uv)` in a shader reads one pixel of an image without mixing it with its neighbours.
- **Screenshots in the level-hub example.** A level's owner uploads a PNG, JPEG or WebP picture on
  its page, or a game sends one with `PUT /api/levels/:id/picture`
  ([examples/server/level-hub](examples/server/level-hub/README.md)).
- **New sample game: `examples/games/meadow`.** A field of grass and a pond moved by shaders: ripples in
    a `feedback` canvas lift the water, a wind picture leans the grass, and each blade is stiff and dry
    in its own way ([docs/games.md](docs/games.md)).
- **Cutting and filling in the Model tool.** **Cut** cuts a face in two between two clicks on its
  outline, and the faces across those edges get the new points, so the solid stays closed; **Fill**
  puts a face on every opening of a solid. `gay edit --cmd` has `model-cut` and `model-fill`. The
  model plugin gains `model-split-edge`, `model-cut-face`, `model-open-loops` and `model-fill`, and
  `model-check` now reports a face whose outline crosses itself.
- **Drawing shapes in the Model tool.** The Model tool's **Draw** mode draws a rectangle, a
  polygon or a circle on the ground or on a face, in steps, and makes it a solid whose far face is
  picked, so the next drag pulls it to its height. `gay edit --cmd` has `model-shape`, and the
  `model-*` commands describe themselves for `gay mcp --edit`. The model plugin gains
  `model-ground`, `model-face-plane`, `model-plane-point`, `model-plane-coords`, `model-plane-hit`,
  `model-rect`, `model-circle` and `model-outline-solid`.
- **Joining solids and tidying faces in the Model tool.** **Join** makes two solids that meet face
  to face one closed solid, and **Tidy** makes faces that lie in one plane one face and drops
  needless points, so a model bakes to fewer triangles. `gay edit --cmd` has `model-join` and
  `model-tidy`; the model plugin gains `model-join` and `model-tidy`.
- **Colours on a model's materials.** A material takes `color: "#rrggbb"`: `model-draw` draws its
  faces in it (tinting its image when it has one) and a `.glb` gets it as the base colour. The Model
  tool's **Materials** has a row of colours, and `model-material` takes `color`.
- **Materials in the Model tool.** The panel lists a model's materials; each takes an image from
  the game's `assets/` and a size, and **To face** and **To solid** give the current one to what
  is picked. `gay edit --cmd` has `model-material` and `model-assign`.
- **Flat faces and snapping in the Model tool.** A face that a move bends is cut into triangles
  when the drag ends, a dragged point snaps onto a nearby point of the model, and a drawn corner
  snaps to a point on its plane. The model plugin gains `model-mend`.
- **Painting on models.** The Model tool's **Paint** mode paints on a model with a ball brush that
  runs round corners, with an eraser and undo a stroke at a time, and saves the paint as
  `assets/<name>.paint.png`. The model plugin gives every face its patch of that image
  (`model-paint-layout`, `model-paint-mesh`), and `model-make`, `model-bake` and `model-draw` take the
  paint mesh along for a model with a `paint` key. `gay edit --cmd` has `model-paint`.
- **The model plugin.** A game describes 3D geometry as solids of flat faces (`requires: [model]`):
  boxes, prisms and cylinders, faces with holes and concave outlines, a `double` switch for sheets
  seen from both sides and a `smooth` one for round surfaces. The plugin checks that solids are
  closed, makes a mesh for each material (in memory, or baked to `assets/<model>.<material>.obj`),
  draws them with images that repeat by world position, gives physics a `mesh` shape and writes a
  `.glb` file for other tools ([docs/plugins/model.md](docs/plugins/model.md)).
- **Pockets, windows and hollow rooms in the Model tool.** A shape drawn on a face can go **In**
  (a pocket) or **Through** (a hole out through the face behind) as well as **Out**, and **Shell**
  hollows a solid into walls, so a box becomes a room with a door and windows. `gay edit --cmd` has
  `model-pocket` and `model-shell`; the model plugin gains `model-pocket` and `model-shell`.
- **Scale and taper in the Model tool.** **Scale** scales the picked face about its middle, which
  tapers a box or turns a round into a cone's stump, or a whole solid about its foot with **Whole**
  on. `gay edit --cmd` has `model-scale`, with a factor for each axis when wanted.
- **Stamps on models.** In the Model tool's **Paint** mode, **Stamp** puts a region of one of the
  game's sheets (a region `assets/<sheet>.atlas.json` names) on a model as paint: upright on a wall,
  turned a quarter at a time, and folded onto the next face where it reaches over an edge. The
  eraser, undo and **Save** treat it as they treat a stroke. `gay edit --cmd` has `model-stamp`.
- **The Model tool.** The scene editor has a modelling tool (the pyramid icon) for the model
  plugin's files: it shows a model in a 3D view of its own, picks faces and points, pushes and pulls
  a face along its normal, deletes and flips faces, makes them single or double sided, and saves
  `models/<name>.yaml` with its meshes baked to `assets/`. `gay edit --cmd` has `model-get`,
  `model-new`, `model-set`, `model-select`, `model-move`, `model-face` and `model-save`, and its
  `undo` and `redo` now take back a tool's own edits as ctrl+z does. The model plugin gains
  `model-pick-face`, `model-pick-point`, `model-move-points`, `model-remove-face`, `model-flip-face`,
  `model-set-face` and `model-data-problem`.
- **The Model tool adds an image from anywhere on the disk.** **Add**, beside the materials' image
  list, opens the system's file dialog and copies the PNG picked there into the game's `assets/`
  (#1264).
- **The Model tool's brush and materials take any colour.** The first swatch of each row of
  colours opens a picker (shades, hues and a hex field) beside the eight ready-made colours
  (#1264).
- **The Model tool picks edges.** **Edge** mode picks the edge nearest the mouse; it drags and
  takes the handles like a point, so pulling one top edge of a box down makes a ramp.
  `model-select` takes `edge: [a, b]`, and the model plugin has `model-pick-edge` (#1263).
- **The Model tool draws the model's edges.** Thin lines mark the outline of every face turned
  to the camera, so the faces of a plain white model can be told apart; **Edges**, in the corner
  of the model view, turns them off (#1263).
- **The Model tool has handles.** Three arrows stand on the picked face, point or whole solid;
  a drag from an arrow's tip moves the pick along x, y or z alone (#1263).
- **The Model tool can hide the game above the model.** **Hide game**, in the corner of the
  model view, gives the model the whole view; **Show game** brings the game back (#1265).
- **The Model tool says where a material's image and a stamp's sheet come from.** The image
  list has a label and a **Refresh** button that reads the game's images and sheets again, so a
  PNG added or sliced while the editor is open shows up without a restart; while the game has
  none, the panel says where to put them (#1264).
- **A model made in the Model tool goes into the scene with one click.** **To scene**, beside
  each saved model, adds it to the open scene as one entity with a look for each of its meshes,
  and the 3D tool takes over to place it (#1263).
- **The Model tool's handles turn and size as well as move.** **Move**, **Turn** and **Size** in
  the corner of the model view choose what a drag from a handle's tip does: turn the picked face,
  edge or solid round that axis in steps of 15 degrees, or stretch it along that axis (#1263).
- **Whole solids in the Model tool.** With **Whole** on, a pick stands for its solid: drag it, nudge
  it, delete it, **Turn** it a quarter and **Copy** it. Paint goes along with a move.
  `gay edit --cmd` has `model-move` with `solid`, `model-turn`, `model-copy` and `model-remove`.
- **Outpost, a sample level made in the Model tool.** `examples/games/outpost` has a hut, stairs and
  a deck as three models with materials, stamps and paint, the command lists that made them, and a
  short game that reads them, draws them and rolls a ball over their faces.
- **A performance record from the player's machine.** With `performance-record: true` in `config()`, a
  game reads `engine://performance.json`: the last 600 ticks' times, the spikes, GPU time, memory and
  the engine's version, in bundles and in the browser too. The game's own menu can let the player save
  it ([docs/performance.md](docs/performance.md#a-record-from-a-player)). `examples/games/sparks` does
  so with P.
- **`gay pkg update` asks before a package wants more.** When a new version's `plugin.yaml` changes
  its kind, requires more (capabilities or packages), or turns `override` on, and on every update of
  a `kind: source` package, the update shows what it asks for and waits for a yes (`--accept`
  without a terminal; **Accept what updates ask** in the editor's Plugins tool)
  ([docs/plugins.md](docs/plugins.md#updates-that-ask-for-more)).
- **The `portals` sample is replaced by Hollowpane.** `examples/games/portals` is gone; the portal game
  that grew out of it is
  [Hollowpane](https://github.com/Bogay/gay-engine-examples/tree/main/hollowpane) in the examples
  repository.
- **Meshes and images can load before they are drawn.** The `preload` pick (`pick-preload`) loads
  them ahead, on a thread on the desktop, and says how far it is, so a new place doesn't stall its
  first frame. `mesh-free` now also gives back the images of a mesh loaded from a file
  ([docs/3d.md](docs/3d.md#loading-ahead-and-freeing)).
- **`quick-match` plugin**: a "quick match" button. A queue on a gay-server app (or Worker) groups
  players by mode and rating, takes ratings further apart the longer someone waits, and sends each
  group to a relay room of its own; an app can bring its own rule. `examples/server/quick-match` is
  the app (docs/plugins/quick-match.md).
- **Downloads you can check.** Every file of a release has a GitHub artifact attestation, a signed
  record that this repository's release workflow built it: `gh attestation verify FILE --repo
  Bogay/ysengine` checks a download
  ([docs/getting-started.md](docs/getting-started.md#checking-a-download)).
- **Release statements.** `gay bundle --sign` writes `<name>.release.json` beside the package: the
  game's versions, where to get each, what each wants from its sandbox, which take over a running
  version's state (`--migrates-from V`) and which are taken back (`--yank V`), signed by the owner.
  `http` with `"as" "release"` reads one and checks it against the key kept for the game, refusing
  an expired one or one older than a statement seen before (desktop only for now). The shelf
  plugin keeps and serves them (`PUT /api/releases`, the entry's `release`)
  ([docs/release-statements.md](docs/release-statements.md)).
- **A linked game steps on the input it is sent.** Over a remote link (`gay run --remote`, a page's
  `?remote=`), `host-step(id n input)` now runs its updates on `input` in place of the device's own,
  as a hosted game's step does, and the step effect's `"inputs"` runs one update on each input of a
  list, so a test or a script can play a game on another machine or in a browser. `host-shot(id
  width)` asks for a picture of another width than 640. On `play.html?core=1`, a link's set-state
  and Console now reach the game ([host](docs/prelude/host.md#games-on-another-device)).
- **Sprites that move along paths without the game moving them**: a `riders` command gives paths and, for
    each sprite on them, when it set off and where it stops; the engine works out where they are at
    `now`. The game's lists change only when something happens to a sprite, so belts, roads and streets
    can carry tens of thousands ([docs/drawing.md](docs/drawing.md#moving-many-sprites-along-paths)).
- **A save writes only what changed.** Saving a scene, prefab or any other YAML file over one that is
  there (the editor, `fs-write-yaml`) keeps the comments, blank lines, quotes and one-line entities of
  everything you didn't edit, where it used to write the whole file again without its comments.
- A game can save its whole picture as a PNG (`fs-write-screen`, `{"fs" "write" "screen" true}`), get
  a handle to a file it wrote under `user://` (`fs-handle`) and send that file with an http upload, by
  POST or by the new `"put"` method (`http-put-file`), which signed upload addresses want. A sandboxed
  game gets the picture and the handles only with `--allow capture`
  ([docs/prelude/fs.md](docs/prelude/fs.md#saving-the-screen)).
- `gay script` works on files of any kind: `list-files` lists a folder and the folders in it,
  `hash-file` gives a file's sha256, and `upload-file` sends a file with a PUT
  ([docs/scripts.md](docs/scripts.md#sending-files)).
- **Script props: defaults that count, and shapes you can see.** An entity from a scene file or
  `scene-instance` now has its script's prop defaults, the values the Inspector shows in grey, so only
  entities made in code need `script-with-defaults`. Props have the types `point`, `size` and `list`,
  and `show: box`, `circle` or `point` draws a prop in the editor's 2D view, such as the ground a door
  covers (docs/prelude/script.md, "Showing a prop in the editor").
- **A script plays a game over a remote link.** `gay script` has `remote-listen`, `remote-ask` and
  helpers (`remote-step`, `remote-state`, `remote-shot`, ..): the script listens, a game started
  with `--remote` or a browser page links to it, and the script steps it on the input it sends,
  reads its state and takes its picture. With `{"dir" game "web" true}` the listener serves the
  game's browser build, so one script can test a game in a browser
  ([docs/scripts.md](docs/scripts.md#playing-a-game-from-a-script)).
- **gay-server: files from base64.** `blob-put-bytes(key base64 type)` keeps bytes an API answered inside
  its JSON, such as a screenshot, as a blob ([docs/server.md](docs/server.md#files-blobs)).
- gay-server: `blob-reply` sends an `etag` and a `content-type` of the app's own when its headers have
  them, and a file stored compressed goes out once with its `content-encoding` (on Workers it was
  compressed again). `accepts-encoding?(req "br")` says whether the client takes one
  ([docs/server.md](docs/server.md#files-blobs)).
- gay-server: `req.text` is the body as sent for JSON and form bodies too, so an app can check a
  webhook's signature with `hmac-sha256` (docs/server.md, "Checking a webhook").
- **A connection limit for gay-server.** app.yaml `limits.connections` (10,000 by default, 0 for no
  limit) caps the client connections open at once, WebSockets included; one more gets a 503 with
  `retry-after`. `/metrics` counts the connections open and turned away
  ([docs/server.md](docs/server.md)).
  There was no limit before: an app that holds more than 10,000 connections at once must raise it.
- **`gay-server dev` reads the app's `.dev.vars`.** A name under `env:` or `secrets:` that the
  environment doesn't set takes its value from the app's `.dev.vars`, the dotenv file `wrangler dev`
  reads for a Worker; `gay-server run` never reads it
  ([docs/server.md](docs/server.md#while-you-develop-devvars)). The same page says how secrets work
  behind a sandbox's proxy that adds the credential on the way out.
- **Sign-in links by e-mail for gay-server.** The `email` plugin sends a message through Resend,
  Postmark or Cloudflare Email Service (or to the log while developing), and `email-link` signs a
  visitor in to an `auth` account with a one-use link, or adds an address to one
  ([docs/plugins/email-link.md](docs/plugins/email-link.md)).
- **gay-server reads `env:` values from files.** A name under app.yaml `env:` may come from the
  file `NAME_FILE` points at, or from the file `NAME` in `--secrets-dir DIR` (systemd's
  `$CREDENTIALS_DIRECTORY` by default), as Docker, Kubernetes and Vault Agent hand secrets over. A
  file is read again every few seconds, so a rotated secret arrives without a restart
  ([docs/server.md](docs/server.md#where-env-values-come-from)). A name set in two places now stops
  the server.
- gay-server: `error-headers` in app.yaml gives headers, such as a `content-security-policy`, to the errors
  the server answers itself: a 413, a 504, a 500, a 404 for a path no route has
  ([docs/server.md](docs/server.md#headers-on-the-servers-own-errors)).
- gay-server: `fetch` also sends PUT, PATCH and DELETE (`"method" "put"`), natively, on Workers and in
  `gay script`. A game's `http` effect sends GET, POST and PUT.
- **gay-server apps can hold a key without reading it.** A name under app.yaml `secrets:` gives the
  app a handle in `req.secrets` instead of the value in `req.env`. The server fills the handle where
  an ask takes a key (`hmac-sha256`, `sign-jwt`, `verify-jwt`, `same-secret`, `upload-url`), and no
  ask's answer holds the value. A test file sets made-up values with `secrets:`
  ([docs/server.md](docs/server.md#secrets-keys-the-app-never-reads)).
- **A native plugin takes secrets in its own asks and signers.** A Rust crate compiled into a
  gay-server of your own registers kinds of ask, with the places their bodies take a secret, and
  signers for a fetch's headers (`gay_server::extend::register`): the server fills the handles in
  and scrubs the answers as it does for its own
  ([docs/server.md](docs/server.md#secrets-in-a-native-plugin)).
- **A gay-server app's `fetch` can send a secret it never reads.** app.yaml `secrets:` may be a map
  that says where each secret goes: `GH_TOKEN: {hosts: [api.github.com], in: header}` (`in`: the
  authorization header by default, `header:<name>`, `url` or `body`). The handle goes in the
  request where the value belongs, and a header also takes `{"bearer" handle}` or
  `{"basic" [id handle]}`. A secret in another place or to another host fails the ask. A handle is
  now good for the request that got it alone
  ([docs/server.md](docs/server.md#sending-a-secret-with-fetch)).
- **`gay-server lint` knows a secret used the wrong way.** `secret-compare` is an error where
  `req.secrets.NAME` is compared with `==` or read as text (compare with `same-secret`), and
  `secret-in-env` warns of a name under app.yaml `env:` that reads like a key, a token or a
  password. The hello, relay, cloud-saves and leaderboard examples keep their keys under
  `secrets:` now; their values come from the same variables as before
  ([docs/lint.md](docs/lint.md)).
- **A gay-server secret can be opaque.** `secrets: {NAME: {opaque: true}}` gives the app a value
  that is no text in `req.secrets.NAME`: asks take it where they take a handle, and no text the app
  builds or a caller sends stands for the secret. A fetch's `"url"` may be a list of parts, so an
  opaque secret can be one of them
  ([docs/server.md](docs/server.md#opaque-secrets-a-value-that-is-no-text)).
- **The email and share plugins take their keys from `secrets:`.** `EMAIL_KEY` goes under app.yaml
  `secrets:` with the provider's host (`EMAIL_KEY: {hosts: [api.resend.com]}`,
  [docs/plugins/email.md](docs/plugins/email.md)), and `share-discord` and `share-github` take the
  handles of `req.secrets` (a webhook is `{hosts: [discord.com], in: url}`,
  [docs/plugins/share.md](docs/plugins/share.md)). A fetch takes `"query" {name value}`, which joins
  the URL's query after a secret is filled in
  ([docs/server.md](docs/server.md#sending-a-secret-with-fetch)).
- **A gay-server app with `secrets:` runs on Cloudflare Workers.** The values are the Worker's
  secrets (`wrangler secret put NAME`); main.ys holds handles, as on gay-server, and answers and
  the log lines of failed `later` work never show a value. `workers.vars` and `--var` refuse a
  secret's name ([docs/server.md](docs/server.md#on-cloudflare-workers)).
- gay-server: `sign-jwt` signs with an RSA private key (RS256) when the key is PEM text, so an app
  can sign in to an API as a GitHub App does.
- gay-server: `upload-url(store key opts)` signs a URL that a client sends a big file to, straight into
  an R2 or S3-compatible bucket, and `blob-hash(key)` gives the sha256 of the bytes a stored file really
  has ([docs/server.md](docs/server.md#uploads-straight-to-the-bucket)).
- **A mesh shader's vertex part reads images**: `image("name" uv)` works in `defshader-vertex`, so
    a height map raises a grid, a wind map pushes grass, and a `feedback` canvas moves a water mesh.
    The two parts of a shader share its 4 images (docs/drawing.md, "Moving vertices by an image").
- **The sun's shadows can reach far and stay sharp near the camera.** `light3d`'s `shadows` takes
  `cascades` (1 to 4): that many shadow maps, thin slices of the view close by and deep ones far
  away, blended where they meet ([docs/3d.md](docs/3d.md#sun-shadows)). Without it shadows draw as
  before.
- **The `share` relay opens GitHub issues and puts files into Discord messages.** `share-github` makes an
  issue of each report, with the picture in it and links to the files; a public repository's issue leaves
  the log and the recording out. Discord messages carry up to 10 MB of the files themselves, so a clip
  plays there. In a gay-server app, `fetch` sends `"multipart"` with files the app keeps
  (`{"blob" key}`; [docs/server.md](docs/server.md)). The report window waits for a video that is still
  being made, or lets the player leave it out ([docs/plugins/share.md](docs/plugins/share.md#github-issues)).
- **`share` plugin: clips and bug reports from inside a game.** F9 sends the last seconds as a video and
  F8 opens a report window with a screenshot, the system info, the log and the run's input recording,
  each of which the player can leave out. They go to Discord webhooks given with `--server`, and a run
  that stopped with an error is offered as a report at the next start. `examples/games/ledge` uses it
  ([docs/plugins/share.md](docs/plugins/share.md)). A server in config `servers` may be `null`, for an
  address only `--server` gives, and `gay lint` warns about a webhook's address in the code
  (`webhook-address`). Toggles under 24 px high show their mark.
- **A relay for the `share` plugin, so public builds can send clips and bug reports.** A gay-server app
  with `requires: [rate-limit, share]` keeps the Discord webhooks, takes reports only from the games it lists, limits
  how many come, checks the files and posts messages with links to them, or has players send files
  straight to an R2 bucket. A game names it with `"relay"` in `share-start`.
  `examples/server/share-relay` is the app, for your own machine or Cloudflare Workers
  ([docs/plugins/share.md](docs/plugins/share.md#a-relay)).
- **Clips of the last seconds.** With `take: true`, `{"take" "movie" "out" "user://clip.mp4" "last" 20}`
  renders the last seconds a player played as a video, in the background while the game goes on. When
  such a game stops with an error, the engine leaves the error, the log and the run's recording in
  `user://reports/pending/` for the game to offer to send ([docs/takes.md](docs/takes.md)).
- **A player's run as a recording.** With `take: true` in `config()`, a desktop run keeps its inputs
  since the start, and `{"take" "save" "out" "user://bug.jsonl.gz"}` saves them as a recording that
  `gay replay`, `shot`, `movie` and `bench` read ([docs/takes.md](docs/takes.md)). These commands now
  read any `.jsonl.gz`, and warn when the game's code or data files changed since it was recorded.
- **`gay test <dir> --web` tests a game in a real browser.** It serves the game's browser build,
  opens it in Chrome, plays a recording (the game's `demo.jsonl`, `--input FILE`, or `--ticks N`
  idle updates) there and on the desktop, and fails when the two states differ or the page logs an
  error; it prints the load time and the time per update, and saves both pictures
  ([docs/testing.md](docs/testing.md#in-a-browser)). A remote link takes a `restart` request, with
  a seed (`remote-restart(seed)` in a script).
- **Waypost keeps a world from someone else up to date.** Its Orchard (3) is a signed game package
  from `orchard.example`; the world-update plugin asks before 2.0.0 writes the shared key
  `apples`, and Y swaps it in while you play, with 1.0.0's state (`examples/games/waypost/orchard.sh`).
  After "later", a version that wants more is asked about again only after the wait, not at every
  look.
- **A script drives a real browser.** The new [webdriver](docs/plugins/webdriver.md) plugin for
  `gay script` starts Chrome through `chromedriver`, opens a page, runs JavaScript in it, presses
  keys, clicks, takes its picture and reads its console (`wd-start`, `wd-go`, `wd-js`, `wd-wait`,
  `wd-press`, `wd-shot`, `wd-errors`, ..). With `remote-listen` one script tests a game's browser
  build. Scripts also get `write-bytes(path base64)` and `at-exit(ask)`, an ask done when the script
  ends, however it ends.
- **The website serves game exports to any origin.** `website/public/_headers` adds
  `Access-Control-Allow-Origin: *` under `/apps/` and `/examples/`, so a launcher there (Gatehouse)
  can run games in sandboxed frames. docs/sharing.md says which servers a launcher on a page needs
  CORS from.
- **The website has a launcher at `/play/`.** The Website workflow packs four example games as an
  unsigned shelf at `/shelf/` (the examples' `gatehouse/make-shelf.sh`) and names it in
  `/servers.json`; `/play/` shows the examples' Gatehouse, which reads that shelf and asks before it
  runs each game in a sandboxed frame. It needs the galleries built on an engine with the browser
  launcher (0.7.0, or `engine: source`).
- **Trying a new version of a world.** `host-open-pack` takes `"trial" true`: the new version
  of a signed world opens beside the old one with its own copy of the saves and doesn't raise
  the version floor, so a broken update no longer locks the player out of the version before it.
  `host-confirm(id)` keeps it (the slots it changed over the old version's) and `"rollback" true`
  goes back one version once ([docs/prelude/host.md](docs/prelude/host.md#trying-a-new-version)).
- **The world-update plugin.** A hub that hosts signed worlds keeps them up to date while the
  player is in them (`requires: [world-update]`): it reads each world's release statement, asks the
  player once and again whenever a version wants more (http hosts, net, shared-state keys), lets a
  version apply by itself after 48 hours, honours pins and yanks, tries the new version beside the
  old one, hands the state over (`wu-handover` in the world), confirms it and can go back once.
  Anything that fails leaves the old version playing. A world names the shared-state keys it wants
  with the new config key `shared:`, and `"as" "release"` answers carry `now`
  ([docs/plugins/world-update.md](docs/plugins/world-update.md)).
- **The first ticks of an online game are the same in the browser and on the desktop.** The
  browser's `mouse` lacked `clicks`, `dx`, `dy` and `locked` in the ticks before the first input
  arrives, so a game that read them could get out of sync with a desktop player.
- **`table-csv-out` writes numbers that read back the same.** `1.0` was written as `1` and came back
  as a whole number, and very big or small ones (`1e300`) came back as text. They are written as
  `1.0` and `1e300` now ([docs/table.md](docs/table.md)).
- **The editor no longer works out its tool list many times a frame.** Each toolbar button
  looked up every hook of every plugin for its tooltip, which took about 30 ms of every update
  and made every tool feel slow, the Model tool most of all (#1266). `gay edit` also takes
  `--profile`, `--profile-out`, `--flame` and `--trace`, to time the editor itself.
- A game linked to `gay mcp --listen` or to a script's `remote-listen` says when the session has ended,
  and no longer tries to link again.
- **`gay mcp` tells an agent what it got wrong.** `eval` doesn't run code that would give a wrong value
  without an error, and shows how to write code that doesn't compile. A misspelt key or state path is
  named with the one it is most like, the list of keys has the ones the game's code reads, and a long
  `recording` reports how far it is ([docs/mcp.md](docs/mcp.md#looking-with-eval)).
- **A broken glTF file is an error, not a crash.** An accessor whose `count` or offsets went past
  its buffer could make the engine run out of memory or stop.
- **Growing text keeps its letters.** Text in a TTF font drawn in many sizes, such as a title that
  scales up, could show pieces of other letters for a frame when the glyph atlas filled up ("glyph atlas
  full; starting over"). The atlas now adds pages within a frame and starts over only between frames.
- **`gay lint` and the editors' checks no longer crash on an empty list.** `()` anywhere in a game's
  code, or an empty clause of a `fn*`, stopped the whole tool.
- `gay lint`'s `operator-in-body` and `mixed-operators` find `==` and `=~` too: `fn([m] m.kind == "x")`
  returns `"x"` for every `m` and is written `fn([m] (m.kind == "x"))`.
- **A `lod` card draws under `anim`.** A band's mesh with no clips, nodes or morph targets (a far
  card) now draws as it is when the command has `anim`, `morph`, `pose` or `retarget`, instead of
  being an error that left its band empty, so an animated character can turn into a card far away
  ([docs/3d.md](docs/3d.md#simpler-meshes-far-away)).
- **A game linked to `gay mcp --listen` always hears that the session ended.** When the session
  closed while it was asking the game whether it was still there, the game never got the goodbye:
  it kept saying "can't link; trying again" instead of handing the game back.
- **The right message for a broken mesh shader.** A `defshader` with a mistake that reads
  `world-pos`, `world-normal` or the sun shows that mistake. It showed `invalid field accessor` for
  the mesh input before, whatever was wrong ([docs/drawing.md](docs/drawing.md)).
- **Paint on a model no longer leaves thin lines of the surface along its edges.** The paint
  mesh lifted every face along its own normal, so two painted faces parted at the edge between
  them; a corner now moves once, to where it is the same hair off every face that meets there
  (#1264). Models saved with paint get the new mesh the next time they are saved or baked.
- **Joining an open room no longer stalls the game now and then.** A player who came in while others
  played could run ahead of the note that says from which tick their seat counts, and then never sent
  their first inputs, so everyone waited for them for good. They now wait for that note.
- **Wrong particle and clip files say what is wrong.** A flat particle file with `area: 1.5` or
  `gravity: [0]`, and a sprite clip with `durations` whose `frames` isn't a list, stopped the game
  with an internal error. The check now names the key and what it takes.
- **"Plugin" everywhere.** The website, the docs, the editor and the engine's messages now call
  everything a game `requires:` a plugin, as [docs/plugins.md](docs/plugins.md) does. The editor's
  Packages tool is titled Plugins (`{cmd: tool, tool: packages}` still picks it). A package is only
  the `.gay` file that `gay pkg` fetches and publishes.
- **`rate-by-ip` counts an IPv6 address by its network.** One connection has a whole /64 of addresses, so
  limits per address let it through again and again
  ([docs/plugins/rate-limit.md](docs/plugins/rate-limit.md)).
- **`re-matches` with `\S`, `\W` or `\D` in a class.** `re-matches(/([\s\S]*)/ text)` gave `nil` where
  `re-find` found a match. It now reads the pattern the same way.
- **An online game gets its seat back over a slow line.** After a drop the desktop engine dialled
  the relay again every second, even with an attempt still at its handshakes, so a line that needed
  longer never came back. It now dials again a second after an attempt fails, or after 10 seconds.
- **Hot reload sees a changed file that has no `!ys-0` line.** A `src/*.ys` or plugin file without
  the header loaded with the game but was skipped when it changed while the game ran, so the old
  code kept running until a restart. The game now compiles again and keeps its state, on the
  desktop and in the browser.
- **`say`, `out` and `println` print on the desktop.** A game's `say`, `out` and `println` lines
  showed only in the browser's console. `gay run` and the other commands dropped them, and kept
  every line in memory for the whole run. They now go to the terminal (stderr) after the call that
  printed them, and nothing is kept ([docs/game-api.md](docs/game-api.md)).
- **Security hardening for fetch, `did:web`, paths, sandboxes and sessions.** `did:web` allows only `GET`, refuses IP literals and local domains, and fetches
  through `gay-http` without redirects. Signed game packages verify that `.gay/index.yaml` agrees
  with `.gay/signature.json`. Asset paths, `Files::place` and sandbox `allow` lists refuse path
  traversal, dangling symlink escapes and comma-injected flags. Signing out of a session older
  than a day no longer writes the session back, also when another request of it is still running.
- **Expired `kv` rows are deleted.** Keys with a ttl, such as sessions and rate limits, stayed in the
  database for good after they expired. Each write with a ttl now deletes up to 20 of them.
- **gay-server's text log leaves out queries.** A request's line shows `/path?...`, as a query may
  hold a sign-in token or code; the JSON log already left it out.
- **gay-server closes connections that send nothing.** A client that connected over HTTP and never
  sent a byte kept its connection open for good; it now gets the same 10 seconds as one that is slow
  with its headers.
- **An `sql` that opens a transaction no longer catches other requests' writes.** On gay-server a
  `BEGIN` stayed open on a connection that later requests share, and what they wrote was never
  committed. It is now rolled back and answers `"ok" false`; use `sql-batch`
  ([docs/server.md](docs/server.md)).
- **Models whose parts share vertices draw much faster.** A `.glb` whose parts all point at one list
  of vertices (VRoid avatars) no longer gets a copy of the list for each part, and a mesh drawn with
  an outline is posed once a frame, not twice.
- **Cheaper animated characters.** A posed glTF mesh works out its smooth normals only when a
  shader that reads `smooth-normal` (an outline) draws it, so a 7,000-vertex character costs about
  0.15 ms a pose instead of 0.7 ms; pictures stay the same ([docs/3d.md](docs/3d.md)).
- **`mesh-hulls` no longer stops the engine on a mesh the decomposition gives up on.** parry's
  convex decomposition panicked on some meshes (Glimmerward's demo crashed when Sever cut the mound).
  With `max: 1` the [slice plugin](docs/slice.md) now builds the one hull from the mesh's points; with
  more, a failure answers with that one hull, except in the browser, where the page still stops.
- **A slow test file gets 60 seconds.** `gay test` stopped a file after 20 s, a load's limit, so a long
  one could fail on a busy machine.
- `toon-edges` no longer draws thin stray lines round eyes and hair when the window is not exactly the canvas's size, and parts drawn `plain` have no outline.
- **A number field keeps the first digit you type.** Typing 53 over a selected 5 gave 3, because a
  digit equal to the value already shown was taken for no typing at all.
- **Pausing effects with a dt of 0 keeps a game real-time.** `vfx-step(s 0)` while an effect played
  made a real-time game turn-based once the effect ended, and it stood still. `vfx-step` now asks for
  ticks only in a turn game ([docs/vfx.md](docs/vfx.md#time)).
- **`gay test --web` works on a game that loads as it starts.** A script's end of a remote link now
  asks the game how it is every 2 seconds, so a page no longer drops the link after 8 seconds without
  an ask (the desktop's half of the test takes longer than that on a big game). A page's update on
  an input sent over the link gets the game's `fs`, pick and `http` answers, as on the desktop. And
  `--settle SECONDS` plays the game on the page first, for a game that waits for its pictures and
  meshes ([docs/testing.md](docs/testing.md#a-game-that-loads-as-it-starts)).
- **A long streamed reply on Cloudflare Workers goes on.** Server-sent events were cut off by the next
  request once they had run for twice `limits.deadline-ms`.
- **Games in windows keep their saves across visits in the browser.** A launched game's save
  slots, `user://` files and secrets now live in the page's private storage, keyed by its verified
  signer and `id` (else its hash) with the desktop's rules: the first signing key is kept and a
  version may only go up. `game.hosts.windows.keptGames()` and `forget(folder)` list and remove
  them from a launcher's page (docs/frame.md).
- **Games in windows in the browser.** `launch` (`game` `open` with `"display" "window"`) now works
  on a page: the game package runs in a sandboxed frame over the page, under a strip with its
  name, its signer and a Close button, and reports in `input.games` as on the desktop. `host-send`,
  `host-pause`, `host-play`, `host-state` and `host-close` reach it. What it saves is kept by who
  it is, for as long as the page stays open. `gay bundle --web` ships `frame.html` and serves the
  export's files to any origin (`_headers`), which the frame needs (docs/frame.md).
- **A sandboxed frame for games in the browser.** `web/frame.html` runs a game someone else made
  inside an `<iframe sandbox>` with an opaque origin: no storage of its own, with saves, `user://`
  files and secrets kept by the page that opened it over a `MessagePort`, and `http`, `open`,
  `notify`, `secrets` and `net` only as that page's `allow` list says, read by the same code as
  `gay run --sandboxed --allow` (docs/frame.md). It is the first part of a browser game launcher.
- **Smooth heightfields.** `mesh-heightfield` gives each vertex the normal of the slope between
  its neighbours, so terrain shades smoothly instead of in flat facets, and the mesh shares its
  vertices. `{"flat" true}` as a sixth argument keeps the old faceted look.
- **Several looks in the Inspector.** An entity that draws a list of looks (a sprite and its light) is
  edited like any other: the new **Looks** row picks a look, adds one and removes one, and the look
  rows edit the picked one, over a prefab's list too. Lights have an **At** row (docs/editor.md).
- **Prefabs with parts, made and managed in the editor.** Save as prefab and New from selected take
  the entity's children along, and can write over a prefab that is there (**Replace**). **Unpack**
  turns an instance back into plain entities, to change its parts and save them again. The Assets
  tool's prefabs have **Rename**, which also changes every scene and prefab that uses it, and
  **Delete**, which refuses while one does. From a script: `prefab-from` with `replace: true`,
  `prefab-unpack`, `prefab-rename` and `prefab-delete`. Renaming an entity now also fixes the
  `listens` and the camera that name it (docs/editor.md, "Assets").
- **Set up layers in the editor.** The Tiles tool's new **Settings** button shows the picked layer's
  keys as fields: name, sheet, tileset, tile and cell size, place, z, parallax, shape and hidden,
  with Back, Forward and Delete. **New image layer** adds a picture behind the tiles. A scene's first
  tilemap layer takes the game's tileset when there is one. From a script: `layer-get`, `layer-add`,
  `layer-set`, `layer-move` and `layer-delete` (docs/editor.md, "Layer settings").
- **3D scenes keep their cameras, lights, sun and sky in the file.** A scene file's `sun`, `sky`
  and `fog` and its entities' `{light3d: true}` (a point light) and `{camera3d: true}` looks draw
  with `scene-draw`, so a 3D game no longer adds them in code. Cameras are virtual: the one with
  the highest `priority` is live (`scene-camera-use` picks another), with `follow`, `offset` and
  `look-at`. The editor edits all of them (the Scene section, light3d and camera3d shapes, Set from
  view, Look through), and its 3D view shows the game's sky.
- **Editor fixes from the first editor-only example (Bellmarsh).** Adding a prefab whose look is a
  list (a sprite and a light), or that has no look (a zone), no longer gives it a blue box of its
  own. The selection box of a sprite uses its region's pivot from the atlas, and a look that plays
  a frame clip gets a box (from the clip's first frame). Saving a whole number typed as a decimal
  (`1.0`) no longer makes the next save report a change on disk.
- **Editor 3D view: clicks and drops meet the real mesh.** The editor asks the engine for each
  mesh's bounds and triangles, so a click selects the mesh under the mouse and a drop from Assets
  rests on its surface (a terrain's slope) instead of a one-unit box; the engine's own pick of a
  click now wins as documented. The orbit camera belongs to the view, so Assets keeps it and a right
  drag there turns it. Full bright keeps the colour of `blend: add` draws.
- **Play-mode edits written back to the scene (editor UX phase 7).** While playing, the Inspector's
  pos, rot, scale, tags and props rows are fields: Enter writes a value into the scene and the
  running game. **Keep** and **Keep all** write the values the game has now into the scene, so what
  you tuned while playing stays after Stop. New commands: `{cmd: play}` and `{cmd: live-keep}`.
- **vrm: ask again while a model loads.** `vrm-loaded(av answer)` and `vrm-asks(av answer mesh)`
  keep asking for a VRM file's JSON while the browser answers the pick with "still loading", so an
  avatar no longer stays in its T-pose on a page (docs/plugins/vrm.md).

- **A dock under the editor's view (editor UX PR 12-13).** The terminal button at the right end of
  the status bar opens a bottom panel with the game's Console and Log, with any tool on and while playing; drag its top
  edge to resize it. An editor plugin adds a tab with `ed-<name>-dock(ui s r)` (and
  `ed-<name>-dock-edits`). `{cmd: dock, tab: log}` opens it from a script.
- **vrm package: VRM avatars.** `requires: [vrm]` reads a VRM 0.x or 1.0 avatar from a mesh
  pick: expressions as morph weights (`vrm-face`), clips borrowed from an animation library by
  humanoid bones (`vrm-retarget`, Quaternius' library mapped), MToon materials as toon looks
  with outlines (`vrm-toon`), eyes and head that look at a point (`vrm-look`) and spring bones
  for hair and skirts, stepped in the game's state (`vrm-spring-step`) (docs/plugins/vrm.md).
  The toon package's outline now follows a mesh's `pose` and `retarget` too.

- **`retarget` on mesh draws: another file's clips.** `retarget: {mesh: moves, bones: {...},
  rest: TPose, turn: 3.14159}` plays `moves`'s clips (named by `anim`) on a mesh by mapping
  bone names, so a VRM avatar with no clips of its own can walk, idle and dance with an
  animation library's moves (docs/3d.md, "Animated meshes").

- **`pose` on mesh draws: bones set from code.** `pose: {node: {rot turn pos scale}}` turns,
  moves or scales a glTF file's nodes over what its clips give (or its rest pose): a head that
  follows the camera, a tail that swings, an arm that aims. `rot` replaces a node's rotation,
  `turn` turns it on top of the clip; children, the skin and `attach` follow, and mesh picks
  take the same `pose` for `joints` and `geometry` (docs/3d.md, "Animated meshes").

- **Sprite, text and mesh looks in the Inspector (editor UX PR 3).** The Shape menu adds sprite, text
  and (at a 3D pos) mesh; their rows pick an image and atlas region, a font, or a built-in shape or
  model file from `assets/`, and set a text's words and size. A new sprite starts as the first image,
  centred.
- **`group` `scissor`.** `scissor: [x y w h]` cuts a group's pixels to a box without giving
  its 3D a view of its own: the camera projects over the whole canvas as without it, only
  the box is drawn, and meshes wholly outside the box are culled. A view through a portal,
  drawn `into` a screen-sized image, now costs only the portal's share of the screen
  (docs/3d.md). Clipped groups also cull meshes their clip cuts away.
- **Add search and the entity list's menu (editor UX PR 4).** The toolbar's + opens a searchable
  Add dialog (boxes, lights, plugin entities, prefabs; Enter repeats the last); the Add dropdown is
  gone. Right-clicking the entity list gives Add child, Duplicate, Rename, Delete, Save as prefab and
  Detach from parent.

- **glTF materials' `alphaMode`, and VRM files' expression names.** `OPAQUE` (the default)
  now ignores a material image's alpha, `MASK` cuts it at `alphaCutoff` and `BLEND` blends it.
  The parts that don't blend draw with the opaque meshes and cast sun shadows, so a VRoid
  character no longer turns wholly see-through (and shadowless) because its eyelashes blend.
  **Breaking** for a file whose image has alpha but whose material doesn't say `BLEND` or
  `MASK`: it now draws opaque, as glTF says. Morph target names are read from the first
  primitive's `extras.targetNames` when the mesh has none (VRM 0.x), and a mesh pick with
  `"gltf" true` answers the file's glTF JSON (docs/3d.md), so a package can read a VRM
  file's humanoid bones, expressions and spring bones.
- **A tree-sitter grammar for YS (`crates/tree-sitter-ys`).** It gives Neovim and Helix syntax
  highlighting for `.ys` files, and lets [ast-grep](https://ast-grep.github.io/) search and
  rewrite them by syntax ([crates/tree-sitter-ys/README.md](crates/tree-sitter-ys/README.md)).
  Its rules (`scripts/ast-grep.sh scan -U`) rewrote the lint's `vec-of-map` and `get-in` cases
  in every `.ys` file: `mapv`/`filterv` and `get-in` across the prelude, editor, plugins,
  tests and sample games.
- **`camera3d` clip plane.** `clip: [nx ny nz d]` draws only what is on the plane's front
  side (nx·x + ny·y + nz·z + d ≥ 0), cutting through meshes that cross it and leaving out
  (and not picking) those wholly behind it. A view through a portal cuts at the far portal's
  plane, so what stands between that camera and the portal no longer covers the opening
  (docs/3d.md).
- **`plugins.lock` keeps every character it is given.** A source, hash or other value with a
  character that JSON writes as it is but YAML reads otherwise (NEL, the other C1 controls, DEL,
  the line and paragraph separators, a byte order mark) is now written escaped, so the lock reads
  back as written (#1056, found by fuzzing).
- **2D rotate and scale handles (editor UX PR 2).** The Select tool's box gets a square on each
  corner and edge (scale; shift keeps the shape) and a knob over it (turn; shift or the grid snaps to
  15°), about the entity's pos and in its own frame. W/E/R in a 2D scene pick move-only, the knob
  or the squares; Q shows them all.
- **Editor keys (editor UX PR 1).** Q picks the Select tool, Ctrl+1 to Ctrl+9 the tools by their place,
  and W/E/R the 3D gizmo modes in a 3D scene; tooltips show each tool's key, and Ctrl+/ (or the
  palette menu's Keyboard shortcuts) lists every key. A plugin tool can name its own key in
  `plugin.yaml` (`editor: {key: ...}`). `{cmd: keys}` returns the list.
- **Selection overlays and scene script lints (editor UX PR 5).** A selected entity's collider and
  a selected path's line now show in the Select tool (and any other), through a new plugin hook
  `ed-<p>-sel-overlay(s r ids)`. `gay lint` (and the LSP) check scenes against the game's
  defscripts: `scene-script` (no such script), `scene-prop` (a prop that doesn't fit its schema) and
  `scene-listens` (no sender, no hook, or an event the sender doesn't emit).
- **The classic browser studio is gone (studio-in-YS PR 7).** **Breaking** for links:
  `web/index.html` (the CodeMirror studio) and the website's `/repl/classic/` are removed, as
  0.6.0 said. The studio is `web/edit.html` (the website's `/repl/`), with its Code tool,
  Console and Log; play a game alone with `web/play.html#<game>`. The REPL's `:profile` and
  `game.profileStart()` / `profileStop()` go with it: use the editor's Profile tab or
  `game.profileRequest`. The editor no longer has an embedded mode (`env.edit.embedded`).
- **The VS Code extension is gone.** `editors/vscode` had no users, so it is removed; `gay lsp`
  stays and works in any editor with an LSP client ([docs/lsp.md](docs/lsp.md)).
- **`gay server <args..>` runs `gay-server` (docs/server.md).** `gay server dev examples/server/hello`
  does what `gay-server dev examples/server/hello` does, with the same arguments and exit code. `gay`
  finds the program in `$GAY_SERVER`, next to itself, or on PATH; the Linux `gay` archive now ships it.
- **The sketch moved to `examples/sketch/`.** It was `sketch/` at the repo root. On the desktop
  run it with `gay run examples/sketch`; the browser page is still `web/sketch.html`.
- **The browser engine is 8.2 MB gzipped, from 6.6 MB in 0.6.0.** Its wasm module now also holds the
  game core and physics that `play.html?core=1` runs on. To make up for part of that, it no longer
  carries function names (`GAY_WASM_NAMES=1 scripts/build-web.sh` keeps them) and is built for size
  except for the code that runs every tick. The file is 24.7 MiB unpacked, under the 25 MiB a file that
  Cloudflare serves. `cargo xtask check` now fails when a package grows past its limit in
  `scripts/wasm-sizes.txt`.
- **TTF text is shaped: kerning, ligatures and right-to-left scripts (#909).** Text in a TTF font
  goes through HarfRust (the HarfBuzz project's Rust port): kerning pairs ("AV", "To") and the
  font's usual ligatures ("fi") are on, scripts that join or reorder (Arabic, Hebrew, Devanagari,
  Thai ...) lay out as the font says, and right-to-left runs are ordered with the Unicode bidi
  rules. **Changed:** Latin text in a TTF font is a little narrower where the font kerns, so
  `text-width`, `text-wrap` and what is drawn move slightly (the bitmap font is untouched).
  **Added:** the `text` command, `text-width`, `text-wrap` and the other text helpers take
  `features: ["liga" "-kern" "ss01"]` to switch OpenType features on or off. Drawing and
  measuring use one shaping function, and `text-wrap` shapes each line once, so a line wrapped at
  its own `text-width` still fits, on the desktop, in the browser and in `gay test`. Rich text keeps
  ligatures off, since it places each character.
- **A game package updates by downloading only the files that changed (#915).** `http` with `"as"
  "pack" "game" true` takes `"from" <hash of the kept older version>`. With a server that answers
  `Range` requests (the shelf does), the desktop and the browser fetch the new package's zip
  directory and index, then only the files the old copy lacks, and rebuild it; the result is checked
  as a whole download is (hash, signature) and must be signed by the old copy's owner. Anything
  else downloads the package whole. The answer gains `"delta"` and `"fetched"`. A shelf entry may
  name `previous`, the hash a launcher passes as `"from"`.
- **The browser keeps downloaded game packages across visits (#915).** A game package a launcher
  loads with `"as" "pack" "game" true` is now kept in the page's private storage (OPFS), as the
  desktop keeps its copies, so a request with its `"hash"` is answered from there with `"kept"
  true` after a reload, once its files match the hash again. `pack-forget` removes the stored
  copy. Where the browser has no such storage or won't let the page write to it (Safari before 26,
  a private window, a full disk), packages stay in memory as before, with one console warning.
- **Binary files through `fs`.** `{"fs" "write" ... "bytes" b}` writes bytes as they are (`b` a base64
  string or a list of integers 0 to 255, at most 64 MiB), and `"as" "bytes"` reads any file as
  `{"bytes" base64 "size" n}`, on the desktop and in the browser (OPFS for `user://`). New helpers
  `fs-write-bytes`, `fs-read-bytes`, `fs-bytes`, `fs-bytes-base64` and `fs-base64-bytes`
  ([docs/prelude/fs.md](docs/prelude/fs.md#binary-files)). Save slots stay JSON.
- **Unread `into` images are skipped.** A group drawn `into` an image is drawn only when
  something drawn reads it: not when nothing names it, nor when only meshes or billboards
  out of the camera's view wear it, nor when only such an unread image draws it. A portal
  game no longer has to work out which views are worth drawing (docs/drawing.md).
- **Level of detail.** `lod: [[40, tree-low], [120, tree-card], [300, null]]` on a `mesh` or
  `meshes` command draws simpler meshes as the camera moves away, and nothing past the last
  distance with `null`. The engine picks each item's band every frame from its distance to the
  camera, and the sun's shadow follows the same band (docs/3d.md, "Simpler meshes far away").
- **chunk package.** `requires: [chunk]` streams a world made of chunks: `chunk-plan` says which
  chunks near the player to make (nearest first, a few an update) and which far ones to drop,
  with a gap between the two so walking back and forth doesn't churn them; `chunk-step` does it
  to a map of chunks. Also `chunk-key`, `chunk-centre`, `chunk-dist` and `chunk-around`
  (docs/plugins/chunk.md).
- **`scripts/mock-leaderboard.py` is gone.** The browser's http test (`web/http.e2e.mjs`) runs the
  real leaderboard app, `examples/server/server-leaderboard` on gay-server, on the same port, and
  the docs point `examples/games/leaderboard` at it.
- **Scripts can load built-in packages.** A `gay script` names them on one line,
  `requires =:: [html]`, and they load before its code, as in a server app; `gay lint` and
  `gay lsp` read the same line (docs/scripts.md, "Using built-in packages").
- **`gay doc` renders its pages in YS.** The pages come from
  `crates/gay-devtools/src/doc/site.ys`, built into the binary, and their Markdown goes through
  `md-page`, so guides get emphasis, nested lists and pictures' text right; the Rust renderer
  (about 1,000 lines) is gone. `gay doc --json` prints what the reader found, for pages of
  your own (docs/doc-comments.md).

## 0.6.0 (2026-12-21)

- **A video plays its own sound (#908).** The Opus track inside a WebM now plays with the
  picture, when no sound file sits beside the video, on the desktop (`--features video`, decoded
  with the pure-Rust opus-pure) and in the browser. `{"sound" "intro.webm"}` plays only a video's
  sound. `examples/video/cutscene` is a new sample: a short intro with its own sound, then a
  title; Space skips it, P pauses and the arrows seek.
- **A sound can start part-way through, and a video's sound follows it (#908).** `{"sound" "talk"
  "from" 2.5}` starts 2.5 s into the file, for a one-shot or a voice (a loop then goes round to
  its start), on the desktop, in `gay movie` and in the browser. A video's sound now starts again
  at the video's time after a pause, a seek or a loop, instead of staying silent until the video
  starts over, and `"bus"` on a `video` effect picks the bus its sound plays on.
- **Ogg sounds play on the desktop again.** A `sound` from an `.ogg` file (a one-shot or a voice,
  not the music) played nothing on the desktop and in `gay movie`: rodio's Vorbis decoder starts
  with an empty span, which the mixer took for the end. Ogg music was silent the same way. A sound
  file of 10 s or less is now decoded whole on its first play and kept; a longer one is decoded
  as it plays and seeks to where it starts.
- **Audio buses (#910).** `config()`'s new `buses:` names paths for sound, each with a parent,
  a volume, effects (`highpass`, `lowpass`, `compressor`, `delay`, `reverb`) and `duck`, which lowers it while something
  plays on another bus (music under dialogue). `master`, `music` and `sound` are always there. A
  `sound` or `music` effect picks its bus with `"bus"`, and the new `bus` effect (`set-bus`) changes
  a bus's volume and effects live, ramped over `"fade"` (under water, a muffled pause menu). The
  player's `volume` levels are now the buses' levels, so a change reaches sounds already playing,
  one-shots too, and a game's own bus may be named there. Desktop and browser run the same effects
  (docs/prelude/sound.md, "Buses").
- **Remote debugging: hot reload and pictures (#906).** The text files you change in the
  folder the editor (or `host-listen` with a `dir`) has open, from when it starts waiting, go
  to the game on another machine once it links, and it reloads them as it does its own: new code keeps the state, scene
  edits apply, changed data starts it again. Pictures, sounds and plugin manifests aren't sent. The editor's new
  **Picture** button, and Pause and step, show the game's frame now in the view (`host-shot`,
  at most 640 pixels wide), on the desktop and in the browser (docs/editor.md, "The game on
  another machine"; docs/prelude/host.md, "Games on another device").
- **Remote debugging in the editor and the browser (#906).** The editor's new **Remote** button
  waits for the game on another machine and shows how to link it: the `gay run --remote` command
  for a PC or a Steam Deck, and a QR code for a phone, whose page is the game's browser build
  served by the editor on the same port. Once linked, Pause, step, the Debug and Profile tabs,
  the Console, the Log, the live inspector and scene edits work on it; Stop runs the game here
  again. `web/play.html?remote=ws://...` links a browser game (web/remote.js), and
  `host-listen` and `host-remote-of` are in the host prelude (docs/editor.md, "The game on
  another machine"). A paused turn-based game in the browser no longer updates on input.
- **Remote debugging, desktop (#906).** A game can debug a game running on another machine on the
  same network: it listens with `{"game" "listen" "id" id}` and `input.games.<id>.remote` gives an
  address with a token made when it starts listening; the other machine runs `gay run <game> --remote ws://PC:7781/?token=...`.
  Once linked, `host-play`, `host-pause`, `host-step`, `host-state`, `host-set-state`, the Console,
  `host-debug`, `host-profile`, scene edits and its `log` lines work as for a hosted game, while it
  draws and takes input on its own machine. Only machines on the local network with the current token
  link, one at a time; a link that drops or goes quiet for 8 seconds leaves the game playing, and it dials again. `gay run` also holds a game the
  debugger stopped at a breakpoint, as a hosted game was held. The editor's panel for it and the
  browser come next (docs/commands.md, "Remote debugging"; docs/prelude/host.md, "Games on another
  device").
- **Videos in the browser (#908).** The `video` effect plays in the browser too, with the page's
  own `<video>` element kept at the video's tick time and its frames copied straight into a GPU
  texture, so `requires: [video]` works on the web and in `gay bundle --web` exports. There a
  video's `length` and `size` arrive once the page has read the file. Rollback keeps the videos
  in the browser as on the desktop, and the desktop now writes each new frame into one texture
  instead of making a new one. See docs/video.md, "In the browser".
- **Videos: the `video` effect and the video plugin (#908).** `{"video" "intro" "file"
  "videos/intro.webm"}` plays an AV1 video in WebM from `assets/` on the game's tick clock, so
  replays, `shot`, `movie` and rollback show the same frames; `"pause"`, `"seek"` and `"stop"`
  control it, `"loop" true` starts over at the end, and a sound file beside it
  (`videos/intro.ogg`) plays with it. Its id names its picture, so `sprite: intro` (or a
  texture, a canvas image) draws the current frame, and `input.videos.intro` has its `time`,
  `length`, `playing`, `ended` and size. The new prelude module `video` has `play-video`,
  `pause-video`, `seek-video`, `stop-video`, `video-state`, `video-time`, `video-ended?` and
  `video-fit` (letterboxed in a box). The frames come from the `video` native plugin
  (`requires: [video]`), which decodes with rav1d; it is off by default: build with
  `--features video` (nasm needed on x86). Native plugins can draw with the new
  `NativePlugin::pictures` hook. The browser doesn't play videos yet. See docs/video.md.
- **`alpha` on a `group` (#462).** `{"group" [...] "alpha" 0.5}` draws the group as one layer at that
  opacity, so overlapping shapes inside don't show through each other and a fade or crossfade is one
  key, not a rewrite of every command's colour. Nested alphas multiply, `0` draws nothing, and it
  works with `clip`, `blend`, `post` and the group's transform. A group in a lit group, holding 3D of
  its scene, or of one plain `rect` or `circle` fades its colours instead; `into` ignores `alpha`
  (docs/game-api.md, "group").
- Fix: a colour string with non-ASCII characters (such as `"#aé123"`) no longer crashes the renderer; it is a bad colour like any other.
- **Security: the web-package download (`gay bundle --web` and the like) no longer accepts `http://` hosts that only start with `localhost` or `127.0.0.1`** (`http://localhost.evil.com`); every package, registry and DID download now goes through one agent with the strict https check, and `http://[::1]` is accepted.
- **Breaking (tests): `gay test` runs the physics world.** `test-init` builds it from init's
  `physics` effects, and `test-step` (and `test-update`, `test-run`, `test-idle`, the edit and
  online helpers) step it by the input's `dt` and pass what moved as `input.physics` before
  `update`, as `shot` does, so a test can hold a key for 60 ticks and check where the hero landed.
  Each state a helper returns keeps its own copy of the world. A state the test built or changed
  itself (`assoc(s ...)`, or one from the game's own functions) has no world and steps without
  physics, as before; the new `test-with-world(s from)` gives it a copy of `from`'s. A physics
  game's tests used to see no `input.physics`; states from `test-init` and `test-step` now move
  under the world. A test that relied on that builds its state by hand, or gives its own
  `"physics"` report in the opts (docs/testing.md, "Physics").
- **hex: movement ranges with costs and a stop rule (#754).** The hex package (now 1.1) has
  `hex-reach(center budget opts)`: every hex a walk can end on with `budget` move points, as
  `{hex [cost from]}`, with a `"cost"` function per hex entered (above 0; `nil` blocks it) and a `"stop"`
  function for hexes a walk may enter but not leave, such as next to an enemy (a zone of control).
  `hex-reach-path(reach to)` gives the way there, start first. Ties break the same way every time.
- **An error from a replaced prelude function names your definition.** When a game defines a
  function named like a prelude one, the prelude calls the game's. If that
  call stops the game, such as a wrong number of arguments passed to `cell-center` at a prelude
  line, the error now ends with `` `cell-center` here is the game's (src/20-grid.ys:12), not the
  prelude's ``. A game's own call of its function gets no such line.
- **`music` plays a sound made with `sound-make`.** `{"music" "song"}` loops the made sound of that name
  when there is one (made sounds win over files, as for `sound`), on the desktop and in the browser. Its
  length is known from the samples, so `input.music.pos` is exact from the first tick and wraps at the
  loop, which lets a synth soundtrack rendered in `init` drive the game's clock. Volume, fades and stop
  work as for file music. Making the sound again leaves the playing track alone; the new samples are used
  the next time the music starts.
- **`gay yarn tag` and `gay yarn strings`: line ids and string tables by hand.** `gay yarn tag <dir>` adds a
  `#line:<file>_<n>` tag to every line and option in `dialogue/*.yarn` that has no `#line:` or `#shadow:`
  tag, editing the files in place and keeping everything else as it was (comments, other tags, CRLF); a
  second run changes nothing, and `--check` changes nothing and exits 1 when a line lacks an id, for CI.
  `gay yarn strings <dir>` prints the `dialogue:` section of a string table, with the lines' text under
  their `dialogue.<file>.<id>` keys, to paste into `lang/<default>.yaml`. Ids must be unique across the
  whole game (docs/plugins/yarn.md, "Translations").
- **Fixed: third-party notices list the crates of the system the binary is for.** `notices.yaml` was
  made for the Linux build and every release binary shipped that list, so the Windows and macOS
  ones named Linux-only crates (zbus, ...) and left out their own (`windows-sys`, objc2, ...). It
  now has a crate list for each release target; a build embeds its own (`gay licenses`,
  `engine://notices.yaml`), and `gay bundle --engine FILE` ships the list of the system `FILE` is
  for. `just notices-check` still fails when any target's list is stale.
- **Clearer errors in plugin.yaml, app.yaml, config() and relay messages.** These are read as typed
  structures now, and each error names the file and the key path in the docs' words, like
  `app.yaml: limits: unknown key "cpu" (known: cpu-ms, ...)` or
  ``config(): wake[1]: invalid type: integer `1`, expected text``. A `null` value means the key is unset
  in app.yaml too. In config(), a wrong type is still a warning, but a list with one bad entry now
  falls back to its default as a whole. The engine's relay client reports a known message with a
  missing or wrong field, such as ``relay: away: missing field `player` ``, and drops it, where it used
  to fall back to a default without saying so. A join fails on such a message, and a WebTransport
  `inputs` datagram with a bad entry is dropped whole.
- **Examples: animation graphs.** `examples/games/rig`'s tank plays idle, drive and bash from a graph
  (timeline clips crossfaded), and the new `examples/games/ledge` is a sprite platformer whose hero
  follows the game's mode, picks frames by `by` and puffs dust on footstep events. Fixed: a trigger
  fired on a scene entity before its graph's first step was dropped.
- **Breaking: `gay serve` is gone; the relay is a gay-server app.** Run
  `gay-server run examples/server/relay` (port 7878, on 127.0.0.1 unless `--host 0.0.0.0`), or
  build it as a Cloudflare Worker with `gay-server build examples/server/relay --target workers`
  (docs/multiplayer.md, "Hosting a relay"; docs/cloudflare.md). Its settings are environment
  variables: `--token` is `RELAY_TOKEN`, `--jwt-key`/`--jwt-issuer`/`--jwt-audience` are
  `JWT_KEY`/`JWT_ISSUER`/`JWT_AUDIENCE` (the key text itself, not a file), `--rejoin-timeout` is
  `REJOIN_TIMEOUT`; `--cert`/`--key` is `--tls CERT KEY`, the `--max-*` caps are app.yaml
  `limits`, and `--lag`/`--jitter` work as before. `--stats` is gone (use `--metrics`), and so
  are `--wt-port` (app.yaml `webtransport: {port}`) and `--no-wt`. `relay/cloudflare` (the
  workers-rs relay) is removed. The Website workflow deploys the new relay as the same Worker,
  `gay-relay` (a migration deletes the old Room and Lobby classes), and needs a gay-server with
  actors: 0.6.0 or `engine: source`. In the engine, crates/gay-formats/src/relay.rs (the room
  rules) and slots.rs (with the loom test crate) are removed; `check_meta` moved to wire.rs.
  `gay token` and every client are unchanged.
- **gay-server: test lag and a cap on actors' logs together.** `gay-server run|dev --lag MS
  --jitter MS [--lag-seed N]` holds what actors' sockets are sent, as `gay serve --lag` does;
  `actors.<kind>.limits.logs-mb` (512) caps all of a kind's logs together, and /metrics has
  `gay_server_actor_log_bytes`. The YS relay now does all `gay serve` did, and the browser e2e
  tests, `scripts/soak.py` (fixed for protocol version 2) and a new `cargo xtask check` step,
  relay-conformance (the engine's `external_relay*` checks), run against it.
- **Editor: Graphs tool.** A read-only view of the animation state graphs in `animations/`: states
  as boxes and transitions as labelled arrows under the game, the graph's problems (`ag-check`
  with the game's clips), and while playing the selected entity's state lit with each state's
  share and the clips it draws. **Bake mesh lengths** writes a mesh's glTF clip lengths into the
  graph's `lengths:` line, keeping the rest of the file. Commands `graph-get` and `graph-bake`
  do the same for agents. The anim-graph plugin adds `ag-weights(player)` and `ag-clips(graph)`.
- **gay-server: WebTransport for actors.** `actors.<kind>.webtransport: true` lets WebTransport
  sessions (UDP, app.yaml `webtransport: {port}`) join that kind's actors beside its WebSockets:
  datagrams and streams arrive as `message` events (`datagram` true for a datagram), a `send` with
  `"datagram" true` goes out as one, and events carry the `webtransport` offer (port and
  certificate hash). The YS relay (`examples/server/relay`) uses it to offer datagrams to fixed
  rooms, as `gay serve` does, and now passes the engine's relay checks
  (`external_relay`, `external_relay_webtransport`, `external_relay_accounts`). Native only.
- **`fog: false` and `sky: false` per draw or group.** `fog: false` on a `mesh`, `billboard`,
  `meshes`, `billboards`, `ribbon` or group leaves the camera's fog off that draw (a command's own
  value wins over its group's), so a normals pass keeps far meshes' colours. `sky: false` on a group
  keeps the camera's sky out of it: a group drawn `into` an image is clear where no mesh is.
  Games that don't use them draw as before (#970).
- **Smooth outlines on hard-edged meshes (#970).** A `defshader-vertex` part reads a new
  `smooth-normal`: the average of the normals of all vertices at its position, worked out when a
  mesh is uploaded (built-ins, glTF and OBJ). Pushing a hull out along it keeps a cube's faces (and a
  cylinder's caps) joined where `world-normal` split them. The toon plugin's outline uses it. It
  adds one vertex attribute (12 bytes a vertex). The web tests' pixel readback (`takePixels`,
  `canvasPng`) now waits up to 20 s instead of 5 s for the GPU, so heavy posts on software WebGPU
  finish; it still returns as soon as the pixels are ready.

- **The relay in YS.** `examples/server/relay` is the multiplayer relay as a gay-server app on
  actors: lobby, rooms, seeds, rejoin with the input log, open seats, spectators, tokens and
  accounts, in YS. Run it with `gay-server run examples/server/relay` or build it for Cloudflare
  Workers; the engine plays through it unchanged (`tests/server/relay.e2e.mjs`, and
  `web/lobby.e2e.mjs` now takes `--relay`). To make it possible, an actor's reducer may ask
  `crypto` and `random`, its events carry the app's `env`, and when two kinds' paths both fit a
  WebSocket the longer fixed prefix wins.
- **anim-graph: blend spaces, picks and state events.** A graph state may be `blend: param` with
  `clips: [[value clip] ...]` (1D, `sync: true` for one phase) or `by: param` with
  `clips: {value: clip}` (keeps its time when the value changes), and carry `events` at fractions
  of a pass (with `vfx` under `ag-animate`). `ag-check(graph clips)` names clips that are graphs and
  states missing a clip length; `ag-animate` stops on a graph with problems, naming its file.
- **anim-graph package** (`requires: [anim-graph]`, [docs/plugins/anim-graph.md](docs/plugins/anim-graph.md)):
  animation state machines as files in `animations/` (a file with `states`). Transitions on
  triggers (`ag-fire`, with `buffer`), conditions on params, `after`, `at: end` or an exit time,
  `then`, and `follow` for games with their own state; crossfades that never snap when
  interrupted. `ag-step` / `ag-layers` for any game, `ag-animate` for scene entities with
  `anim: {graph: name}`, `ag-check`, `ag-trace` for tests.
- **Clips mix by weight.** `tl-mix(entity layers clips)` crossfades timeline clips, and a scene
  player may hold `layers: [[clip time weight loop] ...]`: timeline clips mix, a mesh look gets
  its glTF clips as the blend list, frame clips show the heaviest (`dissolve: true` on the look
  draws the two heaviest). See docs/prelude/timeline.md, "Mixing clips".
- **Mipmaps for asset images that shaders read.** `image("name" uv)` in a `defshader` (2D, post or
  mesh) now reads an `assets/` image through a mip chain, built on the CPU in linear light, with
  trilinear filtering. A fine pattern far away or at a grazing angle (TAM hatching on a floor) now
  averages to grey instead of aliasing into noise. The image takes about a third more memory,
  once, when a shader first reads it. Sprites and meshes are unchanged (nearest, or mipmapped with
  `filter: linear`). No new shader names: `image-lod` is not added yet.
- **`depth(uv)`, `world-at(uv)` and `screen-pos(p)` in mesh shaders (#970).** A `defshader` on a
  mesh, billboard or ribbon reads the opaque meshes' depth, so a shield can glow where it cuts
  into the scene: `abs(depth(xy / size) - screen-pos(world-pos).z)` is its distance to what is
  behind it (`far` where nothing opaque is). The frame's 3D is drawn in two passes, with a depth
  pack between, only when a drawn shader reads depth. See docs/drawing.md, "Depth in mesh shaders".
- **Breaking: multiplayer messages are KYAML (protocol version 2).** Each message is one KYAML
  map, the strict flow-style subset of YAML (`{type: "input", tick: 3, input: {..}}`): double-quoted
  strings, bare or quoted keys, JSON numbers, no block style, anchors, aliases, tags or `---`. JSON
  is KYAML, so JSON clients still work; block-style YAML messages are refused. The reader is
  `crates/gay-formats/src/kyaml.rs` (through `NetMessage`, fuzzed). Engines and relays must be
  updated together: a version 1 client gets "version" refused. `actors.<kind>.messages:` frames
  are read the same way. tests/net/rollback-vectors.yaml is KYAML now.
- **defshader: `range-max`, `hash` and `noise` (#970).** `reduce _ start range-max(steps 32)`
  loops `steps` times (a param or any number), at most 32: the WGSL loop runs to the cap and breaks
  at the count, so a slider's steps cost the steps and not the slider's max. A loop that may stop
  early (`range-max`, or `reduced`) with `fwidth`, `dpdx` or `dpdy` in it is now an error when the
  shader loads (WGSL forbids it; naga does not catch it). New built-ins: `hash`, `hash2`,
  `hash3` (a PCG integer hash, 0..1, the same on every GPU) and `noise`, `noise2`, `noise3`
  (smooth value noise, 0..1). See docs/drawing.md "Shaders: defshader".
- **Actors on Cloudflare Workers.** `gay-server build --target workers` now builds apps with
  `actors:`: each actor is a Durable Object (`ACTORS`, class `Actor`) that holds its sockets with the
  hibernation API and keeps its state, log and alarm in storage; frames and replies are checked by
  the same Rust as `gay-server run`. `crates/gay-server/tests/actors-e2e.mjs` runs the same checks
  on both. An existing `wrangler.toml` needs the new binding and migration (`build` notes it).
- **gay-server actors: WebSockets with state.** app.yaml `actors:` names kinds of actor, each at a
  WebSocket path (`/room/:name`). Every key is one actor whose events (a socket joining, a message,
  a socket leaving, an alarm, a note from another actor) run one at a time through main.ys's
  `actor(state event now)`, which gives back the new state and what to send, close, log or tell.
  gay-server checks each frame against the kind's `limits` and `messages:` schemas before YS sees
  it. Natively only for now; Workers come next. See docs/server.md "Actors" and
  `examples/server/chat-actors`.
- **defshader fixes (#970).** A number beside a vector in `clamp`, `min`, `max`, `pow`, `step`,
  `smoothstep` and `mix` is made the vector's type, so `clamp(c.rgb 0 1)` no longer fails WGSL
  validation. A call that is not a WGSL built-in or a `defshader-fn` (`det-sin`) is reported as
  "unknown function" when the shader loads, and `gay lint` reports it as `unknown-shader-fn`.
  docs/drawing.md now says what text `size` means for the bitmap font (a scale, default 2) and
  that a post's `sample(uv)` reads linear light.

- **schema plugin (#537).** `requires: [schema]` checks data a game or app didn't write itself (a
  save from an older version, a data file, an `http` answer, a message from another player) against
  a schema written as plain data: `schema-check(schema value)` gives the problems back as data
  (`[{"path" ["tags" 2] "message" "wants a string, not 3"}]`, `[]` when it fits) and
  `schema-fill(schema value)` puts in the defaults of missing keys. The checker is Rust, in
  gay-server apps too. See docs/schema.md.

- **toon: inner lines (`toon-edges`).** The outline leaves out lines inside a shape (a
  sleeve over an arm). `toon-edges(camera meshes opts)` draws the meshes into an image of
  normals and part tags and inks, in a post pass, where the depth jumps, the surface turns
  sharply or two looks meet. Painted-on `plain` parts make no lines.

- **Website shader gallery.** The site has a `/shaders/` page next to `/examples/` and `/apps/`:
  the `shader-*` examples of gay-engine-examples (its `tools/gallery.ys --kind shader --site`),
  one page each with the live shader and its sliders, the shader's code and where the technique
  came from (its PROVENANCE.md). The Website workflow builds it when the examples rev has them.

- **`split` and `split-lines` drop trailing empty strings (#465).** As in Clojure and libys,
  `split("a\nb\n\n" /\n/)` and `clojure.string/split-lines("a\nb\n\n")` give `["a" "b"]`. A
  negative limit (`clojure.string/split s re -1`) keeps them. `lines` and `words` are unchanged.

- **toon package (#922).** `requires: [toon]` brings cel-shading shaders for 3D meshes (`toon`,
  `toon-hair`, `toon-face`, `toon-ramp`, `toon-outline`) and `toon-mesh(name opts)`, which draws a
  model toon-shaded with an inverted-hull outline and a look per glTF material (`"parts"
  {"Hair" "hair" "Face" "face"}`). See docs/plugins/toon.md.

- **Mesh shaders read the sun (#922, toon gap 4).** A `defshader` on meshes reads `sun-dir` (the
  way to the sun), `sun-color`, `ambient` and `sunlit` (1 in the sun, 0 in shadow), so a toon
  shader lights an `unlit` mesh itself and still takes shadows. An `unlit` mesh whose shader
  reads them casts the sun's shadow. `sun-dir` and `sun-color` also work in a vertex part.

- **Mesh cull and vertex inputs (#922, toon gap 3).** `cull: back | front` on `mesh` and `meshes`
  leaves faces out (both sides are still drawn by default; a mirroring scale keeps the same
  faces). A `defshader-vertex` part now reads its vertex's `world-normal`, `color` and `uv`. Together
  they draw an outline as an inverted hull: the same mesh again, pushed out along its normals,
  with `cull: front`. No second model file is needed.

- **Mesh parts by material (#922, toon gap 2).** `parts: {material: {shader params color unlit
  hide}}` on a `mesh` draws each named glTF material its own way (a character's face, hair and
  eyes each with their own shader or params) and the rest as the command says. Works with
  `anim`, `morph`, `attach` and sun shadows. Unknown names are reported with the names the file
  has.

- **Sound effects in the sketch and the editor (studio PR 11).** A new built-in plugin, `sfx`
  (`requires: [sfx, synth]`, [docs/plugins/sfx.md](docs/plugins/sfx.md)): a game keeps its sound
  effects as numbers in `data/sfx.yaml` and makes them into sounds with `sfx-sounds(env)`, and
  `sfx-editor` is a ui widget that makes and tunes them (presets, sliders, mutate, a waveform), grown
  out of sfxlab. The sketch's **Sound** and the editor's new **Sound effects** tool use it. In the
  browser the sketch's game now also sees its text files (`data/sfx.yaml`).

- **Pixel art in the sketch and the editor (studio PR 10).** A new built-in plugin, `pixel`
  (`requires: [pixel]`, [docs/plugins/pixel.md](docs/plugins/pixel.md)): a pixel art editor as a ui
  widget (Pen, Erase, Fill, Pick, a 16-colour palette, frames with a preview, undo) that saves PNG
  sprite sheets with an atlas and keeps the picture as `<name>.pixel.yaml`. The sketch's **Draw** and
  the editor's new **Pixel art** tool use it. A file written into a hosted game's `assets/` (the
  sketch's `play/assets/`, the edited game's) now shows in that game at once, on the desktop and in
  the browser, instead of after a restart.

- **Assets in the sketch, and fs copy of a picked file (studio PR 9).** The sketch's **Assets**
  button adds an image or a sound you pick to the game's `assets/`, which the game then draws or
  plays by name; the browser keeps them with the code. Games can do the same: `fs` `copy` takes
  `"file"`, a handle from `open-file` `"as" "file"`, in place of `"path"`, and copies the picked
  file's bytes to `"to"` without passing them through the game (`fs-copy-picked(id file to)`).

- **The sketch (studio PR 8).** `web/sketch.html` (and `gay run sketch`): one `main.ys` with the
  game running beside it, like pyxel's web editor. Run starts it afresh, Live loads changes as you
  type and keeps the game's state, Share puts the code in a link, Export saves `main.ys`. It is a
  YS app (`sketch/`) that hosts the game with its code in memory. Pages can pass env keys of their
  own to a game (`Game({pageEnv})`, `env.sketch` here).

- **The browser studio is the scene editor (studio PR 6).** `web/edit.html` (the website's
  `/repl/`) is the studio now: the YS scene editor as a whole page, with its Code tool (tabs, any
  text file, syntax colours), Console and Log, and a toolbar **Games** dialog that opens the other
  games, your copies of them (kept in the browser), a folder by URL or a zip, and downloads the open
  game as a zip. The CodeMirror studio stays one release as the classic studio (`web/index.html`,
  `/repl/classic/`). The page and the editor talk with `to-host` / `input.from-host`, as a hosted
  game and its host do.

- **Mesh shaders read images by name (#922, toon gap 1).** `image("name" uv)` now works in a
  `defshader` drawn on a `mesh`, `billboard`, `meshes`, `billboards` or `ribbon`, as it does in
  2D shapes and posts: an asset, a canvas or a group drawn `into` the name. A toon ramp, a matcap
  or a shadow mask goes beside the mesh's own `texture`. Before, such a shader couldn't draw
  meshes.

- **Editor: the Tiles tool on isometric and staggered layers (#912, part 2).** The mouse picks
  the diamond it is over, the view draws diamond outlines, grid lines and the brush as the game
  draws the tile, growing past the left or top edge keeps the old cells where they were (layer
  `x`/`y` and entities move by the diamond offsets), a staggered layer's **+ / - top** works in
  row pairs, and the path preview steps between the shape's neighbours. New layers copy the
  shape of the layer they are made like. The terrain preview stays square-only.

- **Isometric and staggered tilemaps, y-sort (#912).** The `tilemap` command and scene tilemap
  layers take `shape: isometric` (a turned grid of diamonds) or `shape: staggered` (rows of
  diamonds, odd rows half a cell right); tiles taller than the diamond stand up out of it, drawn
  back to front. `world-to-cell`, `cell-to-world`, `cell-center`, `tilemap-path`, `tilemap-flow`,
  `tilemap-path-points` and `scene-path` follow a `"shape"` in their options (a scene layer holds
  one), and the new `grid-to-world` / `world-to-grid` (square and isometric) and
  `cell-neighbors` help move things on a diamond map. `tilemap-move`, `tilemap-hit?` and
  `tilemap-colliders` stay square: on a diamond map they throw, and moving in grid space is the
  way. A group with `y-sort: true` draws its children by their feet (`feet`, else `y`), and a
  scene file with `y-sort: true` does the same for its entities' looks within a `z` (a look's
  `feet` offsets its entity's `pos`). LDtk import stays square for now.
- **Editor: timeline curves (#914, part 2).** The Timeline panel's **Curves** toggle shows the
  picked number track as a graph (one line per item of a list value): drag keys in time and value,
  drag the selected key's `in`/`out` handles (the other turns to stay in line; alt moves one alone),
  and **Smooth** or **Corner** a key. `anim-scrub` takes `curves` and `path`, so a `shot` can show
  the graph.

- **Curved timeline keys (#914, part 1).** A timeline key may have Bézier handles, `in: [dt, dv]`
  and `out: [dt, dv]`, relative to the key, as path nodes do. A segment between number keys (or
  number lists, `dv` then a list) with a handle at either end follows a cubic curve in time and
  value (a missing handle is a third of the straight line), for overshoots and hand-shaped motion;
  the curve wins over the key's `ease`. Old clips play as before. `tl-check` reports bad handles,
  and the editor's `anim-key` command takes `in` and `out` (`null` drops one).

- **Text areas: undo, indent, comment toggle and bracket match (studio PR 2).** `ui-text-area`
  takes ctrl+z / ctrl+shift+z (or ctrl+y) to undo and redo, a word of typing or an erase at a
  time (a text the game sets itself is a step too). Tab / shift+tab with a selection indent and
  outdent its lines. The `comment` option makes ctrl+/ comment lines out or back in, and
  `brackets` boxes the bracket at the cursor and its match. `ui-typing?` says a text field or area
  has the focus; with it, ctrl+z in the editor's Code tool no longer undoes the scene.
- **Faster string indexing (studio PR 1).** `subs`, `get`/`nth` on a string and `index-of` with
  `from` no longer copy the whole text on each call, and text areas keep their rows between
  frames: a text area over a 4,644-line file went from 14.6 to 1.6 ms a frame idle.
- **gay-server on the GitHub Release.** A release now carries `gay-server-X.Y.Z-<target>` for
  Linux beside the engine, and the Website workflow uses it (and the release's engine and wasm
  for the REPL and galleries, `engine: latest` by default; `engine: source` builds from ref).
- **CI no longer skips tests quietly.** The browser e2e tests, most web unit tests, the
  fuzzing, Kani and Miri steps and the Worker halves of the gay-server e2e tests had been
  skipped on every CI run for a missing prerequisite. CI now installs them all
  (`scripts/ci-setup.sh`), and under `GAY_CI` a missing prerequisite fails unless
  `scripts/ci-skips.txt` lists it; `cargo xtask check` lists every skip in
  `out/check/skips.tsv` (CONTRIBUTING.md, "Before you push").

## 0.5.0 (2026-12-19)

- **Gantry example (#905, part 3).** `examples/games/gantry`: a small platformer level built only
  with the scene editor's commands, whose lift, crawler and drone ride paths drawn with the Path
  tool (`props: {track, speed}`, `scene-curve`, `curve-nearest` for the start). `demo.jsonl` plays
  it through.
- **Editor: the Path tool (#905, part 2).** An editor plugin (`editor/plugins/path/`) that draws
  an entity's `path:` in the 2D view: click to add nodes (drag to pull handles), click the line to
  insert, drag nodes and handles (alt moves one handle alone), click the first node to close,
  alt-click or Delete removes a node (Delete never deletes the entity here). **Add > path** makes a
  path entity, the Inspector shows a Path row with **Edit**, and `--cmd` has `path-add`,
  `path-move`, `path-remove` and `path-close`. Plugins can now add Add-menu entries
  (`ed-<p>-add-item`), Inspector rows (`ed-<p>-insp?`, `-insp-row`, `-insp-edits`) and take the
  Delete key (`ed-<t>-delete-key`).
- **Paths on scene entities (#905, part 1).** An entity's `path: {nodes: [...], closed: bool}`
  holds a 2D curve in the curve prelude's Bézier node format (`[x y]` or `{pos, in, out}`), in the
  entity's own space. `scene-curve(s id)` bakes it in world space (pos, rot, scale and parents
  applied) for `curve-at`, `curve-length` and `path-follow`; the new `curve-nearest(curve [x y])`
  gives the closest point and its distance along. `scene-file` names an entity with a wrong path
  (`scene-curve-check`). The editor's Path tool draws them.
- **Portals example** (`examples/games/portals`, from SSStand's #917). A 10-level first-person
  portal puzzle built from scene files: see-through portals, momentum through the pair, cubes,
  buttons, doors, moving platforms, turrets and hazards. Its objects are entity scripts
  (`defscript`) with props for the Inspector, doors `listens` to their buttons, and `update` is a
  `tick-run` pipeline.
- **Editor: the Inspector's Script section.** Pick an entity's script from the game's `defscript`s
  (read from the code without running it); its `props::` give each prop a typed field (number with
  min/max, checkbox, entity menu, options menu) and a grey default; **Open code** shows the
  `defscript`; problems (undefined script, wrong prop type, missing sender, no `on-` hook, an event
  the sender doesn't emit) show in amber and **Check scripts** checks the whole scene. **Listens**
  edits who the entity listens to and shows who listens to it. Also `{cmd: scripts}`,
  `{cmd: check-scripts}` and the fs `code` request's `scripts` op.
- **3D sky.** `sky` on `camera3d` draws a gradient (`top`, `horizon`, `bottom`) or an
  equirectangular image (`sky: name`, or `{image: name, turn: degrees}`) behind the meshes. `fog`
  with no `color` fades into the sky behind each pixel, and the sun's `ambient: sky` (or `{sky: k}`)
  lights surfaces with the sky's colour the way they face. Scenes without `sky` draw as before.
  `examples/games/mesh-terrain` has an evening sky.
- **UI kit: arrows and the d-pad move the focus by position (#913).** Up / down / left / right go
  to the nearest widget that way, by last frame's rects, so grids and rows of buttons work with a
  gamepad; with nothing below or above, up / down still step in call order and wrap, and tab still
  goes in call order. A widget's `opts` `"nav"` (`{"down" id ...}`) names a neighbour by hand.
  Sliders, toggles, fields, dropdowns, tabs, panels and menus keep left / right while focused.
  Left / right used to do nothing on other widgets; up / down used to follow call order only.
- **Entity scripts (prelude `script`).** An entity names its script (`script: chaser`) and
  `defscript chaser:` declares it in one place: `props::` (types and defaults, plain YAML a tool can
  read), `emits::`, `listens::` and `step`, `spawn`, `draw` and `on-EVENT` hooks. `scripts-step` runs
  every step hook over the state as the tick began, each returning only its own entity, so order
  doesn't matter; events go by `to` (an id, `..`, `*`, the nearest name) or to whoever lists the sender
  in its `listens` (`{from, as}` picks the hook). Also `scripts-step-tree` (parents first),
  `scripts-deliver`, `scripts-draw`, `scripts-check`, `scene-scan` and `tick-run` for `update` as named
  stages (`tick-tweens` is the tween module's stage). `gay lint` and the LSP check hook bodies. docs/prelude/script.md.
- **Editor physics tool: Trace sprite.** Makes a 2D collider from a sprite look's opaque pixels:
  the outline is simplified to a tolerance in pixels and cut into convex `poly` parts (`shapes` when
  there are several), placed where the sprite is drawn. Also the `trace-collider` command. An `fs`
  read `as: alpha` gives a PNG's alpha, one hex digit per pixel.
- The editor has a hidden colour theme. (Hint: it lives in the palette menu, and you have to ask for it by name.)
- **Editor: icon toolbar, panels that fold, pin, lock and resize, a light theme.** The toolbar is
  icon buttons with tooltips (Lucide icons, ISC, in the notices), one per tool in place of the Tool
  menu, plus the 3D gizmo's modes in a 3D scene; an editor plugin names its icon in `plugin.yaml`
  (`editor: {icon: ruler, tip: "..."}`). Scenes, Entities and the Inspector collapse to a rail, pin
  open, lock read-only and resize by dragging their edges (double-click resets), all remembered. The
  colours are daisyUI-style tokens, dark by default with a light theme in the palette menu; the
  physics tool's overlays use them too. The Inspector has a fuzzy property filter (ctrl+shift+f), the
  Entities filter keeps the tree's shape and matches what an entity is (`3d`, `body`, `mesh ...`),
  and a 3D entity's vector `rot` and `scale` are fields.
- `ui-tooltip` in a turn-based game (dt 0, like the editor) asks for a `wake-in` after its delay, so
  the tip shows without the mouse moving again.
- **Editor physics tool: every body field, 3D colliders and a preview.** The Body tab edits every
  `phys-add` option (mass, gravity scale, damping, CCD, sleep, lock rotation, one-way, vel/spin,
  offset, angle, round, pack, the 32 collision layers and mask), joints get limits, the whole motor
  and break force/torque, and **Collider from look** refits a collider. In a 3D scene the tool shows
  collider wireframes (hulls and trimeshes by their real edges) with resize handles, makes a box,
  ball, capsule, hull or trimesh collider from an entity's mesh, and edits 3D joints. **Preview**
  (2D and 3D) runs the scene in a second hosted copy of the game, paused, with Play, Pause, Step and
  Reset. New commands `auto-collider` and `physics-preview`.
- **`scale-body: true`** on a scene entity makes its `scale` resize its body too, and a scene file's
  top-level `physics:` map becomes the world through the new `scene-physics(file)`.
- A `pick` mesh question can name a hosted game's mesh by its `host-asset` name, with or without
  a GPU.
- **Editor 3D tool: move, rotate and scale gizmos.** W/E/R (or the panel's Gizmo row) switch modes;
  rotate has a ring per axis and writes a quaternion `rot` unless the turn stays a plain yaw; scale
  has axis cubes and a centre cube. Local or world axes, snap steps for move/turn/scale (kept between
  sessions, as Grid on/off and its size now are), F to focus, 7/1/3 top/front/side views, 5 for an
  orthographic view, fly with WASDQE while right-dragging, shift-click and box select, and several
  selected entities transform together about their centre. A 3D scene opens in the 3D tool, and
  dragging a mesh, sprite or prefab from Assets shows a ghost where it will land. `{cmd: view-3d}`
  takes `mode`, `space`, `ortho` and the snap steps.
- **The sample games moved to `examples/games/`**, next to the server apps in `examples/server/`:
  `gay run examples/games/pong` (`just run pong` is unchanged). In the browser REPL a game's
  address is `/examples/games/<name>/` now.
- **Game packages in a viewport keep their saves**: a package opened with `host-open-pack` writes its
  `save` slots to disk, in the same storage as the same package in a window or run by itself (keyed
  by signer and id), so a world keeps its progress across runs. The slots it started from come once
  in `input.games.<id>.saves`, so replays stay exact ([docs/prelude/host.md](docs/prelude/host.md#games-from-game-packages)).
- **Waypost's map window**: in `games/waypost`, M downloads the Map world as a game package and
  opens it in a window of its own with `launch`; the hub tells it where you are and what you carry,
  and its 1/2/H move the hub ([docs/games.md](docs/games.md)).
- **Breaking: `launch` is a `game` effect now**: a game package opens in a window of its own with
  `launch(id hash allow)`, the `{"game" "open" .. "display" "window"}` effect, and reports in
  `input.games.<id>` like a hosted game (`"status"` `"running"`, `"paused"`, `"exited"` or
  `"failed"`, with `"code"` and `"error"`). `host-send`, `host-pause`, `host-play`, `host-state` and
  `host-close` reach it, and its `to-host` messages come back as `host-messages-of`. The `{"launch"
  hash}` effect and `input.launched` are gone: use `launch(id hash allow)` and `host-status(in id)`
  ([docs/sharing.md](docs/sharing.md#launching-games)).
- **Game packages in the browser**: `http` `"as" "pack" "game" true` now works in the browser too.
  The package is checked as on the desktop, its signature verified against its signer's DID
  document, and kept in the page's memory; `host-open-pack` runs it as a hosted game from there
  ([docs/prelude/http.md](docs/prelude/http.md#game-packages)).
- **Hosted games get answers to their requests**: in a live `run`, a hosted game's `http`
  requests, `source` calls and `notify` effects go out (within its sandbox) and their answers come
  back in its later inputs. They pass through the hosting game's input
  (`input.games.<id>.answers`), so recordings and replays keep them (desktop;
  [docs/prelude/host.md](docs/prelude/host.md#what-a-hosted-game-may-do)).
- **Hosted games from downloaded game packages**: `host-open-pack(id hash allow)` (`host-open`
  with `"pack" hash`) opens a game package the game downloaded (`http` `"as" "pack" "game" true`)
  in a viewport, sandboxed with only what `allow` lists, like `launch` but in the hosting game's
  window. A sandboxed game's hosted games now run in its sandbox too (desktop;
  [docs/prelude/host.md](docs/prelude/host.md#games-from-game-packages)).
- **Hosted games and their host send each other messages**: `host-send(id msg)` reaches the hosted
  game's next update as `from-host(in)`, and its `to-host(msg)` effects come back in the host's next
  input as `host-messages-of(in id)`, on the desktop and in the browser. A hub game can open other
  games as worlds in its own window and share a global state with them; `games/waypost` does
  ([docs/prelude/host.md](docs/prelude/host.md#messages-and-shared-state)).
- **`http: ["*"]` lets requests go to any host**: for an app that goes where its player says,
  such as a launcher loading a URL typed in. A sandboxed game gets it only with `--allow http=*` or
  `all` ([docs/prelude/http.md](docs/prelude/http.md#allowed-hosts)).
- **Games upload files the player picks** (#861): `fs-open-file(id accept "file")` answers a handle
  (`{"name" "file" "size"}`, `fs-file(in id)`) instead of the bytes, and an `http` POST sends it
  with `"file" handle` (the whole body, `http-upload`) or `"multipart" {name value}`
  (multipart/form-data with text fields and `http-file(handle)` files, `http-multipart`), up to
  64 MB a file, on the desktop and in the browser ([docs/prelude/http.md](docs/prelude/http.md#uploading-files)).
  `open-file` now refuses an unknown `as`.
- **Game packages**: `gay bundle <game> --out FILE.gay [--sign]` packs the game alone, without
  an engine, as one `.gay` whose index says `kind: game` and previews its `id`, `title`, `about`,
  `version`, `engine` and `requires`, for launchers ([docs/sharing.md](docs/sharing.md#game-packages)).
  New `config()` keys `id` (`<domain>/<name>`, the game's full name; `--sign` signs with its
  domain's key) and `version`. Without `app-id`, the system's name for a game is now made from its
  `id` (`bogay.dev/farm` → `dev.bogay.farm`); the lint's `app-id-domain` warns when an `app-id`
  starts with another domain. `gay pkg add` refuses a game package.
- **Launching games**: `{"launch" hash "allow" [..]}` runs a downloaded game package in a process of
  its own, sandboxed with what `allow` lists (or `"all"`), one at a time per game, ending with the
  launcher; `input.launched` reports running, exited or failed ([docs/sharing.md](docs/sharing.md#launching-games)).
- **Sandboxed runs**: `gay run <dir> --sandboxed [--allow ...]` runs a game someone else made with
  nothing it wasn't given: no sources, a read-only folder, its own storage keyed by its verified
  signer (first key pinned, versions only go up) or hash, `http` only to `--allow http=HOST` hosts
  and never to local addresses (by name or as resolved), and `open`, `notify`, the keychain and
  online play only when allowed ([docs/sharing.md](docs/sharing.md#sandboxed-runs)).
- **Downloading game packages**: `http` `"as" "pack"` with `"game" true` loads a whole game
  package (up to 512 MB): written to disk as it comes (`input.http-progress` counts it), unpacked a
  file at a time, kept by hash, and its signature verified by the engine (the answer's `signature`
  verdict, kept and recorded). `{"pack-forget" hash}` removes a kept pack. Desktop only for now
  ([http](docs/prelude/http.md#game-packages)).
- **Game package follow-ups** (from the Gatehouse launcher example): a game package asked for by
  its `"hash"` that is kept here already answers from the kept copy (`"kept" true`), so a launcher
  started again needs no download to launch it; `pack-forget` keeps a package a launched game still
  runs from; the index preview gains `wants` (`{"http" [hosts] "net" true}`, from the config's
  `http`, `servers` and `relay`) for a launcher to show before it runs the game.
- **gay-shelf/1**: one shelf format for launchers and shell games
  ([docs/shelf-format.md](docs/shelf-format.md)): `{"format" "gay-shelf/1" "games" [..]}`, each
  entry a game package or a cartridge (`kind`) with what a launcher shows, optional `includes`
  of other shelves, and rules for forks and newer readers. **Breaking**: the shelf package's
  `/shelf.json` and `GET /api/carts` answer in it (`games`, not `carts`), and it takes game
  packages too (`?category=game|app|tool`); `games/cartshell` reads it and plays only the
  cartridges. The server's `package-check` answers for game packages. The editor's cartridge
  tool gains **Publish game** (`{cmd: game-publish}`; core `{"fs" "pkg" "op" "game"}`, unsigned).

- **Cartridges**: a scene and every file it uses as one `.gay`, loaded and played while a game
  runs ([docs/cartridges.md](docs/cartridges.md)). The editor's cartridge tool (Tool menu, or
  `{cmd: cart-pack}`) packs one; `http` with `"as" "pack"` loads an asset pack from a URL
  (desktop and browser), checked and kept by hash, its files then `pack://<name>/...` and its YAML in
  the answer; the built-in `cart` plugin (`requires: [cart]`) turns it into a scene for
  `scene-spawn` (`cart-load`, `cart-info`, `cart-file`, `cart-spawn`). `games/cartshell` lists
  cartridges from a server and plays them. The gay-server `shelf` package and
  `examples/server/cart-shelf` (gay-server or Cloudflare Workers) keep uploaded cartridges and
  serve the shelf, with private shelves by code; `package-check` now also answers a package's
  `paths` and the data of its top-level YAML files (`yaml`). The cartridge tool's **Publish** (and
  `{cmd: cart-publish}`) uploads to a shelf with the token `gay pkg login <shelf>` kept, private
  shelves remembered in `carts/shelf.yaml`; the editor's `{"fs" "pkg" "op" "upload"}` sends a game
  file to a server that way.

- **ysc's tree evaluator is gone.** The register VM, the default since 0.4.0, now runs
  everything: top-level forms, `try` and `defonce` too. `GAY_YSC_VM=0` and the browser's `?vm=0`
  no longer do anything. Before it went, every repo and example game gave the same pictures and
  states on both (docs/performance.md, "The register VM").
- **Shaders in GLSL**: `defshader-glsl name: |` takes a fragment shader written in GLSL, Shadertoy
  style: it defines `void mainImage(out vec4 fragColor, in vec2 fragCoord)` and reads `iTime`,
  `iResolution`, `iUV`, `iColor`, `iTexture` (what a `post` covers) and `iChannel0`..`iChannel3`.
  `fragCoord` starts at the bottom left as on Shadertoy, and images at the top left as `iUV`
  does. `uniform float`/`vec2`/`vec3`/`vec4` lines (and `vec3`/`vec4` arrays) are parameters,
  given in a draw's `params:` as for `defshader`, and a `uniform sampler2D` reads the canvas or
  image of that name. It draws shapes, sprites, text, canvases and posts, not meshes. Compile
  errors give the line and column in your GLSL. See
  [drawing.md](docs/drawing.md#shaders-in-glsl-defshader-glsl) and `games/shadertoy`.
- **System notifications**: the `notify` effect shows a notification from the system,
  now or `"in"` some seconds, replaces it by `"id"` and cancels it; `{"notify" "ask"}` answers
  in `input.notify` whether the system shows them and how `"in"` works there. On Linux and the
  BSDs it goes to the desktop's notification service, and an `"in"` of a second or more is
  kept in a file under `~/.local/state` and shown by a small windowless process of the game's
  own program (`gay notify-daemon`), so it shows after the game has closed, while the player
  stays logged in; `{"notify" "login" "on" true}` also starts it at the next login while notes
  wait (an autostart entry, or the Background portal inside Flatpak), so they show after a
  restart.
  In the browser it uses the Notification API (the first `ask` shows the browser's prompt),
  and `"in"` waits while the page is open. On Windows it is a toast, and Windows itself keeps
  an `"in"` of 3 seconds or more, so it shows after the game has closed; the new `app-id`
  config key names the game there. On macOS a game started from its `.app` uses the
  notification centre, and macOS keeps an `"in"` of a second or more; outside a bundle it shows
  them with `osascript`, and `"in"` waits while the game runs. Replays, `shot`,
  `test` and hosted games print `[notify] ...`, and online games drop it. A `notify` cargo
  feature (on by default) builds it. See [docs/game-api.md](docs/game-api.md#notifications).
- **macOS bundles are apps**: `gay bundle` for macOS (`--engine` with the macOS binary, or
  bundling on a Mac) makes `<game>.app`, with the program in `Contents/MacOS`, `game/` in
  `Contents/Resources` and an `Info.plist` that names it by the game's title and `app-id`,
  beside `README.txt` and the notices; bundled into a folder on a Mac it is signed ad hoc. It
  opens with a double click without a Terminal window, and is what the notification centre
  needs. See [docs/sharing.md](docs/sharing.md).
- **`gay doc` documents plugins**: `gay doc <plugin-folder>` makes a page for a plugin folder (a
  `plugin.yaml` or `.ys` files, no `main.ys`) with its manifest (description, id, version, kind,
  engine, requires, licence, repository) and README.md, and by default the site now has every
  built-in plugin (with its guide from `docs/plugins/`) and native plugin (each function with
  its arguments and doc). A `kind: wasm` plugin's `functions:` and a `kind: source` plugin's
  `ops:` are listed too. Name a built-in or native plugin to document only it
  (`gay doc hex --no-prelude`); `--no-builtin` leaves them out. Names in docs link to plugins'
  definitions after the prelude's. `gay pkg pack` and `gay pkg publish` warn when public
  definitions have no doc comment.
- **backend/ is split up**: the example gay-server apps are in `examples/server/` (hello,
  cloud-saves, server-leaderboard, live-board, htmx-todo, pages, docs-site, level-hub, registry,
  github-sign-in), the project website is `website/`, and the e2e tests that drove the apps over
  HTTP and in a browser are `tests/server/<app>.e2e.mjs`. Each example keeps its own `test/`.
  **Breaking** for scripts and Dockerfiles that name `backend/<app>`: use `examples/server/<app>`
  (the Dockerfile's default `APP` is now `examples/server/hello`).

- **`pick mesh` can answer a mesh's triangles**: `{"pick" "mesh" "mesh" name "geometry" true}`
  adds `"geometry"` in the map `mesh-make` takes (`positions`, `indices`, `normals`, `uvs`,
  `colors`), as drawn or, with `anim`/`time`/`loop`/`morph`, in that skinned and morphed pose.
- **Faster game loads**: the prelude is compiled once at build time instead of on every load, hot
  reload and lint, and the load-time lint runs on its own thread beside the load (`shot` and
  `test` still print its lines before they finish); a hello-world `shot` went from about 1.05 s to
  0.25 s, and the browser's load from 0.85 s to 0.30 s.
- **Browser downloads stream**: `http` `"as" "pack"` reads the body in bounded chunks and reports
  `input.http-progress` in the browser too. A game package there may unpack to 64 MiB (asset packs
  stay at 32 MiB); the desktop keeps 512 MiB, streamed to disk.
- **Website docs search**: the website's docs have a fuzzy search box over every page and section,
  with the matching written in YS (`website/public/search.ys`, index at `/docs/search.json`).
- **Repo layout and tooling** (for contributors; no change for games): the engine is split into
  crates (`crates/gay` for the `gay` binary, `gay-render`, `gay-physics`, `gay-formats`, and
  `src/` grouped into folders first); `scripts/check.sh`, `file-sizes.sh`, `release.sh` and
  `fuzz.sh` became `cargo xtask check`, `file-sizes`, `release` and `fuzz` (`just check` etc. are
  unchanged), and one-line scripts became justfile recipes. Code files may not pass 1500 lines
  (big existing files may not grow). `cargo xtask check` runs in GitHub Actions on pull requests
  and pushes to main, with `--full` nightly. The browser profiler's frames, memory and profile
  views use the desktop's Rust code through web/engine.

## 0.4.0 (2026-12-12)

- **Sounds with `"at"` stay on the game's clock after a stall**: a tick that ran late used to
  set the audio timeline again from that tick, so everything after it played the stall's length
  late for good (77 ms in one Thrumwood run). Now a late tick plays what is due at once and the
  timeline stays; it moves only when ticks stay late for 0.25 s (the loop dropped time), a pause
  or a restart (#751).
- **app.yaml `workers`**: `gay-server build --target workers` takes the Worker's name, its D1
  database id and its R2 bucket from app.yaml `workers: {name, d1, r2}`, or from
  `GAY_WORKERS_NAME`, `GAY_WORKERS_D1` and `GAY_WORKERS_R2` over it, so a deploy binds an existing
  database by id (an API token scoped to named Workers can't look D1 databases up by name).
  scripts/website-servers.sh passes backend/website/workers.toml's ids that way.
- **`gay-server build --target workers` writes the whole `wrangler.toml`**: `[vars]` from app.yaml
  `workers.vars` and `--var KEY=VALUE` (each must be in `env`), Workers Logs on (`workers.logs:
  false` turns them off), and a D1 binding by name with no placeholder id. scripts/website-servers.sh
  no longer edits the file after the build.
- **Two new lint rules** (`suspicious`, warnings): `one-arg-call-as-fn` flags `conj(a)`, `merge(m)`
  and the like passed as the function of `update-in`, `swap!`, `map`, `reduce`, ..., where YS has
  no partial application and the call is just its argument; `float-index` flags `get`, `nth`,
  `contains?` or a `get-in` path whose index is `quot`, `/` or `floor` of a mouse position, a
  float. docs/yamlscript.md has both as tips (#755).
- **Docs: where to keep `net-me`**: the net prelude's comment, docs/prelude/net.md and
  docs/multiplayer.md ("What a game sees") now say to keep the whole `env.net` in the state as
  `"net"` and call `net-me(s)`; a `"me"` kept anywhere else desyncs an online game from tick 1 (#468).
- **A hint for the AssocEx compile error**: a file whose top level is several bare expressions
  (two `expect(...)` lines) still fails with Glojure's `missing method AssocEx`, as upstream does,
  but the message now names the file and says the likely cause and fix (`=>: expect(1 1)`), as
  the `': '` error does (#415).
- **Regex literals keep `+` in a character class**: `/[*+]/` and `/[-*+]/` match `+` again. The
  front end drops the `+` of a possessive quantifier (`*+`, `?+`, `++`, `{2}+`) only after a real
  quantifier now, not inside `[...]` or after an escaped character such as `\*+` (#463).
- **Website server apps by resource id**: backend/website/workers.toml names each server app's
  existing D1 database id (and R2 bucket), and scripts/website-servers.sh (`--resources FILE`,
  that file by default) writes them into the Workers' wrangler.toml, so deploys bind them as they
  are instead of looking them up by name, and a Worker-scoped API token needs no D1 permission.
- **GitHub sign-in demo**: backend/github-sign-in, the smallest site on the auth package
  (sign in with GitHub, see what the server keeps, sign out, "Forget me"; a nightly run with
  `KEEP_DAYS` forgets older accounts), with a browser test on both targets. The Website
  workflow deploys it as the Worker gay-github-sign-in (with the repository's
  `GH_OAUTH_CLIENT_ID` and `GH_OAUTH_CLIENT_SECRET`, when set, as its client id and secret;
  otherwise the Worker keeps the ones set on it), and /servers/ lists it. scripts/website-servers.sh takes `--secret
  NAME:KEY=ENV` and sets `PUBLIC_URL` to the Worker's address for apps whose app.yaml lists it.
- **Website galleries in the site's own design**: backend/website draws /examples/ and /apps/
  with its layout from gay-engine-examples' `tools/gallery.ys --site` output (now a
  `gallery.json` instead of a page), with a page per game: its frame, controls, Open in studio,
  Source and its friction log. The header lists Games, Apps and Servers. The Website workflow
  builds the galleries before it exports, so export's link check covers them.
- **One leaderboard: backend/server-leaderboard.** **Breaking:** backend/ys-leaderboard (the
  hand-built Worker with its own wasm crate and JavaScript shim, which sent the whole board
  through YS on every score) is gone. backend/server-leaderboard has the same API and rules,
  keeps each score as a row, and runs on gay-server or as a Worker (`gay-server build
  --target workers`); docs/leaderboard.md now covers it. Its 42 checks moved to
  `backend/server-leaderboard/e2e.mjs`; `just leaderboard` runs it on gay-server.
- **Website backend demos**: the Website workflow also deploys backend/live-board, backend/htmx-todo
  and backend/server-leaderboard as Workers, and the site's new /servers/ page lists every server it
  runs. games/leaderboard names its server in `servers:` (so `--server leaderboard=URL` points it
  elsewhere), backend/htmx-todo caps titles at 200 characters and empties its list nightly with
  `KEEP_DAYS`, and scripts/website-servers.sh takes `--var NAME:KEY=VALUE`.
- **The command is `gay` now.** **Breaking:** the binary that was
  `gay-engine` is `gay` (`gay run games/pong`, `gay test`, `gay pkg`, ...);
  the package, crate and `--version` text stay `gay-engine`, and release
  archives keep their `gay-engine-<version>-<target>` names with `gay` inside.
  Script shebangs read `#!/usr/bin/env -S gay script`; the LSP still knows the
  old `gay-engine script` line. Editor setups that name `gay-engine` (VS Code's
  `gayEngine.path` default, Neovim, Helix) now use `gay`.

- **The YS runtime crates got publishable names.** `ysc` is taken on
  crates.io, so the runtime's crates are now `gay-ys` (was `ysc`, folder
  crates/gay-ys, binary `gay-ys`), `gay-ys-front` (was `ys-front`),
  `gay-ys-host` (was `ysc-host`) and `gay-server-core` (was
  `ys-server-core`). Native plugins that depend on `ysc` by path or git
  change the dependency to `gay-ys` and `use ysc::` to `use gay_ys::`
  (`gay_plugin::gay_ys` is the re-export). The runtime is still called ysc
  in docs, and the `GAY_YSC_VM` switch and the wire `runtime: ysc` are
  unchanged.

- **Yanks are signed by the owner.** `gay-engine pkg yank <owner>/<name>@<version>
  [--undo]` signs the yank with the owner's key, and the registry checks it
  against the owner's DID document (a new `did-signed` ask on gay-server);
  an account that only uploaded the owner's signed package can no longer
  yank. A folder registry's index is edited in place.

- **Registries take signed packages by owner.** **Breaking:** registry names
  are full ids, `reg:bogay.dev/trail@^1`, and install as `plugins/trail/`;
  names without an owner are the built-in plugins'. `pkg publish` needs `id:`
  in plugin.yaml and always signs; the registry fetches the owner's
  `https://<domain>/.well-known/did.json` and refuses a package whose
  signature doesn't fit it, so only the domain's key holder can publish under
  it, and refuses a look-alike of another id (case, `-`, `_`, `.` aside).
  Routes and folder layout gain the owner (`/index/<owner>/<name>.json`,
  `PUT /packages/<owner>/<name>`, `GET /owners/<owner>`); the old flat-name
  tables are dropped (002-owners.sql). Registry packages' `requires:` name
  dependencies by full id. `package-check(handle doc)` checks a signature on
  gay-server, and `fetch: [did:web]` lets an app fetch DID documents. A
  registry package's purl is `pkg:gay/<owner>/<name>@<v>?did=...`.

- **Plugin owners and signed packages.** `plugin.yaml` takes `id:
  bogay.dev/trail`, the plugin's full name with its owner's domain, and
  `requires:` may name a plugin by it (a folder of that name with another
  owner's id stops the game). `gay-engine pkg key new|show <domain>` makes
  an Ed25519 signing key (OS keychain, or `GAY_SIGNING_KEY`) and prints the
  `did.json` to publish at `https://<domain>/.well-known/did.json`; `pkg pack
  --sign` (and `pkg publish`, for a plugin with an `id:`) adds
  `.gay/signature.json`. `pkg add` checks the signature against the owner's
  DID document and records `owner` and `key` in `plugins.lock`; `pkg update`
  then refuses an unsigned or other owner's version and warns about a new
  key. See docs/plugins.md, "Owners and signatures".

- **Browser studio** (the REPL page, `web/index.html`, the website's /repl/): every file of a
  game in a tree and tabs with a code editor, the game beside them, the REPL below. Edits
  reach the running game as you type (code reloads keeping the state, scene files as
  `input.scene-edit`, data restarts it) and stay in the browser until reverted; **+ File**
  adds code, scene and data files. **Games** lists every game in `games/`.
- **Studio code intelligence**: the engine's lint underlines problems as you type and lists them
  in a Problems tab; completion, hover help, go to definition (F12 / Ctrl+click, the prelude
  opens read-only) and Format (`gay-engine fmt`), all from the same analyser as the editor's
  Code tool and the LSP.
- **Studio opens .zip files**: a game's folder as a `.zip`, `.gay` or `.tgz` opens as a game of
  its own (read by the engine's archive reader, now in the browser module too), images and sounds
  included. Scene files edited in a game folder that `bundle --web` made reach the game too.
- **Studio copies, folders by URL and zips**: **Make a copy** of a game starts one of your own
  (it keeps its own edits), **Open a folder** opens any game folder by URL (`?open=URL`), and
  **Download .zip** saves the game's files with your edits.
- **Studio bottom panel**: Console (the REPL), Log (the game's log and errors, with places that
  open their lines), Problems, Profiler (start/stop, functions slowest first with links, save the
  report, flame and trace files), Memory (the state's size over time and its largest parts) and
  Frames (each tick's time, spikes and the budget).
- Browser profiler: functions from a hot-reloaded file kept their place (they showed as `engine`).
- **Studio Scene mode**: the scene editor runs in the studio's game pane on the studio's files
  (F6 / **Scene**): it sees the edits made in the code editor, its saves become edits that reach
  the running game, and a scene or effect file opens in it (**Open in Scene**, **VFX graph**).
  The embedded editor (`env.edit.embedded`) has no Code tool. In the browser, `Game.command`
  sends the editor a command and resolves with its reply, as `gay-engine edit --cmd` does.
- **`about` config key**: a sentence or two on the game, for game lists such as the studio's.
  Every game in `games/` has one.
- **SBOM: `gay-engine sbom`.** A CycloneDX 1.6 JSON bill of materials for a
  game: every plugin it loads (its own, built-in and native) with version,
  licence, purl, kind and a SHA-256 of its files, the `.wasm` modules and
  source programs inside them, and GAY Engine with the crates it is built
  from; `dependencies` say who requires what. `--engine` describes the engine
  alone, `--web` the browser module. Bundles carry the game's as
  `sbom.cdx.json`, and releases attach the engine's. The same files give the
  same SBOM. See docs/plugins.md, "SBOM".

- **GitHub releases, package URLs and plugin capabilities.** `pkg add game
  github:someone/gay-trail@v1.2` installs the `.gay` file attached to a GitHub
  release (no `@tag`: the newest), one https download with no git; with a
  registry it is now the usual way to share a plugin, and `git+https://` is
  for branches. **Breaking:** `plugins.lock` is format 2: each package has a
  `purl` (ECMA-427 package URL: `pkg:github/...` with the git tag or release,
  `pkg:gay/...` from a registry, `pkg:generic/...` otherwise), which older
  engines refuse; a format 1 lock still reads and gets purls when next
  written. Built-in and native plugins carry theirs in `engine://notices.yaml`
  and `engine://packages.yaml`. A capability that a loaded plugin's
  `plugin.yaml` requires (`physics`, `audio`, ...) is now checked at startup
  like the game's own, and the error names the plugin. See docs/plugins.md,
  "Packages" and "Package URLs".

- **Scripts**: `gay-engine script FILE.ys [ARGS..]` runs a YS file as a command-line tool:
  `main` gets the arguments (`ARGV`, `ARGS`, `ENV`, `CWD` too), and files, stdin, fetch and
  the server's other asks go through `asks:` blocks; `say`/`out`/`warn` print, `exit(code)`
  sets the status. `gay-engine lint` takes a script file, and the LSP checks a file whose
  first line runs `gay-engine script`. See docs/scripts.md.
- **Scripts run programs and have tests**: `run(argv opts)` and `sh(line opts)` run a
  program to its end (output printed, or `capture`d into the answer; a failing status stops
  the script unless `check` is false), `spawn`, `wait-for` and `kill` start one and go on.
  `gay-engine script --test FILE.ys` runs `FILE.test.yaml`: each test's asks get its
  answers in order, and its exit status, stdout and stderr are checked;
  `--record FILE.ys ARGS..` runs the script for real and adds the run to that file.
- **Lint looks inside asks blocks**: names in `asks:` and `for-asks` bodies are checked in
  gay-server apps too.
- **Plugin names: slash names, `prefix:`, and clashes stop the game.** A
  definition's name may take a `prefix/` (`defn trail/push(t p): ...`,
  `trail/max =: 64`; the one addition to the YS language, in ys-front), and
  plugins name their public functions that way or with `trail-`. A
  plugin.yaml `prefix:` (a name or a list) sets other prefixes; the editor's
  own plugins name theirs and their `ed-<tool>-` hooks. The new lint rule
  `plugin-prefix` warns about a public name in the game's own plugins
  without one, and `pkg publish` refuses such a plugin. **Breaking:** two
  plugins that define the same name now stop the game with an error naming
  both files (it was a warning). See docs/plugins.md, "Names".

- **Servers** (`config` `servers: {hall: "http://localhost:8787"}`): a game names the servers
  it talks to, reads their addresses from `env.servers`, and `--server hall=https://...`
  (desktop) or `?server.hall=https://...` (browser) points one at a deployed copy with no code
  change. Their hosts join the `http` allow-list. See docs/prelude/http.md, "Servers".
- **Website server apps**: the Website workflow (input `servers`) deploys backend/cloud-saves
  and the examples' gloamwell-hall, quillmoot-server and fernreach-post as Workers
  (scripts/website-servers.sh) and lists them in the site's /servers.json for the galleries.
  backend/cloud-saves gets `KEEP_DAYS`, a nightly clean-up for public demo servers.
- **Asks blocks in gay-server apps**: `asks:` writes several asks as lines in order
  (`r =: ask(sql(..))`) instead of nesting a function per ask; a reply on a line of its own
  returns early, and `for-asks`, `each-ask` and `map-asks` go through lists one item at a
  time. `ask(effect)` and `ask-all(effects)` without a function answer inside a block.
  backend/cloud-saves uses them. See docs/server.md, "Asks blocks".
- **Breaking: plugins load in dependency order.** A game's plugins load
  before its `src/*.ys`, each after the plugins its `plugin.yaml` requires
  (ties by name), instead of every file merging by file name; the editor
  (`requires: [plugins/*]`) keeps file-name order. Plugins that require each
  other are an error naming the circle, and a version too old for any plugin
  that asks names all of them. A manifest's `requires:` may name
  capabilities and native plugins. A `kind: source` or `kind: wasm` plugin,
  or a native plugin, loads only when the game's own `requires:` names it; a
  `plugins/` folder named like a capability or native plugin is an error;
  a plugin `pkg` fetched replaces a built-in one only with `override: true`.
  `pkg add` and `pkg update` fetch what a plugin requires from beside it in
  the same source (or the game's registry), `pkg list` shows who requires
  each plugin, and the online `packs` id covers only the plugins the game
  loads. Lint, the LSP and the Code tool read files in the same order. See
  docs/plugins.md, "Load order" and "Dependencies".

- **Breaking: one word, "plugin", and `requires:` turns every plugin on.** Built-in packages
  are now built-in plugins, and the repo's `packages/` folder is `plugins/` (docs:
  `docs/plugins/`). A folder in a game's `plugins/` loads only when config `requires:` names
  it, as built-ins and native plugins already did; a folder no one names gets a warning and
  the new `unused-plugin` lint. `gay-engine pkg add` writes the name into `requires:`. The
  editor's own plugins load with `plugins/*` in its `requires:`. "Package" now means only a
  `.gay` archive and the `pkg` command. See docs/plugins.md, "Turning plugins on".

- **Windows in a browser**: the `window` effect opens a popup there, or a frame on the page
  when the browser blocks popups (or with `?windows=desk`), showing its canvas, with the
  same `input.windows`, `monitors`, `window-closed` and `mouse.window` as the desktop.
  Frames take `decorations`, `always-on-top`, `click-through` and `transparent`, and
  `window-drag` drags them. See docs/game-api.md, "Windows".
- **windows package** (`requires: [windows]`): helpers for games with several windows:
  each window's box on the desktop, the mouse on the desktop, points between the desktop
  and a window, overlaps, shrinking, pushing and following windows, and the `window`
  effects. See docs/plugins/windows.md.
- **Several windows**: the `window` effect opens another window that shows one of the view's
  canvases, and moves, sizes or retitles it (`id: main` places the main window);
  `window-close` closes it. Games that use windows read `input.windows` (each window's
  desktop `xy` and `size` and focus), `input.monitors`, `input.window-moves`,
  `input.window-closed` and `input.mouse.window`. Config `window-moves: true` gives them from
  the first update and runs the game through XWayland on Wayland. `games/portholes` shows
  one world through three windows. See docs/game-api.md, "Windows".
- **Window looks**: config `transparent: true` makes the window see-through where the frame
  is clear (give `background` an alpha below 1; on Windows it presents through
  DirectComposition), `decorations: false` takes the title bar off, `always-on-top: true`
  keeps it above other windows and `click-through: true` passes clicks to what is under it.
  The `window-drag` effect moves a window with no title bar from a mouse press. `shot` of a
  transparent game keeps its alpha. `games/pebble` is a desktop pet made this way. See
  docs/game-api.md, "Window looks".
- **Vertex shaders on meshes**: `defshader-vertex name(pos):` moves a mesh shader's vertices
  before they are drawn (swaying grass, waves, curved space); it shares the `defshader`'s
  params, and its draws are never culled. See docs/drawing.md.
- **`xy` in mesh shaders is the pixel's own place**: it was worked out at the corners and
  blended across, which bent it on surfaces seen at a slant; now `sample(xy / size)` on a
  mesh lines a canvas up with the screen exactly (a portal or mirror view).
- **Render recipes**: docs/drawing.md shows bloom on chosen things, distortion drawn as
  shapes and bloom built from defshaders with `hdr`, `into` and `image`; `games/kiln` puts
  the first three in one scene. `post: bloom` is unchanged (#738).
- **Shaders read images by name**: `image("glow" uv)` in a `defshader` reads a group drawn
  `into` that name, a canvas or an asset (up to 4 a shader), in post passes and on 2D
  shapes, so a post can compose the frame with images drawn apart (#738).
- **Website deploy workflow**: Actions > Website exports `backend/website` and puts it on
  Cloudflare with `wrangler deploy`, from a branch you pick (needs the `CLOUDFLARE_API_TOKEN`
  and `CLOUDFLARE_ACCOUNT_ID` secrets; `dry_run` checks the upload only).
- **Draw a group into an image**: a `group` with `into: name` (or `{name, size}`) draws
  into an image the canvas's size instead of where it stands, with its own posts run over
  it; later commands draw it by name (sprites, tilemaps, mesh textures), as a canvas.
  Glows on chosen things only, masks and trails start here (#738).
- **HDR**: `hdr: true` in `config` draws frames in 16-bit float colour, so colours past
  white (a channel above 1, `blend: add` stacking, shader output) are kept for bloom and
  post shaders, and a new built-in `post: tonemap` (ACES, `exposure` param) rolls them
  back into range. Games without it draw as before (#738).
- **Depth and camera in post shaders**: `depth(uv)` (how far the 3D at a point is),
  `world-at(uv)`, `screen-pos(p)` (where a world point shows, and how far) and `cam-pos`
  in `post` shaders, for fog by distance, glows hidden behind walls and lenses that leave
  what is in front alone. They see the 3D of the group the post is in, else the frame's
  (#738).
- `cam-pos` also works in a `defshader` on meshes, where it is the scene's camera (it
  failed to compile there) (#738).
- **One leaderboard Worker**: the JavaScript `backend/leaderboard` is gone; `backend/ys-leaderboard`
  (the same API, rules and settings, in YS) is the Cloudflare template now, and its `dev.e2e.mjs`
  runs the 42 checks. Keep `rows` to about 1,000 on the Workers free plan, or use
  `backend/server-leaderboard` built for Workers for bigger boards (docs/leaderboard.md).
- **Post effects on part of the frame**: a `post` among a group's own commands now covers
  only that group. The group is drawn into a frame of its own, its posts (bloom too) run over
  it, and the result is drawn where the group stands, so a HUD after it stays sharp. 3D in
  the group uses the `camera3d` and lights given before it. Inside a `canvas`, a post covers
  the canvas (it used to be refused). **Breaking** for a view that put a `post` inside a group
  to cover the whole frame: move it to the top level of the view. `juice-view` does this for
  the posts it is given, so `vfx-view(s "screen")` inside it works as before (#738).
- **Bloom**: `post: bloom` is a built-in post step that makes what is brighter than
  `threshold` glow (`strength`, `radius`). It chains with `defshader` post passes, effect
  files' `post` cues can use it, and a game's own `defshader bloom` still wins (#728).
- **Marks on uneven ground**: `mesh-decal(name [x z] size ground)` makes a mesh for a rune,
  scorch or frost mark whose grid follows the ground's height, with uvs like a `plane`'s so
  the same shader draws on it. `heightfield-height` gives the height of a `mesh-heightfield`
  field at any point, on the drawn triangles (#730).
- **Effects in 3D**: `vfx-play-3d(s name [x y z])` plays a `vfx/` effect file in the 3D scene.
  Its `particles` cues play `3d: true` systems, its `sprite` cues draw as billboards, a cue's
  `at` is `[dx dy dz]` and nested effects follow. Draw them with `vfx-view(s "3d")` among the
  3D commands; `vfx-move-3d` and `particle-play-3d` go with it (#726).
- Colour helpers are about twice as fast: `color-rgba` reads hex with one number parse, and
  `rgba` looks its hex digits up instead of formatting them, so `color-alpha` and
  `color-mix` in a view cost half what they did (#731).
- **More easing curves**: `cubic` and `back` (in, out, in-out) in the prelude's `ease`, and
  everywhere an ease is named (timeline keys, tweens, particle files and effects).
  `out-back` overshoots by about 10% and settles (#727).
- Mesh shaders are built up front: every `defshader` shader's 3D pipelines are made the first
  frame a game draws in 3D, so a shader's first use later doesn't stall that frame (#729).
- **Sung vowels in the synth.** `synth-tone` takes `formant`: a vowel (`a`, `e`, `i`, `o`, `u`)
  or a list the note moves through, for choir pads and chants from a saw (docs/synth.md,
  "Vowels").
- **`defshader` shaders on meshes.** `shader` and `params` work on `mesh`, `billboard`,
  `meshes`, `billboards` and `ribbon`: the shader makes the surface colour, then light and fog
  apply. Mesh shaders also read `world-pos`, `world-normal` and `view-dir`, for rims, dissolves,
  scrolling energy and glowing seams (docs/drawing.md, "Shaders on meshes").
- **3D particle files.** `3d: true` in a `particles/` file moves its particles in x, y and z:
  `sphere`, `shell` and 3D `point`/`box`/`line` positions, circles and rings on the ground,
  velocity cones (`dir`, `spread`), 3D gravity and force, orbit about the vertical. Play one with
  `{particles: name, t, seed, pos: [x y z]}` in a 3D scene: circles draw as spheres, rects as
  cubes, sprites as billboards, lines and trails as ribbons (docs/prelude/particle-file.md).
- **3D ribbons.** `{ribbon: [x y z ...]}` draws a strip through the points that turns to face
  the camera as it bends (or lies across `facing`), with `width`/`widths`, `color`/`colors`, a
  scrolling `texture` (`uv-length` tiles it) and `blend: add`: wind streaks, spiral swirls,
  sword trails and beams without a mesh per frame (docs/3d.md).
- **3D glows: `blend: add` on meshes and billboards.** `mesh`, `billboard`, `meshes`,
  `billboards` and 3D groups take `blend: add`, as 2D commands do: the colour (times its alpha)
  is added to what is behind. Added draws come after the rest of the scene and are depth tested
  without writing depth, so glows overlap in any order and opaque meshes in front still hide
  them (docs/3d.md).
- **YS runs on a register VM: games update about a quarter faster.** ysc compiles each function
  to register ops on its first call instead of walking its expression tree. The example games'
  stress tests update 15% to 40% faster on the desktop and 13% to 27% faster in the browser, with
  the same pictures and states (docs/performance.md, "The register VM"). The tree evaluator stays
  for this release: `GAY_YSC_VM=0`, or `?vm=0` on a browser page, runs it, if a game behaves
  differently on the VM (please file an issue). On the VM a field read (`p.x`) remembers where it found
  the field last, so reads over many entities skip the key search.
- **Faster in the browser: a new allocator.** The web build allocates with talc instead of Rust's default
  wasm allocator: busy games' ticks are 8% to 13% faster in the browser. The module is about 150 KB bigger
  gzipped.
- **Map literals with constant keys are built faster.** `hash-map("x" x "y" y)` and YAML mappings with
  fixed keys skip the per-key lookups: Nightglow's stress tick is 7% faster, Tidecairn's 12%.
- **YS runs faster: operators in place, smaller values.** `a + b`, `- * /`, the comparisons and `p.x`
  are answered in place for numbers (and small maps), and each value is 24 bytes instead of 64. The
  example games' stress tests tick 16% to 31% faster on desktop and 30% to 40% faster in the browser, with
  the same results. `add`/`sub`/`nth` are no longer faster than `+ - p.0` (docs/performance.md).
- **A package registry you can run.** The gay-server `registry` package serves what `gay-engine
  pkg` asks a registry for (index, search, files, publish, yanks, owners), on gay-server or
  Cloudflare Workers; `backend/registry` is a whole app with accounts and API tokens. The server
  checks each `.gay` as `pkg` does (`package-check(handle)`, a new blob ask), the first publisher
  owns a name, and a version is published once.
- **Package registries.** `gay-engine pkg add <game> reg:trail@^1.2` takes the newest version
  that fits from a registry (`--registry`, `GAY_REGISTRY` or `registry:` in the game's
  `plugins.yaml`), checks it against the registry's hash, and adds what it `requires` from the same
  registry. Ranges follow Cargo (`^`, `~`, `>=`, exact). `pkg update` follows the range; `pkg
  install` needs only the lock. `pkg search`, `pkg publish` (to an https registry with a token from
  `pkg login` or `GAY_REGISTRY_TOKEN`, or to a folder) and `pkg login` are new.
- **gay-server backups and JSON logs.** `gay-server db backup <app> out.sqlite` copies an app's
  database consistently while the server runs; `gay-server db restore <app> in.sqlite` checks a copy
  and puts it in place (keeping the old one as `<db>.old`), and refuses while a server has the
  database open. `gay-server run --log json` writes one JSON object per request (time, id, method,
  path, status, ms, asks, bytes, and the app's log lines for it); on Workers, `GAY_LOG = "json"`
  logs the same object for Workers Logs.
- **Files in gay-server: blobs.** `blob-put(key handle)` keeps an upload (`blob-put-text` keeps text),
  `blob-head`, `blob-list` (pages), `blob-delete`, `blob-text`, and `blob-read(key start end)` /
  `upload-read(handle start end)` read a byte range as base64 without the whole file entering YS.
  `blob-reply(key)` sends a stored file with an ETag (its sha256), 304s and Range requests (206/416).
  Natively a folder (`blobs:` in app.yaml, `.data/blobs` by default) plus a `_blobs` table; on Workers
  an R2 bucket bound as `BLOBS`. Works in `gay-server test --db`.
- **glTF morph targets.** Animated meshes play their clips' morph target weights, and a `mesh`
  command's `morph: {Angry: 1}` sets targets by name (with or without `anim`), so RobotExpressive's
  face can frown. The mesh pick answers `morphs`, the target names. Scene mesh looks pass `morph` on.
- **`end` events for mesh clips played once.** A scene mesh look with `loop: false` now sends
  `{"id" id "name" "end" "clip" name}` from `scene-animate` when its glTF clip finishes, as timeline
  clips do. The lengths come from the engine: return `scene-mesh-picks(s)` from update and call
  `scene-take-picks(s in.picks)` (each mesh file is asked once).
- **Uploads in gay-server.** A body that isn't text (`image/png`, `application/octet-stream`, ...), or
  any body on a route marked `{upload: true}` (`[PUT, /files/:name, save, {upload: true}]`), reaches
  the app as `req.upload`: `{size type sha256 handle}`, never the bytes. `multipart/form-data` forms
  give their text fields as `req.body` and their files as `req.files`. New `limits.upload-mb` (10);
  `body-kb` stays the limit for text. Test files send uploads with `upload: {file: fixtures/a.png}`
  (or `base64:`/`text:`) and forms with `files:`. Native and Workers. **Breaking**: a binary body
  used to arrive as `req.text`; send it as `text/plain` to keep that.
- **Scene children on bones.** `bone: Palm2.R` on a child entity hangs it (and its subtree) on that
  node of its parent's mesh look: it draws in the mesh's `attach`, so a sword or a hat follows every
  clip and blend. For game logic, `scene-mesh-picks(s)` asks the engine where the bones are and
  `scene-take-picks(s in.picks)` keeps the answers, so `scene-posed`, `scene-world-all` and
  `scene-follow-bodies` put those children on their bones too.
- **A lobby to watch games in.** `lobby-new({"watch" "only"})`: choosing any room, open seats or not,
  watches it, the name field's button is Watch, and rooms can't be opened from it. The net-me docs
  now say it reads 0 on a spectator (check `net-watching?` first).
- **Sign in with any OpenID Connect provider.** The auth package's built-in `oidc` provider takes an
  issuer URL (`OIDC_ISSUER`, `OIDC_CLIENT_ID`, `OIDC_CLIENT_SECRET`), and `auth-oidc(issuer prefix)` adds
  more: endpoints from discovery, a nonce, `client_secret_post` or `_basic`, and the user from the ID token,
  whose claims and signature (RS256, ES256 or EdDSA against the provider's JWKS) the new `id-token` ask
  checks. New `base64-encode` helper (docs/plugins/auth.md).
- **`static-headers:` in gay-server's app.yaml.** More headers on every static file, such as
  `access-control-allow-origin: "*"` so a browser game on another origin can load the folder's
  pictures with `http-image` (static files are sent before the routes, so `cors` middleware never
  ran for them). `gay-server build --target workers` writes it, and `static-cache`, to
  `public/_headers`.
- **Save a canvas as a PNG.** An fs `write` or `save-as` takes `"canvas" name` in place of text:
  the canvas's pixels, as last drawn, read back from the GPU and written as a PNG (desktop and browser).
  Helpers `fs-write-canvas(id path canvas)` and `fs-save-canvas(id name canvas)`; Easel saves its
  picture with `s`.
- **Per-clip `loop` in mesh blends.** An `anim` blend item takes a fourth value, `true` or `false`:
  `[[Walking, t, 0.7], [Punch, t2, 0.3, false]]` wraps the walk and holds the punch's last frame.
  Items without it take the command's `loop`.
- **Mesh picks without a GPU.** `{"pick" "mesh"}` is answered by reading the file when there is no
  GPU, the same answer the renderer gives (it was an error), and the new `test-picks(s effects)`
  test helper answers a step's pick effects (mesh and point picks) for the next `test-input`.
- **Accounts for gay-server apps.** New server packages `session` (sessions on kv behind an HttpOnly
  cookie, `need-account`, sign out everywhere, CSRF middleware), `rate-limit` (fixed windows on the new
  atomic `kv-add`) and `auth` (names and passwords, sign in with GitHub using OAuth state and PKCE,
  linking, API tokens, link codes for games, with its own tables). Under them: `req.cookies`, list header
  values (several `set-cookie`), `later(answer effect)` for work after the reply, `fetch` form bodies,
  `--fetch-also`, `password-hash`/`password-check` (argon2id natively, PBKDF2 on Workers), sha256 as
  base64url, and migrations shipped by packages. `backend/level-hub` is the example, and
  `packages/auth/fake-github` stands in for GitHub in tests (docs/plugins/auth.md).
- **Attach things to bones.** A `mesh` command takes `attach: {node: [commands]}`: the commands draw
  where that node of the posed glTF file is, so a sword or a hat follows the hand or head through
  every clip and blend (scene mesh looks pass it through too). `{"pick" "mesh"}` now answers the
  file's `nodes`, and with `"joints" [names]` plus `anim`/`time` it gives those nodes' matrices at
  that pose, for hitboxes on bones.
- **Scene mesh looks play their glTF clips.** A look `{mesh: robot, anim: Idle}` now draws the mesh
  posed by its file's clip at the entity's `anim` player time (`scene-animate` moves it), instead of
  looking the clip up in `animations/`. `scene-anim-play(s id "Walking")` switches it, and with
  `fade: 0.2` on the look the switch blends from the old clip over 0.2 s. `loop: false` and blend lists
  pass through to the `mesh` command. A non-looping mesh clip sends no `end` event (the prelude does
  not know its length; ask with `{"pick" "mesh"}`).
- **SDF glows no longer show a box.** A `glow` in `sdf-draw` (and `sdf-shade`) now fades to 0 at
  4 x glow, where the drawn rect ends, instead of stopping at about 1% there, which showed as a lit
  rectangle on dark backgrounds ([#637](https://github.com/Bogay/ysengine/issues/637)). Glows are a
  touch dimmer in their far tail; no `pad` workaround is needed.
- **`gay-server lint <app>`** checks a server app's YS with `gay-engine lint`'s rules against the server
  prelude and the packages `app.yaml` requires, so server names such as `html`, `redirect` and
  `content-file` are no longer "unknown". `gay-engine lint` refuses a folder with an `app.yaml` and
  points there (#640).
- A `pick` effect returned from `init` is now answered in the first update's `input.picks`, on the
  desktop, in `shot` and in the browser; it was dropped before ([#670](https://github.com/Bogay/ysengine/issues/670)).
- **`at` on sound-stop and voice steers** ([#641](https://github.com/Bogay/ysengine/issues/641)). `"at"`
  now times the effects that change a playing sound, on the same delayed clock as the sounds it starts:
  `{"sound-stop" "note" "fade" 0.05 "at" 0.0125}` begins the fade 12.5 ms into the tick, a voice steered
  with `"at"` changes its volume (and starts its `fade` ramp), pitch and pan then, and another sound under
  a playing voice's id stops the old one when the new one starts. So a sequencer can start, glide and
  release its notes on one clock and need not copy the engine's 50 ms latency. `stop-sound(id fade at)`
  takes it too. Desktop and browser (Web Audio scheduled values). Steers without `"at"` still act at once.
  A voice stopped before its `"at"` start no longer plays a few milliseconds.
- **Blender import**. The editor's new `blender-import` tool exports a `.blend` in the game's folder to
  glTF (`blender/robot.blend` to `assets/robot.glb`) by running Blender in the background, each action
  an animation; **Watch** exports again each time Blender saves it, and the view draws the new model.
  Commands `blender-find`, `blender-info` and `blender-import` do the same for agents. Blender 4.0 or
  newer is found from `$BLENDER`, `PATH` or where its installers put it; without one the panel says how
  to get it. It runs through a new native plugin, `blender`, whose source does the work off the
  editor's thread, inside the edited folder only; the editor now runs its sources (`edit` and
  `edit --cmd`). A native plugin's source can now be given the game's folder
  (`NativePlugin::source_in`). See [docs/blender.md](docs/blender.md).
- **Editor Movie button.** While the game plays in the editor, **Movie** renders what you played
  since Play into `movies/<scene>-<n>.mp4` in the game's folder, frame by frame with its sound, as
  `gay-engine movie` does, while the game plays on. Games that host games get it as
  `host-movie(id out opts)` and `host-movie-of(in id)`. A movie never overwrites one already there.
- **A synth plugin: sound from numbers** ([#476](https://github.com/Bogay/ysengine/issues/476)).
  `requires: [synth]` gives sfxr-style one-shot effects from a few parameters (`synth-sfx`, with
  `synth-preset("coin" 3)` and kinds laser, explosion, powerup, hit, jump, blip, kick, snare, hat and
  random, and `synth-mutate` for a cousin of a sound), notes for instruments (`synth-tone`: sine, square,
  saw, triangle or noise, ADSR envelope, unison and detune, FM, a resonant low-pass filter with an
  envelope sweep, glide, vibrato; `"A4"` or MIDI numbers), and `synth-mix` and `synth-echo`. Each gives
  samples for `make-sound`, so they play on the desktop and in the browser like files. The same parameters
  give the same samples everywhere. `games/sfxlab` shows them, and [docs/synth.md](docs/synth.md) lists
  every parameter.
- **`movie --scale` draws sharp.** `gay-engine movie --scale 3` now draws each frame three times as
  big, as `shot --scale` does (text, shapes and 3D at full resolution), instead of stretching the
  game-size picture.
- **`movie` has sound.** `gay-engine movie` mixes the game's `sound` and `music` effects offline,
  in step with the frames rather than in real time, so each sound starts on the frame of the update
  that played it (`at` is exact too). A video (`.mp4`, `.webm`, ...) gets a sound track; PNG frames get
  `audio.wav` (48 kHz stereo) beside them. A GIF has no sound; `--mute` leaves it out.
- **Animated glTF meshes**. A `mesh` draw with `anim: Walking` and `time: 0.4` poses a glTF file at that
  time of that clip: node channels (translation, rotation, scale; STEP, LINEAR and CUBICSPLINE) and
  skins (`JOINTS_0`/`WEIGHTS_0`). `anim: [[Walking 0.4 0.75] [Running 0.1 0.25]]` blends up to 8 clips by
  weight, and `loop: false` stops times at a clip's end instead of wrapping. `{"pick" "mesh" "mesh" name}`
  answers the clips' lengths and the mesh's bounds. Skinning runs on the CPU (about 0.1 ms for a
  7,000-vertex character), the same on the desktop, WebGPU and WebGL2; poses drawn again are not
  skinned again. A skinned file without `anim` now draws its bind pose (before, the skinned node's own
  transform moved it, which glTF says to ignore). Morph targets are not played. See
  [Animated meshes](docs/3d.md#animated-meshes).
- **WebAssembly plugins** ([#489](https://github.com/Bogay/ysengine/issues/489)). A plugin whose
  plugin.yaml says `kind: wasm` is a WebAssembly module (`<name>.wasm`, or `module:`) whose
  `functions:` YS calls as `<plugin>-<function>` (`_` becomes `-`): `functions: [fbm, grid_near]` in
  plugins/noise gives `noise-fbm` and `noise-grid-near`. Same answers on the desktop and in the browser
  (the engine runs modules with wasmi, about 0.3 MB more gzipped wasm in the browser). A module may
  import nothing, so it can't reach files, the network, the clock or randomness; endless loops stop at
  the usual time limit, and its memory is capped at 64 MB. Numbers-only functions are called
  straight; others take and give YS data in a small byte format. On the desktop, changing the .wasm
  is a hot reload that keeps the state (the browser loads modules when the game loads). Plugin
  functions must not keep state between calls (rollback and time travel call them again):
  `gay-engine test` calls each twice and fails on a different second answer. Lint
  and completion know their names and arguments, `gay-engine pkg` packs the module, bundles ship it.
  A function named like one the game already has is an error. In Rust, `gay_guest_abi::plugin!`
  writes the glue for functions of data. See [docs/plugins.md](docs/plugins.md#webassembly-plugins)
  and `games/terrace`, whose `terra` plugin is Rust.

- **`games/rig` shows rigs in motion.** The tank gets an arm that reaches for the gem under the
  mouse with `scene-ik`, X plays a `bash` clip whose `target:` tracks swing the arm (on top of
  its IK pose) and ram the plow into crates, and a shot that hits the rival flashes its `tint`
  red, turret and wheels too. The turret aims with `scene-ik` as well.

- **2D inverse kinematics in the prelude** (`ik`, [docs/prelude/ik.md](docs/prelude/ik.md)).
  `ik-two-bone` solves an arm or a leg with the elbow or knee on the side you pick (`bend` 1 or -1)
  and points it straight at a target out of reach; `ik-chain` moves a longer chain (a tail, a
  tentacle) with FABRIK; `scene-ik(s ids target)` poses parent and child entities with either, so a
  rig from a scene or a prefab reaches for the mouse in one line. Only arithmetic and det trig, so it
  is safe in rollback and lockstep games.

- **Spectators** ([#485](https://github.com/Bogay/ysengine/issues/485)). `gay-engine run <game> --net URL --watch`
  (or `play.html?net=URL&watch=1`) watches a room's game without a seat: before it starts or in the
  middle, in rooms with fixed or open seats, lockstep or rollback. A spectator replays the room's
  log to catch up, then runs every tick the players run; the players never wait for them or hear
  of them. On a spectator's machine `env.net` has `watching: true` and no `me`, and
  `net-watching?(env)` says so. Both relays (`gay-engine serve` and the Cloudflare Worker) take up
  to 32 per room. A spectator needs a relay this new: an older one says so instead of seating them.
  The lobby lists rooms to watch too: `lobby-list({"watch" true})` (the `list` message's `watch: true`)
  adds full and playing rooms, marked `full`, and `lobby-watch(room)` watches one. The ready-made
  lobby screen lists them with `watch` and watches the one you choose; Escape goes back to the lobby.

- **Images over HTTP** ([#470](https://github.com/Bogay/ysengine/issues/470)). An `http` GET with
  `"as" "image" "name" n` (prelude `http-image(id url name)`) answers with a picture instead of a body:
  the engine decodes the PNG or JPEG off the game thread, and `sprite`, `sprites`, a tilemap `sheet`, a
  mesh `texture` and a `billboard` draw it by `n` from the update that gets the answer
  (`{"ok" true "status" 200 "image" n "size" [w h]}`). Up to 8 MB; `{"image-drop" n}` forgets one, so a
  tile cache stays bounded. Desktop and browser. Replays, `shot` and `movie` fetch nothing and draw a
  grey checkerboard of the recorded size instead. JPEG decoding adds about 220 KB to the browser's wasm.

- **Canvases: draw into an image at run time** ([#409](https://github.com/Bogay/ysengine/issues/409)). A
  `canvas: name` command draws its `draw` commands into an image of `size` pixels that `sprite`,
  `sprites`, a tilemap `sheet`, a mesh `texture` and a `billboard` can name like a PNG, on the desktop
  and in the browser. It is drawn again only when what it holds changes. New sample `games/easel`.
  Alpha blending now builds up alpha as "over" does, so soft edges no longer leave a partly clear
  pixel in an opaque frame (`shot` PNGs and `post` passes were a little see-through there).

- **The project website: `backend/website`.** A gay-server app with a home page and the repo's
  `docs/` and README as pages, exported as a static site with `gay-server export backend/website`.
  Links between docs become links between pages and the docs' pictures come along; `scripts/check.sh`
  exports it, so a broken link between docs fails the check.

- **gay-server: `content:` folders leave pictures out, and export ignores links in code.** A
  `content:` folder may hold PNGs, sounds, videos and fonts beside its text (a docs folder with
  its pictures); they are skipped instead of stopping the app as "not UTF-8". `gay-server export`
  only follows `href` and `src` inside tags, so a page showing `<a href="...">` in a code block
  no longer reports a broken link.

- **Text fields open Steam's on-screen keyboard on a Steam Deck.** In Game Mode, tapping a
  `ui-text-field` or `ui-text-area`, or pressing pad-a on it, opens Steam's keyboard, and leaving the
  field closes it, so a name entry no longer needs Steam+X. The widgets send a new
  `{"screen-keyboard" true}` effect, which the desktop engine turns into `steam://open/keyboard`
  under Steam's gamepad UI (no Steamworks needed) and ignores elsewhere.
  `GAY_ENGINE_SCREEN_KEYBOARD=steam` or `off` overrides the check.

- **Editor: Full bright shades faces by direction.** The 3D tool's Full bright lit everything with
  one grey sun, so a white box's top matched the floor and boxes read as hollow. Each face now gets a
  grey by which way it turns (up lightest, then x, z, down) and is lighter higher up, so boxes read
  solid. Editor view only (a viewport's `full-bright`); games are drawn as before.

- **`gay-engine edit` no longer warns about the editor itself** ([#646](https://github.com/Bogay/ysengine/issues/646)).
  The built-in editor's config said `engine: "0.2"`, so every `edit` printed "this game was made
  for GAY Engine 0.2" even for a game made for 0.3. It now names the engine it ships with, and a
  release bumps it with the built-in plugins.

- **Editor: the game in the view gets `env.edit`** ([#645](https://github.com/Bogay/ysengine/issues/645)). On the
  desktop, a hosted game's restart dropped `edit` and `input`, so a game in the editor never saw
  `env.edit` (the scene open in the editor) or the Input tool's unsaved `input.yaml` as `env.input`.
  A game that opens on a title can now start in the scene being edited, as docs/editor.md says.

- **Steam Input no longer shows one pad twice.** The desktop engine hides the pads listed in
  `SDL_GAMECONTROLLER_IGNORE_DEVICES` (and those left out of `..._EXCEPT`), which Steam sets to
  the controllers it stands in for, so on a Steam Deck or with a pad configured in Steam
  `input.pads` has Steam's virtual pad only, not also the real one. Local multiplayer and
  "press A to join" screens counted the real pad as a second player before.

- **Editor: the 3D tool's Cut above y and Full bright** ([#406](https://github.com/Bogay/ysengine/issues/406)). A
  View row over the inspector in the 3D tool: Cut above y hides the level's 3D above a height (per pixel,
  so walls through the cut show their lower part; meshes wholly above it are not picked), so a ceiling no
  longer hides an indoor level; Full bright draws the scene with `color` tints white, a plain grey sun and
  no point lights or fog, so a dark game is visible. Editor view only, for the session; also
  `{cmd: view-3d, cut, cut-y, bright}`. They are the new `cut-y` and `full-bright` options of a host's
  `viewport` (desktop and browser); games draw the very same pixels.

- **Pad B closes UI popups.** `ui-binds` has a `cancel` action (escape, `pad-b`), and popup menus,
  dropdowns, the colour picker, modals (which emit `"cancel"`), drags and number typing use it
  instead of the escape key alone, so a menu opened with the pad can be closed with it (Steam Deck,
  couch play). A game that binds `cancel` through `ui-new`'s `"binds"` changes it for all of them.

- **`bundle --engine FILE` ships another gay-engine binary.** A desktop bundle can carry the release
  binary for another system (Windows, macOS, Linux) instead of the one bundling, so one machine
  bundles for all three, or a Linux binary built against an older glibc, so the bundle starts on
  SteamOS and older distributions. It must be the same version. For Linux binaries `bundle` now
  prints the oldest glibc they start on, and says when that is newer than the release build's.

- **3D: point lights and fog** ([#403](https://github.com/Bogay/ysengine/issues/403)). A `light3d` with
  `pos: [x y z]` is a point light, with `color`, `range` (default 5) and `energy` (default 1), lit per pixel
  like the sun with a smooth `(1 - d / range)^2` fall-off; enclosing 3D groups move it. A scene lights with up
  to 8, the nearest to the camera. `fog: {color, near, far}` on `camera3d` fades meshes and billboards
  (lit or unlit) into `color` with their distance from the camera. A `light3d` without `pos` is the sun
  as before, and scenes without point lights or fog draw the very same pixels. Desktop, WebGPU and
  WebGL2. See [Point lights and fog](docs/3d.md#point-lights-and-fog) and `games/lamps`.

- **The README is an overview now; the reference is in `docs/`** (#705). README.md went from
  1,865 lines to a short overview (quick start, what's in it, commands, docs index). Its sections
  moved unchanged to `docs/game-api.md`, `docs/drawing.md`, `docs/3d.md`, `docs/physics.md`,
  `docs/commands.md` and `docs/sharing.md`, so every anchor keeps its name; notes for coding
  agents are in AGENTS.md.
- **Fuzzing covers plugins** (#694). Three new input kinds, each with a fuzz target and a case:
  `plugin-call` (calls into the compiled-in native plugins, feeding answers back into later
  calls), `wasm-module` (bytes loaded as a `kind: wasm` plugin, each export called) and
  `wasm-answer` (guest ABI values round-trip). See fuzz/README.md.
- **A quicker `scripts/check.sh`** (#712). The game test files run in parallel (114 s to 30 s),
  and the Rust tests are one `cargo test --workspace` call with every crate's features together;
  the per-crate loop runs only with `--full`. The quick check's Rust tests take about 8 minutes
  instead of 17.

## 0.3.0 (2026-12-05)

- **3D: `meshes` and `billboards` batches, frustum culling, opaque meshes drawn near to far** ([#404](https://github.com/Bogay/ysengine/issues/404), [#553](https://github.com/Bogay/ysengine/issues/553)).
  `{meshes: [x y z ...], mesh: name}` draws many copies of one mesh from a flat list of positions, with
  optional per-item `rots` (a yaw, `[x y z]` or a quaternion each), `scales` and `colors`; `{billboards:
  [x y z ...], billboard: image}` does the same for billboards, with per-item `ws`, `hs`, `colors` and
  `regions`. Each draws as one instanced call and looks exactly like the single commands. The engine now
  skips every mesh and billboard whose bounding box is wholly outside the camera's view (behind it, beside
  it or past `far`), so games need not cull in YS; picking is unchanged. Opaque meshes draw nearest first
  so the depth test skips hidden pixels, and see-through meshes (alpha in `color` or the mesh's colours, or
  a half-clear texture) now draw after the opaque ones, in command order. In a scene of 330 billboards
  and 200 meshes round a track, culling left about 150 of the 531 to draw and the batches turned them
  into 4 draw calls. See [Many objects](docs/3d.md#many-objects).

- **tui: `scroll: cursor` for text fields.** A paragraph with a `cursor` can take `scroll: cursor`
  to scroll just enough to keep the cursor in its box, counted in cells and never into half a
  wide character, so CJK notes scroll right. `games/terminal`'s note field uses it (it used to
  scroll by characters and lose the cursor with CJK text).

- **Editor: children moved by a parent's clip are boxed where they are drawn.** A child that a
  `target:` track of its parent's timeline clip moves now has its selection box, dot and pick
  spot where the game draws it, while the Timeline panel previews the parent and at the parent's
  own anim time.

- **The lobby hides rooms with other packages.** A game with packages sends its package id in the
  lobby's `list` as well, and the relay leaves out rooms that play with another `plugins.lock`
  (joining them is refused anyway). Rooms and players without packages see each other as before.

- **Open seats: players join and leave a game while it runs** ([#485](https://github.com/Bogay/ysengine/issues/485)).
  A game with `seats: open` (and `max-players`) in its `config()` plays in rooms that start with
  one player, take newcomers up to the limit while they play, and go on when someone leaves.
  A newcomer catches up from the room's log as a rejoining player does; each join and leave
  lands on a tick the relay picks, so every machine runs it the same way (`input.joined`,
  `input.left`, null for an empty seat in `input.players`). New net helpers `net-seated`,
  `net-here?`, `net-joined`, `net-left`, `net-roster`, `net-open?`; `lobby-leave(p)` sends one
  player back; the lobby lists started open rooms with a free seat. Both relays (`gay-engine
  serve` and the Worker) and both clients support it; open rooms play over the WebSocket only.
  A player may also send `leave` to free their seat at once. Example: `games/campfire`. See
  [docs/multiplayer.md](docs/multiplayer.md#open-seats).
- **Fix: the Cloudflare relay builds again** (its Cargo.toml lacked `serde`, which the shared
  `src/load.rs` now uses).
- **The browser editor's Code tool knows the built-in packages a game requires**: a game with
  `requires: [hex]` no longer shows `unknown name` for every hex function there, and a built-in
  package's `lint.yaml` and `lint/*.ys` rules apply in the browser as on the desktop.
- **Lint: `unknown-effect`** warns about a map handed to `fx` that has no key the engine reads
  as an effect, with the nearest one: `fx(s {"soudn" "hit"})` → did you mean `sound`. The effect
  keys are listed in `crates/ysc-host/src/effects.rs`, checked against the README's table. See
  [docs/lint.md](docs/lint.md).
- **Parent and child entities: inherited tint and timeline targets.** An entity's `tint` multiplies the
  colours of its looks and its whole subtree's ([#612](https://github.com/Bogay/ysengine/pull/612)). A
  timeline track with `target: <id>` in a clip played on an entity moves a descendant instead (a prefab
  child by its name in the prefab), so one clip on a tank recoils its turret; the values are posed, not
  stored, and the nearest ancestor's clip wins. `tl-apply-target`, `tl-targets?`; `scene-check` lists
  targets that aren't below the player. See [docs/prelude/scene.md](docs/prelude/scene.md#timeline-targets).
- **Fix and Fix all in the editor's Code tool**: the strip under the code has a Fix button (or
  mod+.) for the lint's rewrite of the problem on the cursor's line, and Fix all by the Problems
  title makes every fix in the file that keeps its meaning, as `gay-engine lint --fix` does. See
  [docs/editor.md](docs/editor.md).
- **Lint: `duplicate-ui-id`** warns when two ui widgets get the same literal id where one frame
  calls both (`ui-button(ui "ok" ...)` twice in a `view`, or once in the fn a `reduce` calls for each item), so they would share focus, clicks and
  value. Branches of an `if`, `cond` or `case` don't count against each other, and ids made with
  `str(...)` are not checked. See [docs/lint.md](docs/lint.md).
- **`gay-server export`: an app as a static site.** Every page is requested from the app and written as a
  file (`/` is `index.html`, `/about` is `about.html`, `/docs/` is `docs/index.html`), starting from main.ys's
  `export-paths()` (or `/`) and following the links and assets in the HTML; the `static:` folder is copied.
  Broken links are reported with the page they are on, and export fails. `backend/docs-site` is a
  documentation site from Markdown pages and templates in `content/`. See
  [docs/server.md](docs/server.md#static-export).

- **gay-server: content and static files.** app.yaml `content: [content]` reads folders of text when the
  app loads (`content-file("content/guide.md")`, `content-paths("content/docs/")`), and `static: public`
  serves a folder's files before the routes, with their type, an ETag (304s) and `cache-control`
  (`static-cache`). `gay-server test` serves them too; as a Worker, content goes into app.js and the
  static folder into Cloudflare's static assets. `backend/pages` reads `/about` from `content/about.md`.
  See [docs/server.md](docs/server.md#content-and-static-files).

- **Markdown web pages, and Markdown in gay-server.** The markdown plugin has `md-page(text opts?)`:
  `{"html" "meta" "title" "summary" "outline"}` with an id on every heading (the outline's ids, so a
  table of contents links to them), the front matter's text, and `"md-links"` to point links to `.md`
  files at the pages made from them. HTML in the text shows as text and `javascript:` links are emptied
  unless `{"raw-html" true}`. gay-server apps can now say `requires: [markdown]` (any native plugin's
  name) and have `yaml/load` for front matter; `/about` in `backend/pages` uses them. Heading ids from
  `md-parse` and `md-outline` are now unique in a document (`setup`, `setup-1`), as GitHub makes them.
  See [docs/markdown.md](docs/markdown.md#web-pages).

- **Shadows for 2D lights** ([#241](https://github.com/Bogay/ysengine/issues/241)). `occluder: true` on a
  shape, sprite, `sprites` or `tilemap` in a lit group blocks its group's lights: its own body stays lit and
  its shadow starts at its far side (open lines block from both sides; touching tiles make one outline).
  `light2d` takes `shadows: false` (shine through) and `penumbra` (the lamp's width in pixels, for soft edges).
  Scene files take `occluder` on shape and sprite looks and tilemap layers and `shadows`/`penumbra` on light
  looks; the editor's inspector has Occluder, Penumbra and Casts shadows. `games/umbra` shows it. Lit groups
  without occluders draw as before.

- **Cloud saves: the `cloud-save` package and `backend/cloud-saves`.** `requires: [cloud-save]`,
  `cloud-save-start(s env {"url" .. "game" ..})` and `cloud-save-game(s data slot)` keep save slots
  on a server as well as on the machine: saved here at once, sent once they settle, pulled at start.
  Accounts are tokens kept as http secrets; `cloud-save-link-code` and `cloud-save-link` sign in a
  second device with a short code. Every slot has a version, so two machines that changed it apart
  get a `"conflict"` event (or `"on-conflict"` `"local"` / `"cloud"`). The server is a gay-server app,
  `backend/cloud-saves`; `games/keepsake` uses both. See
  [docs/packages/cloud-save.md](docs/packages/cloud-save.md).

- **A credits screen: the `credits` package.** `requires: [credits]` and
  `credits-view(ui id r value)` list everything the game ships with, beside the selected entry's
  licence and full text: the game's own credits (`"own"`), its packages that name a licence (with
  their `license_file`), GAY Engine, the native plugins and every crate and asset in
  `engine://notices.yaml` (which now also has `engine:`, the engine's own licence). The editor's Aa
  menu shows the same under **Third-party notices**, and `games/widgets` has a Credits page. See
  [docs/packages/credits.md](docs/packages/credits.md).

- **Notices list native plugins, and an app's own.** `gay-engine licenses`, bundles'
  `THIRD_PARTY_NOTICES` and `engine://notices.yaml` list the native plugins compiled in (`plugins:`,
  with version, licence and notice). An engine or browser module built with an app's plugins
  (`GAY_PLUGINS`) makes its notices while it builds, so those plugins' crates are listed too. See
  [README.md](docs/notices.md#third-party-notices).

- **2D signed distance field shapes: the `sdf` package.** `requires: [sdf]` adds shapes as data
  (`["smooth-union" 12 ["circle" 30] ["move" 40 0 ["box" 50 30]]]`: circles, boxes, segments and triangles,
  moved, turned, scaled, rounded and ringed, joined with union, intersect and subtract, plain or smooth).
  `sdf-define(name shape)` makes a shader for a shape's structure at load; `sdf-draw(name shape opts)` draws
  any shape of that structure with a fill, an outline and a glow, its numbers sent as params; and
  `sdf-distance`, `sdf-inside?` and `sdf-bounds` measure the same data on the CPU, for hit tests that match
  the pixels. The shader helpers (`sdf-circle`, `sdf-box`, `sdf-smin`, ...) work in any `defshader`.
  See [docs/packages/sdf.md](docs/packages/sdf.md) and `games/putty`.

- **Shaders: helper functions, loops, and vector and array parameters.** `defshader-fn name(args): body`
  defines a helper any shader can call (inlined at each call, so it works on floats and vectors alike).
  `reduce(fn([acc i] ...) start range(n))` in a shader is a loop of a fixed count (at most 1024); at the end
  of its body `if`/`cond` run only the branch taken and `reduced(x)` stops the loop, so a shader can raymarch
  a 3D signed distance field (`games/lava`). `name =: param(vec2)`/`vec3`/`vec4` declares a vector parameter
  and `param(vec4 8)` or `param(float 8)` an array one, given as lists in `params:` and indexed with
  `xs.0`, `xs.$i` or `get(xs i)`. A shader's parameters now share 56 floats instead of 8 (float params work
  as before). See the README's "Helper functions and loops".

- **Plugins say their licence.** Native plugins give a `version`, an SPDX `license` and `notice` text
  (all optional on `gay_plugin::NativePlugin`; the engine's own give their crate's), which
  `plugin-info(name)` returns with `kind: native`; `native-plugins()` lists them. A plugin.yaml can name
  its licence text with `license_file:` (a file in its folder, which `pkg pack` and `pkg add` check is
  there), and `license` and `repository` must be text. See
  [docs/plugins.md](docs/plugins.md#the-manifest).

- **htmx in gay-server.** The server prelude reads htmx's request headers (`htmx?(req)`, `htmx-target`)
  and sets the ones it acts on (`htmx-trigger`, `htmx-retarget`, `htmx-reswap`, `htmx-push-url`,
  `htmx-redirect`, `htmx-refresh`); `htmx-view(req page part)` answers htmx with the part and others with
  the page. The html package takes `name?=expr` for an attribute that is there only when expr is true
  (`input(type=checkbox checked?=t.done)`). `backend/htmx-todo` is a todo list that updates in place. See
  [docs/server.md](docs/server.md#htmx).

- **HTML as YAML data: the `html` package.** `requires: [html]` (which loads `template` too) writes HTML
  Pug-style: keys are elements (`div.card#main(href=/x hx-post=/like)`), values are their content, and
  text and attributes are escaped. `html-string(tree)` renders data built in code; `html-render(tree data
  opts)` treats the tree as a template, where strings hold `{{ }}` tags and keys can be `if`, `else`,
  `each x in xs`, `with`, `include card title="New"`, `extends layout` and `block name`;
  `html-render-block` renders one block alone. Values are escaped with `html-escape` unless opts says
  otherwise. Also in gay-server apps (`requires: [html]`). See [docs/packages/html.md](docs/packages/html.md).

- **3D: repeating and scrolling textures on meshes and billboards** ([#549](https://github.com/Bogay/ysengine/issues/549)).
  `repeat: true | x | y` and `offset: [u v]` on `mesh` and `billboard`, spelled as on a sprite: with
  `repeat` uvs outside 0..1 wrap around the image instead of taking its edge pixels, so tiled ground is one
  mesh with uvs 0..n rather than four vertices a tile; `offset` (image pixels) moves the image across the
  mesh, for scrolling water. `mesh-heightfield` takes an optional `uv-scale` (a number or `[u v]`) so its
  uvs run 0..uv-scale. An atlas `region` can't repeat: a draw with both is drawn without `repeat` and
  reports an error. Draws without them look as before.

- **Text templates: the `template` package.** `requires: [template]` adds `template-render(t data opts)`:
  `{{ value | filter }}` tags, `{{#if}}`/`{{else if}}`/`{{#unless}}`, `{{#each xs as x, i}}`, `{{#with}}`,
  partials with locals (`{{> card title="New"}}`), layouts (`{{#extends layout}}` with `{{#block}}`s),
  `template-render-block` for one block alone (an htmx-style fragment), and an `"escape"` hook for values.
  Block tags on their own lines leave no blank lines. gay-server apps load built-in packages with a new
  app.yaml `requires:` key; `backend/pages` renders pages with it. See
  [docs/packages/template.md](docs/packages/template.md).

- **3D groups: one transform for a model made of parts; native `m4-mul` and `m4-compose`** ([#550](https://github.com/Bogay/ysengine/issues/550)).
  A `group` with `pos: [x y z]`, `matrix`, a three-number `scale` or a `rot` list is a 3D group: its
  `pos`, `rot`, `scale` or `matrix` (read as a `mesh`'s) move, turn and scale the meshes and billboards
  inside it, nested 3D groups compose, and picking sees the moved meshes. A billboard's position moves
  and its size scales with the group; it still faces the camera. Every other group stays 2D as before.
  The prelude's `m4-mul` and `m4-compose` are now ysc natives giving the same numbers: posing 36 parts
  with them went from 4.3 ms to 0.1 ms a tick, and as one 3D group per model to 0.02 ms.
  `games/cubes` has a drone drawn this way. See [3D groups](docs/3d.md#3d-groups).

- **Normal maps for 2D lights** ([#241](https://github.com/Bogay/ysengine/issues/241)). `normal: name` on a
  `sprite`, `sprites` or `tilemap` in a lit group names a normal map laid out like its image, and the group's
  lights shade its bumps from the side they shine from; normals turn with `rot`, flips and groups. `light2d`
  takes `height` (default a quarter of its radius). Scene files take `normal` on sprite looks, image and
  tilemap layers and `height` on light looks, and the editor's inspector edits both.
  `scripts/normal-map.py` makes a normal map from a height map; `games/relief` shows it. Sprites without a
  normal map draw as before.

- **Reading YAML and JSON in the file's key order** ([#494](https://github.com/Bogay/ysengine/issues/494)).
  `{"fs" "read" ... "as" "json" "ordered" true}` (`fs-read-ordered`) gives maps whose keys keep the file's order, on
  the desktop, in the browser and in replays, so a data tool shows a file's columns as written. Other reads,
  `env.data` and the game's own maps are unchanged.

- **Secrets for API tokens** ([#493](https://github.com/Bogay/ysengine/issues/493)).
  `{"secret" "set" "name" "github" "value" v}` (`secret-set`) keeps a token the player gave, in a file only they can
  read in their data folder on the desktop and in page storage in the browser, and an `http` header value
  `{"secret" "github"}` (`http-secret`) is filled in from it as the request goes out. The token is never in the
  state, the F1 pane, a save or a recording; a missing secret answers the request with an error. Also, a `log`
  effect of a map prints JSON in the browser, as on the desktop, instead of `[object Object]`.

- **Native plugins from outside the engine's repository** ([#489](https://github.com/Bogay/ysengine/issues/489)).
  An app lists its own plugin crates in a crate named `gay-extra`, and the engine builds with it in
  place of its empty `crates/gay-extra` through cargo's `[patch]`: in a checkout, `GAY_PLUGINS=<folder>
  scripts/build.sh`, `scripts/build-web.sh` and `cargo install --path . $(scripts/plugins.sh)`. Nothing in the engine is edited,
  and the desktop engine, the browser module and `bundle --web` all have the plugins. See
  [docs/plugins.md](docs/plugins.md#a-plugin-of-your-own).

- **GAY Engine now stands for Great Animated Yaml Engine** (was Great Autoload Yaml Engine). Only the
  expanded name changes: the `gay-engine` crate and binary keep their names.

- **The libys parity tools are gone.** `scripts/parity.sh`, `scripts/get-libys.sh` and the ys-front parity
  check, with their `just` recipes (`parity`, `front-parity`, `libys`) and `check.sh --full` steps, are removed:
  nothing in the repo downloads libys any more. ys-front's golden files, made from libys 0.3.7's answers, still
  run in `cargo test`. To compare with a new upstream release, restore the tools from git history.

- **Save-as, offer and open-file** ([#480](https://github.com/Bogay/ysengine/issues/480),
  [#487](https://github.com/Bogay/ysengine/issues/487)). `{"fs" "save-as" "name" "board.yaml" "yaml" d}`,
  `{"fs" "offer" "path" "user://exports/a.svg"}` and `{"fs" "open-file" "accept" [".yaml"] "as" "yaml"}`
  (`fs-save-as`, `fs-offer`, `fs-open-file`) ask the player for a file of their own: the system's save and open
  dialogs on the desktop (rfd, through the xdg desktop portal on Linux, no GTK), a save picker or download and a
  file picker in the browser. The answer comes in a later input once the player chose, and is recorded, so
  replays never open a dialog. `GAY_ENGINE_DIALOG` answers for the player in scripts.

- **Sounds from samples** ([#476](https://github.com/Bogay/ysengine/issues/476)).
  `{"sound-make" "blip" "rate" 22050 "samples" [...]}` (`make-sound` in the prelude) makes a sound from a list of
  samples, mono or interleaved stereo, and `sound` then plays it under that name like a file, on the desktop and in
  the browser. A game can render a synth's instruments in `init` instead of shipping them as files.

- **A sound can start at a set time within its tick** ([#474](https://github.com/Bogay/ysengine/issues/474)).
  `{"sound" "kick" "at" 0.0042}` starts 4.2 ms after the tick's nominal time (ticks times `dt`), however late or
  bunched the frame ran it, on the desktop (counted in the mixer's frames) and in the browser (the AudioContext's
  clock). Such sounds play a fixed 50 ms late; sounds without `at` start at once. A sequencer at 60 ticks a second
  with steps 125 ms apart now lands them exactly 125 ms apart, where they were 114 or 142 ms.

- **Frames are drawn only when the picture may have changed** ([#471](https://github.com/Bogay/ysengine/issues/471),
  [#492](https://github.com/Bogay/ysengine/issues/492)). The window drew a frame on every vsync whatever happened. Now it
  draws after an update, a reload, a window event, and while the dev tools, hosted games or online play are on.
  An idle turn-based game (delve, Xvfb + lavapipe) went from 263% CPU to 0.5%, and pong (60 ticks) from 229% to 46%.
- **`update-again` and `wake-in`** ([#477](https://github.com/Bogay/ysengine/issues/477),
  [#492](https://github.com/Bogay/ysengine/issues/492)). A turn-based game can ask for one more update now
  (`{"update-again" true}`) or after some seconds (`{"wake-in" 1.0}`); the update's `input.woke` says `"again"` or
  `"timer"`. The ui prelude asks for one after a frame with events, so turn-based ui shows a click's result at once.

- **`env.mode`** ([#490](https://github.com/Bogay/ysengine/issues/490)). `init` sees how the game runs:
  `"run"` (`run`, `edit`, bundles, the browser), `"replay"`, `"shot"` (`shot`, `movie`, `vfx-strip`) or `"test"`.
  A game whose plugin reads the live machine can use recorded data when it isn't `"run"`.

- **Fallback fonts** ([#507](https://github.com/Bogay/ysengine/issues/507)). An entry of the config's `fonts`
  list can be `{name: mono, fallback: [huninn, noto-kr]}`: a character `mono` lacks is drawn with the first of
  those fonts that has it, and `text-width` measures it that way, on the desktop and in the browser (which loads
  the fallback fonts too). Mixed-script text such as CJK in a monospace code span keeps its own font for the rest.

- **The browser catches up when a page falls behind** ([#475](https://github.com/Bogay/ysengine/issues/475)).
  The page ran one tick per frame, so a slow page slowed the game (and a music game's tempo). It now keeps up
  like the desktop: up to 5 ticks in a row, then one render, dropping time only when that isn't enough.

- **Characters ride rising platforms without sinking** ([#548](https://github.com/Bogay/ysengine/issues/548)).
  A `character` whose `phys-move` pressed it down onto a rising `kinematic` lift (the docs' "stay pressed to
  the floor") sank through it, even with `ride: true`. `ride` now adds the lift's motion after the move, so the
  lift carries the character up, and a move first pushes the character out of anything that moved into it.

- **avg: stories built and verified by avgc.** `requires: [avg]` plays a story written in
  Typst for [avgc](https://github.com/Bogay/avgc) from `story/<name>.ir.json`, with avgc's
  own VM (copied into `crates/avg-vm`, refreshed by `scripts/sync-avgc.sh`), so the game
  runs the code avgc's verifier checked. The native plugin (`avg-story`, `avg-start`,
  `avg-step`) keeps nothing; the `avg` package keeps the story's state in `s["avg"]` and
  draws a stage, a typewriter box with avgc's rich text, menus and endings
  (`avg-load`, `avg-update`, `avg-view`), and hands waiting stage commands to the game's
  own modes (`avg-mode`, `avg-finish`). `story/` files reach `init` as `env.story` and
  reload while the game runs, staying on the same line. `games/avg-tutorial` plays avgc's
  tutorial. See [docs/packages/avg.md](docs/packages/avg.md).

- **`run` no longer warns "no mesh" for meshes `init` makes** ([#551](https://github.com/Bogay/ysengine/issues/551)).
  A window now applies init's `mesh-make` effects when it opens, so the first frame (drawn before the first
  update in a turn-based game) finds them.

- **Crowds: `grid-separate` (spatial) and `nav-move` (nav).** `grid-separate(g r opts)` gives
  every entity's push away from the ones within `r` in one call (`share`, `nudge`, and `every
  [n k]` to move part of the crowd each tick). `nav-move(nav flow x y step opts)` takes one
  step along a flow field toward the next cell's middle, or straight to a `goal` point when
  near it, sliding along closed cells, with `slow` for costly cells. On Saltmarch's battles
  they cut a tick by about a quarter: 400 units from 13.8 to 10.2 ms, 800 from 27.3 to 19.8 ms
  (#419).
- **Widgets on a zoomed canvas: `ui-transform-begin` / `ui-transform-end`**
  ([#479](https://github.com/Bogay/ysengine/issues/479)). Widgets between them are laid out in
  canvas coordinates shown at `[x y] + canvas * scale`: their pictures are scaled in one group, and
  the mouse, a text field's cursor and the IME's place are mapped back, so a node editor can put
  number fields, dropdowns and text fields on its nodes. Popups opened inside (dropdown lists,
  colour pickers) show at screen size under the scaled widget. `"clip"` keeps the canvas and its
  mouse inside a screen rect. See [ui-layout](docs/prelude/ui-layout.md).

- **Text input from the app examples.**
  - **Enter keeps its place** ([#522](https://github.com/Bogay/ysengine/issues/522)): `input.text`
    now holds Enter as `"\n"`, so Enter and a letter typed in the same update reach a
    `ui-text-area` in the right order (it used to put the letter first), with auto-indent. A game
    that appends `typed-text` to a one-line string should drop `"\n"`; `type-into` and
    `ui-text-field` already do.
  - **Shortcuts don't type** ([#505](https://github.com/Bogay/ysengine/issues/505)): a letter
    pressed with Ctrl, Alt or Cmd held no longer reaches `input.text`, so Ctrl+F in a focused field
    doesn't add an "f" (it did on X11). AltGr, and Option on a Mac, still type.
  - **`ui-text-field` has a cursor and a selection**
    ([#481](https://github.com/Bogay/ysengine/issues/481)): click, drag, double click, left /
    right, home / end, ctrl+a, copy, cut and paste, as in `ui-text-area`. The focus arriving at the
    field selects all its text, so a prefilled Rename or Save as field (`ui-modal`'s `"field"`) is
    replaced by typing. The caret is now a bar, not an underscore.
  - **`ui-text-area` `"wrap"`** ([#506](https://github.com/Bogay/ysengine/issues/506)) soft-wraps
    long lines at the box's width (at spaces and between CJK characters), with up / down and home
    / end by row and line numbers per source line. Both text widgets also get ctrl+left / right by
    word, and the area ctrl+home / end.

- **`tilemap-colliders` turns solid tiles into physics bodies** ([#352](https://github.com/Bogay/ysengine/issues/352)).
  `tilemap-colliders(grid size solid opts)` gives `phys-add` effects for fixed boxes: runs of
  solid cells on a row join, and so do runs with the same columns on the rows below, so a wall
  is one body. `"top" {"plank" 6}` makes thin boxes at the top of the cell, and body keys such
  as `"friction"` go to every body.

- **tui: a `cells` node for character maps.** `{cells: ['#..#' ...], styles: ['0110' ...],
  palette: [style ...]}` draws a grid of characters with a palette index for each, grouping
  runs of one style in Rust, so a roguelike map no longer needs styled spans built in YS.
  `scroll: [row col]` shows part of a bigger map (#384).

- **`camera-pan-zoom` for canvases and editors.** One call per tick pans the camera with a
  middle or right drag (or space + left drag) and zooms about the pointer with the wheel,
  within an `area` of the screen and zoom limits. `camera-zoom-at` sets the zoom keeping a
  screen point fixed.

- **The editor shows CJK text** ([#249](https://github.com/Bogay/ysengine/issues/249)). Its own
  fonts have no CJK characters, so entity ids such as `主人公` were boxes. A new `font-fallback`
  effect draws the CJK characters a font lacks with an installed font (on the desktop the
  system's CJK font: Microsoft YaHei, Yu Gothic, PingFang, Noto Sans CJK through fontconfig, ...;
  in the browser the browser's own fonts), and the editor turns it on. The Aa menu's new **CJK
  font** item picks the style: Auto, 简体中文, 繁體中文, 日本語 or 한국어. Any game can use the
  effect too. A CJK character a font lacks now measures one em in `text-width` (half for
  halfwidth forms), drawn with the fallback or as the missing glyph, instead of the missing
  glyph's width, so text measures the same whichever font draws it.

- **Browser IME text** ([#413](https://github.com/Bogay/ysengine/issues/413)): Chinese, Japanese and
  Korean input methods now work in `ui-text-field` and `ui-text-area` in the browser too. While the
  `ime` effect is on, a hidden text area at the caret has the focus and its composition becomes
  `input.preedit`, the committed text `input.text`; typing, shortcuts and game keys work as before.
  See [input](docs/prelude/input.md).
- **More of Clojure's core on ysc.** `partition-by`, `update-vals`, `update-keys`, `memoize`
  and `clojure.string/replace-first` now exist, and `clojure.string/replace` (and `replace-first`)
  take a function of the match as the replacement, as in Clojure, where it used to insert
  `#function[fn]` (#464). `clojure.math` gains `asin`, `acos`, `sinh`, `cosh`, `tanh`, `cbrt`,
  `hypot`, `expm1`, `log1p`, `signum`, `to-degrees`, `to-radians`, `floor-div` and `floor-mod`
  (#473, #357).
- **`yaml/load` and `yaml/dump`.** YAML text to data and back in YS code: `yaml/load` parses like
  `data/*.yaml` (the same fuzzed parser) and fails with a catchable error naming the line, and
  `yaml/dump` gives the text the `fs` effect's `yaml` writes, so a game's "copy as YAML" matches its
  saved files (#478).
- **Clickable links in rich text: `rich-hit`, `rich-rects` and `rich-pieces`**
  ([#510](https://github.com/Bogay/ysengine/issues/510)): `rich-hit(layout x y opts)` gives the
  piece of a `rich-layout` under a point, with its span's keys (`"link"` from `md-parse`, or any
  of the game's own), `rich-rects(layout match opts)` the boxes of the pieces whose span matches,
  for underlines and hover, and `rich-pieces` every piece with its place. A game no longer reads
  the layout's internals. Neighbouring spans that look the same but carry different keys (two
  links in a row, or a link in the text's own colour) are now separate pieces; before, they were
  drawn as one run that kept only the first span's keys. See
  [links and hit tests](docs/prelude/rich.md#links-and-hit-tests).
- **Rect tests take `[x y w h]` vectors, and stateless rolls.** `point-in-rect?`,
  `circle-rect-hit?` and `hit?` take rects as `{x y w h}` maps or `[x y w h]` vectors (the ui
  kit's form), and points as maps or `[x y]`. `roll-at(seed keys...)` gives a float in [0, 1)
  from a seed and any numbers or strings, and `roll-at?(seed p keys...)` gives a chance, with no
  state passed along. They're the same on every machine, for per-hit crits and drops (#392).
- **3D: textures on meshes and camera-facing sprites.** `{"mesh" "wall" "texture" "bricks"}` draws
  a PNG asset (named like a sprite; `region` and `filter` work too) over the mesh's uvs, now read
  from glTF `TEXCOORD_0`, OBJ `vt`, `mesh-make`'s `uvs` (`mesh-heightfield` makes them) and the
  built-in shapes; it is lit like a colour, or `unlit`. `{"billboard" "tree" "pos" [x y z] "w" 1.2}`
  draws an image or atlas region at a 3D point that faces the camera (`lock: y` keeps it upright,
  `pivot`, `color`, `unlit`, `flip-x`), with the depth test, after the meshes and farthest first;
  clear texels are cut out and the rest blends. Desktop, WebGPU and WebGL2. `games/mesh-terrain`
  shows both (#402).
- **`http` effects trust the system's certificates** ([#491](https://github.com/Bogay/ysengine/issues/491)):
  on the desktop, https requests used only Mozilla's bundled roots, so behind a TLS-inspecting
  proxy (companies, schools, some cloud containers) every request failed with `invalid peer
  certificate: UnknownIssuer`. They now use the system's store, and `SSL_CERT_FILE` and
  `SSL_CERT_DIR` when set, as curl and git do. See [http](docs/prelude/http.md#certificates).
- **Breaking: libys is gone from the engine** ([#157](https://github.com/Bogay/ysengine/issues/157)).
  Deprecated in 0.2.0, as promised: games run on ysc, the engine's own YS runtime, and nothing
  else. `--runtime libys` and `GAY_ENGINE_RUNTIME=libys` stop with an error that says so (`--runtime
  ysc` is still accepted and changes nothing); `bundle --libys FILE` and `bundle --web --wasm FILE`
  are refused, and bundles no longer write a `runtime` file. `gay-engine prelude-clj` and the
  compiled-Clojure cache it fed (`src/codecache.rs`) are removed, and so is the libys perf
  baseline (`perf/baseline.json`; `bench` compares with `perf/baseline-ysc.json`). `--profile`, the
  debugger and rollback no longer have a "needs ysc" case. What to change: drop `--runtime libys`
  and `--libys`/`--wasm` from scripts; a game that used host interop (`System/...`, `.method`) on
  libys has to do without it, as on ysc in 0.2. The relay still turns away 0.1 and 0.2 clients
  that play on libys, and a recording made on libys replays with the usual runtime warning.
- **`fx` composes, and `fx-split` is public.** `fx(r effect...)` on an fx result adds the effects
  after its own instead of wrapping it again, so a helper's `fx(...)` can be extended by its caller.
  `fx-split(r)` gives `[state effects]` (`engine-split` stays as another name for it). An fx result
  with a key added by hand, or one holding another fx result as its state, now stops with an error
  that says so, where the state used to be lost silently (#385, #388).
- **libys leaves the docs and tools; the prelude's `System/exit` block is gone** ([#158](https://github.com/Bogay/ysengine/issues/158)).
  ysc makes host interop (`System/...`, `.method`, `new`, `import`) a compile error, so the
  prelude's libys-only `System/` alias goes; `exit` still stops a game with an error.
  `scripts/perf.sh` and `scripts/soak.py` lost `--runtime`, a relay's refusal for a runtime
  mismatch now asks for the same gay-engine version, and README, CLAUDE.md, CONTRIBUTING, the
  verify skill and docs/*.md describe ysc only (numbers measured on libys are marked as such).
  `scripts/parity.sh` and the ys-front parity check stay as optional dev tools that fetch libys
  themselves (`scripts/get-libys.sh`).
- **Breaking: the browser's libys is gone too.** Pages run on ysc only: `?runtime=libys` (and the
  `ysweb-runtime` meta) only log a warning now, and ys.wasm's Web Worker (`web/ys-worker.js`,
  `web/wasi.js`) and the compiled-Clojure cache (`web/codecache.js`) are removed, so web exports
  ship three fewer files. `scripts/build-web.sh --libys` and `scripts/get-libys.sh --wasm` are
  refused, and the e2e scripts lost `--runtime`. Online, every peer hashes every tick, as ysc
  peers already did. What to change: drop `?runtime=libys` from links and `--libys` from scripts.
- **`mesh-make`: 3D meshes from vertex data at runtime.** `{"mesh-make" "chunk" "positions" [...]
  "indices" [...]}` (also `normals`, `uvs`, `colors`) uploads a mesh once under a name, replacing
  any mesh of that name, and `{"mesh" "chunk"}` draws it like a mesh from a file, picking included;
  `{"mesh-free" "chunk"}` removes it. The vertices are an effect, not state or history, so replays
  match; a rollback game makes it once the tick is confirmed. Sizes and indices are checked (a new
  `mesh-verts` input kind, with a fuzz case). Works on the desktop and in the browser; no files to
  write, no asset reload. `mesh-heightfield` builds one from a grid of heights; `games/mesh-terrain`
  is the demo (#427).
- **`bundle.ignore`, `env.platform`, `--help` and the git revision.** A `bundle.ignore` file in the
  game folder (`.gitignore` syntax, nothing ignored by default) leaves files out of `bundle` and
  `bundle --web` (sources, data and scenes included), and the bundle summary says how many files each line removed; the sample games
  with tests list `tests/` in one. `init` gets `env.platform`, `"desktop"` or `"web"` (the engine
  binary, tests and replays included, says `"desktop"`). `gay-engine --help` prints the usage and exits 0, and `--version` adds the
  git revision when built from a checkout (#359, #430). Not done: extra draws inside the lit pass.
- **Lint rules that come with native plugins**: a native plugin crate can ship lint rules in Rust
  (`NativePlugin::rules`, a `NativeRule` with a YS pattern and a check), named after the plugin and
  set in lint.yaml like any rule. First ones: `tui/duplicate-id` (two nodes of one ui with the same
  id), `table/unknown-option` (an options key a table function doesn't take) and `yarn/bad-script`
  (a Yarn script in the code that doesn't compile). `lint --rules` and `--explain` list them.
- **Lint rule functions, `lint-as` and package rules**: a custom rule can name a YS function
  (`function: lint-long-literal`, in the game's `lint/*.ys`) that decides each match, run with
  YS's core only, a time limit per call and per lint, and a memory budget; `lint-as: {defsystem: defn}` has the lint check a game's macro
  like the form it works like; and a package (a plugin, a built-in package, one from `pkg`) can ship
  `lint.yaml` and `lint/*.ys`, whose rules are named after it and whose levels the game sets. See
  [docs/lint.md](docs/lint.md#rule-functions).
- **Profile views in the editor and the browser.** The editor's Profile tab shows the profile as a
  table, a flame graph (click a box to go to the function), each tick's time with its spikes, and
  the game's memory; `{cmd: profile, view: flame}` picks the view for a shot. In the browser REPL,
  `:profile` and `:profile stop` save the report, a flame graph for speedscope and a Perfetto trace,
  and hosted games give `host-profile-report-of` there too. See [docs/editor.md](docs/editor.md#debug-and-profile).
- **The licence list ships with the engine** ([#422](https://github.com/Bogay/ysengine/issues/422)):
  after `cargo install --git`, `gay-engine licenses` and bundles had no Rust crate list, because the
  build ran `cargo metadata`, which fails when the wasm-only crates were never downloaded. The list now
  lives in a generated, checked-in `notices.yaml` (a release regenerates it with `scripts/notices.sh`);
  builds only render it. `gay-engine licenses --yaml` prints it, `bundle` and `bundle --web` add
  `THIRD_PARTY_NOTICES.yaml` next to the `.txt`, and games can read it with
  `{"fs" "read" "path" "engine://notices.yaml" "as" "yaml"}` (run, bundles and the web). See
  [fs](docs/prelude/fs.md#the-engines-own-files-engine). `save.md` now says `env.data` takes
  `data/*.yaml` too.

- **Desktop IME text** ([#413](https://github.com/Bogay/ysengine/issues/413), the browser is still
  to come): Chinese, Japanese and Korean input methods now work in `ui-text-field` and `ui-text-area`
  on the desktop. Committed text arrives in `input.text`; the text still being composed is
  `input.preedit` (`{"text" "cursor" [from to]}`, `input-preedit(in)`), drawn at the caret by the
  widgets, and the new `{"ime" {"x" "y" "w" "h"}}` effect allows the IME and places its candidate
  window (the widgets send it while focused). The preedit is not shared online. See
  [input](docs/prelude/input.md).

- **Programming games: `host-open` with files in memory, a time limit, and the game's own folder**
  ([#410](https://github.com/Bogay/ysengine/issues/410),
  [#411](https://github.com/Bogay/ysengine/issues/411)): `host-open(id dir {"files" {"main.ys" text
  "src/10-bot.ys" text}})` (and `host-restart` with new `"files"`) runs a hosted game from source
  text in memory, laid over its folder, which need not exist: a bundle, a static export or an
  artifact can run the code a player wrote without writing a file. `"time-limit"` (ms, default
  1000) stops a hosted game's update that runs too long with an error `host-error` shows, instead
  of freezing the host; a restart with new files runs it afresh. A `host-open` folder now starts
  from the hosting game's own folder, as its `fs` paths do, on the desktop and in the browser
  (`..` may go up, but not out of the current directory or page root: games/studio opens
  `../tumble`); one not found there but found in the current directory is still used, with a
  warning, until 0.3. In the browser `web/serve.py` now serves `sources.json` (and data and
  scenes) for games nested in a game's folder, and `"files"` takes code files only. See
  [host](docs/prelude/host.md).

- **Custom lint rules in `lint.yaml`**: a game or a downstream project writes its own rules as YS
  patterns, ast-grep style: `pattern: draw-image($IMG $$$)` with `$X`, `$_` and `$$$`
  metavariables, `inside`/`not-inside` (a pattern or `defn NAME`), a `message` that names what
  matched, a group and level, and a `fix` template the LSP offers as a quick fix. Patterns match
  the compiled code, so every way of writing a call is caught. They run in `gay-engine lint`, the
  LSP and the editor, and take levels, `-D` and `# lint: allow` like built-in rules. See
  [docs/lint.md](docs/lint.md#custom-rules).

- **Style and complexity lint rules, `gay-engine lint --fix` and quick fixes**: ten rules for a
  simpler spelling of the same thing (`bool-if`, `vec-of-map`, `get-in`, `seq-for-not-empty`,
  `empty-for-count-zero`, `when-for-if-nil` (off by default), `single-do`, `redundant-str`,
  `reduce-conj`, `nested-when`), all warnings. Most carry a fix (`vec(map(f xs))` → `mapv(f xs)`),
  made by `gay-engine lint --fix` and offered by the LSP as a quick fix, and only where the file
  still compiles to the same code. See [docs/lint.md](docs/lint.md#fixes).

- **Small vectors are small** ([#429](https://github.com/Bogay/ysengine/issues/429)): on ysc a
  vector of up to 32 items is a plain shared slice, not a 64-item chunk, so `[x y z]` takes about
  300 bytes instead of about 4 KB (10,000 of them: 3 MB, was 42 MB), and states full of positions,
  keys and short lists are smaller and their history lasts longer. Nothing else changes:
  equality, hash, order and every operation are the same in both forms. Vectors past 32 items
  are as before, so many vectors of 33 to 64 items still cost a chunk each; see
  [performance](docs/performance.md#small-vectors).

- **Rich `ui-menu` items and rich labels** ([#393](https://github.com/Bogay/ysengine/issues/393),
  [#390](https://github.com/Bogay/ysengine/issues/390)): a `ui-menu` item may be a map
  `{"label" "image" "note" "disabled"}`, laid out as a row as tall as its content (a picture, a
  dimmer second line); a disabled item is dim, skipped by the keyboard and can't be chosen.
  `ui-button` and menu labels take `"rich" true` for rich-text markup in the theme's font and
  colour, with the plain text kept in the draw command's `"label"`. Plain-string menus are unchanged.
  See [ui](docs/prelude/ui.md).

- **Markdown native plugin** (`requires: [markdown]`, docs/markdown.md): `md-parse` turns Markdown
  (CommonMark with GitHub's tables, task lists, strikethrough and alerts, footnotes, `[[wiki links]]` and
  front matter, parsed by pulldown-cmark) into a flat list of blocks of styled spans, each with its source
  line, ready for `rich-layout`. `md-search` finds every word of a query across many notes (case and
  full-width folded, no spaces needed between CJK words) with line, column and snippet per hit;
  `md-outline`, `md-plain`, `md-words` (CJK characters count as words) and `md-html` for an export.

- **Text areas in a big font place the cursor right.** `ui-text-area` measured every character of a
  font with more than 1,024 characters (most CJK fonts) that isn't Latin-1 as the missing glyph, so in
  Chinese or Japanese the cursor, selections, clicks and the right edge drifted, and lines drew past the
  box. It now measures as `text-width` does.

- **Lint rules for speed and config**: the `perf` group gets `nth-on-seq`, `last-on-vector`,
  `concat-in-reduce` and `json-in-update`; the `engine` group gets `unknown-config-key`, a key in a
  literal `config()` map the engine doesn't read, with the nearest one it does (`widht` → `width`).
  These are warnings. `math-interop` (`Math/sin`, `Math/PI`) is a `correctness` error: ysc stops
  the game on host interop, and libys runs it about 100 times slower in the browser; the message
  names the `clojure::math/` or core function to write. See [docs/lint.md](docs/lint.md).

- **Lint rules for YS traps**: eight `correctness` rules catch code that compiles without a word
  but does something else: `mixed-operators` (`x =: 1 + 2 * 3` is a vector), `operator-in-body`
  (`fn([c] a && b)`), `nested-fn-literal`, `fn-literal-many-forms` (`\(if(a b c) d)`),
  `percent-in-fn-literal`, `namespace-slash` (`clojure.string/join(...)`, which used to show as an
  unknown name `clojure`), `unbounded-iterate` and `core-update`. `gay-engine lint`, the editor and
  the LSP report them, and `run`, `test` and `shot` print them at load. See [docs/lint.md](docs/lint.md).

- **Lint rules you can configure**: every rule has an id and a group (`correctness`, `suspicious`,
  `layout`, ...) with a default level. A game's `lint.yaml` sets levels per rule, group and path;
  `# lint: allow(rule)` silences one line or the block under it; `gay-engine lint -D/-W/-A`,
  `--rules` and `--explain` work on the command line. `run`, `test` and `shot` now print what the
  `correctness` rules find at load (an unknown name, a wrong number of arguments), not only the
  `shadow` warnings. See [docs/lint.md](docs/lint.md).

- Fix: `bundle --web` left out `frames.js` (added for the frame history in the profiler), so every
  web export stopped at "loading…". A test now checks that each shipped file's imports ship too.
- Fix: the editor's JetBrains Mono font is under the SIL Open Font License 1.1, not Apache 2.0;
  `editor/assets/mono-LICENSE.txt` (and the notices built from it) now say so.
- **`http` in online games** ([#373](https://github.com/Bogay/ysengine/issues/373)): lockstep and
  rollback games may send `http` effects now. The request is a settled effect, like `save`: it
  goes out once the tick is confirmed by every player (never on a guess or a re-run, nor while a
  rejoining player replays the log), and only from the player in `"from"` (default 0), so a
  finished match is posted once. The answer is not delivered online (it would desync the game).
  Offline games are unchanged; the browser still drops online requests. See [http](docs/prelude/http.md#online-games).

- **`bundle --web` without an engine checkout** ([#355](https://github.com/Bogay/ysengine/issues/355)):
  releases carry `gay-engine-web-pkg-<version>.tar.gz` (the browser wasm packages) and its `.sha256`;
  when `web/engine/pkg` is not found, `bundle --web` downloads the one for the engine's version,
  checks its SHA-256 and caches it in the user cache folder. A game in its own repository can now
  export for the browser with an installed engine. See [getting started](docs/getting-started.md#a-game-in-its-own-repository).

- **`env.edit` in the scene editor, and saves keep key order** ([#354](https://github.com/Bogay/ysengine/issues/354)):
  when the editor runs your game (`gay-engine edit` and the browser editor), `init` gets
  `env.edit = {"scene" "scenes/level2.yaml"}`, the scene file open in the editor (absent
  otherwise), so a game that starts on a menu can start in that scene; it changes when you switch
  or rename scenes. Saving over an existing scene file now keeps its key order instead of sorting
  (new keys go after, comments still drop). See [the editor](docs/editor.md#what-the-game-knows-in-the-editor).

- **Format YS in your editor**: `gay-engine lsp` answers *Format Document* with the
  [`gay-engine fmt`](docs/lsp.md#gay-engine-fmt) layout, and the scene editor's Code tool has a
  **Format** button (shift+alt+f in the code), desktop and browser. The result is an unsaved edit.

- **`table`, a native plugin for data** (`requires: [table]`): `table-csv` reads CSV or TSV text
  (the csv crate: quotes, line breaks in fields, any separator) into a table whose columns are
  typed number, bool, date or text; `table-of` makes one from records, rows or columns (a JSON
  or YAML file). `table-query` filters (`= != < <= > >= contains starts ends empty in`),
  searches and sorts it into an index vector, and `table-page`, `table-stats`, `table-group`,
  `table-hist`, `table-xy` and `table-csv-out` page, summarise, group, bin, plot and write the
  rows. 200,000 rows read in about 0.3 s and filter or sort in tens of milliseconds. CSV text
  has a fuzz case (`csv`). See [docs/table.md](docs/table.md).

- **Text area as a code editor** ([#414](https://github.com/Bogay/ysengine/issues/414)):
  `ui-text-area` options `"tab"` (Tab inserts that string), `"auto-indent"` and `"indent-after"`;
  `ui-text-area-cursor`, `ui-text-area-select` and `ui-text-area-point` read and set the cursor
  and find a text index on screen, so games no longer reach into `ui-impl-fields-*`.
- **Clearer YS compile errors** ([#357](https://github.com/Bogay/ysengine/issues/357),
  [#415](https://github.com/Bogay/ysengine/issues/415)). `_ =: expr` now binds `_` to ignore a value,
  and a `=>:` block after a `p =: 1` binding compiles (both were "interface conversion ... AssocEx"
  with no line). A `": "` inside a plain scalar (`str("Tools: " n)`) says so in a hint and names the
  line of your own file (also in the Code tool's lint, which was a line off for files without a `!ys`
  header), not a line of the joined source. A parenthesised group followed by an operator in a call's
  arguments (`vector((x * 2) + (w / 2) cy)`, silently four elements) is now an error at the call:
  wrap the whole expression in parentheses.

- **`gay-engine fmt <dir|file.ys>... [--check]`**: removes trailing whitespace (not inside `|`/`>`
  text blocks), turns CRLF into LF and ends each YS file with one newline, keeping a change only when
  the file compiles to the same code. `--check` exits 1 when a file would change, for CI. See
  [docs/lsp.md](docs/lsp.md#gay-engine-fmt).

- **Character mover: contacts, riding and one-way platforms** ([#351](https://github.com/Bogay/ysengine/issues/351)):
  after a `phys-move`, `phys-touching(s id)` gives `{"down" "up" "left" "right"}` (a ceiling hit, walls) and
  `phys-ground(s id)` the id of the body below; the option `"ride" true` moves with that body's velocity
  (a kinematic lift); a body option `"one-way" "up"` makes a platform solid only from above, for bodies and
  characters. `games/tumble` no longer passes a `step` option the mover never read. See [physics](docs/prelude/physics.md).

- **`fs` `"code"` requests take a `"root"`** (a folder of the game or `user://`) to check another
  folder's code, such as a hosted game or a player's program. A `"files"` path that would not be
  checked is now an error instead of being ignored, and a name defined in two files is reported on
  both files. See [docs/prelude/fs.md](docs/prelude/fs.md#checking-code).

- **`input.music`** ([#426](https://github.com/Bogay/ysengine/issues/426)): while a `music` effect has set a
  track, every update's input carries `{"name" "waltz" "pos" 3.42 "playing" true}` (seconds into the track after its
  loop; false while it waits for the browser's first click or has not begun), recorded like the rest of the input so
  replays and rollback match. Without audio (`--mute`, `shot`, no device) `pos` is the update time since the music was
  set. See [sound](docs/prelude/sound.md#where-the-music-is) and the input table in the README.

- **Flame graphs, traces and a JSON profile report.** `run` and `shot` take `--flame out.svg` (a
  flame graph of every call path; `.folded` for speedscope or inferno), `--trace out.json` (each
  tick and YS call on a timeline that Perfetto and `chrome://tracing` open) and `--profile-out
  out.json` (every function and the call tree as JSON, for scripts and agents). `{cmd: profile,
  report: true}` in `edit --cmd` and `host-profile-take(id true)` give the same report. See
  [docs/performance.md](docs/performance.md#where-the-time-goes-call-by-call---flame-and---trace).

- **`gay-engine lint <dir>...`**: checks games' YS from the command line with the editor's and
  `lsp`'s checks, prints one `file:line:col: severity rule: message` line per problem and exits 1 on
  an error (on any problem with `--strict`), for CI. It adds `layout` warnings: trailing whitespace,
  CRLF line ends, a missing final newline, blank lines at the end, and lines over `--max-line N`.
  Each problem now names its `rule` (`unknown-name`, `unused-local`, ...), and the editor's
  `{cmd: lint}` takes `layout: true` and `max-line` for the same. See
  [docs/lsp.md](docs/lsp.md#gay-engine-lint).

- **Memory profiler.** `--profile` also prints how big the state is, the program's memory
  (now and its peak) and what time travel keeps, the state's 20 largest parts with their
  paths (`flow.dist`, `ents[0]  (biggest of 300)`), and a warning when the state keeps
  growing. F1 shows `mem state 2.8 MB  heap 18 MB  history 40 MB`, and `{cmd: profile}`
  replies the same numbers as JSON (`memory`, keys in
  [docs/performance.md](docs/performance.md#for-agents-the-memory-section)).

- **Spikes: each tick's time.** The engine keeps the last 600 ticks' update, YS, frame and GPU
  times. F1 draws them as a graph with a line at one tick's budget and spikes in red; while F2
  is paused, `[` and `]` jump to the previous and next spike, marked red on the timeline.
  `--profile` ends with a `frames:` line (p50/p95/p99/max and the spike ticks), `{cmd: profile}`
  in `edit --cmd` and `host-frames-of` give the same numbers as JSON (`frames`), and the browser
  has `game.stats.frames.report()`. See [docs/performance.md](docs/performance.md#spikes-each-ticks-time).

- **Maps of 9 to 32 keys are 3 to 5 times faster on ysc** ([#397](https://github.com/Bogay/ysengine/issues/397)): a map is a plain vector of pairs up to 32 keys (it was 8), where `assoc` and reads were several times slower from the 9th key. Such maps also take a fraction of the memory (about 4 KB at 32 keys, against 25 KB or more), which helps frame history and rollback. Iteration order is unchanged. docs/performance.md says what is left past 32.

- **`nav-cuts?`** ([#401](https://github.com/Bogay/ysengine/issues/401)): `nav-cuts?(nav cells goals starts opts)`
  in the nav plugin says whether closing `cells` would cut any of `starts` off from all `goals`
  (the "can the player build here?" test of a maze game), in one native search that stops once
  every start is reached, honouring `"diagonal"` and the no-corner-cutting rule as `nav-flow` does.
  docs/pathfinding.md also covers the diagonal-corner trap of "build off the route" checks and
  that `nav-step` is nil from a cell with no way out.

- **yarn: gamepad and input actions in the dialogue box** ([#395](https://github.com/Bogay/ysengine/issues/395)):
  `dlg-update` also takes the pad's A and d-pad / left stick, and `"actions" {"next" "use" "up" "up" "down" "down"}`
  (with `"binds"`) reads the game's own actions, so rebinds work. A line may end the speaker's
  name with the fullwidth `：`. See [yarn](docs/packages/yarn.md).

- **`run --history N`** and the `history` config key set how many states F2 time travel keeps (0 for
  none). `run --profile` and the F1 overlay show the history's time per update, and the engine
  now measures how much memory the history holds only every few updates when a measure is dear
  (big states), counting the last measured growth in between.

- **`load` effect and `ui-over?`** ([#358](https://github.com/Bogay/ysengine/issues/358),
  [#400](https://github.com/Bogay/ysengine/issues/400)): `{"load" "world"}` (`load-effect`,
  `loaded-data`) reads a save slot back while the game runs; the answer is in the next update's
  `input.load`. Off in online games. The ui kit gets `ui-over?(ui)` (the mouse is over a widget,
  or a `ui-block` rect) and `ui-claimed?(ui)` (this frame's press went to a widget), so a click on a HUD needn't also
  reach the game under it. See [save](docs/prelude/save.md) and [ui](docs/prelude/ui.md).

- **`gay-engine test` errors name the game's file and line.** An error in game code called from a
  test led with `main.ys: ys:7:9` and a quoted line of the test helpers; it now leads with the
  innermost frame in `src/...`, `main.ys` or the test file, with that line quoted, and each
  `in f, calling g` line has its file:line, as under `run` and `shot`.

- **Big save slots load fast.** `env` (with the save slots) reaches `init` as data, not as source the
  engine compiled: a 3 MB slot took about 1 GB and 1.6 s to load, now 280 MB and 0.4 s.

- **ui kit: a nil `"color"` and clicks on empty canvas** ([#364](https://github.com/Bogay/ysengine/issues/364), [#366](https://github.com/Bogay/ysengine/issues/366)):
  `{"color" nil}` now draws the themed fill like a missing `"color"` in every widget, and a mouse press
  on empty space keeps the keyboard focus (only a text field or text area loses it), so the first click on the page
  no longer stops Enter working on a title menu.

- **`run`, `test` and `shot` warn when a game replaces a prelude or clojure.core function**
  ([#405](https://github.com/Bogay/ysengine/issues/405)): a top-level `defn` with such a name
  replaces it for the whole program, so they print the editor lint's `shadow` warnings (file:line)
  to stderr at load. A `# shadow-ok` comment right above the definition silences it for an
  intended override (the editor lint honors it too).

- **Game data in YAML** ([#399](https://github.com/Bogay/ysengine/issues/399)): `data/<name>.yaml`
  and `.yml` reach `env.data` like `data/<name>.json` (map keys are strings, as in scenes), in
  `test-init`, the web export and the browser page too. Hand-written tables can keep their comments.
  `cards.json` next to `cards.yaml` is an error, naming both. See [README.md](docs/game-api.md#initenv).

- **`bench --rollback` takes one game folder or a folder of them, and `--input FILE`.** It warns when a game has no `bench.jsonl`/`demo.jsonl` and is timed on empty input. `docs/testing.md` now says how `test-step` passes an `http` answer to `update` and how to record input with `run --record` for `shot --input`.

- **`rich-text` remembers its layouts.** `rich-layout` keeps the last 256 layouts by text and
  layout options, so cards, tooltips and the yarn box that draw the same markup every frame are
  laid out once (28 cards: 28 ms to 3.4 ms an update on ysc, same pixels).

- **yarn: the default box goes on only on a click inside it.** `dlg-update` took a press anywhere
  on the screen; the new option `"click"` is `"box"` (default), `"screen"` (the old behaviour) or
  `false`. The docs now say a translated line must repeat its `Name: ` speaker, and describe `"next"`.

- **Built-in plugins no longer warn on 0.2.** `hex`, `procgen`, `yarn` and the editor's plugins said
  `engine: "0.1"`, so every game using one and every `edit` run printed "was made for GAY Engine 0.1"
  ([#398](https://github.com/Bogay/ysengine/issues/398)). They say 0.2 now, a test fails when one
  falls behind, and `scripts/release.sh` bumps them.

- **`shot --scale N`** draws screenshots N times the game's size, as a window that big shows the
  game: shapes, TTF text and 3D at full resolution, sprites scaled up with the game's `filter`.
  Before, a 480 x 270 game always gave a 480 x 270 picture.

- **`zoom: auto`** in `config` opens the window at the biggest whole zoom that fits the screen, so
  a 480 x 270 game opens at 1440 x 810 on a 1920 x 1080 screen and 960 x 540 on a 1440 x 900
  laptop, instead of a 480 x 270 window everywhere. A number still works as before.

- **More key names.** `f1`-`f12`, `pageup`, `pagedown`, `insert` and the punctuation keys (`, . / - = [ ] ; '`, backtick, backslash) reach games on the desktop and the web (the engine still keeps F1, F2 and F11 on the desktop; in the browser F5, F11 and F12 keep their browser meaning too). A `phys-set` of `pos` followed by `phys-move` in the same update now moves from the new position instead of losing the set.

- **Fixes**: `net-online?` no longer takes a game state with its own `"players"` vector for an online
  input (it needs `"tick"` and inputs with `"keys"`) ([#417](https://github.com/Bogay/ysengine/issues/417));
  a hosted game whose code fails to load no longer prints "keeping state" every tick, and `host-error`
  still has the real error ([#416](https://github.com/Bogay/ysengine/issues/416)).
- **Fixes: time-travel trimming, `quit` with `--profile`, closing the window.** `engine-forget` returns nil, so a full
  history no longer converts the whole kept-states map to JSON every update (#428). A game that quits with `{"quit" true}`
  now leaves through the event loop, so `run --profile` prints its table (#432). A resize or redraw that arrives while the
  window closes (or at zero size) no longer reconfigures the surface, which panicked under Xvfb/lavapipe (#369).

- **Writing a file under `assets/` reloads only that file** ([#430](https://github.com/Bogay/ysengine/issues/430)):
  an `fs` write used to drop every loaded sprite, font and mesh on the desktop; now only the sprite,
  atlas, font or mesh written is read again. In the browser, the renderer now looks in the page's own
  folder (memory or picked folder) before fetching `assets/` over HTTP, so a mesh a game writes is seen.

- **The `tui` plugin answers the mouse and keys.** `tui` also gives each `id`'s area and each
  list's and table's state (scroll offset, rows on screen), `tui-hit(r x y)` the ids under a
  point (a popup covers what is under it) and `tui-row(r id x y)` the list item or table row
  there; a paragraph's `cursor` places the text cursor for text fields. **Breaking**: two nodes with
  the same `id` are now an error (in 0.2.0 ids did nothing yet); give each node its own id. `games/terminal` is driven by keys, clicks, the wheel and a note field.
  See [docs/tui.md](docs/tui.md#input-and-state).

- **Yarn-compatible dialogue** ([#317](https://github.com/Bogay/ysengine/issues/317)):
  `requires: [yarn]` plays branching dialogue written in Yarn Spinner's script language from a
  game's `dialogue/*.yarn` files: lines with speakers, options with conditions, `<<if>>`,
  `<<declare>>`/`<<set>>`, `<<jump>>`, `<<detour>>`, commands, `<<once>>`, node and line groups
  with saliency, smart variables, enums, markup with `[select]`/`[plural]`, and a type checker
  whose errors name the file and line. A native plugin parses the scripts (again when one is
  saved); the `yarn` package runs them with `dlg-start`, `dlg-step`, `dlg-choose`, `dlg-line`
  and `dlg-options`, keeping all its state in the game's state, and draws a default box with
  `dlg-update`/`dlg-view`. Unhandled `<<commands>>` become `dlg.<name>` events; `#line:` ids
  are translated from `lang/` as `dialogue.<file>.<id>`. It passes Yarn Spinner's own test
  scripts. `games/dialogue` now uses it. See [docs/packages/yarn.md](docs/packages/yarn.md).

## 0.2.0 (2026-12-03)

- **Pathfinding native plugin** (`requires: [nav]`): `nav-grid` makes a grid from rows of tiles
  (square cells, or hexes with `{"hex" "odd-r"}`), `nav-path` finds the cheapest way (A*),
  `nav-flow` makes one flow field that any number of chasers follow with `nav-step` and
  `nav-dist`, `nav-reach` lists where a unit can move for so much, and `nav-set` opens and
  closes cells. It gives the same paths as `tilemap-path`, `tilemap-flow` and the hex package's
  `hex-path`, about a hundred times faster. `games/horde` shows three hundred chasers on one
  flow field. See [docs/pathfinding.md](docs/pathfinding.md).

- **Fixed:** `tilemap-path`, `tilemap-flow`, `grid-path`, `graph-path` and the hex package's
  `hex-path` kept their search's queue out of order (a new entry went one place past the end),
  so now and then a path was a step longer than the cheapest. They now always find the
  cheapest path. On random maps about 2 paths in 100 take another way than before (a few of
  them shorter, the rest equally cheap), so a replay recorded with an older engine may go
  differently where a game follows them.

- **Terminal UIs** (`requires: [tui]`), a native plugin built on [ratatui](https://ratatui.rs):
  a game describes panels, lists, tables, tabs, gauges, sparklines, bar charts, charts,
  canvases and scrollbars as plain data (`rows:`/`cols:` layouts, popups with `area:`), and `tui(ui opts)` lays it out, draws it into a
  grid of cells with no terminal, and turns the grid into draw commands, the same on the desktop
  and in the browser. Box drawing, blocks and braille are drawn as shapes, so borders join at any
  size even with the bitmap font; wide (CJK) characters take two cells and can have their own
  font. `tui-buffer` and `tui-view` do the two halves, `tui-text(g)` gives a grid as text.
  `games/terminal` is a dashboard made with it. See [docs/tui.md](docs/tui.md).

- **Deprecated: libys.** `--runtime libys` (`GAY_ENGINE_RUNTIME=libys`), `?runtime=libys`
  (ys.wasm), `bundle --libys` and `bundle --web --wasm` still work in 0.2.0 and print a
  warning; 0.3.0 removes them. Games run on ysc, the default; what ysc does differently is in
  [crates/ysc/README.md](crates/ysc/README.md). If your game needs something only libys
  does, say so in an issue before 0.3.0.

- **Regex script classes on ysc:** `\p{Greek}`, `\p{Han}`, `\p{Arabic}` and every other Unicode
  script now work in YS on ysc, desktop and browser, so no regex works only on libys any more.
  They mean what they mean on libys (Go): the Script property, `\p{^Greek}` for "not Greek",
  and Go's `\p{C}`, which leaves out unassigned code points. Scripts new in Unicode 16 (such as
  `\p{Garay}`) work on ysc only. **Breaking** (ysc only): names in `\p{..}` must be spelled as Go
  spells them, as on libys; `\p{greek}`, `\p{Letter}` or `\p{Grek}` used to work on ysc and are
  now an error that names the right spelling (`\p{Greek}`, `\p{L}`).

- **Native plugins** ([#101](https://github.com/Bogay/ysengine/issues/101)): Rust crates built
  into the engine that give YS functions it calls directly, answering in the same tick, on the
  desktop and in the browser alike. A game names the ones it uses in `requires:`; they run on
  ysc (on libys the game stops and says so). The first is the **spatial hash**
  ([#319](https://github.com/Bogay/ysengine/issues/319)): `spatial-grid(ents cell)` once a tick,
  then `grid-near(g x y r)` for the entities near a point and `grid-pairs(g r)` for every pair
  near each other, as sorted index lists, identical to its YS reference. `games/swarm` shows it
  with a thousand dots. See [docs/plugins.md](docs/plugins.md#native-plugins) and
  [docs/spatial.md](docs/spatial.md).

- **Public and internal package files:** `exports: [buttons/**, click]` in a package's
  `plugin.yaml` names its public files. Loading a game and `gay-engine pkg verify` warn when the
  game's own code or data names one of the others, which the package may move in any update.
  See [docs/plugins.md](docs/plugins.md#public-and-internal-files-exports).

- **Packages can move files:** `renamed: {buttons/blue: ui/buttons/blue}` in a package's
  `plugin.yaml` keeps the old address `pack://<package>/buttons/blue` working: it reads the new
  file and warns once with the new address, and a moved data file is in `env` under both. See
  [docs/plugins.md](docs/plugins.md#moving-a-packages-files-renamed).

- **Override a package's files:** config `assets: {override: {pack://ui/buttons/blue: my-blue}}`
  makes every use of a package's file read the game's own (or another package's) instead,
  including uses from the package's own prefabs: images with their atlas, sounds, fonts,
  meshes, and data files when the game has one of that kind. The package stays untouched, so
  `pkg verify` and `pkg update` keep working. See
  [docs/plugins.md](docs/plugins.md#overriding-a-packages-files).

- **gay-server scheduled runs:** app.yaml `cron: ['*/15 * * * *']` calls main.ys's
  `scheduled(event)` on that schedule (UTC), which can ask as a handler does. On Cloudflare
  Workers it runs on Cron Triggers, which `build --target workers` writes into
  `wrangler.toml`. `GET /__scheduled?cron=..` runs one now (in `dev`, or with
  `--test-scheduled`), and `gay-server test` can test one (`scheduled: {cron, time}`). See
  [docs/server.md](docs/server.md#scheduled-runs-cron).
- **Editor:** the Assets tab's Files can show a package's `assets/` (picked above the
  thumbnails, with its version and licence). They are read-only, a dropped one names its
  `pack://` address, and a package with `exports:` shows only those unless **internal** is
  on. See [docs/editor.md](docs/editor.md#assets-and-prefabs).

- **Editor packages:** the editor's new **packages** tool lists the game's plugins with their
  version, source and whether they were changed since they were installed, and adds,
  updates and removes packages as `gay-engine pkg` does. Your own editor plugins (an importer,
  say) install with `gay-engine pkg add --editor <source>` into the editor's folder in your
  data folder, and every `gay-engine edit` loads them. See
  [docs/editor.md](docs/editor.md#packages) and [docs/plugins.md](docs/plugins.md#editor-tools).

- **Package assets:** a plugin or built-in package can carry `assets/`, `prefabs/`,
  `scenes/`, clips, `lang/` and the rest, and games use them by address:
  `sprite: pack://kenney-ui/buttons/blue`, `{"sound" "pack://kenney-ui/click"}`,
  `env.prefabs["pack://kenney-ui/button"]`, or `pack-asset("kenney-ui" "buttons/blue")` in
  code. Its string tables go under the game's. It works on the desktop, in the browser, in
  hosted games and in bundles; an address naming a package the game doesn't have says so.
  See [docs/plugins.md](docs/plugins.md#package-assets).

- **Built-in packages:** optional modules that ship with the engine in `packages/<name>/`
  load only into games that name them in config's `requires:` (`requires: [hex]`), so the
  prelude doesn't have to hold everything. They load like plugins, in the browser and in
  bundles too, and a game's own `plugins/<name>/` copy wins. See
  [docs/plugins.md](docs/plugins.md#built-in-packages).

- **HTTP servers in YS (experimental):** `gay-server`, a separate small binary (no window,
  GPU or sound), runs a folder with a `main.ys` that answers HTTP. Routes are data
  (`[GET, /users/:id, get-user]`), handlers are plain functions of the request, middleware
  wraps handlers (`cors` comes with it), and I/O is an ask (`ask(fetch(url) \(json(_.body)))`)
  instead of async/await. `gay-server dev` reloads on save, and `gay-server test` runs requests
  with scripted answers, without the network. `backend/hello` is an example. See
  [docs/server.md](docs/server.md).

- **gay-server storage and crypto:** apps get a SQLite database (`sql`, `sql-batch`,
  `kv-get`/`kv-put`/..., `migrations/*.sql`) and crypto asks (`sha256`, `hmac-sha256`,
  `same-secret`, `random-hex`, `verify-jwt`, `sign-jwt`). `gay-server test --db` runs them for
  real. `backend/server-leaderboard` is the leaderboard on gay-server, every score a row: it
  passes the Worker's 42 checks and takes a score in ~3 ms at 10,000 rows.

- **gay-server one-file builds and streamed replies:** `gay-server build <app>` makes one file
  (the binary with the app inside) to copy to a server, and `crates/gay-server/Dockerfile`
  makes an image of it. `stream`, `chunk` and `event-stream`/`sse` send a reply in parts, such
  as server-sent events, natively and on Workers.

- **gay-server in production:** SIGTERM drains requests in flight before stopping
  (`limits.drain-ms`), `--tls cert key` serves HTTPS, `--metrics ADDR` serves Prometheus
  metrics, and `limits.memory-mb` stops a runaway request alone instead of the whole server.
  `scripts/soak-server.py` checks that memory stays flat under load for an hour.

- **gay-server apps on Cloudflare Workers:** `gay-server build <app> --target workers` makes
  the same app a Worker (`npx wrangler deploy` from the output folder): the server's core as a
  wasm module, with D1 for `sql` and `kv`. `backend/server-leaderboard` passes the
  leaderboard's 42 checks there too. See [docs/server.md](docs/server.md#on-cloudflare-workers).

- **Regexes:** `(?i)` and Unicode classes such as `\p{L}` and `\p{Cc}` now work in YS on ysc,
  as they did on libys. `\w`, `\d`, `\s` and `\b` are ASCII-only on ysc too, as on libys (they
  matched any letter, digit or space before); use `\p{L}`, `\p{N}` or `\p{Z}` for every script.
  Script classes such as `\p{Greek}` are still libys-only.
- **`json/load` and `json/dump`** can be called by those names (ysc only; libys has no short name).

- **procgen package:** an optional package in `packages/procgen/` (not in the prelude) with
  seeded level makers that return plain grids and points: cellular-automata caves
  (`procgen-caves`, keeping the biggest cave or tunnelling to it), BSP rooms and halls
  (`procgen-rooms`), random walks (`procgen-walk`), Poisson-disc points (`procgen-poisson`),
  `procgen-scatter` for spreading things over a level, and `procgen-bands` for noise grids.
  All randomness goes through `roll` on the state, so a seed always makes the same level.
  `games/delve` now has 6 levels, the last 3 made by it. `scripts/test-packages.sh` runs
  package tests. See [docs/packages/procgen.md](docs/packages/procgen.md).

- **Fix:** on ysc, a `sorted-set` now stays sorted as items are added (`conj`, `into`) and
  after `empty`, as on libys and in Clojure; before, only the items it was made with were
  sorted and later ones went at the end. Adding an item that doesn't compare with the others
  (a string to a set of numbers) is an error, as in Clojure, and `contains?`, `get` and `disj`
  find an item that compares equal (`1.0` finds `1`).

- **Asset packs and `.gay` files:** `pkg add`, `pkg pack` and `pkg show` refuse a
  `kind: assets` package that has a `.ys` file. `pkg pack` now writes `.gay/index.yaml` (every file's size and
  SHA-256, and the package's hash) and the zip comment `gay-package 1`, and stores images and
  sounds uncompressed; `pkg add` checks a `.gay` against its index and names a file changed
  after packing. `gay-engine pkg show <source>` lists a package's manifest, licence, hash and
  files without installing it. See [docs/plugins.md](docs/plugins.md#the-gay-file).

- **Packages:** `gay-engine pkg add <game> <source>` copies a plugin from a git repository
  (`git+https://host/repo#v1.2`, with `--subdir` for one in a folder), an `https://` `.gay`,
  `.zip` or `.tgz`, or a local folder or `.gay` file into `plugins/<name>/`, and records
  where it came from, the exact commit and a hash of its files in `plugins.lock`.
  `pkg update`, `install` (bring back missing folders), `verify` (did the files change?), `list`
  and `remove` look after them, and `pkg pack <plugin>` writes a `.gay` file (a zip) to
  share one. Nothing is fetched while a game runs and no package code runs while installing,
  so the browser, bundles and replays see plain plugin folders. A manifest's `requires` can
  now ask for a version: `requires: [{name: geom, version: "1.2"}]`. See
  [docs/plugins.md](docs/plugins.md#packages).

- **Plugin name clashes are warned about:** when a plugin's file defines a name the prelude
  has, a name another plugin defines, or one of the game's hooks (`init`, `update`, `view`,
  `config`, `scene-edited`), the engine prints a warning naming both, once per game. They all
  share one namespace, so the later definition used to win silently. See
  [docs/plugins.md](docs/plugins.md#names).

- **Aseprite import:** the editor's new `aseprite-import` tool (and `aseprite-info` /
  `aseprite-import` commands) turns Aseprite's sprite-sheet export (JSON, with tags and
  slices; TexturePacker's JSON too) into `assets/<sheet>.atlas.json` and a clip per tag in
  `animations/`, with frame durations, forward / reverse / ping-pong order and repeat
  counts. A slice's pivot becomes the frames' pivots, and 9-patch slices become nine-slice
  regions. **Watch** imports again on each export. `games/aseprite-demo` shows it; see
  [docs/aseprite.md](docs/aseprite.md).

- **Hex grids:** a new built-in package in `packages/hex/` (`requires: [hex]`;
  not part of the prelude): axial and cube coordinates, offset maps stored as rows
  (`odd-r`, `even-r`, `odd-q`, `even-q`), neighbours, distance, turning, `hex-line`,
  `hex-ring`, `hex-range`, `hex-reachable` and `hex-path`, and pixel conversion for pointy
  and flat tops (`hex-from-pixel` for the mouse, `hex-corners` to draw). `games/hexes` shows
  it. See [docs/packages/hex.md](docs/packages/hex.md).

- **Asset packs:** a plugin whose `plugin.yaml` says `kind: assets` carries only assets and
  data, never code: a `.ys` file in one stops the game with an error naming it, so adding an
  asset pack can't run anything. See [docs/plugins.md](docs/plugins.md#asset-packs-kind-assets).

- **More random helpers:** `roll-weighted` (loot tables), `roll-normal` (bell curve),
  `roll-dice(s 2 6)`, `roll-in-circle` and `roll-in-rect`; shuffle bags (`bag-draw`) where
  every item comes up once per round; and named streams (`roll-on(s "fx" roll-int 1 6)`)
  so cosmetic rolls don't change the gameplay ones. See [docs/prelude/rng.md](docs/prelude/rng.md).

- **Jump buffers, coyote time and combos:** `input-actions` with `prev` now keeps the last
  second of presses in `"recent"`. `action-buffered?(act "jump" 0.12)` is true for a press a
  little before it is needed, `action-consume` uses it up, and `input-combo?(act ["down"
  "right" "punch"] 0.3)` matches a sequence. In the timer module, `grace-tick` / `grace?` /
  `grace-end` give coyote time. `games/tumble`'s hero jumps with both. See
  [input](docs/prelude/input.md#buffered-presses-and-combos) and [timer](docs/prelude/timer.md#grace-coyote-time).

- **List helpers:** a new `coll` prelude module for the list chores games write by hand:
  `find-index(s.enemies where("x" 3 "y" 4))`, `find-first`, `count-where`, `remove-at`,
  `insert-at`, `update-at` (safe in games that define `update`), `update-where`,
  `remove-where`, `push-capped` (a message log), `index-by`, `sum-by`, `min-by`, `max-by`,
  `nearest` and `within`. `games/delve` uses them. See [docs/prelude/coll.md](docs/prelude/coll.md).

- **Scene stack and fades:** `scene-push(s "pause")` puts a scene over the current one (only
  the top one updates, every one draws, bottom first) and `scene-pop` goes back;
  `scene-fade-to(s "play" 0.6)` fades out, switches and fades back in (options `"color"`
  and `"how"`: go, push or pop); `scene-fade-pop` pops behind a fade. See [docs/prelude/scene.md](docs/prelude/scene.md#pushing-a-scene-over-another).

- **Smooth motion and steering:** a new `move` prelude module: `smooth-damp` (ease toward a
  target without overshoot, like Unity's SmoothDamp) and `spring-step` for numbers and
  points, `v-approach`, `v-limit`, `angle-diff`, `angle-approach` and `angle-to`, and
  steering behaviours (`steer-seek`, `steer-flee`, `steer-arrive`, `steer-separate`,
  `steer-wander`, `v-steer`). See [docs/prelude/move.md](docs/prelude/move.md).

- **Noise:** a new `noise` prelude module: seeded gradient (Perlin-style) noise in 1D, 2D and
  3D (`noise1`, `noise2`, `noise3`), fractal noise (`noise-fbm`) and whole grids for maps
  (`noise-grid`). Values are in -1..1 and the same bits on every machine, so a level made
  from a seed matches online. See [docs/prelude/noise.md](docs/prelude/noise.md).

- **Grid helpers:** a new `grid` prelude module for puzzle games and roguelikes, on the
  same grids as tilemaps: `grid-neighbors`, `grid-flood` and `grid-regions` (flood fill,
  islands), `grid-line` (Bresenham), `grid-fov` (field of view for fog of war),
  `grid-runs` (match-3), `grid-drop` (let pieces fall), `grid-rotate`, `grid-flip-x`,
  `grid-flip-y` and `grid-transpose`, plus `grid-get` / `grid-set` by cell. See
  [docs/prelude/grid.md](docs/prelude/grid.md).

- **Number and time formatting:** a new `fmt` prelude module for HUDs: `fmt-time(83.4)` is
  `"1:23"`, `fmt-int(12345)` is `"12,345"`, and `fmt-fixed`, `fmt-pad`, `fmt-percent`,
  `fmt-signed`, `fmt-compact` (`"12.5K"`) and `fmt-ordinal`. See [docs/prelude/fmt.md](docs/prelude/fmt.md).

- **State machines:** a new `fsm` prelude module. A machine is a plain map (`fsm-new("idle")`)
  that knows its state, the one before and the time spent in it. Switch with `fsm-go`, or
  with `fsm-send` and a transition table that can have a `"*"` row for every state and
  `"after"` timeouts (`fsm-step`); `fsm-entered?` runs something once when a state starts.
  `games/snake` keeps its mode this way. See [docs/prelude/fsm.md](docs/prelude/fsm.md).

- **Events:** a new `events` prelude module: `emit(s "hit" {"damage" 2})` queues a named
  event in the state, `events-add` queues the events tweens, effects, clips, timers and
  ui widgets return (with a prefix such as `"tween.done"`), and `events-run(s handlers)`
  hands each one to its handler by name, including events the handlers emit, and returns
  `[s effects]`. See [docs/prelude/events.md](docs/prelude/events.md).

- **Tasks (`81-task.ys`): step lists that wait across ticks.** YAMLScript has no async/await;
  a task is the way to write "wait a second, send a request, wait for its answer, wait for a
  key, then go on" as one list, like a promise chain. `task-run(s name steps)` starts one,
  `tasks-step(s in)` moves them on each update and returns `[s effects events]`. Steps:
  `task-call`, `task-fx`, `task-set`, `task-wait`, `task-await` (http and fs answers, with
  `timeout`, `into` and `or`), `task-until` (input), `task-wait-signal`, `task-tween`,
  `task-all`, `task-any`, `task-if` and `task-loop`. A task is plain data in the state, so it
  saves, hot reloads, rolls back and replays halfway through. `games/leaderboard` sends its
  score with one. See docs/prelude/task.md.

- **2D lights:** a `group` with `ambient: color` is lit: what it draws is multiplied by the
  ambient plus its `light2d` lights, point lights or cones (`radius`, `color`, `energy`,
  `cone`, `rot`, `soft`), moved and scaled with the group. `unlit: true` skips the lights.
  Desktop, WebGPU and WebGL2 draw them the same. Scene files light themselves with
  `look: {light: radius}` and a top-level `ambient`, and the editor shows each light's
  radius or cone with a handle to resize and turn it, edits radius, colour, cone and energy
  in the inspector, adds a light from the Add menu and sets the scene's ambient. New sample
  `games/lantern`. See the README's "2D lights" and docs/prelude/scene.md#lights.

- **Leaderboard template:** `backend/leaderboard` is a leaderboard Cloudflare Worker to deploy
  to your own account (one Durable Object per board, on the free plan). Games use it with the
  `http` effect: `GET /boards/<board>?limit=N` and `POST /boards/<board>/scores`, the same API
  as `scripts/mock-leaderboard.py`. Each board sets its score range, higher or lower is better,
  every score or each player's best, a name length, a size and a per-address rate limit;
  sending can need a shared key or a login token (the relay's accounts). CORS for browser
  builds. `games/leaderboard` runs against `npx wrangler dev` unchanged. See docs/leaderboard.md.

- **3D parents:** `parent:` works for 3D entities too (an `[x y z]` pos, or a list rot). A
  child's pos turns with its parent's rotation, rotations multiply (a world rot is a
  quaternion unless both are yaws, which add up), scales multiply per axis, and mesh looks
  draw at the world pose. `scene-attach`, `scene-detach`, `scene-set-world`,
  `scene-to-world` and `scene-to-local` work in 3D. An entity with a 3D rot and a parent was
  an error before. The editor's 3D tool shows and moves children where they are drawn. See
  docs/prelude/scene.md#parent-and-child-entities.

- **Parents in the editor:** the entity list is a tree (prefab instances show their children);
  drag a row onto another to make it a child, between rows to make it a sibling, or below the
  last row to make it a root, or pick the inspector's new **Parent**. Each keeps where it is in
  the world. The view shows, picks, drags and nudges children where they are drawn and writes
  their local values; alt+click selects the top ancestor. Delete, duplicate, copy and paste take
  the children along, and renaming fixes them. New `--cmd` commands `attach` and `detach`; `get`
  replies an entity's `world` pose. See docs/editor.md.

- **Scene and prefab format 2: overriding inside lists, and saying "empty".** In a list of
  maps that all have a different `name` (a look made of parts), an entity's items now
  merge into its prefab's by name instead of replacing the whole list. Keys starting with
  `$` are merge directives: `{$delete: true}` removes a prefab's key or a named item, and
  an item with `$replace: true` makes its list replace the prefab's whole. `null` is a plain
  value (the LDtk importer's empty fields stay `null`). Format 1 files keep their meaning:
  they are upgraded as they are read (each `null` in an entity becomes `{$delete: true}`),
  and the editor saves format 2, which engines before this one refuse by name. A key of
  your own starting with `$` in an entity is now an error that names it.
  `scene-merge(prefab e)` and `scene-upgrade(doc)` are new. See
  docs/prelude/scene.md#prefab-overrides.

- **Parent and child entities:** a scene entity with `parent: <id>` keeps its `pos`, `rot` and
  `scale` relative to that entity, so turrets, held items and multi-part characters move
  together. `scene-posed` gives the world pose (same as before for entities without a parent),
  `scene-draw` draws a child after its parent with its `z` added to the parent's, `hidden: true`
  hides an entity and its subtree, and `inherit: [pos]` follows without turning. New:
  `scene-attach`, `scene-detach` (both keep the world pose), `scene-remove` (the subtree and its
  bodies), `scene-set-world`, `scene-to-world`, `scene-to-local`, `scene-children`,
  `scene-descendants`, `scene-root`, `scene-world-all`, `scene-follow-bodies` (kinematic child
  bodies) and `scene-check`. A prefab may have `children:`, instanced as `<id>/<name>` and
  overridden by name; `scene-instance` spawns a prefab with its children from code.
  `games/rig` shows them. See docs/prelude/scene.md#parent-and-child-entities.

- **Rollback netcode:** `netcode: rollback` in `config()` (ysc only) runs online play ahead on
  guessed inputs and re-runs the ticks a wrong guess touched, so a slow network no longer slows
  the game the way lockstep does; `rollback-window` caps the re-run (default 8) and the delay
  defaults to 2. Desktop and browser play together. One-shot sounds and rumbles play once, never
  again on a re-run. `pong` and `tumble` opt in; other games stay on lockstep, and
  `run --netcode` (`&netcode=` in the browser) tries a game either way. See
  docs/multiplayer.md#rollback.
- **Browser: Canvas 2D is gone (Breaking for very old browsers).** The page draws only with
  the engine's own wgpu renderer, on WebGPU or WebGL2, so every browser draws what the
  desktop draws (shaders, 3D, `post`, TTF outlines, particles). A browser with neither now
  shows a message saying so instead of a game drawn without shaders; `?renderer=canvas` is
  gone. `requires: [shaders]` and `requires: [3d]` always hold in the browser now.
  `bundle --web` always needs `web/engine/pkg` (`scripts/build-web.sh`), libys exports too.
- **Plugin manifests:** a plugin can have a `plugins/<name>/plugin.yaml` with its `name`,
  `version`, `engine` (refused on an older engine, as config `engine:` is), `kind`,
  `requires` (other plugins; a missing one stops the game by name) and `description`.
  `plugin-info(name)` returns it. Only `kind: ys` runs; `kind: component` is kept for
  WebAssembly component plugins (#101) and is refused with a clear message for now.
  Config `plugins: {<name>: {...}}` holds each plugin's settings, read with
  `plugin-config(name)`; settings for a plugin the game doesn't have warn. `games/sparks`
  has a `trail` plugin that shows both, and the editor's ruler a manifest. See
  docs/plugins.md.
- **Config warnings:** a `config()` key the engine doesn't know (with "did you mean" for a
  near name), a value of the wrong type, and a key newer than the game's `engine:` each give
  one warning when the game loads, instead of nothing. `zoom` and `relay` are read when the
  game starts, and a hot reload that changes them says a restart is needed. `vfx-quality` is
  now listed in the README's config block. The browser doesn't warn yet.
- **Unknown keys in particle and effect files are warnings:** a key the engine doesn't know
  (at the top of a `particles/` or `vfx/` file, in a block's or cue's settings, or a param a
  cue passes that the system doesn't declare) no longer stops the system or effect. It plays
  without the key, the engine prints `warning: particles/fire.yaml: ...` (or `vfx/...`; the console in
  the browser), and `particle-check` / `vfx-check` still list it, as a message starting with
  `warning: `. `check-warning?`, `check-errors` and `check-warnings` split the two. This makes
  these files follow stability rule 4 (an older engine ignores keys a newer one added).
  Unknown block names and cue kinds are still errors.
- **Relay test lag:** `gay-engine serve --lag MS --jitter MS [--lag-seed N]` holds what the
  relay sends each player, WebSocket messages in order and datagrams each on its own, to try
  online games on a slow network from one machine. The Cloudflare Worker takes `LAG_MS` and
  `JITTER_MS` under `wrangler dev`. `web/net-physics.e2e.mjs` takes `--lag`, `--jitter` and
  `--relay`, and runs any game. Off by default. See docs/multiplayer.md.
- **One wasm module in the browser:** ysc, the wgpu renderer and the particle evaluator are now
  one module, `web/engine` (7.6 MB, 2.3 MB gzipped), loaded once by `web/wasm.js`;
  `scripts/build-web.sh engine` builds it (`ysc`, `render` and `particles` still work and build
  it too). Web exports ship `engine/pkg/` instead of `ysc/pkg/`, `render/pkg/` and
  `particles/pkg/`. Physics stays a module of its own.
- **`requires:` in config:** `requires: [webgpu, physics]` lists the capabilities a game
  can't run without (`webgpu`, `shaders`, `3d`, `physics`, `net`, `http`, `audio`,
  `gamepad`, `clipboard`). The desktop engine and the browser check it before the game
  starts and stop it with a message that says what is missing and why; an unknown name is an
  error that says a newer engine may have it. See README's config section.
- **Rollback groundwork (engine side):** the engine can keep a tick as a rollback frame and go
  back to it (the state, the tick, the physics world, a `tick-rate` change and the `locale`),
  and run an update without `view`. Nothing changes for games yet; online play is still
  lockstep. `gay-engine bench --rollback` prints what a rollback of 8 ticks would cost each game
  (docs/performance.md).
- **Effect files:** `vfx/<name>.yaml` holds an effect: a short timeline of cues (particles,
  a flipbook sprite, a nested effect, a sound, a shake, a flash, hitstop, slow-mo, a rumble, a
  `post` shader) with `params` and `events`. `vfx-init` keeps the files in the state,
  `vfx-play(s "hit" x y)` plays one, `vfx-step` fires its cues (sounds and rumbles come back as
  effects) and `vfx-view` draws it; `vfx-move`, `vfx-param` (only `live: true` params: what
  `spawn` and `init` read is fixed at play), `vfx-stop` (with a fade) and `particle-play` for
  a lone burst. Seeds come from a counter, not `roll`; effects run on game time (hitstop
  freezes them) or `clock: real`, and turn games tick while one plays. A moving emitter keeps a
  15 Hz path so world-space particles stay where they were born. `vfx-check` lists problems.
  `env.vfx`, live edits, bundles and `format:` as for the other files. `{particles ...}` takes
  `rate` and `until`, and systems drawn with params are read once, not every frame.
  `games/juice` fires its shakes, flashes and sparks from effect files. See docs/vfx.md.
- **Particle files draw:** `{particles: fire, t, seed, x, y}` in a view draws a system from
  `particles/`, every particle worked out from its age and the seed, so the state keeps a
  clock, not the particles. Same pixels on desktop, WebGPU, WebGL2 and Canvas 2D; replays,
  shots and rejoins match. Takes `rot`, `scale`, `with` (params), `burst` and `path`.
  `vfx-quality` in `config` or `--vfx-quality` thins effects evenly (Canvas 2D draws half
  by default; `?vfx-quality=1` for all). `gay-engine vfx-strip` saves a contact sheet of a
  system at several ages. `rects` take `rots`. `games/sparks` draws its fire, embers and
  fireworks from files. Not yet: `collide`, `events`, stepped particles.
- **`rich-escape` keeps backslashes:** it now puts a `\` before every `[` and `]` instead of
  turning `[` into `[lb]`, so text that has a backslash just before a bracket (a player
  named `a\` followed by `[b]`) shows exactly as written. Found by fuzzing.
- **Null settings take their defaults:** a particle emitter setting that is `null` (`y:`
  with nothing after it) now takes its default, as `particle-check` already assumed,
  instead of stopping the game; so does a timeline key's `ease: null` (linear).
- **LSP:** a message whose `Content-Length` is over 64 MB is refused instead of allocated.
- **Broken sound files:** a WAV file whose header gives a sample rate of 0 is an error
  (the sound doesn't load) instead of a crash. Found by fuzzing.
- **`read-string` with a short `\u` escape:** a string that ends in the middle of a `\u`
  escape (`"\u12"`), or has a multibyte character among its four digits, is now an error
  instead of stopping the game. Found by a Kani proof.
- **Particle files:** `particles/<name>.yaml` holds a particle system in stages of blocks
  (`spawn`, `init`, `update`, `output`, plus `events`), with custom per-particle `attrs` and
  `params` (`live: true` ones may change while an effect plays). `init` gets them as
  `env.particles`; they reload live, ship in bundles and carry `format:` like the other
  files. The flat settings `particle-emitter` takes work as shorthand (`particle-stages`).
  `particle-check` lists problems, including a live param read in `spawn` or `init`. See
  docs/prelude/particle-file.md.

- **Additive blending:** any draw command (or a whole `group`) takes `blend: add`, which
  adds its colour instead of covering what is under it: glows, fire, sparks, light. It
  works with `defshader` shaders, inside clipped groups, on desktop and in the browser
  (WebGPU, WebGL2, and Canvas 2D as `lighter`). Particle emitters take `blend` too.
- **`sprites` batch:** `{sprites: [x y w h ...], sprite: name}` draws many copies of one
  image in one command, with `colors`, `rots` and `regions` per sprite. Particle emitters
  take `sprite: name` to draw their particles as that image. `games/sparks` uses both for a
  soft glow under its fire and fireworks.
- **Canvas 2D sprite colour:** sprites and tilemaps now fade and tint by `color` in the
  Canvas 2D fallback too, as on the GPU (the tint is rounded to 16 levels a channel).
  Before, they drew opaque and untinted there.
- **Accessibility basics** ([docs/accessibility.md](docs/accessibility.md)): the ui theme's
  `text-scale` makes every widget's and label's text bigger, with `ui-em` to size rects
  to match and `ui-set-theme` to change it from a settings screen. `ui-theme-high-contrast`
  is a white-on-black theme with borders around widgets and a thick focus ring (new theme
  keys `border` and `focus-line`), and a label's `"color"` may name a theme color
  (`"dim"`) so it follows. The `content-scale` effect zooms a resizable game. The editor's
  toolbar has an **Aa** menu for zoom and high contrast, kept per user (the editor's save
  slots now live in the user's data folder). `games/widgets` has an Accessibility page.

- **HTTP requests:** the `http` effect sends a GET, or a POST with a JSON body, to a host
  the game lists in `config()` (`http: [scores.example.com, "localhost:8787"]`; requests
  are off without the list). The answer comes in a later input as `input.http`, keyed by
  the request's id (`{"ok" true "status" 200 "body" data}`), so the game keeps running
  while a request is out. Answers are recorded, so `replay`, `shot` and `test` play them
  back without the network. Desktop (rustls) and browser (`fetch`; the server must allow
  the page with CORS). Off in online games and hosted games. Prelude: `http-get`,
  `http-post`, `http-ok?`, `http-body`, `http-error`. New `games/leaderboard`, with a mock
  server in `scripts/mock-leaderboard.py`.

- **Rich text:** the new `rich` prelude module draws BBCode-style markup,
  `"Press [key jump] to [color=gold]jump[/color]"`: `[b]`, `[i]`, `[color]`, `[icon name]`,
  `[key action]`, `[wave]`, `[shake]`, `[lb]`/`[rb]` and `[nomarkup]`, wrapped to a width
  (CJK too), aligned, with outline and shadow, and a typewriter (`"chars"`). Games add their
  own tags (expansions, styles and per-letter effects) in `rich-tags`. Unknown tags stay as
  text. The markup goes in `lang/` tables as it is. See docs/prelude/rich.md and
  `games/dialogue`.
- **Bold and italic text:** the `text` command takes `bold: true` and `italic: true`, faked
  from the one font (a second copy a little to the right, and a slant), in TTF fonts and the
  bitmap font, on desktop and in the browser. Widths don't change.

- **Open relay warning:** `gay-engine serve` still listens on every interface by
  default, for LAN play, but now warns when it has no `--token` or `--jwt-key`, since
  anyone who can reach the port can join. The warning names `--token` and
  `--host 127.0.0.1` (this machine only). No warning on a loopback host.

- **Text outlines and drop shadows:** the `text` command takes `outline: [width color]`
  and `shadow: [dx dy color]`, in TTF fonts and the bitmap font, on desktop and in the
  browser (wgpu and Canvas 2D). Readable HUD text over a busy game no longer needs the
  text drawn 9 times. `text-width` is unchanged. `ui-label` takes `"outline"` and
  `"shadow"`, and the UI theme's `label-shadow` shadows every label. `games/typeset`'s
  title shows both.
- **Parallax and image layers:** tilemap layers and looks in scene files take
  `parallax: p` (or `[px py]`), and `layers:` may hold image layers,
  `{image: sky, parallax: 0.2, repeat: x}`. `scene-camera-view` scrolls each at its own
  speed, measured from where the camera started (so the editor shows them where the file
  puts them), and draws repeating image layers across the whole view. `limits: tilemap`
  leaves parallax layers out. `games/skyline` now uses a scene with a camera.
- **Pointer lock and mouse motion:** `input.mouse` gains `dx`/`dy` (motion since the last
  update, in canvas pixels) and `locked`. `{"cursor" "lock"}` hides the pointer and holds it in
  the window, so the motion keeps coming at the edge (mouse look); any other cursor lets it go.
  In the browser it takes hold after a click, and Escape lets it go. Prelude: `mouse-delta`,
  `mouse-locked?`. `games/cubes` turns the camera with the mouse after a right click. Recordings
  from before replay as before (`dx`/`dy` 0).
- **Gamepad rumble, window icon and cursors:** the `rumble` effect
  (`{"rumble" 0 "strong" 0.8 "weak" 0.3 "secs" 0.2}`, or `input-rumble`) shakes a pad, with
  gilrs force feedback on the desktop and `vibrationActuator` in the browser. `icon: name` in
  `config` makes `assets/<name>.png` the window icon and the browser page's favicon. The
  `cursor` effect also takes `none` to hide the cursor and `{"image" name "hot" [x y]}` (or
  `input-cursor-image`) for an `assets/` PNG. All are output only, so replays don't change.
  `games/juice` and `games/inputs` use them.
- **Nine-slice and repeating sprites:** a `sprite` command takes `slice: [l t r b]` to keep
  its corners at their pixel size while the edges and middle stretch (or repeat with
  `slice-mode: tile`), and `repeat: true | x | y` with `offset: [u v]` to tile an image
  across its box and scroll it. Atlas regions may carry a `slice`. The ui theme gains
  `panel-sprite` and `button-sprite`. Desktop, WebGPU/WebGL2 and Canvas 2D draw the same
  pieces. New sample `games/skyline`.
- **Sound voices, loops and fades:** a `sound` with an `"id"` (or `"loop" true`) is a voice
  that keeps playing: the same id again changes its volume, pitch and pan live, and
  `{"sound-stop" "car" "fade" 0.3}` (`stop-sound`) stops it; a restart stops them all.
  `"fade"` fades a voice in, and on `music` crossfades from the old track
  (`play-music("boss" 1 1.5)`, `stop-music(2)`). `play-sound(["step1" "step2"])` plays one
  of several, picked by `fx` with the state's seed so replays match, and
  `play-sound-at(s name pos)` pans and fades a sound by the scene camera. Desktop and browser.
- **Geometry helpers:** a new `geom` prelude module for lines and polygons: where two
  segments cross, the nearest point on a segment, rays against segments, rects, circles
  and polygons (lasers, line of sight), point in any polygon, area, centroid, bounds,
  convex check, placing a shape (`poly-transform`), convex hulls, and overlap and push-out
  for convex polygons. Also `v-dot`, `v-cross`, `v-lerp`, `v-perp` and `v-rotate`. See
  [docs/prelude/geom.md](docs/prelude/geom.md).
- **Curves:** a new `curve` prelude module: cubic and quadratic Bézier points, Path2D-style
  node lists with handles (`curve-bezier-points`), smooth curves through points
  (`curve-catmull-points`, centripetal Catmull-Rom), and `curve-bake` / `curve-at` for the
  point and heading at any distance along a curve. `path-follow` also walks a baked curve.
  See [docs/prelude/curve.md](docs/prelude/curve.md).
- **Smooth sprite filtering:** `filter: linear` in `config()` draws sprites and tilemaps
  smoothly (bilinear, with mipmaps so big images drawn small don't shimmer) instead of
  with sharp nearest pixels; `filter: nearest|linear` on a `sprite` or `tilemap` command,
  a scene look or a tilemap layer chooses for that draw. The default stays `nearest`, so
  games draw as before. Canvas 2D in the browser uses its image smoothing.
  `games/sprites` shows one HD image both ways.
- **`gay-engine movie`:** turn a `--record` recording into a movie for a trailer or a
  README: PNG frames, an animated GIF, or an mp4 (or webm, mov, mkv) when `ffmpeg` is on
  the PATH. It plays the recording headless, as `shot` does, so the frames are exact;
  `--from`/`--to` pick the span, `--fps` and `--scale` the frame rate and size. No sound yet.
- **Editor Text tab:** the Assets tool lists the languages in `lang/` with how many strings
  each lacks, shows the missing keys with the default's text, and adds a translation as one
  line at the end of the file (comments stay). Agents get `{cmd: lang-get}` and
  `{cmd: lang-add, locale, key, text}`.
- **Translations:** string tables in `lang/<locale>.yaml` and the
  [lang](docs/prelude/lang.md) prelude module: `tr("menu.start")` gives the text in the
  player's language (from the system or the browser, or `--locale`), falling back to the
  game's `default-locale`, with `{name}` placeholders and plural forms. `set-locale` switches
  the language (a setting like the volume), `locales` and `locale-name` make a language menu,
  and `lang-missing` lists untranslated keys. The tables reload while the game runs and ship
  in bundles and the browser. `games/polyglot` shows it in five languages.
- **Concave polygons and thick polylines:** `poly` fills any simple polygon (stars, L shapes,
  arrows), not only convex ones, and `pick` follows its shape instead of its convex hull. The
  new `polyline: [[x y] ...]` draws a thick line through many points with `width`,
  `joint: miter|round|bevel`, `cap: butt|square|round`, `closed` and `colors` per point, on
  desktop, WebGPU/WebGL2 and Canvas 2D; scene looks take it too. A `poly` with an outline
  width (`line: 3`) no longer fails as a bad `line` command. `games/lines` shows them.
- **Memory limit for game code (ysc):** a game whose memory grows past 1024 MB stops with
  an error, as an endless loop does, instead of the operating system killing the engine
  (or the editor, with its unsaved work) or the browser crashing the tab. `memory-limit`
  in `config` sets another limit, in MB. In the browser every game on a page shares the
  page's limit.
- **`games/ldtk-demo`:** LDtk's "Typical TopDown" sample as a small game made only from the
  imported scenes: walls from the IntGrid layer, doors with keys and buttons from LDtk fields
  and entity references, and walking between rooms with `ldtk.neighbours`.
  [docs/ldtk.md](docs/ldtk.md) gains the workflow and a walkthrough of the demo.
- **Editor frame clips:** the Assets tool has a **Clips** tab for the frame clips in
  `animations/`: a preview that plays (or steps frame by frame), editing frames, fps or
  durations and loop with the game showing the change, Save and Revert, and drag a clip
  into the view for an entity that plays it. **Clip** makes one from the regions picked in
  Files. Agents get `{cmd: frame-clip, clip, t, set, save}`.
- **Chinese, Japanese and Korean text measures right:** `text-width` (and so `text-wrap`,
  `text-height` and the UI kit's centring and fitting) used to measure only ASCII and
  Latin-1 in fonts with more than 1024 characters and everything else as the missing
  glyph. Now every character a font has measures its own advance, on desktop and in the
  browser (the font metrics list big fonts' advances as ranges). The browser's Canvas 2D
  text also places those characters at the right advance now.
- `text-wrap` breaks Chinese and Japanese text, which has no spaces, between characters,
  but never before closing punctuation or small kana (`。` `」` `っ`) or after an opening
  bracket (`「` `（`). Korean still breaks at spaces.
- **Relay limits** (`gay-engine serve` and the Cloudflare Worker): messages are at most
  1 MiB and about 1200 a second (4 MiB a second) per connection; `serve` holds at most
  1000 rooms, 1024 connections and 32 from one IP address (`--max-rooms`,
  `--max-connections`, `--max-per-ip`, 0 for no limit), times out WebSocket handshakes
  after 10 s and drops a player it can't send to for 10 s. The Worker caps a room at 64
  sockets and its lobby at 32 per address and 400 listed rooms. Room names and game
  titles are at most 200 bytes online. No normal game comes near these; see
  [Hosting a relay](docs/multiplayer.md#hosting-a-relay). The default host is unchanged.
- **Editor LDtk panel:** pick **ldtk-import** in the Tool menu to see what an import of an
  LDtk project would write (new, changed and hand-edited files, warnings), import it, and
  **Watch** it: each save in LDtk imports again and the open scene updates (see
  [docs/ldtk.md](docs/ldtk.md#the-editor-panel)). Editor plugins can define
  `ed-<name>-update(s in)` to run on every update whichever tool is picked.
- **Volume settings:** the `{"volume" {"master" 0.8 "music" 0.5 "sound" 1}}` effect sets
  the player's levels (0 to 1, each 1 at start; a level left out keeps its value). They
  scale every later sound and change the music at once, on the desktop and in the browser,
  so an options menu no longer has to multiply every `play-sound`. The prelude's
  `set-volume` builds it from key-value pairs or a saved settings map, and `init` may
  return it (the desktop now honours `volume` from init, as the browser did). Delve has
  M (music on/off) and V (volume) keys, saved in its `settings` slot.
- **No more stuck keys after focus loss:** when the window (desktop) or the game's canvas
  (browser: another element, window or tab) loses focus, every held key and mouse button
  is released and touches end, so games see them in `released` instead of keeping them
  held until pressed again (Alt+Tab while walking or dragging). In the browser a mouse
  button let go outside the canvas is released too.
- **Crash logs move out of the bundle too:** a desktop bundle writes `crash.log` next to
  its saves in the player's data folder (`~/.local/share/<game>/crash.log` on Linux)
  instead of next to its binary, so a read-only install still gets a log.
- **Desktop bundles save to the player's data folder** (`$XDG_DATA_HOME/<game>/saves/`, else
  `~/.local/share/<game>/saves/` on Linux; `~/Library/Application Support` on macOS,
  `%APPDATA%` on Windows) instead of `game/saves/` inside the bundle, and print the path
  when they start. Slots an older bundle wrote to `game/saves/` are copied over once.
  `run` on a game folder still uses `<game>/saves/`.
- `gay-engine shot` exits with an error when the game fails (to load, or during the
  ticks). It still writes the picture, with the error drawn on it.
- **New docs:** [docs/getting-started.md](docs/getting-started.md) builds a small game from
  an empty folder, [docs/troubleshooting.md](docs/troubleshooting.md) covers build, window,
  GPU, sound and browser problems, and [CONTRIBUTING.md](CONTRIBUTING.md) covers working on
  the engine. The README now describes ysc as the runtime and has a Known limits section.
- **Editor terrain setup:** the Assets tool's **Terrains** button sets up a tileset's
  terrains on a sprite sheet: click the edges and corners of each tile (its peering
  bits) to give it a mask, drag to paint more, or fill a terrain from a standard layout
  (`sides-4x4`, `wang-4x4`, `blob-47`) at a tile; Save writes `tilesets/<name>.yaml`.
  `edit --cmd` gains `terrain-bits` (read or set a tile's mask) and `terrain-setup`
  (open it, for shots). See docs/editor.md, "Setting up terrains".
- A `justfile` lists the repo's development commands (`just` to see them). `scripts/build-web-render.sh`,
  `-physics.sh` and `-ysc.sh` are now `scripts/build-web.sh render|physics|ysc`, and
  `scripts/get-ys-wasm.sh` is `scripts/get-libys.sh --wasm`.
- **Breaking: ysc is the default runtime.** Games run on ysc, the engine's own YS runtime,
  on the desktop and in the browser; no libys or ys.wasm is needed, and desktop bundles
  and web exports no longer ship them. What can differ from libys: maps of more than 8
  entries keep insertion order (so `scene-view` over many entities can draw in another
  order), recursion stops at about 1,000 calls deep, there is no Java/Go interop, and a
  tick that runs past 5 s stops. To keep a game on libys for now, pass `--runtime libys`
  (`GAY_ENGINE_RUNTIME=libys`; in the browser `?runtime=libys`, with `scripts/build-web.sh
  --libys`); a bundle made that way ships libys. libys is removed in the release after
  this one. Online rooms only seat players on the same runtime.
- **Faster ticks on ysc:** ticks call the game's driver directly instead of compiling a
  snippet each time (the fixed cost per tick drops from about 3.4 ms on libys to 0.02 ms),
  and the desktop engine uses the mimalloc allocator. The 1000-entity swarm probe ticks
  in about 2.6 ms (libys: 14.3 ms). `scripts/perf.sh` checks ysc against
  `perf/baseline-ysc.json`.
- **Browser editor on a static host:** edit.html on a host without serve.py (the REPL
  artifact, `web/build-artifact.sh`) now loads the edited game's code too, so the game runs
  in the view instead of "This folder has no game yet".
- **ysc stops endless loops:** on ysc, a tick that runs longer than 5 s (a load or a
  hot reload: 20 s) stops with "stopped after 5 s: this kept running (an endless loop?)"
  instead of freezing the engine or the browser tab. `try` can't catch it. Values nested
  thousands deep (a vector in a vector in ...) no longer crash the browser when freed.
- **Online play keeps to one YS runtime:** `hello` and `list` carry the engine's
  runtime (`libys`, which ys.wasm matches, or `ysc <version>`). The relay turns away a
  player whose runtime differs from the room's, with a message naming both, and the
  lobby lists only rooms on your runtime. The desync check works on ysc, with ysc's own
  hash, the same on the desktop and in the browser.
- **ysc in the browser:** add `?runtime=ysc` to a browser page (player, REPL or editor) to
  run it on the engine's own runtime, built to wasm (`scripts/build-web-ysc.sh`, part of
  `scripts/build-web.sh`): games load in under half a second instead of 20-30 s, and the
  browser editor no longer crashes in ys.wasm.
- **The ysc runtime:** `--runtime ysc` (or `GAY_ENGINE_RUNTIME=ysc`) runs games on the
  engine's own YS runtime instead of libys: no libys needed, games load in a fraction of
  a second, ticks are many times faster, and errors name the function they happened in.
  libys is still the default. Maps keep insertion order at every size on ysc, so code
  that walks a map of more than 8 entries (for example `scene-view` over many entities)
  can see a different order than on libys.

- **Editor path preview:** in the Tiles tool, shift-click two cells to see the cheapest
  path between them and its cost (Diagonal, Clear, and a Solid field; solid and cost tiles
  come from the layer's tileset). `gay-engine edit <dir> --cmd '{cmd: path, from: [1, 1],
  to: [9, 9]}'` replies with the cells, steps and cost, or why there is no path, so a script
  can check that a level is solvable. `games/maze`'s tileset gives mud `cost: 3`.
- **Editor Input tool:** pick **input** in the editor's Tool menu to edit `input.yaml`: the
  actions games get (the file's and the defaults), their keys by name, "press a key to
  add", remove, rename, repeat, new actions, the dead zone and shared keys marked. The game
  in the view gets the edited file before it is saved. New `--cmd` commands `input-get`,
  `bind`, `unbind`, `input-action`, `input-set`, `input-save` and `input-revert` do the same
  for agents. The editor also watches `input.yaml` for outside changes.
- **On-screen touch controls:** `input.yaml` can place buttons (circles or rects) and
  sticks with a `touch:` section, anchored to a corner or edge. Fingers on them hold
  `touch-<name>` keys (a stick also `touch-<name>-left` ... with analog strength), which
  bind like any key; a control's `action` / `actions` binds them for you.
  `input-actions` reads `input.touches` for them and returns `"touch"`;
  `touch-controls-view(act)` draws the controls once the screen has been touched, and
  `touch-control-at` tells a game which control a click is on. `games/inputs` has a stick
  and three buttons for phones.
- **Scene camera in the editor:** with nothing selected the inspector shows a Scene
  section (the scene's `size` and its `camera:` fields, Add / Remove camera, Preview
  camera), **Camera** in the toolbar draws the camera's start view, drag zone and limits
  over the view, C previews the game camera's view, and `--cmd` gains `scene-set`
  (scene-level twin of `set`) and `preview-camera`. While editing, a game drawn through
  its scene camera now lines up with the editor's markers and tools (they missed when
  the camera wasn't at the origin).
- **Editor terrain brush:** for a tilemap layer with a `tileset`, the Tiles tool shows a
  Terrains row (one swatch per terrain) above the palette; painting a terrain writes its
  name, and the view shows the cell and its neighbours with their resolved edge and
  corner tiles as you paint. The editor reads `tilesets/` and follows changes to it.
  New `edit --cmd` commands: `tileset-get` (with `layer`, the cells as drawn),
  `tileset-set` (a draft the view draws with at once), `tileset-save`, `tileset-revert`,
  and `tool` (pick a tool, so a shot shows its panel).
- **Faster loading:** the compiled prelude is cached, so a game starts in about 0.3 s
  instead of 3 s on the desktop, and the browser loads it in about 3 to 5 s instead of
  about 19 s (see docs/performance.md). The editor's code is cached too. The cache lives
  in the user's cache folder (`GAY_ENGINE_CACHE=DIR` moves it, `=off` turns it off) and
  in IndexedDB in the browser; `bundle --web` ships `src/prelude.clj`.
- **Input actions file:** `input.yaml` at a game's root (`format`, `deadzone`, `actions`;
  an action is a key list or `{keys, repeat}`) reaches `init` as `env.input`, live-reloads
  as the `"input"` of `input.scene-edit`, and ships in bundles and the browser.
  `input-binds(env)` merges default-actions, the file and the player's saved rebinds;
  `input-save-binds` saves only the rebinds. `input-actions` gains a `"strength"` map
  (sticks and triggers give 0..1, `action-strength`; `input-axis` / `input-vec` accept it)
  and, given the last result, held-time `repeat`. New `input-binds-conflicts`,
  `key-label`, `input-file-edited` and a rebinding menu, `ui-rebind-list`.
  `input-actions` returns one more key, `"strength"`; old bindings work as before.
- **Tilesets and terrain autotiling:** `tilesets/<name>.yaml` (sheet, tile size, per-tile
  data and terrains; `format:` as for scenes) reach `init` as `env.tilesets`, live-reload
  under `"tilesets"` in `input.scene-edit`, and ship in bundles and the browser. A terrain
  picks edge and corner tiles from its neighbours in mode `sides` (16 tiles), `corners`
  (16) or `blob` (47), from a standard layout (`sides-4x4`, `wang-4x4`, `blob-47`) and/or
  tiles by mask (`"n e"`, `full`), with variants picked by a hash of the cell. A scene
  tilemap layer with `tileset: <name>` keeps terrain names in its grid and draws the
  resolved tiles (`drawn`), worked out on spawn and live edits, not per frame. New
  terrain module: `terrain-resolve`, `terrain-resolve-at`, `terrain-mask`, `terrain-tile`,
  `tileset-check`. `games/maze` grass now has edges.
- **`tilemap` cells as `[col row]`:** a cell can name a sheet tile by its column and row
  (with `tile`), besides an index or a region name.
- **Tweens module (`74-tween.ys`):** one-line tweens of entity fields and state
  values, kept as plain data in `s["tweens"]`: `tween-to(s "door" "pos" [320 96] 0.4
  "out-quad")`, then `tweens-step(s in.dt)` once per update writes the values and
  returns `[s events]`. Steps combine with `tween-seq`, `tween-par`, `tween-delay` and
  `tween-call` (events), run with `tween-run` (options `loops`, `yoyo`, `speed`,
  `replace`), and stop or pause with `tween-stop`, `tween-stop-target` and
  `tween-pause`. A tween on `pos`/`rot` of an entity with a physics `body` throws.
  The step builder is `tween-prop`; the ease module's low-level `tween` /
  `tween-step` / `tween-value` are unchanged. `games/juice` moves its HUD with tweens.
- **Touch input:** `input.touches` lists the fingers on the screen as
  `{"id" "x" "y" "pressed" "released"}` in canvas pixels, on desktop touch screens
  (winit) and in the browser (pointer events; the canvas no longer scrolls or zooms
  the page on touch). The first finger also drives the mouse on the desktop. Touches
  are recorded and replayed, wake turn-based games, and reach hosted games over their
  canvas. Hand-written input files get `touches: []` filled in.
- **Camera module (`73-camera.ys`):** `camera-step(cam target w h dt)` follows a target
  with a dead zone (`drag`), smoothing, `limits` (a small level is centred), a trauma
  shake with rotation (`camera-shake`) and pixel `snap`, on the same camera map
  `camera-view` draws. A scene file's top-level `camera:` (`follow: player`,
  `limits: tilemap`, ...) is read by `scene-camera-init`, `scene-camera-step`,
  `scene-camera-view` and `camera-mouse`. The juice camera functions are unchanged.
  `games/maze` now has a level bigger than the screen.

- **Pathfinding upgrades:** `tilemap-path` takes a `"cost"` option (a map or function of
  the tile value; `nil`/`false` = impassable), and is several times faster on big maps.
  `world-to-cell`, `cell-to-world`, `cell-center`, `tilemap-hit?` and `tilemap-move` take an
  optional origin (`[x y]` or `{"origin" [x y]}`) for layers drawn away from (0, 0). New in
  `67-path.ys`: `tilemap-path-points` (world points, `"smooth"`), `tilemap-line-clear?`,
  flow fields (`tilemap-flow`, `flow-step`, `flow-dist`), `grid-path`, `graph-path`,
  `path-follow`, and `scene-path` / `scene-path-layer` over a spawned scene tilemap layer.
  `games/maze` has two ghosts on one flow field and mud.
- **Batch draw commands:** `rects: [x y w h ...]` and `circles: [cx cy r ...]` draw
  many shapes in one command, with one `color` or a `colors` list (one per shape), plus
  `fill`, `line` and (rects) `rot`. A flat list is much cheaper to build and send than a
  map per shape (see docs/performance.md). An `id` on a batch covers all of its shapes.
- **`particle-view` returns one batch:** a single `circles` (or `rects`) command with a
  `colors` entry per particle, instead of one `circle`/`rect` command per particle. It
  draws the same; a game that reads the commands it returns needs to read the batch.
- **Animation clip files:** `animations/<name>.yaml` (frames, fps or durations, loop,
  optional sheet; `format:` as for scenes) reach `init` as `env.animations`, live-reload
  while `run` is going, and ship in bundles and the browser. A scene look
  `{sprite: hero, anim: run}` plays a clip by name; `scene-animate(s dt)` steps it and
  returns `[s events]` with an `end` event when a non-looping clip finishes;
  `scene-anim-play` switches clips. New sprite helpers `anim-clip` and `anim-check`.
  Code-defined animation maps work as before.
- **Timeline clips on scene entities:** an entity with `anim: {clip: name}` (optional
  `t`, `speed`, `paused`) plays the timeline clip `animations/<name>.yaml`.
  `scene-animate` steps it and returns its events (with the entity `id`), `scene-draw`
  draws the entity posed by the clip, and `scene-posed(s id)` gives the posed entity;
  the stored entity keeps its authored values. New `scene-anim-restart`, `tl-check` and
  `tl-clip?`. The scene player now names its clip `clip` (`scene-anim-play` used to
  write `name`, which is still read).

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
