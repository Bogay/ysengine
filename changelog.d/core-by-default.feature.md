**Browser games run on the desktop's game core.** `play.html`, and so a web export and the website's
player, now loads, starts and updates a game with the same Rust code as `gay run`, where it had a second
copy in JavaScript. Games play and look the same. So do the studio (`edit.html`), the sketch and
a launcher's sandboxed frames (`frame.html`). `?core=0` in the address of a page other than `frame.html`
goes back to the old copy for a release, in case a game behaves differently there; please report it if
one does.
