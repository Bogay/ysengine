**Games run faster in the browser on a slow computer.** The page ran `view` after every tick, also for
ticks that no frame showed. It now runs it only for a state that is drawn, or whose view is needed (by a
pick, a hosted game or another window). With the CPU slowed 4 times in Chrome, Eaveline goes from about 18
to 30 fps, at its full speed. An error in `view` can show a few ticks later there. A computer that keeps up
draws as before.
