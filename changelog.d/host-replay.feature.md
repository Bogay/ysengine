**A hosted game plays a recording.** `host-open` takes `"replay"` (a file from `gay run --record`)
and `"mute"`. `host-watch` runs updates and answers with parts of the state after each, so a camera
can follow a hero through a run it has not shown yet. Desktop only
([host](docs/prelude/host.md#playing-a-recording)).
`host-recall` also brings back the meshes the game had made (`mesh-make`).
