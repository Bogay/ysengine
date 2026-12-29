**New built-in plugin `explore`: a test can visit every state of a small piece of logic.** Give
`explore/states(start next opts)` a first state and a function that lists the moves from a state, and it says whether
a rule holds in every state the moves lead to, with the shortest way to one where it doesn't, and whether a
goal stays in reach from everywhere (docs/explore.md).
