**Views with tens of thousands of 2D things draw faster.** `riders`, `rects` and `sprites` with long lists
are read in about half the time, and their vertices go to the GPU without being gathered and copied again
each frame. Rulewright's big works, with 3,600 belts and 30,000 items in view, takes 9 ms of processor
time a frame where it took 15 (without a graphics card).
