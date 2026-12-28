**Closing an extra window no longer quits the game**: when the player closed a window that a `window` effect
had opened, the whole game could end with it (seen on Linux with X11). Now only that window closes, and
`input.window-closed` names it.
