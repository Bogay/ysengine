**"Plugin" everywhere.** The website, the docs, the editor and the engine's messages now call
everything a game `requires:` a plugin, as [docs/plugins.md](docs/plugins.md) does. The editor's
Packages tool is titled Plugins (`{cmd: tool, tool: packages}` still picks it). A package is only
the `.gay` file that `gay pkg` fetches and publishes.
