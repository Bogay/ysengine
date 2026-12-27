**Two states that differ only in which flag is set no longer hash alike.** A map's hash added up its
entries' hashes unmixed, so `{door 1, key 0}` and `{door 0, key 1}` got the same number about half the time.
The online desync check could miss such a difference, and a map or set keyed by such maps was slow. `hash` of
a map or a set gives other numbers than before; of a number or a string it gives the same.
