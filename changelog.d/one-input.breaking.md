**Breaking: input follows the same rules in a window and in the browser.** In a window, a key or
button pressed and let go between two updates now has an update of its own: it is in `keys` and
`pressed` first, and in `released` in the next update, where both used to come at once with the
key never held. In the browser, the first finger on the screen holds `mouse-left` from touch to
lift, so a finger can drag, where a tap used to click only after the finger lifted. What to
change: a game that looks for `pressed` and `released` of a key in one update should look over
two, and a game that takes both `touches` and the mouse should leave the first finger to one of
them ([docs/game-api.md](docs/game-api.md)).
