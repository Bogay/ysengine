**`defkernel`: faster functions on numbers.** Write `defkernel step(me others dt):` for `defn` and
the engine compiles the function, with the calls in it, to a flat list of steps on plain numbers. It
gives the same answers to the last bit, and one that does much arithmetic runs two to seven times
as fast. A function that can't be a kernel is an error when the game loads. `gay test` checks every
kernel call against the plain function, and `--profile` marks kernels ([docs/kernels.md](docs/kernels.md)).
