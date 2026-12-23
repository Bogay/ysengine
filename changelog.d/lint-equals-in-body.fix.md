`gay lint`'s `operator-in-body` and `mixed-operators` find `==` and `=~` too: `fn([m] m.kind == "x")`
returns `"x"` for every `m` and is written `fn([m] (m.kind == "x"))`.
