# Known limits

- **Platforms.** Developed and tested on Linux x86_64 (X11 and Wayland). Each release has prebuilt
  binaries for Linux x86_64, macOS (Apple silicon) and Windows x86_64, built by the release
  workflow, but only Linux is played and tested day to day. `bundle` makes a desktop bundle for the
  platform you run it on. The browser build needs WebAssembly with SIMD and WebGL2 or WebGPU:
  Safari or iOS 16.4 (March 2023), Chrome or Edge 91, Firefox 89, or newer. An iPhone 7 and older
  can't run it. It is tested in Chromium.
- **How many things move at once.** Each tick runs your `update` and `view` in the YS
  runtime. In a cloud container (no GPU), 1000 moving entities take about 2.5 ms per tick
  and 5000 about 14 ms, against 16.7 ms for a frame at 60 ticks per second; drawing
  them with batch commands (`rects`, `circles`) instead of a map per shape keeps the view
  cheap. A few thousand simple entities at 60 ticks per second is a comfortable budget;
  past that, use a lower `tick-rate` or physics bodies, which run in Rust.
- **Recursion** stops at about 1,000 calls deep with a catchable "stack overflow"
  error. Loop with `reduce`, `loop`/`recur` or `iterate` instead.
- **A tick that runs past 5 s**, or a game whose memory goes past 1024 MB (`memory-limit`
  in `config`), stops the game (see [When something goes
  wrong](commands.md#when-something-goes-wrong)).
- **No direct interop from game code.** A game's YS can't call Java, Go or the operating
  system itself: files go through the `fs` effect (the game's own folder or the player's
  `user://` folder) and the network through the `http` effect, to the hosts `config`
  lists. Anything else goes through a plugin: a [native plugin](plugins.md#native-plugins)
  (Rust built into the engine), a [`kind: wasm` plugin](plugins.md#webassembly-plugins)
  or a [source](plugins.md#sources), including a [process
  source](plugins.md#process-sources), a program in any language in the game's
  `plugins/` folder (desktop only).
- **Online play** goes through a relay, by lockstep, or by [rollback](multiplayer.md#rollback)
  for a real-time game on ysc that opts in. There is no authoritative server and no public relay; run your own
  (`gay-server run examples/server/relay`, or [on Cloudflare](cloudflare.md)).
- **Window icon.** config's `window: icon` sets the icon of the running window (X11 and Windows;
  Wayland and macOS take the icon from the desktop file or app bundle, so it doesn't show
  there) and the browser page's favicon. The desktop bundle's binary keeps the generic icon
  in file managers.
- **Text.** The bitmap font is ASCII. TTF fonts draw any script, and `text-width` measures
  them as they draw them: shaped with HarfRust, so kerning, ligatures and scripts that join
  or reorder (Arabic, Devanagari, ...) lay out right, and right-to-left runs are ordered with
  the Unicode bidi rules. Not covered: OpenType features for a part of a line (a feature
  applies to the whole text), variable-font axes, vertical text, and `unicode-bidi`'s
  paragraph direction can't be chosen (it follows the first strong character). In a text
  field the caret and the click follow right-to-left text, but a selection that crosses
  directions is one rectangle, and the field draws such a line whole from its start instead of
  scrolling inside it.
