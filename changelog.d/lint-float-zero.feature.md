**`gay lint` finds `== 0` on a mouse or pad number.** In a window these are floats and `0.0 == 0`
is false, so `in.mouse.dx != 0` is true for a mouse that lies still. The new rule `float-zero`
suggests `zero?(...)` ([docs/lint.md](docs/lint.md)).
