# creation-links: players' works shared by a link

A player presses a button, gets a link to what they made, and sends it to a friend, who opens it in the
game. The plugin carries [creations](../creation.md) for that: a game's half that uploads, opens and deletes
one, and a server's half that keeps them. A game wants it when passing files around is too much work. There
are no accounts and no list of works: whoever has a link sees the work, and nobody else finds it. The code
is in [`plugins/creation-links/`](../../plugins/creation-links/).

```yaml
defn config()::
  title: Dots
  requires: [creation, creation-links]
  package: {id: a.example/dots}
  http: {servers: {works: "http://127.0.0.1:7882"}}

defn init(env)::
  dots: [[1, 2], [3, 4]]
  server:: env.servers.works

defn pack(s): creation/pack({"game" "a.example/dots" "kind" "board" "version" 1 "type" "json" "data" json/dump(s.dots)})

defn update(s in):
  r fxs end =: creation-link/step(s.link in)        # nothing while s.link is nil
  s =: if(end assoc(s "link" nil "said" (get(end "link") || end.code)) assoc(s "link" r))
  more =:
    cond:
      fs-ok?(in "pack"): creation-link/upload(s.server "user://share.gay")
      in.pressed.l: vector(s.link vector(fs-write-bytes("pack" "user://share.gay" pack(s).bytes)))
      else: vector(s.link [])
  =>: apply(fx assoc(s "link" first(more)) concat(fxs second(more)))

defn view(s)::
- {text:: str(s.said || "L makes a link"), x: 20, y: 20}
```

