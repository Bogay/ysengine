**An editor plugin says which files it touches.** `wants: {files: {read: [...], write: [...]}}` in its `plugin.yaml`
lists them, and the engine refuses its `fs` requests for any other ([Files an editor plugin may
touch](docs/plugins.md#files-an-editor-plugin-may-touch)). The editor's own plugins all have the list; a plugin without
`wants:` keeps the whole edited folder. `gay pkg update` asks before a version that wants more files.
