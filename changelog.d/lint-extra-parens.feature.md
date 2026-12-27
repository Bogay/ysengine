**The lint finds a second pair of parentheses.** `((x - 10))` works out the number and then calls
it, which fails only when the line runs. `call-of-value` (an error) and `extra-parens` (a warning,
for `max(1 (f(x)))`) point at it ([docs/lint.md](docs/lint.md)).
