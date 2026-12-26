**Long lists that stay the same are read once.** A `rects` or `riders` command that gets the same vectors
as in the last frame is drawn from what was read then, so keep such lists in the state instead of making
them again in `view`. Rulewright's big works goes from 47 to 58 frames a second on a GTX 1060.
