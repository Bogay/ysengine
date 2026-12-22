gay-server: `upload-url(store key opts)` signs a URL that a client sends a big file to, straight into
an R2 or S3-compatible bucket, and `blob-hash(key)` gives the sha256 of the bytes a stored file really
has ([docs/server.md](docs/server.md#uploads-straight-to-the-bucket)).
