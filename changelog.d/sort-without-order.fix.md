**`sort` and `sort-by` no longer crash the engine on a NaN.** A list of more than 20 items with a NaN
among them, or a comparator that contradicts itself, could end the game with a crash screen. Every
item stays in the list now; where a NaN lands is not defined.
