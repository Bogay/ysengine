**Breaking: the email and share plugins take their keys from `secrets:`.** Move `EMAIL_KEY` from the app's
`env:` to its `secrets:` with the provider's host (`EMAIL_KEY: {hosts: [api.resend.com]}`,
[docs/plugins/email.md](docs/plugins/email.md)), and give `share-discord` and `share-github` the
handles of `req.secrets` (a webhook is `{hosts: [discord.com], in: url}`,
[docs/plugins/share.md](docs/plugins/share.md)). gaytekeeper and share-relay list theirs the same
way. A fetch takes `"query" {name value}`, which joins the URL's query after a secret is filled in
([docs/server.md](docs/server.md#sending-a-secret-with-fetch)).
