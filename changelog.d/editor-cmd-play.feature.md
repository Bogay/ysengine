**Play and tidy up from `gay edit --cmd`.** `{cmd: play, ticks: 30, keys: [right]}` plays that many
updates with those keys held and then holds the game. `rename-scene` and `delete-scene` do what the
buttons do, `timeline` closes the Timeline that `anim-*` commands open, and `slice`'s `pivot` goes
on the regions it is given when there is no `grid`. In the window, the arrow keys no longer move the
entity list's selection while the game plays, and **Follow** names a camera target that has no
entity instead of showing "(none)". `host-step` takes the input its updates get
(docs/prelude/host.md).
