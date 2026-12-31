# The VM compared with Babashka

The VM (`crates/gay-ys`) is written from scratch, and a game expects Clojure's answers from it. This program makes
random programs, runs each in the VM and in [Babashka](https://babashka.org), and compares the
answers. It runs every night (`.github/workflows/nightly.yml`), each time from another seed.

```bash
just babashka                       # a minute
just babashka --seconds 600 --seed 7
just babashka --program '(defn f [a] (tap (inc a) 1)) || (f 1) || (f nil)'
```

A program is a function and six calls of it, in the Clojure that YS compiles to; the YS compiler has
tests of its own. An answer is the call's value, floats to the last bit, or that it was an error.
With it comes what `tap` noted on the way, which shows the order that things ran in. The report gives
the shortest programs that differ. A program that takes longer than a second or 256 MB is left out,
and the run fails when that is more than one in a hundred. A panic of the VM ends the run,
and the report has its program.

- `write.rs` writes the programs: numbers, strings, lists, maps, sets, closures, `loop`, exceptions.
- `both.clj` is loaded on both sides, `other.clj` in Babashka alone.

## When they differ

Work out which one is right. A mistake of the VM gets a fix and a test in `crates/gay-ys/tests/natives.rs`.
Where we want another answer than Clojure's, make Babashka give it (`other.clj`) or keep the
programs away from it (`write.rs`), and add a line here.

## Where we differ on purpose

Numbers:

- `/` of two whole numbers gives a float, not a fraction (`write.rs` divides floats only).
- `quot`, `rem` and `mod` of a float by 0 give an infinity or NaN, and `/` an error. Clojure has an error for all four.
- `rem` and `mod` of floats are exact, and what is left of -4.0 is -0.0. Clojure works from the rounded quotient.
- `+` starts from 0, so `(+ -0.0 -0.0)` is 0.0, and `(- 0.0)` is `0 - 0.0`, also 0.0.
- With a NaN on either side, `<` and `<=` are true and `compare` gives -1, so both `(< nan 1)` and `(< 1 nan)` hold;
  `max`, `min` and `sort` follow from that. In Clojure every comparison with a NaN is false. The programs make no NaN.
- `long` of a float that is too big gives the nearest whole number, `int` has 64 bits, and `(* nil)` is an error.
- Floats print in another way when they are very large or small, and `clojure.math/sin` and
  the like may differ in the last bit. The programs use neither.

Lists and maps:

- Lists are worked out at once, so an error in an item always shows, and `peek`, `pop` and `contains?` take one.
- Maps and sets keep the order that keys came in, at any size. The programs keep to eight keys, for which Clojure does too.
- Items that `compare` calls equal, such as 2 and 2.0, stay in the order they had, which for a set is another one.
- `sort-by` and `partition-by` call the function once for each item.
- `assoc` in a vector takes a float for the place, and places have 64 bits, not 32.
- `merge-with` leaves out what isn't a map, and `contains?` of a number is false. Clojure has an error for both.
- `assoc` before the start of a `subvec` is an error. Clojure writes there.

Text:

- A character is a string of one character.
- nil counts as an empty text in `upper-case`, `replace` and the like.
- The text of an error is another. Only that there was one is compared.
