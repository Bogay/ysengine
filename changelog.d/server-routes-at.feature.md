**Put a plugin's routes under a prefix, and give a route its own upload limit.** In a gay-server app
`routes-at('/games' SHELF-ROUTES)` moves the shelf to `/games`, and a route's options take `upload-mb`, for a
smaller limit than the app's `limits.upload-mb`. `gay-server routes` says which rows are never reached
([docs/server.md](docs/server.md)).
