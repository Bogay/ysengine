**A hosted game can make meshes.** `mesh-make` and `mesh-free` in a game opened with
`host-open` now reach the renderer that draws it, on the desktop and in the browser, so games
that build their ground or models as they run (chunks, lathes, built towns) show whole in a
`viewport`. They were dropped before, and the meshes were missing.
