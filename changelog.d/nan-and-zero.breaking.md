**NaN and dividing by 0.0 are as in Clojure.** `<` and `<=` with a NaN were true, whichever side it was
on; every comparison with a NaN is false now, `compare` gives 0, and `max` and `min` give the NaN.
**Breaking:** `quot`, `rem` and `mod` by 0.0 are a `divide by zero` error, as `/` is, where they gave a
NaN or an infinity; test the divisor with `zero?` first.
