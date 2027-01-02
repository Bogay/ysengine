# Licences and third-party notices

GAY Engine is released under the [MIT License](../LICENSE). The engine's Rust crates (`gay-engine`,
`web/engine` and most of `crates/`) declare `license = "MIT"` in their `Cargo.toml`.

Third-party code keeps its own licence:

- `web/vendor/js-yaml.mjs` is MIT (see `web/vendor/js-yaml.LICENSE`).
- Rust dependencies are permissive (MIT, Apache-2.0, BSD, ISC, Zlib, Unicode-3.0 and similar),
  except the Symphonia audio decoders pulled in by `rodio` and boolmesh (below), which are MPL-2.0.
  MPL-2.0 is file-level copyleft: it does not affect this crate's licence, but a shipped binary must
  say where their source can be found. Rapier, parry, nalgebra and winit are Apache-2.0,
  which asks for their notices to travel with binaries.
- `crates/gay-ys-front` is a Rust port of YAMLScript's compiler (MIT) and of go-yaml's scanner and
  parser (Apache-2.0 and, for what go-yaml ported from libyaml, MIT). Its notices are in
  `licenses/`, and in the third-party notices under `other`.
- `crates/gay-desktop/src/wallpaper/cosmic-overlap-notify-unstable-v1.xml` is a protocol file of COSMIC
  under a permissive licence of its own (HPND-sell-variant), which is at its head and in the notices.
- `vendor/boolmesh/` is boolmesh with changes of ours (`vendor/boolmesh/CHANGES.md`), and stays
  MPL-2.0. Crates in `vendor/` are in the notices although they are path dependencies, with their
  source in this repo.

## Licences we accept

`deny.toml` lists the licences a crate may have. `cargo xtask licences`, a step of `cargo xtask check`,
runs [cargo-deny](https://github.com/EmbarkStudios/cargo-deny) over every `Cargo.lock` in the repo and fails on
a crate with another one, or with none. It looks at more than the notices list: at crates that only
tests and build scripts use, and at those of every system and feature.

A crate that offers a choice (`MIT OR LGPL-2.1-or-later`) passes when one of them is allowed. Code that
isn't a crate of its own, such as a port or C sources inside a crate, isn't seen: its licence is
checked by hand and listed as above.

## Third-party notices

The engine carries its own notices, in `notices.yaml` at the repo root: one entry per crate or
asset with its name, version, SPDX licence, repository and the licence files the crate ships (each
text once, in `texts`). Crates that ship no licence file get the standard text from `licenses/`.
The `native` section is the binary's crates and the editor's fonts, with one crate list for each
release target (`native.targets.<triple>`: Linux `x86_64-unknown-linux-gnu`, macOS
`aarch64-apple-darwin`, Windows `x86_64-pc-windows-msvc`), as the crates differ by system (zbus
on Linux, the `windows` crates on Windows, objc2 on macOS); the licence `texts` are shared. The `web`
list is a web export's: the crates of the `web/engine` wasm module, and js-yaml. The file is
generated at release time (`just notices`, run by `cargo xtask release`; `just notices-check` fails when it
is stale), so `cargo install --git` needs no `cargo metadata`. Every build renders the text lists
from it (`build/notices.rs`) and embeds the list for its own target, as `native: {target, features,
crates, texts, other}` (`gay licenses --yaml` and `engine://notices.yaml` show that shape), `target`
being the build's own. A target that isn't listed (aarch64 Linux, say) gets the first listed target
with the same OS, else the Linux list, with a `cargo:warning`, and a `list-for: <triple>` key naming
the target whose crate list that is (the key is absent when the list is the target's own). The
engine also carries the other two targets' lists (about 2.5 MB more in the binary: each as text
and as YAML), for `gay bundle --engine`.

The native plugins compiled in are listed too, under `plugins:` (and "Native plugins compiled in"
in the text), each with its version, SPDX licence and any notice it ships (`NativePlugin`'s
`version`, `license` and `notice`) and a `purl` (`pkg:gay/<name>@<version>?engine=<engine
version>`, [plugins.md](plugins.md#package-urls)). An engine built with an app's own native plugins
(`GAY_PLUGINS`, [plugins.md](plugins.md#a-plugin-of-your-own)) makes its notices again
while it builds, from the lockfile it builds with, so the app's plugin crates and everything they
pull in are listed with the rest; so does the browser module (`scripts/build-web.sh`).

- `gay licenses` prints the notices for this binary, `--web` the ones for a web export,
  and `--self` GAY Engine's own licence. `--yaml` prints `notices.yaml` (with `--web`, only the
  web export's part).
- `gay-server` has a list of its own, `crates/gay-server/THIRD_PARTY_NOTICES.txt`: the crates of
  the program for Linux and of `gay-server.wasm`. `just notices` makes it with `notices.yaml`.
  `gay-server licenses` prints it, an app built with `gay-server build` prints it with
  `--licenses`, and the release has it next to the program and as a download.
- `gay bundle` puts `LICENSE.txt`, `THIRD_PARTY_NOTICES.txt` and `THIRD_PARTY_NOTICES.yaml`
  in every bundle, desktop or web (with `--engine FILE`, the list for the system that file is
  for: Linux, macOS or Windows, not this binary's; the crates of an app's own plugins
  are in this binary's list only), and `sbom.cdx.json`, the same crates as a CycloneDX SBOM with
  the game's plugins (`gay sbom`, [plugins.md](plugins.md#sbom)).
- A game can read the data with `{"fs" "read" "path" "engine://notices.yaml" "as" "yaml"}`, in
  `run`, bundles and the browser (see [fs](prelude/fs.md#the-engines-own-files-engine)).
  The [credits plugin](plugins/credits.md) shows it as a credits screen in one call,
  and the editor's Aa menu has the same view (**Third-party notices**).

A game's own assets (fonts, images, sounds) are the game author's to credit. The sample games
credit theirs next to them: the Outfit font (`outfit-OFL.txt`) and, for `examples/games/ldtk-demo`, LDtk's
sample level and tileset (MIT, `examples/games/ldtk-demo/assets/LDtk-LICENSE.txt`).
