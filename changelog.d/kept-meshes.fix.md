**Batches of meshes that don't change cost less.** On the desktop, a `meshes` command that hands over the
same lists as in the frame before is not read again, and a `rects` or `riders` command inside a group
with a `post` isn't either.
