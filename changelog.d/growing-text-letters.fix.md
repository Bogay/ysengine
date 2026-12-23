**Growing text keeps its letters.** Text in a TTF font drawn in many sizes, such as a title that
scales up, could show pieces of other letters for a frame when the glyph atlas filled up ("glyph atlas
full; starting over"). The atlas now adds pages within a frame and starts over only between frames.
