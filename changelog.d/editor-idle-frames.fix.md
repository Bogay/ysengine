**The editor no longer draws while nothing changes.** A game that hosts others (the editor
hosts the game it edits) drew a frame on every pass of its event loop, as fast as the window
let it: hundreds of frames a second with the editor left alone. It now draws when a hosted game
sends a new picture, and looks for one every 2 ms while an answer is awaited.
