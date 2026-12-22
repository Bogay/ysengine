gay-server: `error-headers` in app.yaml gives headers, such as a `content-security-policy`, to the errors
the server answers itself: a 413, a 504, a 500, a missing blob's 404
([docs/server.md](docs/server.md#headers-on-the-servers-own-errors)).
