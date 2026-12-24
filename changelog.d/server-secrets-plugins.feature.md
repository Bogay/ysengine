**The email and share plugins take their keys from `secrets:`.** `EMAIL_KEY` goes under app.yaml
`secrets:` with the provider's host (`EMAIL_KEY: {hosts: [api.resend.com]}`,
[docs/plugins/email.md](docs/plugins/email.md)), and `share-discord` and `share-github` take the
handles of `req.secrets` (a webhook is `{hosts: [discord.com], in: url}`,
[docs/plugins/share.md](docs/plugins/share.md)). A fetch takes `"query" {name value}`, which joins
the URL's query after a secret is filled in
([docs/server.md](docs/server.md#sending-a-secret-with-fetch)).
