# admin: the operator's page

Whoever runs a server for a game needs to look at what players sent and act on it: hide a work, stop an
account, read a bug report. This gay-server plugin draws that page at `/admin`, for one operator, who signs in with a passkey, a mailed link or a key. The app names
the screens it wants, and a screen is a map: a table, one row in full, and buttons. The plugin reads no
table of the database by itself. The code is in [`plugins/admin/`](../../plugins/admin/).

```yaml
routes =: vec(concat(admin/ROUTES [['GET' '/' 'home']]))
middleware =:: [admin]

defn note-rows(req q):
  ask: sql('SELECT id, words FROM notes WHERE instr(lower(words), lower(?)) > 0 LIMIT ? OFFSET ?' q.search q.limit q.offset)

defn note-delete(req id body):
  ask sql('DELETE FROM notes WHERE id = ?' id): \(when-not(_.ok hash-map('error' _.error)))

NOTES =::
  name: notes
  title: {en: Notes, zh: 筆記}
  search: Words
  columns:
    id: {title: No., kind: number}
    words: {title: Words}
  rows:: note-rows
  actions:
    delete: {title: Delete, confirm: true, do:: note-delete}

defn admin-options(req):
  mail =: hash-map('to' req.env.ADMIN_EMAIL 'send' email/send)
  =>: hash-map('mail' mail 'title' 'Notes' 'screens' [NOTES])
defn admin(next): admin/with(next admin-options)
defn home(req): text("notes\n")
```

[`examples/server/gaymeroom`](../../examples/server/gaymeroom/) is a whole server with it.

## Using it

1. Add `requires: [rate-limit, html, email, admin]` to `app.yaml`, a database, and
   `env: [PUBLIC_URL, ADMIN_EMAIL, EMAIL_PROVIDER, EMAIL_FROM]`.
2. Put `admin/ROUTES` among the routes and a middleware around `admin/with`, as above.
3. Set your address, how the mail is sent ([email](email.md)) and the server's own address. To try it:
   `EMAIL_PROVIDER=log PUBLIC_URL=http://localhost:8787 ADMIN_EMAIL=you@example.com EMAIL_FROM=me@example.com`.
4. Open `/admin` and press "Mail me a link". The link leads to the page where you add a passkey for next time.

