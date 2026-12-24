**A held key no longer adds frames in a window.** The engine drew an extra frame each time the
OS repeated a held key (25 or more a second), on top of the frames its ticks draw, so a heavy
game's frames came at uneven gaps while a key was down. A game that ticks now draws only for
its ticks; a game with `tick-rate: 0` still updates and draws for each repeat.
