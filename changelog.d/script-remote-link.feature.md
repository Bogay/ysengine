**A script plays a game over a remote link.** `gay script` has `remote-listen`, `remote-ask` and
helpers (`remote-step`, `remote-state`, `remote-shot`, ..): the script listens, a game started
with `--remote` or a browser page links to it, and the script steps it on the input it sends,
reads its state and takes its picture. With `{"dir" game "web" true}` the listener serves the
game's browser build, so one script can test a game in a browser
([docs/scripts.md](docs/scripts.md#playing-a-game-from-a-script)).
