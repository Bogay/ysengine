**Shaders that read their own last picture.** A `canvas` with `feedback: true` keeps the picture
it had a tick before, and its commands read it by the canvas's own name (`image("pond" uv)`,
`sprite: pond`): ripples, trails, reaction-diffusion and Shadertoy-style buffers. It is drawn once
per game tick, so its speed doesn't depend on the screen
([docs/drawing.md](docs/drawing.md#canvases-that-build-on-their-last-picture)).
