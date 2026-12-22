**`gay pkg update` asks before a package wants more.** When a new version's `plugin.yaml` changes
its kind, requires more (capabilities or packages), or turns `override` on, and on every update of
a `kind: source` package, the update shows what it asks for and waits for a yes (`--accept`
without a terminal; **Accept what updates ask** in the editor's Packages tool)
([docs/plugins.md](docs/plugins.md#updates-that-ask-for-more)).
