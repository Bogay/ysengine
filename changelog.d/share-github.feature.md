**The `share` relay opens GitHub issues and puts files into Discord messages.** `share-github` makes an
issue of each report, with the picture in it and links to the files; a public repository's issue leaves
the log and the recording out. Discord messages carry up to 10 MB of the files themselves, so a clip
plays there. In a gay-server app, `fetch` sends `"multipart"` with files the app keeps
(`{"blob" key}`; [docs/server.md](docs/server.md)). The report window waits for a video that is still
being made, or lets the player leave it out ([docs/plugins/share.md](docs/plugins/share.md#github-issues)).
