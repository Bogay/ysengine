**The first ticks of an online game are the same in the browser and on the desktop.** The
browser's `mouse` lacked `clicks`, `dx`, `dy` and `locked` in the ticks before the first input
arrives, so a game that read them could get out of sync with a desktop player.
