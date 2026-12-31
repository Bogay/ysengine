**Limits on what an uploaded package holds.** `package-check` refuses an index over 2 MB, a
`plugin.yaml` over 64 KB, and an `id`, `version`, `engine` or `requires` that is too long
([docs/server.md](docs/server.md)). YAML in a package or a creation can't use aliases to grow far
beyond its text. The registry takes no game packages, and a description of at most 500 characters. A
shelf has room for 500 MB from an account and 10,000 MB in all, unless its options say otherwise
([docs/plugins/shelf.md](docs/plugins/shelf.md)).
