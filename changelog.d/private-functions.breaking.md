**A plugin's private functions are its own.** A function a plugin defines with `defn-` is visible only
in that plugin's files, so another plugin or the game can use the same name and neither replaces the
other. **Breaking** for a game that called another plugin's `defn-` function: make it `defn`, with the
plugin's prefix. gay-server stops when two plugins define the same public name, as games do
([docs/plugins.md](docs/plugins.md#names)).
