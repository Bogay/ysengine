# email-link: signing in with a link by e-mail

A gay-server plugin (not for games): a visitor types an e-mail address, gets a link, and is signed
in without a password. It adds a way into the accounts of the [auth](auth.md) plugin, beside
passwords and GitHub. It is plain YS in [`plugins/email-link/`](../../plugins/email-link/), and
works the same on gay-server and on Cloudflare Workers.

```yaml
# app.yaml
requires: [email-link, html]
env: [PUBLIC_URL, EMAIL_PROVIDER, EMAIL_FROM]
fetch: [api.resend.com]
secrets:
  EMAIL_KEY: {hosts: [api.resend.com]}

# main.ys
middleware =:: [session-load, csrf]

routes =::
- [POST, /email,      ask-link]
- [GET,  /email-link, open-link]
- [POST, /email-link, use-link]

defn ask-link(req):
  email-link-send req get(req.body 'email') get(req.body 'next'):
    \(text(if(get(_ 'ok') 'Check your inbox.' get(_ 'error'))))

defn open-link(req):
  token =: get(req.query 'token')
  email-link-peek req token:
    fn(r):
      if get(r 'ok'):
        html(confirm-page(req token get(r 'email')))
        text(400 get(r 'error'))

defn confirm-page(req token email):
  field =: str('<input type="hidden" name="token" value="' html-escape(token) '">')
  button =: str('<button>Sign in as ' html-escape(email) '</button>')
  =>: str('<form method="post" action="/email-link">' csrf-field(req) field button '</form>')

defn use-link(req):
  email-link-claim req get(req.body 'token'):
    fn(r):
      cond:
        not(get(r 'ok')): text(400 get(r 'error'))
        get(r 'linked'): redirect(303 '/settings')
        else: session-start(req get(r 'account') redirect(303 get(r 'next')))
```

## Using it

Turn it on with app.yaml `requires: [email-link]`, which loads auth, session, rate-limit and
[email](email.md) too. Set up a provider as email.md says, or `EMAIL_PROVIDER=log` to read the
links in the log while developing. `PUBLIC_URL` is the site's address, which links start with.

## The page a link opens

Mail scanners open the links in a mail before the reader does, so opening one must not use it up.
The link's page (`GET /email-link`) shows the address and a button, and the button's form posts the
token back. Showing the address also tells a visitor who was sent someone else's link.

## Accounts and addresses

An address is one more identity of an account, as a GitHub user is: `auth-ways` lists it with
provider `email`, and `auth-unlink(account 'email' k)` removes every address of the account. A
new address makes a new account, named after the part before the `@` (`ann`, or `ann-1f3a` when
`ann` is taken). Account names are often public, so say so on the page or let people choose one.

Asked for by a signed-in request, the link adds the address to that account instead. Such a link
works only in a session of the same account: otherwise someone could mail their own link to you, and
your click would put your address on their account. Refused elsewhere, the link stays good. Accounts
are never joined because a GitHub user and a link have the same address.

## Functions

| Function | What it does |
|---|---|
| `email-link-send(req address next k)` | Mails a link. `k` gets `{"ok" true "email" address}`, the same for an address with an account and one without, or `{"ok" false "error" text}`. `next` is where to go after (a path on this site). |
| `email-link-peek(req token k)` | For the link's page: `{"ok" true "email" address "linking" bool}`, and the link stays good. |
| `email-link-claim(req token k)` | Uses the link up: `{"ok" true "account" a "created" bool "linked" bool "next" path}`, as `auth-oauth-callback` gives. |
| `email-link-message(req url)` | The mail's `{"subject" "text"}`, and `"html"` if you add it. Define your own to change the words. |

A link works once, for `EMAIL-LINK-MINUTES` (15). `EMAIL-LINK-PATH` is its path, and
`EMAIL-LINK-LIMITS` how many mails may be asked for: 20 an hour from one client address, and 3 in
15 minutes to one e-mail address. The token is 32 random bytes, and kv keeps only its SHA-256.

## Limits

- The 3 mails in 15 minutes to one address count whoever asks for them, so someone else can use up
  an address's mails for that long. Keep a second way to sign in, such as a password.
- Whoever can read the inbox can sign in, as with any site that resets passwords by e-mail.
- Addresses are kept in lower case and compared as text: `ann+game@example.com` and
  `ann@example.com` are two.

## Tests

[`crates/gay-server/tests/email.rs`](../../crates/gay-server/tests/email.rs) runs
[`plugins/email-link/test-app`](../../plugins/email-link/test-app/main.ys) with a stand-in for the
provider: signing in, a used link, adding an address, and the limits.
