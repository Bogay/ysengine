**A flat particle file with a range for `angle`, `spread` or `drag` says what is wrong.** These
take a number in a flat file, and `[0, 1]` there passed the check and then stopped the game with an
internal error when `particle-emitter` ran it. A malformed `parts` list did the same.
