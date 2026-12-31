**Drawing thousands of meshes costs the processor a little less.** What the items of a batch share is
looked up and set once, not for each of them, and the list of what to draw keeps its memory from one
frame to the next.
