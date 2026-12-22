**Hot reload sees a changed file that has no `!ys-0` line.** A `src/*.ys` or plugin file without
the header loaded with the game but was skipped when it changed while the game ran, so the old
code kept running until a restart. The game now compiles again and keeps its state, on the
desktop and in the browser.
