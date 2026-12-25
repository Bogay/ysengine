**The F1 overlay no longer stalls a game with a large state.** Four times a second it wrote out
every part of the state several times over to find what fits on a line, about 25 ms for a state of 3.8 MB.
