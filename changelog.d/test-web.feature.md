**`gay test <dir> --web` tests a game in a real browser.** It serves the game's browser build,
opens it in Chrome, plays a recording (the game's `demo.jsonl`, `--input FILE`, or `--ticks N`
idle updates) there and on the desktop, and fails when the two states differ or the page logs an
error; it prints the load time and the time per update, and saves both pictures
([docs/testing.md](docs/testing.md#in-a-browser)). A remote link takes a `restart` request, with
a seed (`remote-restart(seed)` in a script).
