**Reading lists and comparing is faster.** `nth(v i)`, `[x y] =: v`, `get(m k)` and `a == b` are
operations of the VM instead of calls, and calls of the other built-in functions cost a little less.
A game's update takes 3% to 19% fewer CPU instructions ([docs/performance.md](docs/performance.md#the-register-vm)).
