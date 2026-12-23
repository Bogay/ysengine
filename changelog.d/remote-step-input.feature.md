**A linked game steps on the input it is sent.** Over a remote link (`gay run --remote`, a page's
`?remote=`), `host-step(id n input)` now runs its updates on `input` in place of the device's own,
as a hosted game's step does, and the step effect's `"inputs"` runs one update on each input of a
list, so a test or a script can play a game on another machine or in a browser. `host-shot(id
width)` asks for a picture of another width than 640. On `play.html?core=1`, a link's set-state
and Console now reach the game ([host](docs/prelude/host.md#games-on-another-device)).