Other plugins bring screens ready to list: `creation-links/SCREENS` of
[creation-links](creation-links.md#taking-a-work-down) is one, so `'screens'` can be
`vec(concat(creation-links/SCREENS [NOTES]))`.

## Ways to sign in

The options say which ways there are, and the sign-in page shows those:

| Way | What it takes | A browser stays signed in for |
|---|---|---|
| A mailed link | `'mail' {'to' address 'send' fn}` and `PUBLIC_URL`. `fn(req msg k)` sends a message, as `email/send` does. | 1 hour |
| A passkey | `PUBLIC_URL`, and a first sign-in by one of the others to add it on `/admin/passkeys`. | 12 hours |
| A key | `'key' req.secrets.ADMIN_KEY`, a long random one: `openssl rand -hex 32`. Scripts need it. | 12 hours |

Leave out the key and there is nothing to keep or to leak: the mail is the way back in when every
passkey is lost. Whoever can read that mailbox can sign in, so it is as safe as the mailbox. A server that
can't send mail needs the key instead.

- A link works once, for 15 minutes. Opening it shows a button, as mail scanners open links too. The site mails
  at most three in 15 minutes, to the operator alone, whoever asks. They may land in the spam folder.
- A passkey is for the host name in `PUBLIC_URL`. After the site moves to another, sign in by mail there and add a new one.
- Someone signed in with a passkey is asked for it again before adding or deleting one. After a link or the
  key they aren't, or a lost passkey could never be replaced.
- Deleting a passkey signs its browsers out, and "Sign out everywhere" on the same page signs out all.
  The operator gets a mail about each passkey added or deleted, when there is mail.
- The last passkey can't be deleted while there is no other way in.

## Writing a screen

A title is text, or `{en: .., zh: ..}` for a page that follows the browser's language.

| Key | Meaning |
|---|---|
| `name` | The screen's address: `/admin/<name>`. |
| `title` | Its name in the menu. |
| `columns` | `{key {title kind}}`: the row's keys to show, in this order. The first column links to the row's page when there is a `detail`. |
| `rows` | `fn(req q)` gives `{"rows" [..]}`, or `{"error" text}`; what `sql` answers fits as it is. Each row has an `"id"`. |
| `detail` | `fn(req id)` gives one row in full: `{"title" t "row" row "fields" [{"title" t "kind" k "value" v}]}`, or nil when there is none. |
| `actions` | The buttons, see [below](#adding-a-button). |
| `search` | What the search box says. Without it there is no box. |
| `overview` | `fn(req)` gives a list of fields for the first page, such as how many rows there are. |
| `file` | `fn(req id name)` gives the reply with a file of a row, at `/admin/<name>/<id>/file/<file>`: a screenshot, for an `image` field. |
| `log-views` | True writes into the log who was looked at, too, for rows that hold private things. |

`q` says which rows: `"limit"` and `"offset"` go into the query, and `"search"` is
what was typed, `''` for nothing, which `instr(lower(words), lower(?)) > 0` finds in every row. (`LIKE` takes no
long pattern on Cloudflare.) A limit is one more than a page
shows, which is how the plugin knows that there is a next page.

A `kind` says how a value is drawn:

| Kind | What it shows |
|---|---|
| `text` | The text, or the reader's language of `{en zh}`. It is the default. |
| `words` | Text with its line breaks. |
| `number`, `size` | A number, and a number of bytes as KB or MB. |
| `time` | Milliseconds since 1970 as a date and time in UTC. |
| `yes-no` | Yes or no; 0 is no. |
| `link` | A link, when it is an address on this server or on the web; anything else stays text. |
| `image`, `video` | The picture or film at an address on this server. |
| `json` | Data as JSON, or a text that holds it. |

## Adding a button

An action is a button on a row's page, or a form under the table when it has `fields`.

| Key | Meaning |
|---|---|
| `title` | What the button says. |
| `do` | `fn(req id body)` does it. It gives nil when it is done, `{"error" text}` when it isn't, or `{"show" text}` for something to read once, such as a new token. |
| `confirm` | True asks once more on a page of its own. |
| `when` | `fn(row)` says whether a row has the button; `row` is the `detail`'s. It only hides the button, so `do` checks what must hold. |
| `fields` | `{name {title}}`: a form for something new. `do` gets nil as the id and the fields in `body`. |

Each button that is pressed is a line in the log, a screen that every app has: when, which screen, which
button, on what, by which way of signing in (a passkey's name), and how it ended (`not finished` when it broke off). What is typed into `fields` is in that
line too, so a secret is no field: make it on the server and `show` it. `admin/log(req screen action target result)` adds a line of your own.

## Using it from a script

The same addresses answer with JSON for a request with the key (`'key'` in the options) in `Authorization`, and need no confirming:

```bash
curl -H "authorization: Bearer $ADMIN_KEY" "https://games.example/admin/notes?search=hello"
curl -H "authorization: Bearer $ADMIN_KEY" -d id=12 https://games.example/admin/notes/do/delete
```

## Functions

| Function | What it does |
|---|---|
| `admin/with(next options)` | Middleware: gives the admin routes what `options(req)` says: `'key'` (a handle from `req.secrets`), `'mail'`, `'screens'` and `'title'`. |
| `admin/log(req screen action target result)` | Writes a line into the log. It asks. |
| `admin/page(req status at title body)` | Gives a page in the same look, with the menu; `body` is a list of [html](html.md) trees and `at` the name of the open screen. |
| `admin/value(req kind value)` | Gives a value drawn as its kind, for `admin/page`. |

`admin/ROUTES` is the list of routes. The guard on them is `admin/check`, and a route of your own can have
it too: `['GET' '/admin/notes/export' 'export' ['admin/check']]`.

## How it keeps others out

- The cookie holds a random id. The database keeps the session under a hash of it, and only the hash of a
  link's token and the public half of a passkey, so a copy of the database signs nobody in. With a key, the
  hash is made with it, and a new key signs everybody out.
- What a passkey signs is a random challenge that works once, for five minutes, checked by
  [`passkey-check`](../server.md#passkeys).
- An address has ten tries at signing in in ten minutes, and 120 requests a minute with `Authorization`. A
  key of 64 random digits can't be guessed at that speed; a short word can.
- A form counts only when the browser says that it comes from this very site, and with the session's own
  token in it. Other sites under the same domain, as on `workers.dev`, don't count.
- The sign-in page and the passkeys page run one script of the plugin's own; the others run none. Nothing is loaded
  from elsewhere, and what players wrote is plain text on them.
- Set `PUBLIC_URL` to the `https://` address of the server: the cookie is then sent over https alone.

## Cost

A page is two queries for the session, and what the screen asks for. An action writes one row
into the log. Pages count their way in with `OFFSET`, so a very late page of a large table is slow; a search
gets there faster.

## Limits

- There is one operator. Two people can each have a passkey, and the log says which one was used, but both can do everything.
- Passkeys were tried with Chrome's virtual authenticator, not yet with a phone or Windows Hello.
- A table shows what its plugin gives it. There is no form to edit a row.
- Times are in UTC.
- The log is never emptied by itself.

## Tests

`gay-server test plugins/admin/test-app --db` tries what is refused and the answers for a script, and
`tests/server/admin.e2e.ys` signs in and presses the buttons as a browser does, on gay-server and as a Worker.
`tests/server/admin-passkeys.e2e.ys` does the mailed link and the passkeys in Chrome, on both.
