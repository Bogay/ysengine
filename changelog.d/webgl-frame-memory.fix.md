**A frame of many passes no longer runs the browser page out of memory.** On WebGL2 the page kept
everything a frame submitted to the GPU until the frame was over, so a frame that drew many
canvases, layers or hosted games at once could pass the page's 1024 MB and stop the game with
"memory went over its limit". What a frame submits is now freed as the frame goes.
