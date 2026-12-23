**A relay for the `share` plugin, so public builds can send clips and bug reports.** A gay-server app
with `requires: [rate-limit, share]` keeps the Discord webhooks, takes reports only from the games it lists, limits
how many come, checks the files and posts messages with links to them, or has players send files
straight to an R2 bucket. A game names it with `"relay"` in `share-start`.
`examples/server/share-relay` is the app, for your own machine or Cloudflare Workers
([docs/plugins/share.md](docs/plugins/share.md#a-relay)).
