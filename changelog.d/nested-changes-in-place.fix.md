**`assoc-in`, `update-in` and `update` change big data faster.** When nothing else holds the value, they
change it in place at every level, where they copied part of each vector or map on the way: one item in a
vector of 3,600 inside a map takes 0.3 microseconds instead of 1.8. `assoc(s "xs" assoc(s.xs i x))` still
copies, so `assoc-in(s ["xs" i] x)` is now the faster way to write it.
