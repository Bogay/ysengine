**Post passes that draw an image.** A `post` with `into: {name: shade, size: 0.5}` puts its result in an
image for the posts after it, at a smaller size if you like, and still reads the whole frame and its
depth. The `ao` plugin uses it to work out its shade at half size.
