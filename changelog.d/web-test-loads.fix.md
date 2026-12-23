**`gay test --web` works on a game that loads as it starts.** A script's end of a remote link now
asks the game how it is every 2 seconds, so a page no longer drops the link after 8 seconds without
an ask (the desktop's half of the test takes longer than that on a big game). A page's update on
an input sent over the link gets the game's `fs`, pick and `http` answers, as on the desktop. And
`--settle SECONDS` plays the game on the page first, for a game that waits for its pictures and
meshes ([docs/testing.md](docs/testing.md#a-game-that-loads-as-it-starts)).
