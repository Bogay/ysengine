**Reading lists and comparing is faster.** `nth(v i)`, `v.0`, `[x y] =: v`, `get(m k)` and `a == b` are
operations of the VM instead of calls, and calls of the other built-in functions cost a little less.
A game's update takes 5% to 23% fewer CPU instructions ([docs/performance.md](docs/performance.md#the-register-vm)).
