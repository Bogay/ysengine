**Dividing the smallest whole number by -1 no longer ends the program.** `quot`, `rem`, `mod` and `/`
of -9223372036854775808 by -1 crashed the engine; they now give Clojure's answers (`/` gives the
float). `disj` of nil gives nil, as in Clojure.
