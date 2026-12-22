gay-server: `blob-reply` sends an `etag` and a `content-type` of the app's own when its headers have
them, and a file stored compressed goes out once with its `content-encoding` (on Workers it was
compressed again). `accepts-encoding?(req "br")` says whether the client takes one
([docs/server.md](docs/server.md#files-blobs)).
