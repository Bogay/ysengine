**A plugin registry can be plain files on any static host**, such as a GitHub repo: `gay pkg publish` to a
folder also writes `index.json`, which lists every package, and `gay pkg search` reads it when the host has
no search. `gay pkg index <folder>` writes it again. A plugin's `opens: [.ldtk]` in `plugin.yaml` says
which files it is for, and the registry lists that too ([docs/plugins.md](docs/plugins.md#registries)).
