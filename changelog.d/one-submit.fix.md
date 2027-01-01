**Games that draw many canvases or post passes run faster in the browser.** A frame's drawing goes
to the GPU in one go instead of one for each canvas and pass, which Chrome takes far less time over:
a game with a pixel look went from 44 to 57 frames a second on a GTX 1060.
