**Breaking: an effect does one thing in the browser too.** A map with two effects' names, such as
`{"title" "Delve" "copy" "text"}`, did both in the browser and one in a window. Now it does one in
both, and the console says which one was left out. What to change: return a map for each
([docs/game-api.md](docs/game-api.md)). The browser's console also names an effect it doesn't know
(`unknown effect: soudn`), as a window's does.
