**A game whose updates are too slow keeps more of its frame rate.** When every update takes longer
than about 8 ms and the game falls behind, fewer than five updates run before each picture, as many
as fit in 40 ms. A game at 17 ms an update used to drop from 60 pictures a second to about 11; it now
shows about 25 and runs a little slower instead.
In a window, the updates that catch up no longer run `view` for a picture nobody sees, as in the
browser. `m4-apply`, `m4-apply-dir` and `heightfield-height` are faster.
