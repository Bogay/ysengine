**Meshes and images can load before they are drawn.** The `preload` pick (`pick-preload`) loads
them ahead, on a thread on the desktop, and says how far it is, so a new place doesn't stall its
first frame. `mesh-free` now also gives back the images of a mesh loaded from a file
([docs/3d.md](docs/3d.md#loading-ahead-and-freeing)).
