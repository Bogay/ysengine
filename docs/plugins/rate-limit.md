# rate-limit: fixed-window limits for gay-server

A gay-server package (not for games): limit how often an address, an account name or
any other key may do something. It is plain YS in
[`plugins/rate-limit/`](../../plugins/rate-limit/) over the server's `kv-add` ask, so
every isolate, and every server sharing the database (or D1 on Workers), counts together.

```yaml
# app.yaml
requires: [rate-limit]

# main.ys
routes =::
- [POST, /sign-in, sign-in, [sign-in-limit]]

sign-in-limit =: rate-limit('sign-in' 10 60 rate-by-ip)     # 10 a minute per address

# Inside a handler, for a key known once the body is read: 5 a minute per name.
defn sign-in(req):
  rate-check req 'sign-in-name' 5 60 get(req.body 'name'): \(check-password(req))
```

| Name | |
|---|---|
| `rate-limit(name limit seconds key-fn)` | middleware: at most `limit` requests per `seconds` for each `key-fn(req)` |
| `rate-limit(name limit seconds key-fn over)` | the same; `over(req retry-seconds)` answers the ones over (an HTML page) |
| `rate-check(req name limit seconds key k)` | a step: `k()` gives the answer when under the limit (and a 7th argument `over`, as above) |
| `rate-by-ip(req)` | the client's address, for `key-fn`; of an IPv6 address the first 64 bits, as one connection has all the addresses in them |

Over the limit the answer is a 429 with `Retry-After` (seconds to the window's end). If
the count can't be kept (the database fails) the answer is a 503: a broken store never
turns a limit off.

Each request falls in a fixed window (`rl:<name>:<key>:<window>` in kv, one `kv-add`
each). That costs one write per request and lets through at most twice the limit across
the edge between two windows, which is fine for slowing down password guessing. The keys
expire with their window.

`examples/server/cloud-saves` limits new accounts and link-code tries with it.
