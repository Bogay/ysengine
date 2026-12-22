gay-server: `req.text` is the body as sent for JSON and form bodies too, so an app can check a
webhook's signature with `hmac-sha256` (docs/server.md, "Checking a webhook").
