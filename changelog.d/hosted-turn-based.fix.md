**A hosted turn-based game wakes and reads its files.** A hosted game with `tick-rate: 0` now takes
its first update when it starts to play, and its `update-again` and `wake-in` effects wake it as in
a window. A hosted game's `fs` and `load` requests are answered (they never were), through the
hosting game's input like its `http` answers, so tools such as Siftglass and Wayglass work inside
another game.
