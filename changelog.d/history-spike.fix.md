**No more dropped frame every 64 updates in a game with a big state.** `gay run` keeps past states to
step back through, and measured the size of a whole one that often, 25 ms for a state of 20 MB. The bigger
the state, the less often it does so now.