`apps/gaymeroom` is a whole server, and Rulewright and Weftwork in the
[examples](https://github.com/Bogay/gay-engine-examples) are games on it.

## Using it

1. Add `requires: [creation, creation-links]` to the game's `config()`, and the server's address to
   `http: servers`: at most 53 letters after `https://`, as
   the player's key is named after it. An address of `null` leaves the choice to `--server NAME=URL` and
   `?server.NAME=URL`, and the game hides its button while `env.servers.NAME` is nil.
2. Run the server: `gay-server run apps/gaymeroom`, with your game in its `config/games.yaml`.

## Sharing by a link

`creation-link/upload(server path)` begins an upload of the file under `user://` that `creation/pack` made.
It gives `[r effects]`: the game keeps `r`, sends the effects, and gives `r` to
`creation-link/step(r in)` in each update until an `end` comes back. `end` has the `"link"` to show and the
`"code"` to keep in the save, for deleting the work later.

- **Upload the original.** A work that somebody else made and that the player didn't change goes up as the
  file it came in, so its author stays its author.
- **Every upload has a link of its own**, also of a work that the server has already.
- **Tell the player that the link is not a secret.** Whoever they give it to can pass it on.

## Opening a link

A player pastes the link (`in.paste`) or comes from the button on the work's page, which opens the game
with `?param.creation=CODE`, so `env.params.creation` has the code in `init`. `creation-link/code(server text)`
takes the code out of either, and gives nil for anything else, a link of another server too: a game
only talks to the servers its config names.

```yaml
code =: creation-link/code(s.server (in.paste || s.param))
r fxs =: creation-link/fetch(s.server code)
```

The `end` of a fetch has the file in `"bytes"`. It is a stranger's, so it goes through `creation/open` and the
same card as a file from the disk ([Opening a work](../creation.md#opening-a-work)).

## Deleting

The first upload to a server makes the player's key for it, a
[secret](../prelude/http.md#a-key-the-game-never-sees) that the game itself never sees.
`creation-link/delete(server code)` sends it, and the server deletes a work only for the key that uploaded it.
`creation-link/mine(server)` lists what the player has there, the newest 200.

Without accounts the key is in one place: a player who clears the browser's data or moves to another computer
can't delete what they uploaded before, and asks the operator. On a server [with accounts](#with-accounts) every
device of the account can.

## A server for your game

An app has `requires: [rate-limit, html, creation-links]` in its `app.yaml`, a database, `blobs:`, and a
middleware that gives the plugin its options:

```yaml
routes =: creation-link/ROUTES
middleware =:: [cors, links]

GAMES =::
  a.example/dots: {name: Dots, kinds: [board], play: 'https://a.example/dots/'}

defn options(req): hash-map('games' GAMES)
defn links(next): creation-links/with(next options)
```

The server reads every file by the same rules as the game (`creation-check` in [server.md](../server.md)),
takes only the games and kinds on its list, and keeps a file it packed itself, so nothing hides beside the
parts that a creation has. It keeps the hash of a delete key, never the key.

A link opens a page in Chinese or English that says what the work is, with a button to the game, the file
as a download and a form to report it. Everything a player wrote is plain text there: an address in it is no
link, the page's title (which chats show) names only the game, and search engines are asked to stay out.

### With accounts

In an app whose [`auth`](auth.md#players-of-a-game) plugin keeps players' accounts, a work belongs to the account of the
device that uploaded it, and every device of that account lists and deletes it. The same key is the player's
sign-in, so nothing changes in the game. The app hands three things to the accounts, and
one to this plugin:

```yaml
routes =: vec(concat(auth/PLAYER-ROUTES creation-link/ROUTES))
middleware =:: [cors, accounts, links]

defn forget-player(id): creation-links/forget(id)
defn account-options(req): hash-map('joined' creation-links/adopt 'forget' forget-player)
defn accounts(next): auth/players-with(next account-options)

defn options(req): hash-map('games' GAMES 'there' auth/account-there?)
defn links(next): creation-links/with(next options)

defn scheduled(event): auth/players-clean([creation-links/HOLDERS])
```

| Name | What it does |
|---|---|
| `creation-links/adopt(account key-hash)` | Gives an account the works that a key uploaded outside any. |
| `creation-links/forget(account)` | Deletes an account's works and files, 40 at a time: it gives `{'error' .. 'more' true}` while there are more. |
| `creation-links/HOLDERS` | The query for the accounts that have works, which stay when they have no device left. |

An account that the operator stopped can't upload (403 `"disabled"`), and still lists and deletes its works.

### Taking a work down

The plugin has two screens for the [admin](admin.md) plugin, the operator's page at `/admin`: every work,
newest first, with a search by code or words, and the ones that were reported. An app without that page can't
take a work down.

```yaml
# app.yaml has requires: [rate-limit, html, creation-links, admin] and secrets: [ADMIN_KEY]
routes =: vec(concat(creation-link/ROUTES admin/ROUTES))
middleware =:: [cors, links, admin]

defn admin-options(req): hash-map('key' req.secrets.ADMIN_KEY 'screens' creation-links/SCREENS)
defn admin(next): admin/with(next admin-options)
```

| Button | What it does |
|---|---|
| Hide | Stops every link with the same content, whatever its title, author or game, and refuses it when it comes again. |
| Show again | Takes that back. |
| Put the reports aside | The work is in order: forgets what was reported about it. |
| Delete this link | Deletes this one link and its file. It may be uploaded again. |

A reported work stays on its screen after its uploader deleted it, with what was said about it. A script
presses the same buttons ([Using it from a script](admin.md#using-it-from-a-script)):

```bash
curl -H "authorization: Bearer $ADMIN_KEY" -d id=K7QX2M9ARTB4 https://works.example/admin/creations/do/hide
```

A changed work has other content, so hiding one stops the same file, not a determined person. The limits
[below](#options) are what slows that down, and `'off'` stops all uploads at once.

## Functions

| Function | What it does |
|---|---|
| `creation-link/upload(server path)` | Begins to upload the creation in a `user://` file. It gives `[r effects]`. |
| `creation-link/fetch(server code)` | Begins to get the work under a code. It gives `[r effects]`. |
| `creation-link/delete(server code)` | Begins to delete a work that this player uploaded. It gives `[r effects]`. |
| `creation-link/mine(server)` | Begins to list this player's works. It gives `[r effects]`. |
| `creation-link/step(r in)` | Takes the answers for `r` and gives `[r effects end]`. `end` is nil while it goes on; then `{"ok" true "code" c "link" l}`, with `"bytes"` for a fetch, `{"ok" true "works" [{"code" "link" "game" "kind" "title" "size" "created"} ..]}` for a list, or `{"ok" false "code" why}`. |
| `creation-link/code(server text)` | Gives the code in a link of this server or in a code typed alone (small letters are fine, and spaces or `-` between groups of four), or nil. |
| `creation-link/url(server code)` | Gives the link of a code. |

One upload, one fetch, one list and one delete can run at the same time, each with its own `r`. When one fails,
`why` is a word for the game to put in its own language:

| Code | Meaning |
|---|---|
| `"offline"` | The server didn't answer. |
| `"gone"` | No work has this code any more, or it isn't this player's to delete. |
| `"hidden"` | The operator took this work down, so it can't be uploaded. |
| `"limit"` | Too many uploads for now. |
| `"disabled"` | The operator stopped this player's account. |
| `"off"`, `"full"` | The server takes no new works, or has no room. |
| `"too-big"`, `"files"` | The work is over the server's size, or brings pictures, sounds or models that it doesn't take. |
| `"game"`, `"kind"`, `"damaged"`, `"not-creation"`, `"newer"` | The server doesn't take this game or kind, or doesn't read the file. |
| `"file"`, `"key"`, `"server"` | The file isn't there, the key couldn't be sent, or the server gave an answer that isn't one of these. |

## Options

What the server's `options` may give:

| Option | Default | Meaning |
|---|---|---|
| `'games'` | `{}` | `{id {'name' n 'kinds' [k ..] 'play' url}}`: what it takes. `'play'` is where the game runs in a browser, for the page's button; without it there is none. |
| `'max-kb'` | 256 | The size of a file, at most 700, because a game takes an answer of 1 MB. |
| `'pictures'` | false | True lets works bring [pictures](../creation.md#pictures). Nobody has looked at one before it can be opened, and the page doesn't show them, so think about who looks at reports first. Works with sounds or models are always refused. |
| `'per-ip'` | `[10 600]` | Uploads from one address in that many seconds. |
| `'per-ip-day'`, `'per-day'` | 50, 2000 | Works kept in a day from one address, and from everyone. |
| `'total-mb'` | 1000 | The size of all files together. |
| `'reports'` | `[10 500]` | Reports in a day from one address, and from everyone. |
| `'there'` | none | `fn(account-id)`, whether a player's account is still there: `auth/account-there?` in an app with accounts. An upload that crosses the account's delete is dropped by it. |
| `'off'` | false | True takes no new works. The links there are go on. |

## In the browser

Everything works the same. The delete key is in the page's storage, sealed as every
[secret](../prelude/http.md#where-secrets-are-kept) is. A game in a sandboxed frame needs `secrets` allowed.

## Cost

An upload is one request of the file's size. `gay-server` on the same computer answers one of about
2 KB in 7 to 10 ms and a fetch in 2 ms, so the way there and back is most of the wait. On the server a work
takes its file and a few small rows.

## Limits

- Nothing proves who made a work: `author` is only what the file says.
- A work can't be replaced under the same link. A changed work gets a new one.
- Without accounts, the player's key can't be moved to another computer.
- Online games have no secrets and get no answers from servers, so sharing belongs in the menu before a match.
- The server doesn't look at what a work says or shows. Reports and `hide` are the operator's part.

## Tests

`plugins/creation-links/tests/creation-links.ys` plays the answers of the engine and a server to the game's
half. `gay-server test plugins/creation-links/test-app --db` tries each option, and
`tests/server/creation-links.e2e.ys` and `tests/server/players.e2e.ys` run the example server on gay-server and as a
Worker.
