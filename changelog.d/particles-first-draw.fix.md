**A particle file's first draw no longer stops the game**: with an empty shader cache, the first
frame that drew particles waited about half a second on the desktop for the graphics driver. Their
shader is now built in the background as soon as the game has a particle file, and the CPU draws the
particles until it is ready.
