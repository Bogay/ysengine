# email: sending e-mail from gay-server

A gay-server plugin (not for games): sends an e-mail through a provider's HTTP API or a Cloudflare
Worker's own binding, or writes it to the log while you develop. An app wants it for sign-in links
([email-link](email-link.md) builds on it), receipts or notices. It is plain YS in
[`plugins/email/`](../../plugins/email/) over the server's `fetch` ask, so a provider works the same
on gay-server and on Cloudflare Workers.

```yaml
# app.yaml
requires: [email]
env: [EMAIL_PROVIDER, EMAIL_FROM]
fetch: [api.resend.com]
secrets:
  EMAIL_KEY: {hosts: [api.resend.com]}

# main.ys
routes =::
- [POST, /invite, invite]

defn invite(req):
  msg =::
    to:: get(req.body 'email')
    subject: You are invited
    text: Come and play at https://example.com
  email/send req msg:
    fn(r):
      if get(r 'ok'):
        text('sent')
        text(400 get(r 'error'))
```

## Using it

Turn it on with app.yaml `requires: [email]`, list the settings below in `env:`, list the
provider's host in `fetch:`, and list `EMAIL_KEY` in `secrets:` with that host
([server.md](../server.md#sending-a-secret-with-fetch)). The plugin holds a handle for the key,
and the server puts the value into the request to the provider alone. Postmark reads the key from
a header of its own, so its rule is `{hosts: [api.postmarkapp.com], in: 'header:x-postmark-server-token'}`.

| Variable | Meaning |
|---|---|
| `EMAIL_PROVIDER` | `resend`, `postmark`, `cloudflare`, `worker` or `log` |
| `EMAIL_FROM` | the sender: an address, or `Name <address>` with Resend and Postmark. Its domain must be set up at the provider. |
| `EMAIL_KEY` | the provider's API key, in `secrets:` (`wrangler secret put EMAIL_KEY` on Workers) |
| `EMAIL_ACCOUNT` | the Cloudflare account id, for `cloudflare` only |
| `EMAIL_BASE` | another base URL for the API, so a test can stand in for it (add `'env:EMAIL_BASE'` to the key's `hosts`) |

| Provider | Host for `fetch:` |
|---|---|
| [Resend](https://resend.com/docs/api-reference/emails/send-email) | `api.resend.com` |
| [Postmark](https://postmarkapp.com/developer/api/email-api) | `api.postmarkapp.com` |
| [Cloudflare Email Service](https://developers.cloudflare.com/email-service/api/send-emails/rest-api/) | `api.cloudflare.com` |

With `EMAIL_PROVIDER=worker`, a Cloudflare Worker sends the message itself: there is no key and no
host for `fetch:`, and app.yaml's `workers.mail` says whom it may write to
([server.md](../server.md#sending-mail-from-a-worker)). Without a domain of its own it reaches only
addresses confirmed in the Cloudflare account, so it is for mail to the site's owner. On gay-server it
answers `"ok" false`.

With `EMAIL_PROVIDER=log`, nothing is sent: the whole message goes to the server's log. Use it only
while developing, since a sign-in link in a log signs in anyone who reads it.

## Sending to a visitor's address

A form that mails any address it is given can be used to flood someone's inbox. Put a
[rate limit](rate-limit.md) on it by client address and by e-mail address, as email-link does.

## Adding a provider

Providers are data (`email/PROVIDERS`), for any API that takes one JSON object and a key in a
header:

```yaml
email/PROVIDERS =: assoc(email/PROVIDERS 'mine' MY-PROVIDER)   # lint: allow(duplicate-def)

MY-PROVIDER =::
  base: https://mail.example.com
  path: /send
  header: authorization
  prefix: 'Bearer '
  fields: {from: from, to: to, subject: title, text: body}
```

`fields` gives the API's name for each part of a message; a part it doesn't list isn't sent.

## Functions

The [API reference](https://gay-engine-website.bogay.workers.dev/doc/email/)
lists every function, from the comments in the plugin's source.

## Limits

- One recipient a message, and no attachments, copies or templates.
- No SMTP: a provider needs an HTTP API, except `worker`.
- `"ok" true` means the provider took the message, not that it arrived; bounces show in the
  provider's own dashboard.

## Tests

In `gay-server test`, the message is a `fetch` ask, so a test can check it and script its answer
([`plugins/email-link/test-app`](../../plugins/email-link/test-app/test/email.yaml) does for each
provider). No test talks to a real provider.
