**Dividing the smallest whole number by -1 no longer ends the program.** `quot`, `rem`, `mod` and `/`
of -9223372036854775808 by -1 crashed the engine; they now give Clojure's answers (`/` gives the
float). `range` with a step past the largest or smallest whole number stops there, where it took all
the memory. `disj` of nil gives nil, as in Clojure.
