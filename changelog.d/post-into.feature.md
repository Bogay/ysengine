**Post passes that draw an image.** A `post` with `into: {name: shade, size: 0.5}` puts its result in an
image for the posts after it, at a smaller size if you like, and still reads the whole frame and its
depth. `depth-size` in a shader is how many pixels that depth has. The `ao` plugin uses both to work out
its shade at half size.
