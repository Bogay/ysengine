**Faster vector maths.** The `v3-*` functions, `m4-apply` and `m4-apply-dir` run as compiled code,
so a game that calls them thousands of times an update has more time left. The answers are the
same to the bit. A piece of text in a vector is now an error; it used to be joined into the answer.
