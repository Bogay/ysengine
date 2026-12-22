A game can save its whole picture as a PNG (`fs-write-screen`, `{"fs" "write" "screen" true}`), get
a handle to a file it wrote under `user://` (`fs-handle`) and send that file with an http upload, by
POST or by the new `"put"` method (`http-put-file`), which signed upload addresses want. A sandboxed
game gets the picture and the handles only with `--allow capture`
([docs/prelude/fs.md](docs/prelude/fs.md#saving-the-screen)).
