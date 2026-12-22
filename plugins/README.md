# Built-in plugins

Each folder here is a plugin that ships with GAY Engine but loads only into a game
that asks for it in config's `requires:` (`requires: [hex]`). See
[docs/plugins.md](../docs/plugins.md#built-in-plugins).

Layout, as for any plugin:

```
plugins/<name>/
  plugin.yaml      # name (= folder), version ("1.0"), description, engine if needed
  NN-<name>.ys     # top-level .ys files load by file name with the game's
  tests/           # tests and anything else here don't load
  README.md
  server/          # .ys files for gay-server apps, when a plugin has a half for
                   # each side (quick-match): crates/gay-server-core/src/packages.rs
```

build/prelude.rs embeds each package's top-level `.ys` files and `plugin.yaml` into the
engine; web/sources.py lists them for the browser. Prefix public names with the
package's name, and add a changelog entry (a file in `changelog.d/`) when a package's names change.
